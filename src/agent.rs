use std::fs::{self, File, OpenOptions};
use std::io::{self, BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::config::{AgentConfig, UpsDriverKind};
use crate::events::{Event, EventHistory, EventKind, EventLogger};
use crate::notify::{Notifier, NotifyTarget};
use crate::shutdown::{self, PlannedCommand, ShutdownOperation, ShutdownRequest};
use crate::ups::{LineState, MicroLinkUpsDriver, MockUpsDriver, UpsDriver, UpsSnapshot};
use crate::AppResult;

const HISTORY_MAX_POINTS: usize = 100_000;
const HISTORY_LOG_REWRITE_INTERVAL_SECS: u64 = 10 * 60;
const LOW_THRESHOLD_CONFIRMATION_SAMPLES: u8 = 2;

#[derive(Debug, Clone)]
pub struct LatestSnapshot {
    pub driver_name: String,
    pub timestamp_secs: u64,
    pub snapshot: UpsSnapshot,
}

#[derive(Debug, Clone, serde::Deserialize, serde::Serialize)]
pub struct HistorySnapshot {
    pub timestamp_secs: u64,
    pub battery_capacity_percent: Option<u8>,
    pub runtime_remaining_secs: Option<u64>,
    pub load_percent: Option<u8>,
    pub line_state: LineState,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShutdownStatusKind {
    Idle,
    Pending,
    Started,
}

#[derive(Debug, Clone)]
pub struct SharedShutdownStatus {
    pub kind: ShutdownStatusKind,
    pub scheduled_at_secs: Option<u64>,
    pub due_at_secs: Option<u64>,
    pub total_delay_secs: Option<u64>,
}

impl Default for SharedShutdownStatus {
    fn default() -> Self {
        Self {
            kind: ShutdownStatusKind::Idle,
            scheduled_at_secs: None,
            due_at_secs: None,
            total_delay_secs: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuntimeCalibrationStatusKind {
    Idle,
    Running,
    Finished,
    Aborted,
    Failed,
}

#[derive(Debug, Clone)]
pub struct SharedRuntimeCalibrationStatus {
    pub kind: RuntimeCalibrationStatusKind,
    pub started_at_secs: Option<u64>,
    pub finished_at_secs: Option<u64>,
    pub updated_at_secs: Option<u64>,
    pub status_value: Option<i32>,
    pub status: Option<String>,
}

impl Default for SharedRuntimeCalibrationStatus {
    fn default() -> Self {
        Self {
            kind: RuntimeCalibrationStatusKind::Idle,
            started_at_secs: None,
            finished_at_secs: None,
            updated_at_secs: None,
            status_value: None,
            status: None,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct SharedAgentState {
    config: Arc<RwLock<AgentConfig>>,
    latest_snapshot: Arc<RwLock<Option<LatestSnapshot>>>,
    last_successful_snapshot_timestamp_secs: Arc<RwLock<Option<u64>>>,
    history: Arc<RwLock<Vec<HistorySnapshot>>>,
    shutdown_status: Arc<RwLock<SharedShutdownStatus>>,
    runtime_calibration_status: Arc<RwLock<SharedRuntimeCalibrationStatus>>,
    energy: Arc<RwLock<EnergyAccumulator>>,
    history_file_lock: Arc<Mutex<()>>,
    history_log_last_rewrite_secs: Arc<RwLock<u64>>,
    event_history: EventHistory,
}

impl SharedAgentState {
    pub fn new(config: AgentConfig) -> Self {
        Self {
            config: Arc::new(RwLock::new(config)),
            latest_snapshot: Arc::new(RwLock::new(None)),
            last_successful_snapshot_timestamp_secs: Arc::new(RwLock::new(None)),
            history: Arc::new(RwLock::new(Vec::new())),
            shutdown_status: Arc::new(RwLock::new(SharedShutdownStatus::default())),
            runtime_calibration_status: Arc::new(RwLock::new(
                SharedRuntimeCalibrationStatus::default(),
            )),
            energy: Arc::new(RwLock::new(EnergyAccumulator::default())),
            history_file_lock: Arc::new(Mutex::new(())),
            history_log_last_rewrite_secs: Arc::new(RwLock::new(0)),
            event_history: EventHistory::default(),
        }
    }

    pub fn config(&self) -> AgentConfig {
        self.config
            .read()
            .ok()
            .map(|guard| guard.clone())
            .unwrap_or_default()
    }

    pub fn replace_config(&self, config: AgentConfig) -> AppResult<()> {
        config.validate()?;
        {
            let mut guard = self
                .config
                .write()
                .map_err(|_| crate::app_error("shared agent config lock is poisoned"))?;
            *guard = config.clone();
        }
        self.trim_history(now_secs(), config.history_retention_secs());
        Ok(())
    }

    pub fn set_snapshot(&self, driver_name: &str, snapshot: &UpsSnapshot) {
        self.set_snapshot_with_health(driver_name, snapshot, true);
    }

    fn set_snapshot_with_health(
        &self,
        driver_name: &str,
        snapshot: &UpsSnapshot,
        successful: bool,
    ) {
        let timestamp = now_secs();
        let mut snapshot = snapshot.clone();
        if let Ok(mut energy) = self.energy.write() {
            energy.apply(&mut snapshot, timestamp);
        }

        let latest = LatestSnapshot {
            driver_name: driver_name.to_string(),
            timestamp_secs: timestamp,
            snapshot: snapshot.clone(),
        };
        if let Ok(mut guard) = self.latest_snapshot.write() {
            *guard = Some(latest);
        }
        if successful {
            if let Ok(mut guard) = self.last_successful_snapshot_timestamp_secs.write() {
                *guard = Some(timestamp);
            }
        }

        let history_point = HistorySnapshot {
            timestamp_secs: timestamp,
            battery_capacity_percent: snapshot.battery_capacity_percent,
            runtime_remaining_secs: snapshot.runtime_remaining_secs,
            load_percent: snapshot.load_percent,
            line_state: snapshot.line_state,
        };
        let config = self.config();
        if let Ok(mut guard) = self.history.write() {
            guard.push(history_point.clone());
            retain_recent_history(&mut guard, timestamp, config.history_retention_secs());
        }

        if let Some(path) = config.telemetry_history_log() {
            if let Err(err) = self.persist_history_sample(&path, &history_point, timestamp) {
                eprintln!(
                    "openapc-agent: failed to write telemetry history {}: {err}",
                    path.display()
                );
            }
        }
    }

    pub fn set_communication_lost(&self, driver_name: &str, message: &str) {
        let mut snapshot = self
            .latest_snapshot()
            .map(|latest| latest.snapshot)
            .unwrap_or_default();
        snapshot.line_state = LineState::Unknown;
        snapshot.battery_capacity_percent = None;
        snapshot.battery_voltage_volts = None;
        snapshot.runtime_remaining_secs = None;
        snapshot.load_percent = None;
        snapshot.energy_kwh = None;
        snapshot.raw_status = Some(message.to_string());
        self.set_snapshot_with_health(driver_name, &snapshot, false);
    }

    pub fn reset_energy(&self) -> f64 {
        if let Ok(mut energy) = self.energy.write() {
            energy.reset(now_secs());
        }
        if let Ok(mut guard) = self.latest_snapshot.write() {
            if let Some(latest) = guard.as_mut() {
                if latest.snapshot.line_state == LineState::Unknown {
                    latest.snapshot.energy_kwh = None;
                } else {
                    latest.snapshot.energy_kwh = Some(0.0);
                }
            }
        }
        0.0
    }

    pub fn latest_snapshot(&self) -> Option<LatestSnapshot> {
        self.latest_snapshot
            .read()
            .ok()
            .and_then(|guard| guard.clone())
    }

    pub fn last_successful_snapshot_timestamp_secs(&self) -> Option<u64> {
        self.last_successful_snapshot_timestamp_secs
            .read()
            .ok()
            .and_then(|guard| *guard)
    }

    pub fn history(&self) -> Vec<HistorySnapshot> {
        self.history
            .read()
            .ok()
            .map(|guard| guard.clone())
            .unwrap_or_default()
    }

    pub fn load_history_from_file(&self, path: &Path) -> io::Result<usize> {
        let _guard = self.lock_history_file()?;
        let file = match File::open(path) {
            Ok(file) => file,
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(0),
            Err(err) => return Err(err),
        };

        let now = now_secs();
        let cutoff = now.saturating_sub(self.config().history_retention_secs());
        let mut points = Vec::new();
        for line in BufReader::new(file).lines() {
            let line = line?;
            if let Ok(point) = serde_json::from_str::<HistorySnapshot>(&line) {
                if point.timestamp_secs >= cutoff {
                    points.push(point);
                }
            }
        }

        points.sort_by_key(|point| point.timestamp_secs);
        if points.len() > HISTORY_MAX_POINTS {
            let remove = points.len() - HISTORY_MAX_POINTS;
            points.drain(0..remove);
        }
        let loaded = points.len();

        if let Ok(mut guard) = self.history.write() {
            *guard = points;
        }
        if let Ok(mut guard) = self.history_log_last_rewrite_secs.write() {
            *guard = now_secs();
        }
        self.write_history_to_file_locked(path)?;
        Ok(loaded)
    }

    fn trim_history(&self, timestamp_secs: u64, retention_secs: u64) {
        if let Ok(mut guard) = self.history.write() {
            retain_recent_history(&mut guard, timestamp_secs, retention_secs);
        }
    }

    pub fn shutdown_status(&self) -> SharedShutdownStatus {
        self.shutdown_status
            .read()
            .ok()
            .map(|guard| guard.clone())
            .unwrap_or_default()
    }

    fn set_shutdown_status(&self, status: SharedShutdownStatus) {
        if let Ok(mut guard) = self.shutdown_status.write() {
            *guard = status;
        }
    }

    pub fn runtime_calibration_status(&self) -> SharedRuntimeCalibrationStatus {
        self.runtime_calibration_status
            .read()
            .ok()
            .map(|guard| guard.clone())
            .unwrap_or_default()
    }

    pub fn set_runtime_calibration_status(&self, status: SharedRuntimeCalibrationStatus) {
        if let Ok(mut guard) = self.runtime_calibration_status.write() {
            *guard = status;
        }
    }

    pub fn event_history(&self) -> EventHistory {
        self.event_history.clone()
    }

    fn persist_history_sample(
        &self,
        path: &Path,
        point: &HistorySnapshot,
        timestamp_secs: u64,
    ) -> io::Result<()> {
        let _guard = self.lock_history_file()?;
        append_history_point_to_file(path, point)?;

        let should_rewrite = self
            .history_log_last_rewrite_secs
            .read()
            .map(|guard| timestamp_secs.saturating_sub(*guard) >= HISTORY_LOG_REWRITE_INTERVAL_SECS)
            .unwrap_or(false);
        if should_rewrite {
            self.write_history_to_file_locked(path)?;
            if let Ok(mut guard) = self.history_log_last_rewrite_secs.write() {
                *guard = timestamp_secs;
            }
        }

        Ok(())
    }

    fn write_history_to_file_locked(&self, path: &Path) -> io::Result<()> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent)?;
            }
        }

        let temp_path = history_rewrite_temp_path(path);
        let mut file = File::create(&temp_path)?;
        for point in self.history() {
            serde_json::to_writer(&mut file, &point).map_err(io::Error::other)?;
            file.write_all(b"\n")?;
        }
        file.flush()?;
        file.sync_all()?;
        fs::rename(&temp_path, path).inspect_err(|_| {
            let _ = fs::remove_file(&temp_path);
        })
    }

    fn lock_history_file(&self) -> io::Result<std::sync::MutexGuard<'_, ()>> {
        self.history_file_lock
            .lock()
            .map_err(|_| io::Error::other("telemetry history lock is poisoned"))
    }
}

fn append_history_point_to_file(path: &Path, point: &HistorySnapshot) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }

    let mut file = OpenOptions::new().create(true).append(true).open(path)?;
    serde_json::to_writer(&mut file, point).map_err(io::Error::other)?;
    file.write_all(b"\n")
}

fn history_rewrite_temp_path(path: &Path) -> PathBuf {
    let mut temp = path.to_path_buf();
    let extension = temp
        .extension()
        .and_then(|value| value.to_str())
        .map(|value| format!("{value}.tmp"))
        .unwrap_or_else(|| "tmp".to_string());
    temp.set_extension(extension);
    temp
}

fn retain_recent_history(
    history: &mut Vec<HistorySnapshot>,
    timestamp_secs: u64,
    retention_secs: u64,
) {
    let cutoff = timestamp_secs.saturating_sub(retention_secs);
    history.retain(|point| point.timestamp_secs >= cutoff);
    if history.len() > HISTORY_MAX_POINTS {
        let remove = history.len() - HISTORY_MAX_POINTS;
        history.drain(0..remove);
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct EnergyAccumulator {
    total_kwh: f64,
    last_timestamp_secs: Option<u64>,
    last_native_energy_kwh: Option<f64>,
}

impl EnergyAccumulator {
    fn apply(&mut self, snapshot: &mut UpsSnapshot, timestamp_secs: u64) {
        let native_energy_kwh = finite_non_negative(snapshot.energy_kwh);
        if snapshot.line_state == LineState::Unknown {
            self.last_timestamp_secs = None;
            self.last_native_energy_kwh = native_energy_kwh;
            snapshot.energy_kwh = None;
            return;
        }

        if let Some(previous_timestamp) = self.last_timestamp_secs {
            let elapsed_secs = timestamp_secs.saturating_sub(previous_timestamp);
            if elapsed_secs > 0 {
                if let Some(current) = native_energy_kwh {
                    if let Some(previous) = self.last_native_energy_kwh {
                        if current >= previous {
                            self.total_kwh += current - previous;
                        }
                    }
                } else if let Some(watts) = estimated_output_watts(snapshot) {
                    self.total_kwh += watts * elapsed_secs as f64 / 3_600_000.0;
                }
            }
        }

        self.last_timestamp_secs = Some(timestamp_secs);
        self.last_native_energy_kwh = native_energy_kwh;
        snapshot.energy_kwh = Some(self.total_kwh);
    }

    fn reset(&mut self, timestamp_secs: u64) {
        self.total_kwh = 0.0;
        self.last_timestamp_secs = Some(timestamp_secs);
    }
}

fn finite_non_negative(value: Option<f64>) -> Option<f64> {
    value.filter(|value| value.is_finite() && *value >= 0.0)
}

fn estimated_output_watts(snapshot: &UpsSnapshot) -> Option<f64> {
    let load_percent = snapshot.load_percent?;
    let max_watts = snapshot
        .model
        .as_deref()
        .and_then(estimated_max_watts_from_model)
        .unwrap_or(700.0);
    Some(max_watts * f64::from(load_percent) / 100.0)
}

fn estimated_max_watts_from_model(model: &str) -> Option<f64> {
    let rating = first_model_rating(model)?;
    Some(rating * 0.7)
}

fn first_model_rating(model: &str) -> Option<f64> {
    let mut current = String::new();
    for ch in model.chars().chain(std::iter::once(' ')) {
        if ch.is_ascii_digit() {
            current.push(ch);
            continue;
        }

        if !current.is_empty() {
            if let Ok(value) = current.parse::<u16>() {
                if (250..=5000).contains(&value) {
                    return Some(f64::from(value));
                }
            }
            current.clear();
        }
    }
    None
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

#[derive(Debug, Clone)]
pub struct AgentOptions {
    pub config_path: Option<PathBuf>,
    pub mock_state_file: Option<PathBuf>,
    pub ups_driver: Option<UpsDriverKind>,
    pub serial_port: Option<PathBuf>,
    pub serial_baud_rate: Option<u32>,
    pub usb_hidraw_path: Option<PathBuf>,
    pub usb_report_id: Option<u8>,
    pub usb_report_size: Option<usize>,
    pub once: bool,
    pub probe_only: bool,
    pub execute_shutdown: bool,
    pub poll_interval_secs: Option<u64>,
    pub shutdown_delay_secs: Option<u64>,
}

impl AgentOptions {
    pub fn from_env_args() -> AppResult<Self> {
        let mut options = Self {
            config_path: None,
            mock_state_file: None,
            ups_driver: None,
            serial_port: None,
            serial_baud_rate: None,
            usb_hidraw_path: None,
            usb_report_id: None,
            usb_report_size: None,
            once: false,
            probe_only: false,
            execute_shutdown: false,
            poll_interval_secs: None,
            shutdown_delay_secs: None,
        };

        let mut args = std::env::args().skip(1);
        while let Some(arg) = args.next() {
            match arg.as_str() {
                "--config" => {
                    options.config_path =
                        Some(PathBuf::from(expect_string_value(&arg, args.next())?))
                }
                "--mock-state" => {
                    options.mock_state_file =
                        Some(PathBuf::from(expect_string_value(&arg, args.next())?))
                }
                "--driver" | "--ups-driver" => {
                    let value = expect_string_value(&arg, args.next())?;
                    options.ups_driver = Some(UpsDriverKind::parse(&value)?);
                }
                "--serial-port" | "--serial-path" => {
                    options.serial_port =
                        Some(PathBuf::from(expect_string_value(&arg, args.next())?))
                }
                "--serial-baud" | "--serial-baud-rate" | "--baud" => {
                    options.serial_baud_rate = Some(expect_u32_value(&arg, args.next())?)
                }
                "--usb-device" | "--usb-path" | "--usb-hiddev" | "--usb-hiddev-path"
                | "--hiddev" | "--usb-hidraw" | "--usb-hidraw-path" | "--hidraw" => {
                    options.usb_hidraw_path =
                        Some(PathBuf::from(expect_string_value(&arg, args.next())?))
                }
                "--usb-report-id" => {
                    options.usb_report_id = Some(expect_u8_value(&arg, args.next())?)
                }
                "--usb-report-size" => {
                    options.usb_report_size = Some(expect_usize_value(&arg, args.next())?)
                }
                "--once" => options.once = true,
                "--probe" | "--snapshot" | "--print-snapshot" => options.probe_only = true,
                "--execute-shutdown" => options.execute_shutdown = true,
                "--poll-seconds" => {
                    options.poll_interval_secs =
                        Some(expect_u64_value("--poll-seconds", args.next())?)
                }
                "--shutdown-delay" => {
                    options.shutdown_delay_secs =
                        Some(expect_u64_value("--shutdown-delay", args.next())?)
                }
                "-h" | "--help" => {
                    print_agent_usage();
                    std::process::exit(0);
                }
                _ => return Err(crate::app_error(format!("unknown argument: {arg}"))),
            }
        }

        Ok(options)
    }
}

pub fn run_from_options(options: AgentOptions) -> AppResult<()> {
    // Try to auto-detect config file if not specified
    let config_path = options.config_path.or_else(|| {
        let candidates = [
            "/etc/openapc/openapc.toml",
            "/usr/local/etc/openapc/openapc.toml",
        ];
        candidates
            .iter()
            .find(|path| std::path::Path::new(path).exists())
            .map(std::path::PathBuf::from)
    });

    let mut config = AgentConfig::from_optional_file(config_path.as_deref())?;
    if let Some(path) = options.mock_state_file {
        config.mock_state_file = Some(path);
    }
    if let Some(driver) = options.ups_driver {
        config.ups_driver = driver;
    }
    if let Some(path) = options.serial_port {
        config.serial_port = Some(path);
    }
    if let Some(baud_rate) = options.serial_baud_rate {
        config.serial_baud_rate = Some(baud_rate);
    }
    if let Some(path) = options.usb_hidraw_path {
        config.usb_hidraw_path = Some(path);
    }
    if let Some(report_id) = options.usb_report_id {
        config.usb_report_id = report_id;
    }
    if let Some(report_size) = options.usb_report_size {
        config.usb_report_size = report_size;
    }
    if let Some(seconds) = options.poll_interval_secs {
        config.poll_interval_secs = seconds;
    }
    if let Some(seconds) = options.shutdown_delay_secs {
        config.shutdown_delay_secs = seconds;
    }
    if options.execute_shutdown {
        config.execute_shutdown = true;
    }
    validate_runtime_options(&config, options.once)?;

    let mut driver = build_ups_driver(&config)?;
    if options.probe_only {
        return print_ups_snapshot(&mut driver);
    }

    let shared_state = SharedAgentState::new(config.clone());
    let event_history = shared_state.event_history();
    if let Some(path) = &config.event_log {
        if let Err(err) = event_history.load_from_file(path) {
            eprintln!(
                "openapc-agent: failed to load event history from {}: {err}",
                path.display()
            );
        }
        if let Err(err) = event_history.load_read_state_from_file(path) {
            eprintln!(
                "openapc-agent: failed to load event read state for {}: {err}",
                path.display()
            );
        }
    }
    if let Some(path) = config.telemetry_history_log() {
        if let Err(err) = shared_state.load_history_from_file(&path) {
            eprintln!(
                "openapc-agent: failed to load telemetry history from {}: {err}",
                path.display()
            );
        }
    }
    let logger = EventLogger::new(config.event_log.clone()).with_history(event_history);
    if !options.once {
        if let Some(addr) =
            crate::api::spawn_api_server(&config, config_path.clone(), shared_state.clone())?
        {
            logger.log(&Event::new(
                EventKind::Info,
                format!("OpenAPC REST API listening on http://{addr}"),
            ))?;
        }
    }

    let notifier = Notifier::default();
    let target = if config.notify_all {
        NotifyTarget::All
    } else {
        NotifyTarget::Users(Vec::new())
    };

    run_agent_with_state(
        config,
        driver,
        logger,
        notifier,
        target,
        options.once,
        Some(shared_state),
    )
}

fn validate_runtime_options(config: &AgentConfig, once: bool) -> AppResult<()> {
    config.validate()?;

    if once && config.execute_shutdown {
        return Err(crate::app_error(
            "--once cannot be used when real shutdown execution is enabled",
        ));
    }

    Ok(())
}

fn build_ups_driver(config: &AgentConfig) -> AppResult<Box<dyn UpsDriver>> {
    let result = match config.ups_driver {
        UpsDriverKind::Mock => {
            Ok(Box::new(MockUpsDriver::new(config.mock_state_file.clone())) as Box<dyn UpsDriver>)
        }
        UpsDriverKind::Serial => build_serial_ups_driver(config),
        UpsDriverKind::Usb => build_usb_ups_driver(config),
    };

    // If USB or Serial driver fails with permission error, provide helpful message
    if let Err(ref err) = result {
        let err_str = err.to_string();
        if err_str.contains("Permission denied") || err_str.contains("permission denied") {
            return Err(crate::app_error(format!(
                "{}\n\nHint: USB and serial UPS devices require root permissions.\n\
                 Run with sudo, or add your user to the appropriate group (dialout, plugdev).\n\
                 Example: sudo openapc-agent --config /etc/openapc/openapc.toml",
                err_str
            )));
        }
    }

    result
}

fn print_ups_snapshot(driver: &mut dyn UpsDriver) -> AppResult<()> {
    let snapshot = driver.snapshot()?;
    println!("driver={}", driver.name());
    println!("line_state={}", snapshot.line_state);
    if let Some(value) = snapshot.battery_capacity_percent {
        println!("battery_capacity_percent={value}");
    }
    if let Some(value) = snapshot.runtime_remaining_secs {
        println!("runtime_remaining_secs={value}");
    }
    if let Some(value) = snapshot.load_percent {
        println!("load_percent={value}");
    }
    if let Some(value) = snapshot.model {
        println!("model={value}");
    }
    if let Some(value) = snapshot.serial {
        println!("serial={value}");
    }
    if let Some(value) = snapshot.raw_status {
        println!("raw_status={value}");
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn build_serial_ups_driver(config: &AgentConfig) -> AppResult<Box<dyn UpsDriver>> {
    let path = config.serial_port.as_ref().ok_or_else(|| {
        crate::app_error("serial UPS driver requires serial.port or --serial-port")
    })?;

    if config.serial_baud_rate == Some(crate::upslink::UPSLINK_SERIAL_BAUD_RATE) {
        return Ok(Box::new(crate::linux::open_upslink_serial(path)?));
    }

    match crate::linux::open_microlink_serial_auto(path, config.serial_baud_rate, None) {
        Ok(translator) => Ok(Box::new(
            MicroLinkUpsDriver::new("microlink-serial", translator).with_pending_blob(),
        )),
        Err(microlink_err) if config.serial_baud_rate.is_none() => {
            match crate::linux::open_upslink_serial(path) {
                Ok(driver) => Ok(Box::new(driver)),
                Err(upslink_err) => Err(crate::app_error(format!(
                    "failed to open serial UPS device {} (microlink: {microlink_err}; upslink: {upslink_err})",
                    path.display()
                ))),
            }
        }
        Err(err) => Err(err),
    }
}

#[cfg(not(target_os = "linux"))]
fn build_serial_ups_driver(_config: &AgentConfig) -> AppResult<Box<dyn UpsDriver>> {
    Err(crate::app_error(
        "serial UPS driver is currently implemented for Linux only",
    ))
}

#[cfg(target_os = "linux")]
fn build_usb_ups_driver(config: &AgentConfig) -> AppResult<Box<dyn UpsDriver>> {
    if let Some(path) = &config.usb_hidraw_path {
        if crate::linux::is_hiddev_device_path(path) {
            return Ok(Box::new(crate::linux::open_hiddev_standard_ups(path)?));
        }

        let translator = crate::linux::open_microlink_usb_device(
            path,
            config.usb_report_id,
            config.usb_report_size,
        )?;
        return Ok(Box::new(MicroLinkUpsDriver::new(
            "microlink-usb",
            translator,
        )));
    }

    if let Some(driver) = crate::linux::open_first_hiddev_standard_ups()? {
        Ok(Box::new(driver))
    } else {
        let translator = crate::linux::open_first_microlink_usb_device(
            config.usb_report_id,
            config.usb_report_size,
        )?;
        Ok(Box::new(MicroLinkUpsDriver::new(
            "microlink-usb",
            translator,
        )))
    }
}

#[cfg(not(target_os = "linux"))]
fn build_usb_ups_driver(_config: &AgentConfig) -> AppResult<Box<dyn UpsDriver>> {
    Err(crate::app_error(
        "USB hidraw UPS driver is currently implemented for Linux only",
    ))
}

pub fn run_agent<D: UpsDriver>(
    config: AgentConfig,
    driver: D,
    logger: EventLogger,
    notifier: Notifier,
    notify_target: NotifyTarget,
    once: bool,
) -> AppResult<()> {
    run_agent_with_state(config, driver, logger, notifier, notify_target, once, None)
}

#[derive(Debug, Clone, Copy)]
struct PendingShutdown {
    scheduled_at_secs: u64,
    due_at_secs: u64,
    due_at: Instant,
    total_delay_secs: u64,
}

#[derive(Debug, Clone, Copy)]
enum ShutdownState {
    Idle,
    Pending(PendingShutdown),
    Started,
}

fn run_agent_with_state<D: UpsDriver>(
    config: AgentConfig,
    mut driver: D,
    logger: EventLogger,
    notifier: Notifier,
    notify_target: NotifyTarget,
    once: bool,
    shared_state: Option<SharedAgentState>,
) -> AppResult<()> {
    let mut shutdown_state = ShutdownState::Idle;
    let mut previous: Option<UpsSnapshot> = None;
    let mut previous_line_state: Option<LineState> = None;
    let mut low_battery_state = LowThresholdState::default();
    let mut low_runtime_state = LowThresholdState::default();

    logger.log(&Event::new(
        EventKind::Info,
        format!("openapc-agent started with {} UPS driver", driver.name()),
    ))?;

    loop {
        let current_config = shared_state
            .as_ref()
            .map(SharedAgentState::config)
            .unwrap_or_else(|| config.clone());
        let current_notify_target = if shared_state.is_some() {
            notify_target_for_config(&current_config)
        } else {
            notify_target.clone()
        };

        let snapshot = match driver.snapshot() {
            Ok(snapshot) => snapshot,
            Err(err) => {
                let message = format!("UPS snapshot failed: {err}");
                if let Some(shared_state) = &shared_state {
                    shared_state.set_communication_lost(driver.name(), &message);
                }
                emit_line_state_event(
                    &logger,
                    &notifier,
                    &current_notify_target,
                    &mut previous_line_state,
                    LineState::Unknown,
                    message,
                )?;
                if once {
                    return Err(err);
                }
                thread::sleep(Duration::from_secs(current_config.poll_interval_secs));
                continue;
            }
        };

        if let Some(shared_state) = &shared_state {
            shared_state.set_snapshot(driver.name(), &snapshot);
        }

        let low_battery = low_battery_state.observe(
            snapshot.battery_capacity_percent,
            current_config.low_battery_percent,
        );
        let low_runtime = low_runtime_state.observe(
            snapshot.runtime_remaining_secs,
            current_config.low_runtime_secs,
        );
        let thresholds = LowThresholdObservations {
            battery: low_battery,
            runtime: low_runtime,
        };

        emit_state_events(
            &StateEventContext {
                config: &current_config,
                logger: &logger,
                notifier: &notifier,
                notify_target: &current_notify_target,
            },
            previous.as_ref(),
            &mut previous_line_state,
            thresholds,
            &snapshot,
        )?;

        update_shutdown_state(
            &current_config,
            &logger,
            &mut driver,
            &snapshot,
            thresholds,
            &mut shutdown_state,
            shared_state.as_ref(),
        )?;

        previous = Some(snapshot);

        if once {
            break;
        }

        thread::sleep(Duration::from_secs(current_config.poll_interval_secs));
    }

    Ok(())
}

fn notify_target_for_config(config: &AgentConfig) -> NotifyTarget {
    if config.notify_all {
        NotifyTarget::All
    } else {
        NotifyTarget::Users(Vec::new())
    }
}

fn update_shutdown_state<D: UpsDriver>(
    config: &AgentConfig,
    logger: &EventLogger,
    driver: &mut D,
    snapshot: &UpsSnapshot,
    thresholds: LowThresholdObservations,
    state: &mut ShutdownState,
    shared_state: Option<&SharedAgentState>,
) -> AppResult<()> {
    match *state {
        ShutdownState::Pending(_) if snapshot.line_state == LineState::Online => {
            logger.log(&Event::new(
                EventKind::Info,
                "shutdown cancelled because UPS input power is online",
            ))?;
            *state = ShutdownState::Idle;
            publish_shutdown_state(shared_state, *state);
        }
        _ => {}
    }

    match *state {
        ShutdownState::Idle
            if should_shutdown(snapshot, thresholds.battery, thresholds.runtime) =>
        {
            *state = ShutdownState::Pending(schedule_shutdown(config, logger)?);
            publish_shutdown_state(shared_state, *state);
        }
        ShutdownState::Pending(plan) if Instant::now() >= plan.due_at => {
            if should_shutdown(snapshot, thresholds.battery, thresholds.runtime) {
                match start_shutdown(config, logger, driver) {
                    Ok(()) => {
                        *state = ShutdownState::Started;
                        publish_shutdown_state(shared_state, *state);
                    }
                    Err(err) => {
                        logger.log(&Event::new(
                            EventKind::Info,
                            format!("shutdown execution failed; will retry if thresholds remain low: {err}"),
                        ))?;
                        *state = ShutdownState::Idle;
                        publish_shutdown_state(shared_state, *state);
                    }
                }
            } else {
                logger.log(&Event::new(
                    EventKind::Info,
                    format!(
                        "shutdown cancelled after {} second delay because thresholds recovered",
                        plan.total_delay_secs
                    ),
                ))?;
                *state = ShutdownState::Idle;
                publish_shutdown_state(shared_state, *state);
            }
        }
        _ => {}
    }

    Ok(())
}

fn publish_shutdown_state(shared_state: Option<&SharedAgentState>, state: ShutdownState) {
    let Some(shared_state) = shared_state else {
        return;
    };
    let status = match state {
        ShutdownState::Idle => SharedShutdownStatus::default(),
        ShutdownState::Pending(plan) => SharedShutdownStatus {
            kind: ShutdownStatusKind::Pending,
            scheduled_at_secs: Some(plan.scheduled_at_secs),
            due_at_secs: Some(plan.due_at_secs),
            total_delay_secs: Some(plan.total_delay_secs),
        },
        ShutdownState::Started => SharedShutdownStatus {
            kind: ShutdownStatusKind::Started,
            scheduled_at_secs: None,
            due_at_secs: None,
            total_delay_secs: None,
        },
    };
    shared_state.set_shutdown_status(status);
}

struct StateEventContext<'a> {
    config: &'a AgentConfig,
    logger: &'a EventLogger,
    notifier: &'a Notifier,
    notify_target: &'a NotifyTarget,
}

fn emit_state_events(
    context: &StateEventContext<'_>,
    previous: Option<&UpsSnapshot>,
    previous_line_state: &mut Option<LineState>,
    thresholds: LowThresholdObservations,
    current: &UpsSnapshot,
) -> AppResult<()> {
    emit_line_state_event(
        context.logger,
        context.notifier,
        context.notify_target,
        previous_line_state,
        current.line_state,
        "UPS line state is unknown",
    )?;

    if thresholds.battery.crossed_low {
        context.logger.log(&Event::new(
            EventKind::LowBattery,
            format!(
                "UPS battery capacity is {}%",
                current.battery_capacity_percent.unwrap_or(0)
            ),
        ))?;
    }

    if thresholds.runtime.crossed_low {
        context.logger.log(&Event::new(
            EventKind::RuntimeLow,
            format!(
                "UPS runtime remaining is {} seconds",
                current.runtime_remaining_secs.unwrap_or(0)
            ),
        ))?;
    }

    if crossed_upper_percent_threshold(
        previous.and_then(|snapshot| snapshot.load_percent),
        current.load_percent,
        context.config.output_load_threshold_percent,
    ) {
        context.logger.log(&Event::new(
            EventKind::OutputLoadHigh,
            format!(
                "UPS output load is {}%; event threshold is >{}%",
                current.load_percent.unwrap_or(0),
                context.config.output_load_threshold_percent
            ),
        ))?;
    }

    Ok(())
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct LowThresholdState {
    consecutive_low_samples: u8,
    confirmed_low: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct LowThresholdObservation {
    crossed_low: bool,
    confirmed_low: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct LowThresholdObservations {
    battery: LowThresholdObservation,
    runtime: LowThresholdObservation,
}

impl LowThresholdState {
    fn observe<T: Ord>(&mut self, current: Option<T>, threshold: T) -> LowThresholdObservation {
        let Some(current) = current else {
            self.consecutive_low_samples = 0;
            self.confirmed_low = false;
            return LowThresholdObservation::default();
        };

        if current > threshold {
            self.consecutive_low_samples = 0;
            self.confirmed_low = false;
            return LowThresholdObservation::default();
        }

        let was_confirmed = self.confirmed_low;
        self.consecutive_low_samples = self
            .consecutive_low_samples
            .saturating_add(1)
            .min(LOW_THRESHOLD_CONFIRMATION_SAMPLES);
        self.confirmed_low = self.consecutive_low_samples >= LOW_THRESHOLD_CONFIRMATION_SAMPLES;

        LowThresholdObservation {
            crossed_low: !was_confirmed && self.confirmed_low,
            confirmed_low: self.confirmed_low,
        }
    }
}

fn emit_line_state_event(
    logger: &EventLogger,
    notifier: &Notifier,
    notify_target: &NotifyTarget,
    previous_line_state: &mut Option<LineState>,
    current_line_state: LineState,
    unknown_message: impl Into<String>,
) -> AppResult<()> {
    if previous_line_state
        .map(|line_state| line_state == current_line_state)
        .unwrap_or(false)
    {
        return Ok(());
    }

    *previous_line_state = Some(current_line_state);
    match current_line_state {
        LineState::Online => {
            let event = Event::new(EventKind::Online, "UPS input power is online");
            logger.log(&event)?;
        }
        LineState::OnBattery => {
            let event = Event::new(EventKind::OnBattery, "UPS is running on battery");
            logger.log(&event)?;
            let _ = notifier.notify(notify_target, "OpenAPC", &event.message);
        }
        LineState::Unknown => {
            let event = Event::new(EventKind::CommunicationLost, unknown_message);
            logger.log(&event)?;
        }
    }

    Ok(())
}

fn crossed_upper_percent_threshold(
    previous: Option<u8>,
    current: Option<u8>,
    threshold: u8,
) -> bool {
    let Some(current) = current else {
        return false;
    };
    if current <= threshold {
        return false;
    }
    previous.map(|value| value <= threshold).unwrap_or(true)
}

fn should_shutdown(
    snapshot: &UpsSnapshot,
    low_battery: LowThresholdObservation,
    low_runtime: LowThresholdObservation,
) -> bool {
    if snapshot.line_state != LineState::OnBattery {
        return false;
    }

    low_battery.confirmed_low || low_runtime.confirmed_low
}

fn schedule_shutdown(config: &AgentConfig, logger: &EventLogger) -> AppResult<PendingShutdown> {
    let request = ShutdownRequest {
        delay_secs: config.shutdown_delay_secs,
        grace_secs: config.shutdown_grace_secs,
        message: "OpenAPC has initiated a system shutdown.".to_string(),
        execute: config.execute_shutdown,
        operation: ShutdownOperation::Halt,
    };

    let total_delay_secs = request.delay_secs.saturating_add(request.grace_secs);
    logger.log(&Event::new(
        EventKind::ShutdownScheduled,
        format!(
            "shutdown scheduled in {} seconds (execute={})",
            total_delay_secs, request.execute
        ),
    ))?;

    let scheduled_at_secs = now_secs();
    Ok(PendingShutdown {
        scheduled_at_secs,
        due_at_secs: scheduled_at_secs.saturating_add(total_delay_secs),
        due_at: Instant::now() + Duration::from_secs(total_delay_secs),
        total_delay_secs,
    })
}

fn start_shutdown<D: UpsDriver>(
    config: &AgentConfig,
    logger: &EventLogger,
    driver: &mut D,
) -> AppResult<()> {
    start_shutdown_with_executor(
        config,
        logger,
        driver,
        shutdown::schedule_host_shutdown,
        shutdown::execute_now,
    )
}

fn start_shutdown_with_executor<D: UpsDriver>(
    config: &AgentConfig,
    logger: &EventLogger,
    driver: &mut D,
    queue_shutdown: impl FnOnce(&ShutdownRequest) -> AppResult<PlannedCommand>,
    execute_shutdown: impl FnOnce(&ShutdownRequest) -> AppResult<PlannedCommand>,
) -> AppResult<()> {
    let request = ShutdownRequest {
        delay_secs: 0,
        grace_secs: config.shutdown_grace_secs,
        message: "OpenAPC has initiated a system shutdown.".to_string(),
        execute: config.execute_shutdown,
        operation: ShutdownOperation::Halt,
    };

    logger.log(&Event::new(
        EventKind::ShutdownStarted,
        format!("shutdown command starting (execute={})", request.execute),
    ))?;

    let planned = queue_shutdown(&request)?;
    logger.log(&Event::new(
        EventKind::Info,
        format!("host shutdown queued: {}", planned.render()),
    ))?;

    schedule_ups_power_off(config, logger, driver)?;

    let planned = execute_shutdown(&request)?;
    logger.log(&Event::new(
        EventKind::Info,
        format!(
            "shutdown command {}: {}",
            if planned.execute {
                "executed"
            } else {
                "dry-run"
            },
            planned.render()
        ),
    ))?;

    Ok(())
}

fn schedule_ups_power_off<D: UpsDriver>(
    config: &AgentConfig,
    logger: &EventLogger,
    driver: &mut D,
) -> AppResult<()> {
    if !config.ups_turn_off_on_shutdown {
        return Ok(());
    }

    if !config.execute_shutdown {
        logger.log(&Event::new(
            EventKind::Info,
            "UPS output power-off skipped because shutdown execution is disabled",
        ))?;
        return Ok(());
    }

    match driver.schedule_power_off(config.ups_turn_off_delay_secs) {
        Ok(()) => logger.log(&Event::new(
            EventKind::Info,
            format!(
                "UPS output power-off scheduled in {} seconds",
                config.ups_turn_off_delay_secs
            ),
        ))?,
        Err(err) => logger.log(&Event::new(
            EventKind::Info,
            format!("UPS output power-off request failed: {err}"),
        ))?,
    };

    Ok(())
}

fn expect_string_value(name: &str, value: Option<String>) -> AppResult<String> {
    let value = value.ok_or_else(|| crate::app_error(format!("{name} requires a value")))?;
    Ok(value)
}

fn expect_u64_value(name: &str, value: Option<String>) -> AppResult<u64> {
    Ok(expect_string_value(name, value)?.parse::<u64>()?)
}

fn expect_u32_value(name: &str, value: Option<String>) -> AppResult<u32> {
    Ok(expect_string_value(name, value)?.parse::<u32>()?)
}

fn expect_u8_value(name: &str, value: Option<String>) -> AppResult<u8> {
    Ok(expect_string_value(name, value)?.parse::<u8>()?)
}

fn expect_usize_value(name: &str, value: Option<String>) -> AppResult<usize> {
    Ok(expect_string_value(name, value)?.parse::<usize>()?)
}

pub fn print_agent_usage() {
    println!(
        "Usage: openapc-agent [--config PATH] [--driver mock|serial|usb] [--serial-port PATH] [--serial-baud N] [--usb-device PATH] [--probe] [--once] [--poll-seconds N] [--shutdown-delay N] [--execute-shutdown]"
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn low_threshold_requires_consecutive_low_samples() {
        let mut state = LowThresholdState::default();

        assert_eq!(
            state.observe(Some(90), 15),
            LowThresholdObservation::default()
        );
        assert_eq!(
            state.observe(Some(0), 15),
            LowThresholdObservation {
                crossed_low: false,
                confirmed_low: false,
            }
        );
        assert_eq!(
            state.observe(Some(0), 15),
            LowThresholdObservation {
                crossed_low: true,
                confirmed_low: true,
            }
        );
        assert_eq!(
            state.observe(Some(0), 15),
            LowThresholdObservation {
                crossed_low: false,
                confirmed_low: true,
            }
        );
        assert_eq!(
            state.observe(Some(20), 15),
            LowThresholdObservation::default()
        );
    }

    #[test]
    fn low_threshold_confirmation_resets_on_missing_sample() {
        let mut state = LowThresholdState::default();

        assert_eq!(
            state.observe(Some(0), 15),
            LowThresholdObservation {
                crossed_low: false,
                confirmed_low: false,
            }
        );
        assert_eq!(state.observe(None, 15), LowThresholdObservation::default());
        assert_eq!(
            state.observe(Some(0), 15),
            LowThresholdObservation {
                crossed_low: false,
                confirmed_low: false,
            }
        );
        assert_eq!(
            state.observe(Some(0), 15),
            LowThresholdObservation {
                crossed_low: true,
                confirmed_low: true,
            }
        );
    }

    #[test]
    fn low_threshold_works_for_runtime_values() {
        let mut state = LowThresholdState::default();

        assert_eq!(
            state.observe(Some(60_u64), 120_u64),
            LowThresholdObservation {
                crossed_low: false,
                confirmed_low: false,
            }
        );
        assert_eq!(
            state.observe(Some(60_u64), 120_u64),
            LowThresholdObservation {
                crossed_low: true,
                confirmed_low: true,
            }
        );
        assert_eq!(
            state.observe(Some(180_u64), 120_u64),
            LowThresholdObservation::default()
        );
    }

    #[test]
    fn upper_percent_threshold_fires_only_when_crossed_or_initially_high() {
        assert!(crossed_upper_percent_threshold(None, Some(101), 100));
        assert!(crossed_upper_percent_threshold(Some(100), Some(101), 100));
        assert!(!crossed_upper_percent_threshold(Some(101), Some(101), 100));
        assert!(!crossed_upper_percent_threshold(Some(99), Some(100), 100));
        assert!(!crossed_upper_percent_threshold(Some(95), Some(99), 100));
    }

    #[test]
    fn low_battery_event_ignores_single_zero_capacity_sample() {
        let config = AgentConfig::default();
        let history = EventHistory::default();
        let logger = EventLogger::new(None).with_history(history.clone());
        let notifier = Notifier::disabled();
        let target = NotifyTarget::Users(Vec::new());
        let mut previous_line_state = Some(LineState::Online);
        let previous = UpsSnapshot {
            battery_capacity_percent: Some(95),
            ..UpsSnapshot::default()
        };
        let current = UpsSnapshot {
            battery_capacity_percent: Some(0),
            ..UpsSnapshot::default()
        };
        let mut threshold_state = LowThresholdState::default();
        let low_battery = threshold_state.observe(
            previous.battery_capacity_percent,
            config.low_battery_percent,
        );
        assert!(!low_battery.confirmed_low);
        let low_battery =
            threshold_state.observe(current.battery_capacity_percent, config.low_battery_percent);

        emit_state_events(
            &StateEventContext {
                config: &config,
                logger: &logger,
                notifier: &notifier,
                notify_target: &target,
            },
            Some(&previous),
            &mut previous_line_state,
            LowThresholdObservations {
                battery: low_battery,
                ..LowThresholdObservations::default()
            },
            &current,
        )
        .expect("state events");

        assert!(history
            .recent(10)
            .iter()
            .all(|event| event.kind != EventKind::LowBattery));
    }

    #[test]
    fn low_battery_event_fires_after_confirmed_low_capacity() {
        let config = AgentConfig::default();
        let history = EventHistory::default();
        let logger = EventLogger::new(None).with_history(history.clone());
        let notifier = Notifier::disabled();
        let target = NotifyTarget::Users(Vec::new());
        let mut previous_line_state = Some(LineState::Online);
        let previous = UpsSnapshot {
            battery_capacity_percent: Some(0),
            ..UpsSnapshot::default()
        };
        let current = UpsSnapshot {
            battery_capacity_percent: Some(0),
            ..UpsSnapshot::default()
        };
        let mut threshold_state = LowThresholdState::default();
        assert!(
            !threshold_state
                .observe(
                    previous.battery_capacity_percent,
                    config.low_battery_percent
                )
                .confirmed_low
        );
        let low_battery =
            threshold_state.observe(current.battery_capacity_percent, config.low_battery_percent);

        emit_state_events(
            &StateEventContext {
                config: &config,
                logger: &logger,
                notifier: &notifier,
                notify_target: &target,
            },
            Some(&previous),
            &mut previous_line_state,
            LowThresholdObservations {
                battery: low_battery,
                ..LowThresholdObservations::default()
            },
            &current,
        )
        .expect("state events");

        let events = history.recent(10);
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].kind, EventKind::LowBattery);
        assert_eq!(events[0].message, "UPS battery capacity is 0%");
    }

    #[test]
    fn runtime_event_ignores_single_zero_runtime_sample() {
        let config = AgentConfig::default();
        let history = EventHistory::default();
        let logger = EventLogger::new(None).with_history(history.clone());
        let notifier = Notifier::disabled();
        let target = NotifyTarget::Users(Vec::new());
        let mut previous_line_state = Some(LineState::Online);
        let previous = UpsSnapshot {
            runtime_remaining_secs: Some(1200),
            ..UpsSnapshot::default()
        };
        let current = UpsSnapshot {
            runtime_remaining_secs: Some(0),
            ..UpsSnapshot::default()
        };
        let mut threshold_state = LowThresholdState::default();
        let low_runtime =
            threshold_state.observe(previous.runtime_remaining_secs, config.low_runtime_secs);
        assert!(!low_runtime.confirmed_low);
        let low_runtime =
            threshold_state.observe(current.runtime_remaining_secs, config.low_runtime_secs);

        emit_state_events(
            &StateEventContext {
                config: &config,
                logger: &logger,
                notifier: &notifier,
                notify_target: &target,
            },
            Some(&previous),
            &mut previous_line_state,
            LowThresholdObservations {
                runtime: low_runtime,
                ..LowThresholdObservations::default()
            },
            &current,
        )
        .expect("state events");

        assert!(history
            .recent(10)
            .iter()
            .all(|event| event.kind != EventKind::RuntimeLow));
    }

    #[test]
    fn runtime_event_fires_after_confirmed_low_runtime() {
        let config = AgentConfig::default();
        let history = EventHistory::default();
        let logger = EventLogger::new(None).with_history(history.clone());
        let notifier = Notifier::disabled();
        let target = NotifyTarget::Users(Vec::new());
        let mut previous_line_state = Some(LineState::Online);
        let previous = UpsSnapshot {
            runtime_remaining_secs: Some(0),
            ..UpsSnapshot::default()
        };
        let current = UpsSnapshot {
            runtime_remaining_secs: Some(0),
            ..UpsSnapshot::default()
        };
        let mut threshold_state = LowThresholdState::default();
        assert!(
            !threshold_state
                .observe(previous.runtime_remaining_secs, config.low_runtime_secs)
                .confirmed_low
        );
        let low_runtime =
            threshold_state.observe(current.runtime_remaining_secs, config.low_runtime_secs);

        emit_state_events(
            &StateEventContext {
                config: &config,
                logger: &logger,
                notifier: &notifier,
                notify_target: &target,
            },
            Some(&previous),
            &mut previous_line_state,
            LowThresholdObservations {
                runtime: low_runtime,
                ..LowThresholdObservations::default()
            },
            &current,
        )
        .expect("state events");

        let events = history.recent(10);
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].kind, EventKind::RuntimeLow);
        assert_eq!(events[0].message, "UPS runtime remaining is 0 seconds");
    }

    #[test]
    fn shutdown_requires_confirmed_low_battery_capacity() {
        let config = AgentConfig::default();
        let snapshot = UpsSnapshot {
            line_state: LineState::OnBattery,
            battery_capacity_percent: Some(0),
            runtime_remaining_secs: Some(config.low_runtime_secs + 1),
            ..UpsSnapshot::default()
        };
        let mut threshold_state = LowThresholdState::default();
        let low_battery = threshold_state.observe(
            snapshot.battery_capacity_percent,
            config.low_battery_percent,
        );
        assert!(!should_shutdown(
            &snapshot,
            low_battery,
            LowThresholdObservation::default()
        ));

        let low_battery = threshold_state.observe(
            snapshot.battery_capacity_percent,
            config.low_battery_percent,
        );
        assert!(should_shutdown(
            &snapshot,
            low_battery,
            LowThresholdObservation::default()
        ));
    }

    #[test]
    fn shutdown_requires_confirmed_low_runtime() {
        let config = AgentConfig::default();
        let snapshot = UpsSnapshot {
            line_state: LineState::OnBattery,
            battery_capacity_percent: Some(config.low_battery_percent + 1),
            runtime_remaining_secs: Some(0),
            ..UpsSnapshot::default()
        };
        let mut threshold_state = LowThresholdState::default();
        let low_runtime =
            threshold_state.observe(snapshot.runtime_remaining_secs, config.low_runtime_secs);
        assert!(!should_shutdown(
            &snapshot,
            LowThresholdObservation::default(),
            low_runtime
        ));

        let low_runtime =
            threshold_state.observe(snapshot.runtime_remaining_secs, config.low_runtime_secs);
        assert!(should_shutdown(
            &snapshot,
            LowThresholdObservation::default(),
            low_runtime
        ));
    }

    #[test]
    fn shared_state_marks_latest_snapshot_unknown_when_communication_is_lost() {
        let shared_state = SharedAgentState::new(AgentConfig::default());
        shared_state.set_snapshot(
            "mock",
            &UpsSnapshot {
                line_state: LineState::Online,
                battery_capacity_percent: Some(90),
                battery_voltage_volts: Some(27.2),
                runtime_remaining_secs: Some(1200),
                load_percent: Some(25),
                energy_kwh: Some(0.1),
                model: Some("Back-UPS".to_string()),
                serial: Some("123".to_string()),
                raw_status: Some("ac_present=1".to_string()),
            },
        );

        shared_state.set_communication_lost("mock", "UPS snapshot failed: disconnected");

        let latest = shared_state.latest_snapshot().expect("latest snapshot");
        assert_eq!(latest.snapshot.line_state, LineState::Unknown);
        assert_eq!(latest.snapshot.battery_capacity_percent, None);
        assert_eq!(latest.snapshot.battery_voltage_volts, None);
        assert_eq!(latest.snapshot.runtime_remaining_secs, None);
        assert_eq!(latest.snapshot.load_percent, None);
        assert_eq!(latest.snapshot.energy_kwh, None);
        assert_eq!(latest.snapshot.model.as_deref(), Some("Back-UPS"));
        assert_eq!(
            latest.snapshot.raw_status.as_deref(),
            Some("UPS snapshot failed: disconnected")
        );
    }

    #[test]
    fn energy_accumulator_estimates_from_load_when_native_energy_is_missing() {
        let mut accumulator = EnergyAccumulator::default();
        let mut first = UpsSnapshot {
            load_percent: Some(50),
            model: Some("Smart-UPS 1000".to_string()),
            ..UpsSnapshot::default()
        };
        accumulator.apply(&mut first, 100);
        assert_eq!(first.energy_kwh, Some(0.0));

        let mut second = UpsSnapshot {
            load_percent: Some(50),
            model: Some("Smart-UPS 1000".to_string()),
            ..UpsSnapshot::default()
        };
        accumulator.apply(&mut second, 3700);

        assert!(matches!(second.energy_kwh, Some(value) if (value - 0.35).abs() < 0.0001));
    }

    #[test]
    fn energy_accumulator_uses_native_energy_deltas_when_available() {
        let mut accumulator = EnergyAccumulator::default();
        let mut first = UpsSnapshot {
            energy_kwh: Some(12.0),
            load_percent: Some(50),
            model: Some("Smart-UPS 1000".to_string()),
            ..UpsSnapshot::default()
        };
        accumulator.apply(&mut first, 100);
        assert_eq!(first.energy_kwh, Some(0.0));

        let mut second = UpsSnapshot {
            energy_kwh: Some(12.2),
            load_percent: Some(50),
            model: Some("Smart-UPS 1000".to_string()),
            ..UpsSnapshot::default()
        };
        accumulator.apply(&mut second, 3700);

        assert!(matches!(second.energy_kwh, Some(value) if (value - 0.2).abs() < 0.0001));
    }

    #[test]
    fn reset_energy_clears_latest_display_counter() {
        let shared_state = SharedAgentState::new(AgentConfig::default());
        let snapshot = UpsSnapshot {
            load_percent: Some(50),
            model: Some("Smart-UPS 1000".to_string()),
            ..UpsSnapshot::default()
        };
        shared_state.set_snapshot("mock", &snapshot);

        assert_eq!(shared_state.reset_energy(), 0.0);
        let latest = shared_state.latest_snapshot().expect("latest snapshot");
        assert_eq!(latest.snapshot.energy_kwh, Some(0.0));
    }

    #[test]
    fn shared_state_persists_and_restores_telemetry_history() {
        let path = temp_history_log_path("telemetry-history");
        let _ = std::fs::remove_file(&path);

        let shared_state = SharedAgentState::new(AgentConfig {
            history_log: Some(path.clone()),
            ..AgentConfig::default()
        });
        shared_state.set_snapshot(
            "mock",
            &UpsSnapshot {
                battery_capacity_percent: Some(91),
                runtime_remaining_secs: Some(1200),
                load_percent: Some(20),
                ..UpsSnapshot::default()
            },
        );
        shared_state.set_snapshot(
            "mock",
            &UpsSnapshot {
                battery_capacity_percent: Some(90),
                runtime_remaining_secs: Some(1180),
                load_percent: Some(21),
                ..UpsSnapshot::default()
            },
        );

        let restored = SharedAgentState::new(AgentConfig::default());
        let loaded = restored
            .load_history_from_file(&path)
            .expect("load telemetry history");
        let history = restored.history();

        assert_eq!(loaded, 2);
        assert_eq!(history.len(), 2);
        assert_eq!(history[0].battery_capacity_percent, Some(91));
        assert_eq!(history[1].battery_capacity_percent, Some(90));
        assert_eq!(history[1].runtime_remaining_secs, Some(1180));
        assert_eq!(history[1].load_percent, Some(21));

        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn telemetry_history_retention_trims_old_points() {
        let mut history = vec![
            HistorySnapshot {
                timestamp_secs: 10,
                battery_capacity_percent: Some(100),
                runtime_remaining_secs: Some(1200),
                load_percent: Some(20),
                line_state: LineState::Online,
            },
            HistorySnapshot {
                timestamp_secs: 50,
                battery_capacity_percent: Some(100),
                runtime_remaining_secs: Some(1200),
                load_percent: Some(21),
                line_state: LineState::Online,
            },
            HistorySnapshot {
                timestamp_secs: 100,
                battery_capacity_percent: Some(100),
                runtime_remaining_secs: Some(1200),
                load_percent: Some(22),
                line_state: LineState::Online,
            },
        ];

        retain_recent_history(&mut history, 100, 60);

        assert_eq!(history.len(), 2);
        assert_eq!(history[0].timestamp_secs, 50);
        assert_eq!(history[1].timestamp_secs, 100);
    }

    #[test]
    fn communication_lost_event_fires_only_on_line_state_transition() {
        let history = EventHistory::default();
        let logger = EventLogger::new(None).with_history(history.clone());
        let notifier = Notifier::disabled();
        let target = NotifyTarget::Users(Vec::new());
        let mut previous_line_state = None;

        emit_line_state_event(
            &logger,
            &notifier,
            &target,
            &mut previous_line_state,
            LineState::Unknown,
            "UPS snapshot failed: disconnected",
        )
        .expect("first lost event");
        emit_line_state_event(
            &logger,
            &notifier,
            &target,
            &mut previous_line_state,
            LineState::Unknown,
            "UPS snapshot failed: still disconnected",
        )
        .expect("duplicate lost event");

        let events = history.recent(10);
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].kind, EventKind::CommunicationLost);
        assert!(events[0].message.contains("disconnected"));
    }

    #[test]
    fn online_event_fires_once_when_communication_recovers() {
        let history = EventHistory::default();
        let logger = EventLogger::new(None).with_history(history.clone());
        let notifier = Notifier::disabled();
        let target = NotifyTarget::Users(Vec::new());
        let mut previous_line_state = Some(LineState::Unknown);

        emit_line_state_event(
            &logger,
            &notifier,
            &target,
            &mut previous_line_state,
            LineState::Online,
            "UPS snapshot failed",
        )
        .expect("online event");
        emit_line_state_event(
            &logger,
            &notifier,
            &target,
            &mut previous_line_state,
            LineState::Online,
            "UPS snapshot failed",
        )
        .expect("duplicate online event");

        let events = history.recent(10);
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].kind, EventKind::Online);
    }

    fn temp_history_log_path(name: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        std::env::temp_dir().join(format!("openapc-{name}-{nanos}.jsonl"))
    }

    #[test]
    fn schedules_ups_power_off_after_host_shutdown_is_queued_before_shutdown_now() {
        let config = AgentConfig {
            execute_shutdown: true,
            shutdown_grace_secs: 60,
            ups_turn_off_on_shutdown: true,
            ups_turn_off_delay_secs: 42,
            ..AgentConfig::default()
        };

        let logger = EventLogger::new(None);
        let operations = Arc::new(RwLock::new(Vec::new()));
        let mut driver = RecordingUpsDriver {
            operations: operations.clone(),
            power_off_delay: None,
        };

        start_shutdown_with_executor(
            &config,
            &logger,
            &mut driver,
            {
                let operations = operations.clone();
                move |request| {
                    operations.write().unwrap().push("queue-host".to_string());
                    Ok(shutdown::build_scheduled_shutdown_command(request))
                }
            },
            {
                let operations = operations.clone();
                move |request| {
                    operations.write().unwrap().push("shutdown".to_string());
                    Ok(shutdown::build_shutdown_command(request))
                }
            },
        )
        .expect("shutdown");

        assert_eq!(driver.power_off_delay, Some(42));
        assert_eq!(
            operations.read().unwrap().as_slice(),
            [
                "queue-host".to_string(),
                "ups-power-off".to_string(),
                "shutdown".to_string()
            ]
        );
    }

    #[derive(Debug, Default)]
    struct RecordingUpsDriver {
        operations: Arc<RwLock<Vec<String>>>,
        power_off_delay: Option<u64>,
    }

    impl UpsDriver for RecordingUpsDriver {
        fn name(&self) -> &str {
            "recording"
        }

        fn snapshot(&mut self) -> AppResult<UpsSnapshot> {
            Ok(UpsSnapshot::default())
        }

        fn schedule_power_off(&mut self, delay_secs: u64) -> AppResult<()> {
            self.operations
                .write()
                .unwrap()
                .push("ups-power-off".to_string());
            self.power_off_delay = Some(delay_secs);
            Ok(())
        }
    }
}
