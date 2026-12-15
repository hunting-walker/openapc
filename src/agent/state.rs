use std::fs::{self, File, OpenOptions};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::sync::{broadcast, watch};

use crate::config::AgentConfig;
use crate::events::EventHistory;
use crate::ups::{normalize_device_conflicts, DeviceConflictProcess, LineState, UpsSnapshot};
use crate::AppResult;

const HISTORY_MAX_POINTS: usize = 100_000;
const HISTORY_MAX_LINE_BYTES: usize = 64 * 1024;
const HISTORY_LOG_REWRITE_INTERVAL_SECS: u64 = 10 * 60;
const AGENT_UPDATE_CHANNEL_CAPACITY: usize = 64;
const MAX_ENERGY_SAMPLE_GAP: Duration = Duration::from_secs(300);

#[derive(Debug, Clone)]
pub enum AgentUpdate {
    SnapshotUpdated {
        history_point: Option<HistorySnapshot>,
    },
    HealthUpdated,
    ConfigUpdated,
}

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

#[derive(Debug, Clone)]
pub struct SharedAgentState {
    config: Arc<RwLock<AgentConfig>>,
    latest_snapshot: Arc<RwLock<Option<LatestSnapshot>>>,
    last_successful_snapshot_timestamp_secs: Arc<RwLock<Option<u64>>>,
    history: Arc<RwLock<Vec<HistorySnapshot>>>,
    shutdown_status: Arc<RwLock<SharedShutdownStatus>>,
    runtime_calibration_status: Arc<RwLock<SharedRuntimeCalibrationStatus>>,
    device_conflicts: Arc<RwLock<Vec<DeviceConflictProcess>>>,
    energy: Arc<RwLock<EnergyAccumulator>>,
    history_file_lock: Arc<Mutex<()>>,
    history_log_last_rewrite_secs: Arc<RwLock<u64>>,
    hardware_lock: Arc<Mutex<()>>,
    event_history: EventHistory,
    updates: broadcast::Sender<AgentUpdate>,
    stop_tx: watch::Sender<bool>,
    calibration_watcher_running: Arc<AtomicBool>,
}

impl Default for SharedAgentState {
    fn default() -> Self {
        Self::new(AgentConfig::default())
    }
}

impl SharedAgentState {
    pub fn new(config: AgentConfig) -> Self {
        let (updates, _) = broadcast::channel(AGENT_UPDATE_CHANNEL_CAPACITY);
        let (stop_tx, _) = watch::channel(false);
        Self {
            config: Arc::new(RwLock::new(config)),
            latest_snapshot: Arc::new(RwLock::new(None)),
            last_successful_snapshot_timestamp_secs: Arc::new(RwLock::new(None)),
            history: Arc::new(RwLock::new(Vec::new())),
            shutdown_status: Arc::new(RwLock::new(SharedShutdownStatus::default())),
            runtime_calibration_status: Arc::new(RwLock::new(
                SharedRuntimeCalibrationStatus::default(),
            )),
            device_conflicts: Arc::new(RwLock::new(Vec::new())),
            energy: Arc::new(RwLock::new(EnergyAccumulator::default())),
            history_file_lock: Arc::new(Mutex::new(())),
            history_log_last_rewrite_secs: Arc::new(RwLock::new(0)),
            hardware_lock: Arc::new(Mutex::new(())),
            event_history: EventHistory::default(),
            updates,
            stop_tx,
            calibration_watcher_running: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn subscribe_updates(&self) -> broadcast::Receiver<AgentUpdate> {
        self.updates.subscribe()
    }

    pub fn lock_hardware(&self) -> std::sync::MutexGuard<'_, ()> {
        self.hardware_lock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn request_stop(&self) {
        self.stop_tx.send_replace(true);
    }

    pub fn is_stop_requested(&self) -> bool {
        *self.stop_tx.borrow()
    }

    pub fn subscribe_stop(&self) -> watch::Receiver<bool> {
        self.stop_tx.subscribe()
    }

    pub fn try_claim_calibration_watcher(&self) -> bool {
        self.calibration_watcher_running
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_ok()
    }

    pub fn release_calibration_watcher(&self) {
        self.calibration_watcher_running
            .store(false, Ordering::SeqCst);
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
        let _ = self.updates.send(AgentUpdate::ConfigUpdated);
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
        let sampled_at = Instant::now();
        let mut snapshot = snapshot.clone();
        if let Ok(mut energy) = self.energy.write() {
            energy.apply(&mut snapshot, sampled_at);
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

        let _ = self.updates.send(AgentUpdate::SnapshotUpdated {
            history_point: Some(history_point),
        });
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
            energy.reset(Instant::now());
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
        let _ = self.updates.send(AgentUpdate::SnapshotUpdated {
            history_point: None,
        });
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

    pub fn history_since(&self, since_secs: Option<u64>) -> Vec<HistorySnapshot> {
        let history = self.history();
        match since_secs {
            Some(since) => history
                .into_iter()
                .filter(|point| point.timestamp_secs >= since)
                .collect(),
            None => history,
        }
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
        let mut reader = BufReader::new(file);
        let mut raw_line = Vec::new();
        loop {
            raw_line.clear();
            let read_bytes = (&mut reader)
                .take(u64::try_from(HISTORY_MAX_LINE_BYTES).unwrap_or(u64::MAX))
                .read_until(b'\n', &mut raw_line)?;
            if read_bytes == 0 {
                break;
            }
            if !raw_line.ends_with(b"\n") && read_bytes == HISTORY_MAX_LINE_BYTES {
                let mut discard = Vec::new();
                loop {
                    discard.clear();
                    let skipped = (&mut reader)
                        .take(8 * 1024)
                        .read_until(b'\n', &mut discard)?;
                    if skipped == 0 || discard.ends_with(b"\n") {
                        break;
                    }
                }
                continue;
            }
            if let Ok(line) = std::str::from_utf8(&raw_line) {
                if let Ok(point) = serde_json::from_str::<HistorySnapshot>(line.trim()) {
                    if point.timestamp_secs >= cutoff {
                        points.push(point);
                    }
                }
            }
        }
        if points.len() > HISTORY_MAX_POINTS {
            let excess = points.len() - HISTORY_MAX_POINTS;
            points.drain(..excess);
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

    pub(super) fn set_shutdown_status(&self, status: SharedShutdownStatus) {
        if let Ok(mut guard) = self.shutdown_status.write() {
            *guard = status;
        }
        let _ = self.updates.send(AgentUpdate::SnapshotUpdated {
            history_point: None,
        });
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
        let _ = self.updates.send(AgentUpdate::SnapshotUpdated {
            history_point: None,
        });
    }

    pub fn device_conflicts(&self) -> Vec<DeviceConflictProcess> {
        self.device_conflicts
            .read()
            .ok()
            .map(|guard| guard.clone())
            .unwrap_or_default()
    }

    pub fn set_device_conflicts(&self, conflicts: Vec<DeviceConflictProcess>) {
        let conflicts = normalize_device_conflicts(conflicts);
        let changed = if let Ok(mut guard) = self.device_conflicts.write() {
            if *guard == conflicts {
                false
            } else {
                *guard = conflicts;
                true
            }
        } else {
            false
        };
        if changed {
            let _ = self.updates.send(AgentUpdate::HealthUpdated);
        }
    }

    pub fn flush_history(&self) {
        let Some(path) = self.config().telemetry_history_log() else {
            return;
        };
        let Ok(_guard) = self.lock_history_file() else {
            return;
        };
        if let Err(err) = self.write_history_to_file_locked(&path) {
            eprintln!(
                "openapc-agent: failed to flush telemetry history {}: {err}",
                path.display()
            );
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
        let mut contents = Vec::new();
        for point in self.history() {
            serde_json::to_writer(&mut contents, &point).map_err(io::Error::other)?;
            contents.push(b'\n');
        }
        let permissions = fs::metadata(path)
            .ok()
            .map(|metadata| metadata.permissions());
        crate::persistence::atomic_write(path, &contents, permissions)
            .map_err(|err| io::Error::other(err.to_string()))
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

    let mut line = serde_json::to_vec(point).map_err(io::Error::other)?;
    line.push(b'\n');
    let mut file = OpenOptions::new().create(true).append(true).open(path)?;
    file.write_all(&line)
}

pub(super) fn retain_recent_history(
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
pub(super) struct EnergyAccumulator {
    total_kwh: f64,
    last_sample_at: Option<Instant>,
    last_native_energy_kwh: Option<f64>,
}

impl EnergyAccumulator {
    pub(super) fn apply(&mut self, snapshot: &mut UpsSnapshot, now: Instant) {
        let native_energy_kwh = finite_non_negative(snapshot.energy_kwh);
        if snapshot.line_state == LineState::Unknown {
            self.last_sample_at = None;
            self.last_native_energy_kwh = native_energy_kwh;
            snapshot.energy_kwh = None;
            return;
        }

        if let Some(previous_at) = self.last_sample_at {
            let elapsed = now.saturating_duration_since(previous_at);
            if !elapsed.is_zero() {
                if let Some(current) = native_energy_kwh {
                    if let Some(previous) = self.last_native_energy_kwh {
                        if current >= previous {
                            self.total_kwh += current - previous;
                        }
                    }
                } else if elapsed <= MAX_ENERGY_SAMPLE_GAP {
                    if let Some(watts) = estimated_output_watts(snapshot) {
                        self.total_kwh += watts * elapsed.as_secs_f64() / 3_600_000.0;
                    }
                }
            }
        }

        self.last_sample_at = Some(now);
        self.last_native_energy_kwh = native_energy_kwh;
        snapshot.energy_kwh = Some(self.total_kwh);
    }

    fn reset(&mut self, now: Instant) {
        self.total_kwh = 0.0;
        self.last_sample_at = Some(now);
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

pub(super) fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}
