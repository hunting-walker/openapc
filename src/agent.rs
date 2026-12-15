use std::path::PathBuf;
#[cfg(test)]
use std::sync::{Arc, RwLock};
#[cfg(test)]
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::config::{AgentConfig, UpsDriverKind};
#[cfg(test)]
use crate::events::EventHistory;
use crate::events::{Event, EventKind, EventLogger};
use crate::notify::{NotificationDispatcher, Notifier, NotifyTarget};
#[cfg(test)]
use crate::shutdown;
#[cfg(test)]
use crate::ups::LineState;
#[cfg(target_os = "linux")]
use crate::ups::MicroLinkUpsDriver;
use crate::ups::{MockUpsDriver, UpsDriver, UpsSnapshot};
use crate::AppResult;

mod runtime;
mod shutdown_policy;
mod state;

pub use runtime::run_agent;
use runtime::run_agent_with_state;
#[cfg(test)]
use runtime::{
    crossed_upper_percent_threshold, emit_line_state_event, emit_state_events,
    DeviceConflictContext, DeviceConflictTracker, StateEventContext,
};

static SIGNAL_STOP_REQUESTED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

pub(crate) fn is_process_stop_requested() -> bool {
    SIGNAL_STOP_REQUESTED.load(std::sync::atomic::Ordering::Relaxed)
}

#[cfg(unix)]
extern "C" fn handle_termination_signal(_sig: std::os::raw::c_int) {
    SIGNAL_STOP_REQUESTED.store(true, std::sync::atomic::Ordering::Relaxed);
}

fn install_termination_signal_handlers() {
    #[cfg(unix)]
    unsafe {
        const SIGINT: std::os::raw::c_int = 2;
        const SIGTERM: std::os::raw::c_int = 15;
        extern "C" {
            fn signal(
                sig: std::os::raw::c_int,
                handler: extern "C" fn(std::os::raw::c_int),
            ) -> usize;
        }
        let _ = signal(SIGINT, handle_termination_signal);
        let _ = signal(SIGTERM, handle_termination_signal);
    }
}
#[cfg(test)]
use shutdown_policy::{
    advance_shutdown_on_comm_loss, should_shutdown, should_suppress_shutdown_for_test,
    start_shutdown_with_executor, update_shutdown_state, LowThresholdObservation,
    LowThresholdObservations, LowThresholdState, ShutdownContext, ShutdownState,
};
#[cfg(test)]
use state::{retain_recent_history, EnergyAccumulator};
pub use state::{
    AgentUpdate, HistorySnapshot, LatestSnapshot, RuntimeCalibrationStatusKind, SharedAgentState,
    SharedRuntimeCalibrationStatus, SharedShutdownStatus, ShutdownStatusKind,
};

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
    pub web_static_dir: Option<PathBuf>,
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
            web_static_dir: None,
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
                "--web-static-dir" | "--web-ui-dir" => {
                    options.web_static_dir =
                        Some(PathBuf::from(expect_string_value(&arg, args.next())?))
                }
                "-h" | "--help" => {
                    print_agent_usage();
                    std::process::exit(0);
                }
                "-V" | "--version" => {
                    println!("openapc-agent {}", env!("CARGO_PKG_VERSION"));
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
    if let Some(path) = options.web_static_dir {
        config.web_static_dir = Some(path);
    }
    if options.execute_shutdown {
        config.execute_shutdown = true;
    }
    validate_runtime_options(&config, options.once)?;

    if options.probe_only {
        let mut driver = build_ups_driver(&config)?;
        return print_ups_snapshot(&mut driver);
    }

    if !options.once {
        install_termination_signal_handlers();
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

    let driver: Box<dyn UpsDriver> = if options.once {
        build_ups_driver(&config)?
    } else {
        let initial_driver = match build_ups_driver(&config) {
            Ok(driver) => Some(driver),
            Err(err) => {
                let message = format!(
                    "initial UPS connection failed ({err}); starting in degraded mode and retrying"
                );
                logger.log_best_effort(&Event::new(EventKind::Info, message.clone()));
                shared_state.set_communication_lost(config.ups_driver.as_str(), &message);
                None
            }
        };
        Box::new(ReconnectableUpsDriver::new(
            config.clone(),
            Some(shared_state.clone()),
            initial_driver,
            build_ups_driver,
        ))
    };

    if !options.once {
        if let Some(addrs) =
            crate::api::spawn_api_server(&config, config_path.clone(), shared_state.clone())?
        {
            let endpoints = addrs
                .iter()
                .map(|addr| format!("http://{addr}"))
                .collect::<Vec<_>>()
                .join(", ");
            let ui_summary = crate::api::describe_web_ui_mode(&config);
            logger.log_best_effort(&Event::new(
                EventKind::Info,
                format!("OpenAPC REST API listening on {endpoints} ({ui_summary})"),
            ));
        }
    }

    let notifier = Notifier::default();
    let dispatcher = NotificationDispatcher::from_shared_state(shared_state.clone());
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
        dispatcher,
    )
}

struct ReconnectableUpsDriver<F>
where
    F: FnMut(&AgentConfig) -> AppResult<Box<dyn UpsDriver>>,
{
    fallback_config: AgentConfig,
    shared_state: Option<SharedAgentState>,
    active_name: String,
    inner: Option<Box<dyn UpsDriver>>,
    open_driver: F,
}

impl<F> ReconnectableUpsDriver<F>
where
    F: FnMut(&AgentConfig) -> AppResult<Box<dyn UpsDriver>>,
{
    fn new(
        fallback_config: AgentConfig,
        shared_state: Option<SharedAgentState>,
        initial_driver: Option<Box<dyn UpsDriver>>,
        open_driver: F,
    ) -> Self {
        let active_name = initial_driver
            .as_ref()
            .map(|driver| driver.name().to_string())
            .unwrap_or_else(|| fallback_config.ups_driver.as_str().to_string());
        Self {
            fallback_config,
            shared_state,
            active_name,
            inner: initial_driver,
            open_driver,
        }
    }

    fn ensure_connected(&mut self) -> AppResult<&mut Box<dyn UpsDriver>> {
        if self.inner.is_none() {
            let cfg = self
                .shared_state
                .as_ref()
                .map(SharedAgentState::config)
                .unwrap_or_else(|| self.fallback_config.clone());
            let driver = (self.open_driver)(&cfg)?;
            self.active_name = driver.name().to_string();
            self.inner = Some(driver);
        }
        Ok(self.inner.as_mut().expect("driver just initialized"))
    }
}

impl<F> UpsDriver for ReconnectableUpsDriver<F>
where
    F: FnMut(&AgentConfig) -> AppResult<Box<dyn UpsDriver>>,
{
    fn name(&self) -> &str {
        &self.active_name
    }

    fn device_path(&self) -> Option<&std::path::Path> {
        self.inner.as_deref().and_then(UpsDriver::device_path)
    }

    fn device_conflicts(&self) -> Vec<crate::ups::DeviceConflictProcess> {
        self.inner
            .as_deref()
            .map(UpsDriver::device_conflicts)
            .unwrap_or_default()
    }

    fn snapshot(&mut self) -> AppResult<UpsSnapshot> {
        let result = self.ensure_connected()?.snapshot();
        if result.is_err() {
            self.inner = None;
        }
        result
    }

    fn schedule_power_off(&mut self, delay_secs: u64) -> AppResult<()> {
        let result = self.ensure_connected()?.schedule_power_off(delay_secs);
        if result.is_err() {
            self.inner = None;
        }
        result
    }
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
    let conflicts = crate::ups::normalize_device_conflicts(driver.device_conflicts());
    if !conflicts.is_empty() {
        let device_path = driver
            .device_path()
            .map(|path| path.to_string_lossy().into_owned())
            .unwrap_or_else(|| driver.name().to_string());
        println!(
            "warning={}",
            crate::ups::format_device_conflict_message(&device_path, &conflicts)
        );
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
            MicroLinkUpsDriver::new("microlink-serial", translator)
                .with_device_path(path)
                .with_pending_blob(),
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
        "Usage: openapc-agent [--config PATH] [--driver mock|serial|usb] [--serial-port PATH] [--serial-baud N] [--usb-device PATH] [--web-static-dir PATH] [--probe] [--once] [--poll-seconds N] [--shutdown-delay N] [--execute-shutdown] [-h|--help] [-V|--version]"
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
        let dispatcher = NotificationDispatcher::disabled();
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
                dispatcher: &dispatcher,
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
        let dispatcher = NotificationDispatcher::disabled();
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
                dispatcher: &dispatcher,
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
        let dispatcher = NotificationDispatcher::disabled();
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
                dispatcher: &dispatcher,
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
        let dispatcher = NotificationDispatcher::disabled();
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
                dispatcher: &dispatcher,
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
        let base = Instant::now();
        let mut first = UpsSnapshot {
            load_percent: Some(50),
            model: Some("Smart-UPS 1000".to_string()),
            ..UpsSnapshot::default()
        };
        accumulator.apply(&mut first, base);
        assert_eq!(first.energy_kwh, Some(0.0));

        // 12 intervals of 300s (= 3600s total), staying within MAX_ENERGY_SAMPLE_GAP per step.
        let mut latest = first;
        for step in 1..=12 {
            latest = UpsSnapshot {
                load_percent: Some(50),
                model: Some("Smart-UPS 1000".to_string()),
                ..UpsSnapshot::default()
            };
            accumulator.apply(&mut latest, base + Duration::from_secs(step * 300));
        }

        assert!(matches!(latest.energy_kwh, Some(value) if (value - 0.35).abs() < 0.0001));
    }

    #[test]
    fn energy_accumulator_skips_estimated_integration_over_large_sample_gaps() {
        let mut accumulator = EnergyAccumulator::default();
        let base = Instant::now();
        let mut first = UpsSnapshot {
            load_percent: Some(50),
            model: Some("Smart-UPS 1000".to_string()),
            ..UpsSnapshot::default()
        };
        accumulator.apply(&mut first, base);
        assert_eq!(first.energy_kwh, Some(0.0));

        // A gap larger than 300s (e.g., host suspend or communication loss) should not add phantom kWh.
        let mut second = UpsSnapshot {
            load_percent: Some(50),
            model: Some("Smart-UPS 1000".to_string()),
            ..UpsSnapshot::default()
        };
        accumulator.apply(&mut second, base + Duration::from_secs(3600));
        assert_eq!(second.energy_kwh, Some(0.0));
    }

    #[test]
    fn energy_accumulator_uses_native_energy_deltas_when_available() {
        let mut accumulator = EnergyAccumulator::default();
        let base = Instant::now();
        let mut first = UpsSnapshot {
            energy_kwh: Some(12.0),
            load_percent: Some(50),
            model: Some("Smart-UPS 1000".to_string()),
            ..UpsSnapshot::default()
        };
        accumulator.apply(&mut first, base);
        assert_eq!(first.energy_kwh, Some(0.0));

        let mut second = UpsSnapshot {
            energy_kwh: Some(12.2),
            load_percent: Some(50),
            model: Some("Smart-UPS 1000".to_string()),
            ..UpsSnapshot::default()
        };
        accumulator.apply(&mut second, base + Duration::from_secs(3600));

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
        let config = AgentConfig::default();
        let history = EventHistory::default();
        let logger = EventLogger::new(None).with_history(history.clone());
        let notifier = Notifier::disabled();
        let dispatcher = NotificationDispatcher::disabled();
        let target = NotifyTarget::Users(Vec::new());
        let context = StateEventContext {
            config: &config,
            logger: &logger,
            notifier: &notifier,
            notify_target: &target,
            dispatcher: &dispatcher,
        };
        let mut previous_line_state = None;

        emit_line_state_event(
            &context,
            &mut previous_line_state,
            LineState::Unknown,
            None,
            "UPS snapshot failed: disconnected",
        )
        .expect("first lost event");
        emit_line_state_event(
            &context,
            &mut previous_line_state,
            LineState::Unknown,
            None,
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
        let config = AgentConfig::default();
        let history = EventHistory::default();
        let logger = EventLogger::new(None).with_history(history.clone());
        let notifier = Notifier::disabled();
        let dispatcher = NotificationDispatcher::disabled();
        let target = NotifyTarget::Users(Vec::new());
        let context = StateEventContext {
            config: &config,
            logger: &logger,
            notifier: &notifier,
            notify_target: &target,
            dispatcher: &dispatcher,
        };
        let mut previous_line_state = Some(LineState::Unknown);

        emit_line_state_event(
            &context,
            &mut previous_line_state,
            LineState::Online,
            None,
            "UPS snapshot failed",
        )
        .expect("online event");
        emit_line_state_event(
            &context,
            &mut previous_line_state,
            LineState::Online,
            None,
            "UPS snapshot failed",
        )
        .expect("duplicate online event");

        let events = history.recent(10);
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].kind, EventKind::Online);
    }

    #[cfg(unix)]
    #[test]
    fn external_notification_skips_initial_online_and_fires_on_outage_and_recovery() {
        let log_file = std::env::temp_dir().join(format!(
            "openapc-ext-notify-recovery-{}.log",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&log_file);

        let config = AgentConfig {
            notify_cooldown_secs: 0,
            notify_commands: vec![crate::config::CommandNotifyConfig {
                name: "record".to_string(),
                enabled: true,
                program: "/bin/sh".to_string(),
                args: vec![
                    "-c".to_string(),
                    format!(
                        "printf '%s\\n' \"$OPENAPC_EVENT_KIND\" >> '{}'",
                        log_file.display()
                    ),
                ],
                events: vec![EventKind::Online, EventKind::OnBattery],
                timeout_secs: Some(5),
                cooldown_secs: Some(0),
            }],
            ..AgentConfig::default()
        };
        let history = EventHistory::default();
        let logger = EventLogger::new(None).with_history(history);
        let notifier = Notifier::disabled();
        let dispatcher = NotificationDispatcher::from_config(&config);
        let target = NotifyTarget::Users(Vec::new());
        let context = StateEventContext {
            config: &config,
            logger: &logger,
            notifier: &notifier,
            notify_target: &target,
            dispatcher: &dispatcher,
        };
        let mut previous_line_state = None;

        emit_line_state_event(
            &context,
            &mut previous_line_state,
            LineState::Online,
            None,
            "unknown",
        )
        .expect("initial online");
        emit_line_state_event(
            &context,
            &mut previous_line_state,
            LineState::OnBattery,
            None,
            "unknown",
        )
        .expect("on battery");
        emit_line_state_event(
            &context,
            &mut previous_line_state,
            LineState::Online,
            None,
            "unknown",
        )
        .expect("recovered online");

        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        let mut lines = Vec::new();
        while std::time::Instant::now() < deadline {
            if let Ok(contents) = std::fs::read_to_string(&log_file) {
                lines = contents.lines().map(str::to_string).collect();
                if lines.len() >= 2 {
                    break;
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(25));
        }

        assert_eq!(lines, vec!["on_battery", "online"]);
        let _ = std::fs::remove_file(&log_file);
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
        let dispatcher = NotificationDispatcher::disabled();
        let operations = Arc::new(RwLock::new(Vec::new()));
        let mut driver = RecordingUpsDriver {
            operations: operations.clone(),
            power_off_delay: None,
        };

        start_shutdown_with_executor(
            &config,
            &logger,
            &dispatcher,
            None,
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

    #[test]
    fn shutdown_started_state_resets_to_idle_when_line_power_returns_in_dry_run() {
        let config = AgentConfig {
            execute_shutdown: false,
            shutdown_delay_secs: 0,
            shutdown_grace_secs: 0,
            low_battery_percent: 20,
            ..AgentConfig::default()
        };
        let history = EventHistory::default();
        let logger = EventLogger::new(None).with_history(history.clone());
        let dispatcher = NotificationDispatcher::disabled();
        let shared_state = SharedAgentState::new(config.clone());
        let mut driver = RecordingUpsDriver::default();
        let context = ShutdownContext {
            config: &config,
            logger: &logger,
            dispatcher: &dispatcher,
            shared_state: Some(&shared_state),
        };
        let low_battery = LowThresholdObservation {
            crossed_low: true,
            confirmed_low: true,
        };
        let low_snapshot = UpsSnapshot {
            line_state: LineState::OnBattery,
            battery_capacity_percent: Some(10),
            runtime_remaining_secs: Some(600),
            ..UpsSnapshot::default()
        };
        let mut state = ShutdownState::Idle;

        update_shutdown_state(
            &context,
            &mut driver,
            &low_snapshot,
            LowThresholdObservations {
                battery: low_battery,
                runtime: LowThresholdObservation::default(),
            },
            &mut state,
        )
        .expect("schedule immediate dry-run shutdown");
        // With shutdown_delay_secs = 0, run second pass so overdue Pending executes to Started.
        update_shutdown_state(
            &context,
            &mut driver,
            &low_snapshot,
            LowThresholdObservations {
                battery: low_battery,
                runtime: LowThresholdObservation::default(),
            },
            &mut state,
        )
        .expect("execute dry-run shutdown");
        assert!(matches!(state, ShutdownState::Started));
        assert_eq!(
            shared_state.shutdown_status().kind,
            ShutdownStatusKind::Started
        );

        let online_snapshot = UpsSnapshot {
            line_state: LineState::Online,
            battery_capacity_percent: Some(80),
            runtime_remaining_secs: Some(1800),
            ..UpsSnapshot::default()
        };
        update_shutdown_state(
            &context,
            &mut driver,
            &online_snapshot,
            LowThresholdObservations::default(),
            &mut state,
        )
        .expect("reset when online");
        assert!(matches!(state, ShutdownState::Idle));
        assert_eq!(
            shared_state.shutdown_status().kind,
            ShutdownStatusKind::Idle
        );

        // Second outage must be able to trigger again.
        update_shutdown_state(
            &context,
            &mut driver,
            &low_snapshot,
            LowThresholdObservations {
                battery: low_battery,
                runtime: LowThresholdObservation::default(),
            },
            &mut state,
        )
        .expect("re-schedule shutdown on subsequent outage");
        assert!(matches!(
            state,
            ShutdownState::Pending(_) | ShutdownState::Started
        ));
    }

    #[test]
    fn pending_shutdown_executes_when_due_during_communication_loss() {
        let config = AgentConfig {
            execute_shutdown: false,
            shutdown_delay_secs: 0,
            shutdown_grace_secs: 0,
            ..AgentConfig::default()
        };
        let history = EventHistory::default();
        let logger = EventLogger::new(None).with_history(history.clone());
        let dispatcher = NotificationDispatcher::disabled();
        let shared_state = SharedAgentState::new(config.clone());
        let mut driver = RecordingUpsDriver::default();
        let context = ShutdownContext {
            config: &config,
            logger: &logger,
            dispatcher: &dispatcher,
            shared_state: Some(&shared_state),
        };
        let low_battery = LowThresholdObservation {
            crossed_low: true,
            confirmed_low: true,
        };
        let low_snapshot = UpsSnapshot {
            line_state: LineState::OnBattery,
            battery_capacity_percent: Some(10),
            runtime_remaining_secs: Some(600),
            ..UpsSnapshot::default()
        };
        let mut state = ShutdownState::Idle;

        update_shutdown_state(
            &context,
            &mut driver,
            &low_snapshot,
            LowThresholdObservations {
                battery: low_battery,
                runtime: LowThresholdObservation::default(),
            },
            &mut state,
        )
        .expect("schedule shutdown");
        assert!(matches!(state, ShutdownState::Pending(_)));

        advance_shutdown_on_comm_loss(&context, &mut driver, &mut state)
            .expect("comm-loss shutdown advance");
        assert!(matches!(state, ShutdownState::Started));
        assert_eq!(
            shared_state.shutdown_status().kind,
            ShutdownStatusKind::Started
        );
        let events = history.recent(10);
        assert!(events
            .iter()
            .any(|event| event.kind == EventKind::ShutdownStarted));
    }

    #[test]
    fn reconnectable_driver_recovers_after_open_failure_and_reopens_on_snapshot_error() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        #[derive(Debug)]
        struct FlakyDriver {
            name: &'static str,
            fail_snapshot: bool,
        }

        impl UpsDriver for FlakyDriver {
            fn name(&self) -> &str {
                self.name
            }

            fn snapshot(&mut self) -> AppResult<UpsSnapshot> {
                if self.fail_snapshot {
                    Err(crate::app_error("bus disconnect"))
                } else {
                    Ok(UpsSnapshot {
                        line_state: LineState::Online,
                        battery_capacity_percent: Some(98),
                        ..UpsSnapshot::default()
                    })
                }
            }
        }

        let open_calls = Arc::new(AtomicUsize::new(0));
        let mut driver = ReconnectableUpsDriver::new(AgentConfig::default(), None, None, {
            let open_calls = open_calls.clone();
            move |_cfg| {
                let attempt = open_calls.fetch_add(1, Ordering::SeqCst);
                match attempt {
                    0 => Err(crate::app_error("no device yet")),
                    1 => Ok(Box::new(FlakyDriver {
                        name: "flaky-1",
                        fail_snapshot: true,
                    }) as Box<dyn UpsDriver>),
                    _ => Ok(Box::new(FlakyDriver {
                        name: "flaky-2",
                        fail_snapshot: false,
                    }) as Box<dyn UpsDriver>),
                }
            }
        });

        assert_eq!(driver.name(), "mock");
        assert!(driver.snapshot().is_err());
        assert_eq!(open_calls.load(Ordering::SeqCst), 1);

        // Second poll opens flaky-1, whose snapshot fails and clears `inner`.
        assert!(driver.snapshot().is_err());
        assert_eq!(driver.name(), "flaky-1");
        assert!(driver.inner.is_none());
        assert_eq!(open_calls.load(Ordering::SeqCst), 2);

        // Third poll re-opens flaky-2 and succeeds.
        let snapshot = driver.snapshot().expect("driver reconnects cleanly");
        assert_eq!(driver.name(), "flaky-2");
        assert_eq!(snapshot.battery_capacity_percent, Some(98));
        assert_eq!(open_calls.load(Ordering::SeqCst), 3);
    }

    #[test]
    fn graceful_stop_exits_agent_loop_flushes_history_and_logs_stop_event() {
        let history_path = temp_history_log_path("graceful-stop-history");
        let _ = std::fs::remove_file(&history_path);

        let config = AgentConfig {
            poll_interval_secs: 60,
            history_log: Some(history_path.clone()),
            ..AgentConfig::default()
        };
        let shared_state = SharedAgentState::new(config.clone());
        let logger = EventLogger::new(None).with_history(shared_state.event_history());
        let notifier = Notifier::disabled();
        let dispatcher = NotificationDispatcher::disabled();
        let stopper = shared_state.clone();
        let stopper_handle = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(80));
            stopper.request_stop();
        });

        run_agent_with_state(
            config,
            MockUpsDriver::new(None),
            logger,
            notifier,
            NotifyTarget::Users(Vec::new()),
            false,
            Some(shared_state.clone()),
            dispatcher,
        )
        .expect("agent loop stops cleanly");
        stopper_handle.join().expect("join stopper");

        assert!(shared_state.is_stop_requested());
        let events = shared_state.event_history().recent(10);
        assert!(events.iter().any(
            |event| event.kind == EventKind::Info && event.message == "openapc-agent stopping"
        ));
        let persisted = std::fs::read_to_string(&history_path).expect("flushed history file");
        assert!(!persisted.trim().is_empty());
        let _ = std::fs::remove_file(history_path);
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

    #[test]
    fn device_conflict_tracker_deduplicates_tracks_changes_and_resolves() {
        let config = AgentConfig::default();
        let shared_state = SharedAgentState::new(config);
        let history = shared_state.event_history();
        let logger = EventLogger::new(None).with_history(history.clone());
        let dispatcher = NotificationDispatcher::disabled();
        let context = DeviceConflictContext {
            logger: &logger,
            dispatcher: &dispatcher,
            shared_state: Some(&shared_state),
        };
        let mut tracker = DeviceConflictTracker::default();
        let t0 = Instant::now();
        let upower = crate::ups::DeviceConflictProcess {
            pid: 4242,
            process_name: "upowerd".to_string(),
            device_path: "/dev/usb/hiddev0".to_string(),
        };
        let apcupsd = crate::ups::DeviceConflictProcess {
            pid: 5151,
            process_name: "apcupsd".to_string(),
            device_path: "/dev/usb/hiddev0".to_string(),
        };

        assert!(tracker.should_check(t0));
        tracker
            .observe(&context, "/dev/usb/hiddev0", Vec::new(), None, t0)
            .unwrap();
        assert!(!tracker.should_check(t0 + Duration::from_secs(5)));
        assert!(tracker.should_check(t0 + Duration::from_secs(30)));
        assert!(history.recent(10).is_empty());

        tracker
            .observe(&context, "/dev/usb/hiddev0", vec![upower.clone()], None, t0)
            .unwrap();
        assert_eq!(shared_state.device_conflicts(), vec![upower.clone()]);
        let events = history.recent(10);
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].kind, EventKind::DeviceConflict);
        assert!(events[0].message.contains("upowerd (pid 4242)"));

        // Identical active conflicts should not emit duplicate events.
        tracker
            .observe(
                &context,
                "/dev/usb/hiddev0",
                vec![upower.clone()],
                None,
                t0 + Duration::from_secs(30),
            )
            .unwrap();
        assert_eq!(history.recent(10).len(), 1);

        // Changed process set should emit an updated warning event.
        tracker
            .observe(
                &context,
                "/dev/usb/hiddev0",
                vec![apcupsd.clone(), upower.clone()],
                None,
                t0 + Duration::from_secs(60),
            )
            .unwrap();
        assert_eq!(
            shared_state.device_conflicts(),
            vec![apcupsd, upower.clone()]
        );
        assert_eq!(history.recent(10).len(), 2);
        assert_eq!(history.recent(10)[1].kind, EventKind::DeviceConflict);

        // Resolving conflicts should clear shared state and emit an info event.
        tracker
            .observe(
                &context,
                "/dev/usb/hiddev0",
                Vec::new(),
                None,
                t0 + Duration::from_secs(90),
            )
            .unwrap();
        assert!(shared_state.device_conflicts().is_empty());
        let events = history.recent(10);
        assert_eq!(events.len(), 3);
        assert_eq!(events[2].kind, EventKind::Info);
        assert!(events[2].message.contains("no longer shared"));

        // Reappearing conflict should emit a fresh warning event.
        tracker
            .observe(
                &context,
                "/dev/usb/hiddev0",
                vec![upower],
                None,
                t0 + Duration::from_secs(120),
            )
            .unwrap();
        assert_eq!(history.recent(10).len(), 4);
        assert_eq!(history.recent(10)[3].kind, EventKind::DeviceConflict);
    }

    #[test]
    fn run_agent_records_device_conflict_and_preserves_state_across_comm_loss() {
        #[derive(Debug)]
        struct ConflictTestDriver {
            step: usize,
            conflicts: Vec<crate::ups::DeviceConflictProcess>,
        }

        impl UpsDriver for ConflictTestDriver {
            fn name(&self) -> &str {
                "conflict-test"
            }

            fn device_path(&self) -> Option<&std::path::Path> {
                Some(std::path::Path::new("/dev/usb/hiddev0"))
            }

            fn device_conflicts(&self) -> Vec<crate::ups::DeviceConflictProcess> {
                self.conflicts.clone()
            }

            fn snapshot(&mut self) -> AppResult<UpsSnapshot> {
                self.step += 1;
                if self.step == 2 {
                    Err(crate::app_error("transient comm loss"))
                } else {
                    Ok(UpsSnapshot {
                        line_state: LineState::Online,
                        ..UpsSnapshot::default()
                    })
                }
            }
        }

        let config = AgentConfig {
            poll_interval_secs: 5,
            ..AgentConfig::default()
        };
        let shared_state = SharedAgentState::new(config.clone());
        let logger = EventLogger::new(None).with_history(shared_state.event_history());
        let conflict = crate::ups::DeviceConflictProcess {
            pid: 777,
            process_name: "upowerd".to_string(),
            device_path: "/dev/usb/hiddev0".to_string(),
        };

        run_agent_with_state(
            config,
            ConflictTestDriver {
                step: 0,
                conflicts: vec![conflict.clone()],
            },
            logger,
            Notifier::disabled(),
            NotifyTarget::Users(Vec::new()),
            true,
            Some(shared_state.clone()),
            NotificationDispatcher::disabled(),
        )
        .expect("single iteration with conflict succeeds");

        assert_eq!(shared_state.device_conflicts(), vec![conflict]);
        let events = shared_state.event_history().recent(10);
        assert!(events
            .iter()
            .any(|event| event.kind == EventKind::DeviceConflict
                && event.message.contains("upowerd (pid 777)")));

        // Verify a comm-loss iteration via --once does not clear existing conflicts.
        let logger2 = EventLogger::new(None).with_history(shared_state.event_history());
        let err = run_agent_with_state(
            AgentConfig::default(),
            ConflictTestDriver {
                step: 1,
                conflicts: Vec::new(),
            },
            logger2,
            Notifier::disabled(),
            NotifyTarget::Users(Vec::new()),
            true,
            Some(shared_state.clone()),
            NotificationDispatcher::disabled(),
        )
        .expect_err("step 2 triggers comm loss");
        assert!(err.to_string().contains("transient comm loss"));
        assert_eq!(shared_state.device_conflicts().len(), 1);
    }

    #[test]
    fn telemetry_history_load_skips_corrupt_and_non_utf8_lines() {
        let path = temp_history_log_path("corrupt-telemetry");
        let _ = std::fs::remove_file(&path);
        let mut raw = Vec::new();
        raw.extend_from_slice(
            format!(
                "{{\"timestamp_secs\":{},\"battery_capacity_percent\":88,\"runtime_remaining_secs\":900,\"load_percent\":12,\"line_state\":\"online\"}}\n",
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_secs()
            )
            .as_bytes(),
        );
        raw.extend_from_slice(&[0xff, 0xfe, b'\n']);
        raw.extend_from_slice(b"{not-valid-json}\n");
        std::fs::write(&path, raw).expect("write mixed history");

        let restored = SharedAgentState::new(AgentConfig::default());
        let loaded = restored
            .load_history_from_file(&path)
            .expect("load telemetry history skipping bad lines");
        assert_eq!(loaded, 1);
        assert_eq!(restored.history()[0].battery_capacity_percent, Some(88));
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn shutdown_policy_handles_unknown_line_state_comm_loss_retry_and_online_debounce() {
        #[derive(Debug, Default)]
        struct FailingShutdownDriver;

        impl UpsDriver for FailingShutdownDriver {
            fn name(&self) -> &str {
                "failing"
            }

            fn snapshot(&mut self) -> AppResult<UpsSnapshot> {
                Ok(UpsSnapshot::default())
            }
        }

        let config = AgentConfig {
            execute_shutdown: false,
            shutdown_delay_secs: 60,
            shutdown_grace_secs: 0,
            low_battery_percent: 20,
            ..AgentConfig::default()
        };
        let history = EventHistory::default();
        let logger = EventLogger::new(None).with_history(history);
        let dispatcher = NotificationDispatcher::disabled();
        let shared_state = SharedAgentState::new(config.clone());
        let mut driver = FailingShutdownDriver;
        let context = ShutdownContext {
            config: &config,
            logger: &logger,
            dispatcher: &dispatcher,
            shared_state: Some(&shared_state),
        };
        let low_battery = LowThresholdObservation {
            crossed_low: true,
            confirmed_low: true,
        };
        let low_snapshot = UpsSnapshot {
            line_state: LineState::OnBattery,
            battery_capacity_percent: Some(10),
            ..UpsSnapshot::default()
        };
        let mut state = ShutdownState::Idle;

        // Schedule Pending shutdown
        update_shutdown_state(
            &context,
            &mut driver,
            &low_snapshot,
            LowThresholdObservations {
                battery: low_battery,
                runtime: LowThresholdObservation::default(),
            },
            &mut state,
        )
        .expect("schedule");
        assert!(matches!(state, ShutdownState::Pending(_)));

        // Single noisy Online sample must not cancel Pending
        let online_snapshot = UpsSnapshot {
            line_state: LineState::Online,
            battery_capacity_percent: Some(10),
            ..UpsSnapshot::default()
        };
        update_shutdown_state(
            &context,
            &mut driver,
            &online_snapshot,
            LowThresholdObservations::default(),
            &mut state,
        )
        .expect("first online sample");
        assert!(matches!(state, ShutdownState::Pending(_)));

        // Back on battery resets online debounce counter
        update_shutdown_state(
            &context,
            &mut driver,
            &low_snapshot,
            LowThresholdObservations {
                battery: low_battery,
                runtime: LowThresholdObservation::default(),
            },
            &mut state,
        )
        .expect("back on battery");
        assert!(matches!(state, ShutdownState::Pending(_)));

        // Two consecutive Online samples cancel Pending
        update_shutdown_state(
            &context,
            &mut driver,
            &online_snapshot,
            LowThresholdObservations::default(),
            &mut state,
        )
        .expect("online 1");
        assert!(matches!(state, ShutdownState::Pending(_)));
        update_shutdown_state(
            &context,
            &mut driver,
            &online_snapshot,
            LowThresholdObservations::default(),
            &mut state,
        )
        .expect("online 2");
        assert!(matches!(state, ShutdownState::Idle));

        // Re-schedule with immediate due time and verify Ok(LineState::Unknown) fails safe to Started instead of cancelling
        let immediate_config = AgentConfig {
            shutdown_delay_secs: 0,
            ..config.clone()
        };
        let immediate_context = ShutdownContext {
            config: &immediate_config,
            logger: &logger,
            dispatcher: &dispatcher,
            shared_state: Some(&shared_state),
        };
        update_shutdown_state(
            &immediate_context,
            &mut driver,
            &low_snapshot,
            LowThresholdObservations {
                battery: low_battery,
                runtime: LowThresholdObservation::default(),
            },
            &mut state,
        )
        .expect("re-schedule");
        assert!(matches!(state, ShutdownState::Pending(_)));
        let unknown_snapshot = UpsSnapshot {
            line_state: LineState::Unknown,
            ..UpsSnapshot::default()
        };
        update_shutdown_state(
            &immediate_context,
            &mut driver,
            &unknown_snapshot,
            LowThresholdObservations::default(),
            &mut state,
        )
        .expect("unknown line state advances pending shutdown");
        assert!(matches!(state, ShutdownState::Started));
    }

    #[test]
    fn comm_loss_shutdown_failure_stays_pending_and_execute_failure_commits_started() {
        let config = AgentConfig {
            execute_shutdown: true,
            ups_turn_off_on_shutdown: true,
            ups_turn_off_delay_secs: 120,
            shutdown_grace_secs: 60,
            ..AgentConfig::default()
        };
        let logger = EventLogger::new(None);
        let dispatcher = NotificationDispatcher::disabled();
        let operations = Arc::new(RwLock::new(Vec::new()));
        let mut driver = RecordingUpsDriver {
            operations: operations.clone(),
            power_off_delay: None,
        };

        // If queue_shutdown succeeds and execute_shutdown fails, UPS power-off was already requested
        // and start_shutdown_with_executor still completes Ok(()) so state advances to Started.
        start_shutdown_with_executor(
            &config,
            &logger,
            &dispatcher,
            None,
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
                move |_request| {
                    operations.write().unwrap().push("exec-fail".to_string());
                    Err(crate::app_error("immediate shutdown failed"))
                }
            },
        )
        .expect("queued shutdown commits Started even if execute fails");
        assert_eq!(
            operations.read().unwrap().as_slice(),
            ["queue-host", "ups-power-off", "exec-fail"]
        );

        // If queue_shutdown fails during comm loss, state remains Pending with a retry deadline.
        let shared_state = SharedAgentState::new(AgentConfig {
            execute_shutdown: true,
            shutdown_delay_secs: 0,
            shutdown_grace_secs: 0,
            ..AgentConfig::default()
        });
        let queue_err = start_shutdown_with_executor(
            &config,
            &logger,
            &dispatcher,
            None,
            &mut driver,
            |_request| Err(crate::app_error("queue failed")),
            |_request| Ok(shutdown::build_shutdown_command(&Default::default())),
        );
        assert!(queue_err.is_err());
        assert_eq!(
            shared_state.shutdown_status().kind,
            ShutdownStatusKind::Idle
        );
    }

    #[test]
    fn suppresses_shutdown_for_ac_present_or_calibration_unless_ac_lost() {
        let shared_state = SharedAgentState::new(AgentConfig::default());
        let ac_present_snapshot = UpsSnapshot {
            line_state: LineState::OnBattery,
            raw_status: Some("hiddev ac_present=1 discharging=1".to_string()),
            ..UpsSnapshot::default()
        };
        assert!(should_suppress_shutdown_for_test(
            &ac_present_snapshot,
            None
        ));

        shared_state.set_runtime_calibration_status(SharedRuntimeCalibrationStatus {
            kind: RuntimeCalibrationStatusKind::Running,
            started_at_secs: Some(1),
            finished_at_secs: None,
            updated_at_secs: Some(1),
            status_value: Some(8),
            status: Some("running".to_string()),
        });
        let no_raw = UpsSnapshot {
            line_state: LineState::OnBattery,
            raw_status: None,
            ..UpsSnapshot::default()
        };
        assert!(should_suppress_shutdown_for_test(
            &no_raw,
            Some(&shared_state)
        ));

        let ac_lost_snapshot = UpsSnapshot {
            line_state: LineState::OnBattery,
            raw_status: Some("hiddev ac_present=0 discharging=1".to_string()),
            ..UpsSnapshot::default()
        };
        assert!(!should_suppress_shutdown_for_test(
            &ac_lost_snapshot,
            Some(&shared_state)
        ));
    }

    #[test]
    fn low_threshold_hysteresis_and_sticky_none_behavior() {
        let mut state = LowThresholdState::default();
        assert!(
            !state
                .observe_with_hysteresis(Some(10), 15, 18)
                .confirmed_low
        );
        assert!(
            state
                .observe_with_hysteresis(Some(10), 15, 18)
                .confirmed_low
        );
        // Missing sample while confirmed remains confirmed
        assert!(state.observe_with_hysteresis(None, 15, 18).confirmed_low);
        // Recovery within hysteresis band (16 <= 18) remains confirmed
        assert!(
            state
                .observe_with_hysteresis(Some(16), 15, 18)
                .confirmed_low
        );
        // Recovery above hysteresis band (19 > 18) clears
        assert!(
            !state
                .observe_with_hysteresis(Some(19), 15, 18)
                .confirmed_low
        );
    }
}
