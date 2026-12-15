use std::collections::HashSet;
use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{SystemTime, UNIX_EPOCH};
use tokio::sync::broadcast;

const MAX_EVENT_HISTORY: usize = 500;
const EVENT_UPDATE_CHANNEL_CAPACITY: usize = 64;
const EVENT_LOG_REWRITE_INTERVAL: u64 = 100;
const MAX_EVENT_LOG_LOAD_BYTES: u64 = 1024 * 1024;
const MAX_EVENT_LOG_LINE_BYTES: usize = 64 * 1024;
static NEXT_EVENT_ID: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EventKind {
    Online,
    OnBattery,
    LowBattery,
    RuntimeLow,
    OutputLoadHigh,
    CommunicationLost,
    DeviceConflict,
    ShutdownScheduled,
    ShutdownStarted,
    RuntimeCalibrationStarted,
    RuntimeCalibrationFinished,
    RuntimeCalibrationAborted,
    RuntimeCalibrationFailed,
    Info,
}

impl fmt::Display for EventKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            EventKind::Online => "online",
            EventKind::OnBattery => "on_battery",
            EventKind::LowBattery => "low_battery",
            EventKind::RuntimeLow => "runtime_low",
            EventKind::OutputLoadHigh => "output_load_high",
            EventKind::CommunicationLost => "communication_lost",
            EventKind::DeviceConflict => "device_conflict",
            EventKind::ShutdownScheduled => "shutdown_scheduled",
            EventKind::ShutdownStarted => "shutdown_started",
            EventKind::RuntimeCalibrationStarted => "runtime_calibration_started",
            EventKind::RuntimeCalibrationFinished => "runtime_calibration_finished",
            EventKind::RuntimeCalibrationAborted => "runtime_calibration_aborted",
            EventKind::RuntimeCalibrationFailed => "runtime_calibration_failed",
            EventKind::Info => "info",
        })
    }
}

impl EventKind {
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim() {
            "online" => Some(Self::Online),
            "on_battery" => Some(Self::OnBattery),
            "low_battery" => Some(Self::LowBattery),
            "runtime_low" => Some(Self::RuntimeLow),
            "output_load_high" => Some(Self::OutputLoadHigh),
            "communication_lost" => Some(Self::CommunicationLost),
            "device_conflict" => Some(Self::DeviceConflict),
            "shutdown_scheduled" => Some(Self::ShutdownScheduled),
            "shutdown_started" => Some(Self::ShutdownStarted),
            "runtime_calibration_started" => Some(Self::RuntimeCalibrationStarted),
            "runtime_calibration_finished" => Some(Self::RuntimeCalibrationFinished),
            "runtime_calibration_aborted" => Some(Self::RuntimeCalibrationAborted),
            "runtime_calibration_failed" => Some(Self::RuntimeCalibrationFailed),
            "info" => Some(Self::Info),
            _ => None,
        }
    }

    pub fn severity(&self) -> &'static str {
        match self {
            EventKind::Online | EventKind::RuntimeCalibrationFinished => "success",
            EventKind::OnBattery
            | EventKind::OutputLoadHigh
            | EventKind::DeviceConflict
            | EventKind::ShutdownScheduled
            | EventKind::RuntimeCalibrationStarted
            | EventKind::RuntimeCalibrationAborted => "warning",
            EventKind::LowBattery
            | EventKind::RuntimeLow
            | EventKind::CommunicationLost
            | EventKind::ShutdownStarted
            | EventKind::RuntimeCalibrationFailed => "error",
            EventKind::Info => "neutral",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Event {
    id: String,
    pub timestamp_secs: u64,
    pub kind: EventKind,
    pub message: String,
}

impl Event {
    pub fn new(kind: EventKind, message: impl Into<String>) -> Self {
        let timestamp_secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_secs())
            .unwrap_or(0);

        Self::with_timestamp(timestamp_secs, kind, message)
    }

    pub fn with_timestamp(
        timestamp_secs: u64,
        kind: EventKind,
        message: impl Into<String>,
    ) -> Self {
        let sequence = NEXT_EVENT_ID.fetch_add(1, Ordering::Relaxed);
        Self {
            id: format!("{timestamp_secs}-{sequence:016x}"),
            timestamp_secs,
            kind,
            message: message.into(),
        }
    }

    pub fn parse_log_line(line: &str) -> Option<Self> {
        let (timestamp, rest) = line.split_once(' ')?;
        let timestamp_secs = timestamp.parse::<u64>().ok()?;
        let rest = rest.strip_prefix('[')?;
        let (kind, message) = rest.split_once("] ")?;
        Some(Self::with_timestamp(
            timestamp_secs,
            EventKind::parse(kind)?,
            message,
        ))
    }

    pub fn id(&self) -> String {
        self.id.clone()
    }

    fn log_line(&self) -> String {
        format!("{} [{}] {}\n", self.timestamp_secs, self.kind, self.message)
    }

    fn read_marker(&self) -> ReadEventMarker {
        ReadEventMarker {
            timestamp_secs: self.timestamp_secs,
            kind: self.kind.to_string(),
            message: self.message.clone(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, serde::Deserialize, serde::Serialize)]
struct ReadEventMarker {
    timestamp_secs: u64,
    kind: String,
    message: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EventHistoryUpdate {
    Added(Event),
    ReadChanged { id: String, read: bool },
    AllRead,
    Deleted { id: String },
    Cleared,
}

#[derive(Debug, Clone)]
pub struct EventHistory {
    events: Arc<RwLock<Vec<Event>>>,
    read_event_ids: Arc<RwLock<HashSet<String>>>,
    file_lock: Arc<Mutex<()>>,
    appends_since_rewrite: Arc<AtomicU64>,
    updates: broadcast::Sender<EventHistoryUpdate>,
}

impl Default for EventHistory {
    fn default() -> Self {
        let (updates, _) = broadcast::channel(EVENT_UPDATE_CHANNEL_CAPACITY);
        Self {
            events: Arc::new(RwLock::new(Vec::new())),
            read_event_ids: Arc::new(RwLock::new(HashSet::new())),
            file_lock: Arc::new(Mutex::new(())),
            appends_since_rewrite: Arc::new(AtomicU64::new(0)),
            updates,
        }
    }
}

impl EventHistory {
    pub fn subscribe(&self) -> broadcast::Receiver<EventHistoryUpdate> {
        self.updates.subscribe()
    }

    pub fn push(&self, event: Event) {
        let inserted = {
            let Ok(_guard) = self.file_lock.lock() else {
                if self.push_inner(event.clone()) {
                    let _ = self.updates.send(EventHistoryUpdate::Added(event));
                }
                return;
            };
            self.push_inner(event.clone())
        };
        if inserted {
            let _ = self.updates.send(EventHistoryUpdate::Added(event));
        }
    }

    fn push_inner(&self, event: Event) -> bool {
        let mut removed_ids = Vec::new();
        let mut inserted = false;
        if let Ok(mut guard) = self.events.write() {
            if should_coalesce_event(guard.last(), &event) {
                return false;
            }
            guard.push(event);
            inserted = true;
            let len = guard.len();
            if len > MAX_EVENT_HISTORY {
                removed_ids = guard
                    .drain(0..(len - MAX_EVENT_HISTORY))
                    .map(|event| event.id())
                    .collect();
            }
        }

        if !removed_ids.is_empty() {
            if let Ok(mut guard) = self.read_event_ids.write() {
                for id in removed_ids {
                    guard.remove(&id);
                }
            }
        }

        inserted
    }

    pub fn recent(&self, limit: usize) -> Vec<Event> {
        let limit = limit.min(MAX_EVENT_HISTORY);
        self.events
            .read()
            .ok()
            .map(|guard| {
                let start = guard.len().saturating_sub(limit);
                guard[start..].to_vec()
            })
            .unwrap_or_default()
    }

    pub fn is_read(&self, event: &Event) -> bool {
        self.read_event_ids
            .read()
            .map(|guard| guard.contains(&event.id()))
            .unwrap_or(false)
    }

    pub fn set_read(&self, id: &str, read: bool) -> bool {
        let updated = {
            let Ok(_guard) = self.file_lock.lock() else {
                let updated = self.set_read_inner(id, read);
                if updated {
                    let _ = self.updates.send(EventHistoryUpdate::ReadChanged {
                        id: id.to_string(),
                        read,
                    });
                }
                return updated;
            };
            self.set_read_inner(id, read)
        };
        if updated {
            let _ = self.updates.send(EventHistoryUpdate::ReadChanged {
                id: id.to_string(),
                read,
            });
        }
        updated
    }

    fn set_read_inner(&self, id: &str, read: bool) -> bool {
        if !self.contains_id(id) {
            return false;
        }

        let Ok(mut guard) = self.read_event_ids.write() else {
            return false;
        };
        if read {
            guard.insert(id.to_string());
        } else {
            guard.remove(id);
        }
        true
    }

    pub fn mark_all_read(&self) -> usize {
        let count = {
            let Ok(_guard) = self.file_lock.lock() else {
                let count = self.mark_all_read_inner();
                if count > 0 {
                    let _ = self.updates.send(EventHistoryUpdate::AllRead);
                }
                return count;
            };
            self.mark_all_read_inner()
        };
        if count > 0 {
            let _ = self.updates.send(EventHistoryUpdate::AllRead);
        }
        count
    }

    fn mark_all_read_inner(&self) -> usize {
        let ids = self
            .events
            .read()
            .map(|guard| guard.iter().map(Event::id).collect::<Vec<_>>())
            .unwrap_or_default();
        if let Ok(mut guard) = self.read_event_ids.write() {
            for id in &ids {
                guard.insert(id.clone());
            }
        }
        ids.len()
    }

    pub fn set_read_and_write_to_file(
        &self,
        id: &str,
        read: bool,
        event_log_path: &Path,
    ) -> io::Result<bool> {
        let updated = {
            let _guard = self.lock_file()?;
            let updated = self.set_read_inner(id, read);
            if updated {
                self.write_read_state_locked(event_log_path)?;
            }
            updated
        };
        if updated {
            let _ = self.updates.send(EventHistoryUpdate::ReadChanged {
                id: id.to_string(),
                read,
            });
        }
        Ok(updated)
    }

    pub fn mark_all_read_and_write_to_file(&self, event_log_path: &Path) -> io::Result<usize> {
        let count = {
            let _guard = self.lock_file()?;
            let count = self.mark_all_read_inner();
            self.write_read_state_locked(event_log_path)?;
            count
        };
        if count > 0 {
            let _ = self.updates.send(EventHistoryUpdate::AllRead);
        }
        Ok(count)
    }

    pub fn delete(&self, id: &str) -> bool {
        let deleted = {
            let Ok(_guard) = self.file_lock.lock() else {
                let deleted = self.delete_inner(id);
                if deleted {
                    let _ = self
                        .updates
                        .send(EventHistoryUpdate::Deleted { id: id.to_string() });
                }
                return deleted;
            };
            self.delete_inner(id)
        };
        if deleted {
            let _ = self
                .updates
                .send(EventHistoryUpdate::Deleted { id: id.to_string() });
        }
        deleted
    }

    fn delete_inner(&self, id: &str) -> bool {
        let deleted = if let Ok(mut guard) = self.events.write() {
            let before = guard.len();
            guard.retain(|event| event.id() != id);
            before != guard.len()
        } else {
            false
        };

        if deleted {
            if let Ok(mut guard) = self.read_event_ids.write() {
                guard.remove(id);
            }
        }

        deleted
    }

    pub fn clear(&self) -> usize {
        let count = {
            let Ok(_guard) = self.file_lock.lock() else {
                let count = self.clear_inner();
                if count > 0 {
                    let _ = self.updates.send(EventHistoryUpdate::Cleared);
                }
                return count;
            };
            self.clear_inner()
        };
        if count > 0 {
            let _ = self.updates.send(EventHistoryUpdate::Cleared);
        }
        count
    }

    fn clear_inner(&self) -> usize {
        let count = if let Ok(mut guard) = self.events.write() {
            let count = guard.len();
            guard.clear();
            count
        } else {
            0
        };

        if let Ok(mut guard) = self.read_event_ids.write() {
            guard.clear();
        }

        count
    }

    fn contains_id(&self, id: &str) -> bool {
        self.events
            .read()
            .map(|guard| guard.iter().any(|event| event.id() == id))
            .unwrap_or(false)
    }

    pub fn write_to_file(&self, path: &Path) -> io::Result<()> {
        let _guard = self.lock_file()?;
        self.write_to_file_locked(path)?;
        self.write_read_state_locked(path)
    }

    pub fn delete_and_write_to_file(&self, id: &str, path: &Path) -> io::Result<bool> {
        let deleted = {
            let _guard = self.lock_file()?;
            let deleted = self.delete_inner(id);
            if deleted {
                self.write_to_file_locked(path)?;
                self.write_read_state_locked(path)?;
            }
            deleted
        };
        if deleted {
            let _ = self
                .updates
                .send(EventHistoryUpdate::Deleted { id: id.to_string() });
        }
        Ok(deleted)
    }

    pub fn clear_and_write_to_file(&self, path: &Path) -> io::Result<usize> {
        let count = {
            let _guard = self.lock_file()?;
            let count = self.clear_inner();
            self.write_to_file_locked(path)?;
            self.write_read_state_locked(path)?;
            count
        };
        if count > 0 {
            let _ = self.updates.send(EventHistoryUpdate::Cleared);
        }
        Ok(count)
    }

    fn log_to_file(&self, event: Event, path: Option<&Path>) -> io::Result<()> {
        let inserted = {
            let _guard = self.lock_file()?;
            if self.push_inner(event.clone()) {
                if let Some(path) = path {
                    append_event_to_file(path, &event)?;
                    let appended = self.appends_since_rewrite.fetch_add(1, Ordering::Relaxed) + 1;
                    let oversized = fs::metadata(path)
                        .map(|metadata| metadata.len() > MAX_EVENT_LOG_LOAD_BYTES)
                        .unwrap_or(false);
                    if appended >= EVENT_LOG_REWRITE_INTERVAL || oversized {
                        self.write_to_file_locked(path)?;
                        self.write_read_state_locked(path)?;
                        self.appends_since_rewrite.store(0, Ordering::Relaxed);
                    }
                }
                true
            } else {
                false
            }
        };
        if inserted {
            let _ = self.updates.send(EventHistoryUpdate::Added(event));
        }
        Ok(())
    }

    fn write_to_file_locked(&self, path: &Path) -> io::Result<()> {
        let events = self.recent(MAX_EVENT_HISTORY);
        let mut contents = Vec::new();
        for event in events {
            contents.extend_from_slice(event.log_line().as_bytes());
        }
        let permissions = fs::metadata(path)
            .ok()
            .map(|metadata| metadata.permissions());
        crate::persistence::atomic_write(path, &contents, permissions)
            .map_err(|err| io::Error::other(err.to_string()))
    }

    fn lock_file(&self) -> io::Result<std::sync::MutexGuard<'_, ()>> {
        self.file_lock
            .lock()
            .map_err(|_| io::Error::other("event log lock is poisoned"))
    }

    pub fn load_from_file(&self, path: &Path) -> io::Result<usize> {
        let _guard = self.lock_file()?;
        let mut file = match File::open(path) {
            Ok(file) => file,
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(0),
            Err(err) => return Err(err),
        };

        let file_len = file.metadata()?.len();
        let start = file_len.saturating_sub(MAX_EVENT_LOG_LOAD_BYTES);
        file.seek(SeekFrom::Start(start))?;
        let mut reader = BufReader::new(file);
        let mut raw_line = Vec::new();
        if start > 0 {
            drain_to_newline(&mut reader)?;
        }

        let mut parsed_events = Vec::new();
        let mut skipped_malformed = 0usize;
        loop {
            match read_bounded_line(&mut reader, &mut raw_line, MAX_EVENT_LOG_LINE_BYTES)? {
                LineRead::Eof => break,
                LineRead::Oversized => {
                    skipped_malformed += 1;
                }
                LineRead::Line => {
                    if let Ok(line) = std::str::from_utf8(&raw_line) {
                        let line = line.trim_end_matches(['\r', '\n']);
                        if line.trim().is_empty() {
                            continue;
                        }
                        if let Some(event) = Event::parse_log_line(line) {
                            parsed_events.push(event);
                        } else {
                            skipped_malformed += 1;
                        }
                    } else {
                        skipped_malformed += 1;
                    }
                }
            }
        }

        self.clear_inner();
        if file_len > 0 && parsed_events.is_empty() && skipped_malformed > 0 {
            backup_corrupt_event_log(path);
            self.appends_since_rewrite.store(0, Ordering::Relaxed);
            return Ok(0);
        }

        let mut loaded = 0;
        for event in parsed_events {
            if self.push_inner(event) {
                loaded += 1;
            }
        }
        self.write_to_file_locked(path)?;
        self.appends_since_rewrite.store(0, Ordering::Relaxed);
        Ok(loaded.min(MAX_EVENT_HISTORY))
    }

    pub fn load_read_state_from_file(&self, event_log_path: &Path) -> io::Result<usize> {
        let _guard = self.lock_file()?;
        let state_path = event_read_state_path(event_log_path);
        let contents = match fs::read(&state_path) {
            Ok(contents) => contents,
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(0),
            Err(err) => return Err(err),
        };
        let markers = serde_json::from_slice::<HashSet<ReadEventMarker>>(&contents)
            .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))?;
        let read_ids = self
            .events
            .read()
            .map_err(|_| io::Error::other("event history lock is poisoned"))?
            .iter()
            .filter(|event| markers.contains(&event.read_marker()))
            .map(Event::id)
            .collect::<HashSet<_>>();
        let count = read_ids.len();
        *self
            .read_event_ids
            .write()
            .map_err(|_| io::Error::other("event read state lock is poisoned"))? = read_ids;
        self.write_read_state_locked(event_log_path)?;
        Ok(count)
    }

    fn write_read_state_locked(&self, event_log_path: &Path) -> io::Result<()> {
        let read_ids = self
            .read_event_ids
            .read()
            .map_err(|_| io::Error::other("event read state lock is poisoned"))?;
        let markers = self
            .events
            .read()
            .map_err(|_| io::Error::other("event history lock is poisoned"))?
            .iter()
            .filter(|event| read_ids.contains(&event.id()))
            .map(Event::read_marker)
            .collect::<Vec<_>>();
        let mut contents =
            serde_json::to_vec_pretty(&markers).map_err(|err| io::Error::other(err.to_string()))?;
        contents.push(b'\n');
        let state_path = event_read_state_path(event_log_path);
        let permissions = fs::metadata(&state_path)
            .or_else(|_| fs::metadata(event_log_path))
            .ok()
            .map(|metadata| metadata.permissions());
        crate::persistence::atomic_write(&state_path, &contents, permissions)
            .map_err(|err| io::Error::other(err.to_string()))
    }
}

fn should_coalesce_event(previous: Option<&Event>, event: &Event) -> bool {
    let Some(previous) = previous else {
        return false;
    };

    if previous.kind != event.kind {
        return false;
    }

    event.kind == EventKind::CommunicationLost || previous.message == event.message
}

fn append_event_to_file(path: &Path, event: &Event) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }
    let mut file = OpenOptions::new().create(true).append(true).open(path)?;
    file.write_all(event.log_line().as_bytes())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LineRead {
    Eof,
    Line,
    Oversized,
}

fn drain_to_newline<R: BufRead>(reader: &mut R) -> io::Result<()> {
    let mut discard = Vec::new();
    loop {
        discard.clear();
        let read = reader.take(8 * 1024).read_until(b'\n', &mut discard)?;
        if read == 0 || discard.ends_with(b"\n") {
            return Ok(());
        }
    }
}

fn read_bounded_line<R: BufRead>(
    reader: &mut R,
    buf: &mut Vec<u8>,
    max_bytes: usize,
) -> io::Result<LineRead> {
    buf.clear();
    let read = reader
        .take(u64::try_from(max_bytes).unwrap_or(u64::MAX))
        .read_until(b'\n', buf)?;
    if read == 0 {
        return Ok(LineRead::Eof);
    }
    if buf.ends_with(b"\n") || read < max_bytes {
        Ok(LineRead::Line)
    } else {
        drain_to_newline(reader)?;
        buf.clear();
        Ok(LineRead::Oversized)
    }
}

fn backup_corrupt_event_log(path: &Path) {
    let file_name = path
        .file_name()
        .and_then(|value| value.to_str())
        .unwrap_or("events.log");
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0);
    let backup = path.with_file_name(format!("{file_name}.corrupt-{ts}"));
    let _ = fs::copy(path, backup);
}

pub(crate) fn event_read_state_path(path: &Path) -> PathBuf {
    let file_name = path
        .file_name()
        .and_then(|value| value.to_str())
        .unwrap_or("events.log");
    path.with_file_name(format!("{file_name}.state.json"))
}

#[derive(Debug, Clone)]
pub struct EventLogger {
    path: Option<PathBuf>,
    history: Option<EventHistory>,
    file_lock: Arc<Mutex<()>>,
}

impl EventLogger {
    pub fn new(path: Option<PathBuf>) -> Self {
        Self {
            path,
            history: None,
            file_lock: Arc::new(Mutex::new(())),
        }
    }

    pub fn with_history(mut self, history: EventHistory) -> Self {
        self.file_lock = history.file_lock.clone();
        self.history = Some(history);
        self
    }

    pub fn log(&self, event: &Event) -> io::Result<()> {
        let line = event.log_line();
        {
            let mut stdout = io::stdout().lock();
            let _ = stdout.write_all(line.as_bytes());
            let _ = stdout.flush();
        }

        if let Some(history) = &self.history {
            history.log_to_file(event.clone(), self.path.as_deref())?;
        } else if let Some(path) = &self.path {
            let _guard = self
                .file_lock
                .lock()
                .map_err(|_| io::Error::other("event log lock is poisoned"))?;
            append_event_to_file(path, event)?;
        }

        Ok(())
    }

    pub fn log_best_effort(&self, event: &Event) {
        if let Err(err) = self.log(event) {
            eprintln!(
                "openapc-agent: failed to persist event {}: {err}",
                event.kind
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn event_history_returns_recent_events_in_chronological_order() {
        let history = EventHistory::default();
        history.push(test_event(1, EventKind::Info, "first"));
        history.push(test_event(2, EventKind::OnBattery, "second"));
        history.push(test_event(3, EventKind::Online, "third"));

        let events = history.recent(2);
        assert_eq!(events.len(), 2);
        assert_eq!(events[0].message, "second");
        assert_eq!(events[1].message, "third");
    }

    #[test]
    fn parses_event_log_line() {
        let event = Event::parse_log_line("123 [runtime_low] UPS runtime remaining is 60 seconds")
            .expect("valid event line");
        assert_eq!(event.timestamp_secs, 123);
        assert_eq!(event.kind, EventKind::RuntimeLow);
        assert_eq!(event.message, "UPS runtime remaining is 60 seconds");
    }

    #[test]
    fn event_kind_maps_to_ui_severity() {
        assert_eq!(EventKind::Online.severity(), "success");
        assert_eq!(EventKind::OnBattery.severity(), "warning");
        assert_eq!(EventKind::DeviceConflict.severity(), "warning");
        assert_eq!(EventKind::LowBattery.severity(), "error");
        assert_eq!(EventKind::Info.severity(), "neutral");
    }

    #[test]
    fn device_conflict_event_round_trips_through_log_line() {
        let original = Event::with_timestamp(
            456,
            EventKind::DeviceConflict,
            "UPS device /dev/usb/hiddev0 is also open in another process: upowerd (pid 123)",
        );
        let line = original.log_line();
        let parsed = Event::parse_log_line(line.trim_end()).expect("valid device_conflict line");
        assert_eq!(parsed.timestamp_secs, 456);
        assert_eq!(parsed.kind, EventKind::DeviceConflict);
        assert_eq!(parsed.kind.to_string(), "device_conflict");
        assert_eq!(parsed.kind.severity(), "warning");
        assert_eq!(parsed.message, original.message);
    }

    #[test]
    fn event_history_tracks_read_and_deleted_events() {
        let history = EventHistory::default();
        let first = test_event(1, EventKind::Info, "first");
        let second = test_event(2, EventKind::OnBattery, "second");
        let first_id = first.id();
        let second_id = second.id();
        history.push(first.clone());
        history.push(second.clone());

        assert!(!history.is_read(&first));
        assert!(history.set_read(&first_id, true));
        assert!(history.is_read(&first));
        assert!(history.set_read(&first_id, false));
        assert!(!history.is_read(&first));
        assert!(!history.set_read("missing", true));

        assert!(history.delete(&second_id));
        assert!(!history.delete(&second_id));
        assert_eq!(history.recent(10), vec![first]);
    }

    #[test]
    fn event_history_coalesces_consecutive_link_loss_events() {
        let history = EventHistory::default();
        history.push(test_event(
            1,
            EventKind::CommunicationLost,
            "UPS snapshot failed: first",
        ));
        history.push(test_event(
            2,
            EventKind::CommunicationLost,
            "UPS snapshot failed: second",
        ));
        history.push(test_event(
            3,
            EventKind::Online,
            "UPS input power is online",
        ));
        history.push(test_event(
            4,
            EventKind::CommunicationLost,
            "UPS snapshot failed: third",
        ));

        let events = history.recent(10);
        assert_eq!(events.len(), 3);
        assert_eq!(events[0].kind, EventKind::CommunicationLost);
        assert_eq!(events[0].message, "UPS snapshot failed: first");
        assert_eq!(events[1].kind, EventKind::Online);
        assert_eq!(events[2].kind, EventKind::CommunicationLost);
    }

    #[test]
    fn event_history_rewrites_log_file_after_delete() {
        let path = temp_event_path("rewrite");
        let _ = std::fs::remove_file(&path);

        let history = EventHistory::default();
        let first = test_event(1, EventKind::Info, "first");
        let second = test_event(2, EventKind::OnBattery, "second");
        history.push(first);
        history.push(second.clone());
        history.delete(&second.id());
        history.write_to_file(&path).unwrap();

        let contents = std::fs::read_to_string(&path).unwrap();
        assert!(contents.contains("[info] first"));
        assert!(!contents.contains("[on_battery] second"));
        remove_event_files(&path);
    }

    #[test]
    fn loading_event_history_compacts_log_to_retained_limit() {
        let path = temp_event_path("compact");
        let contents = (0..700)
            .map(|index| format!("{} [info] event-{index}\n", index + 1))
            .collect::<String>();
        std::fs::write(&path, contents).expect("write oversized event log");
        let history = EventHistory::default();

        assert_eq!(history.load_from_file(&path).expect("load event log"), 500);
        let events = history.recent(500);
        assert_eq!(events.len(), 500);
        assert_eq!(
            events.first().map(|event| event.message.as_str()),
            Some("event-200")
        );
        assert_eq!(
            std::fs::read_to_string(&path)
                .expect("read compacted log")
                .lines()
                .count(),
            500
        );
        remove_event_files(&path);
    }

    #[test]
    fn loading_event_history_skips_corrupt_lines() {
        let path = temp_event_path("corrupt");
        std::fs::write(
            &path,
            "not an event\n1 [info] valid event\n2 [unknown] invalid kind\n",
        )
        .expect("write event log with corrupt lines");
        let history = EventHistory::default();

        assert_eq!(history.load_from_file(&path).expect("load event log"), 1);
        let events = history.recent(10);
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].message, "valid event");
        assert_eq!(
            std::fs::read_to_string(&path).expect("read repaired event log"),
            "1 [info] valid event\n"
        );
        remove_event_files(&path);
    }

    #[test]
    fn event_read_state_survives_history_reload() {
        let path = temp_event_path("read-state");
        let history = EventHistory::default();
        let first = test_event(1, EventKind::Info, "first");
        let second = test_event(2, EventKind::OnBattery, "second");
        history.push(first.clone());
        history.push(second);
        history.write_to_file(&path).expect("write event history");
        assert!(history
            .set_read_and_write_to_file(&first.id(), true, &path)
            .expect("persist read state"));

        let restored = EventHistory::default();
        restored
            .load_from_file(&path)
            .expect("reload event history");
        assert_eq!(
            restored
                .load_read_state_from_file(&path)
                .expect("reload read state"),
            1
        );
        let restored_first = restored
            .recent(10)
            .into_iter()
            .find(|event| event.message == "first")
            .expect("restored first event");
        assert!(restored.is_read(&restored_first));
        remove_event_files(&path);
    }

    #[test]
    fn loading_event_history_skips_invalid_utf8_and_oversized_lines() {
        let path = temp_event_path("utf8-oversized");
        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"1 [info] before\n");
        bytes.extend_from_slice(&[0xff, 0xfe, b' ', b'b', b'a', b'd', b'\n']);
        bytes.extend_from_slice(b"2 [info] ");
        bytes.extend(std::iter::repeat_n(b'x', MAX_EVENT_LOG_LINE_BYTES + 128));
        bytes.extend_from_slice(b"\n3 [info] after\n");
        std::fs::write(&path, &bytes).expect("write malformed event bytes");

        let history = EventHistory::default();
        assert_eq!(history.load_from_file(&path).expect("load valid events"), 2);
        let events = history.recent(10);
        assert_eq!(events.len(), 2);
        assert_eq!(events[0].message, "before");
        assert_eq!(events[1].message, "after");
        remove_event_files(&path);
    }

    #[test]
    fn loading_completely_corrupt_event_log_preserves_backup_without_wiping() {
        let path = temp_event_path("all-corrupt");
        let raw = vec![0xff, 0xfe, 0xfd, b'\n'];
        std::fs::write(&path, &raw).expect("write completely corrupt log");

        let history = EventHistory::default();
        assert_eq!(history.load_from_file(&path).expect("load corrupt log"), 0);
        assert_eq!(std::fs::read(&path).expect("original preserved"), raw);

        let parent = path.parent().expect("parent");
        let prefix = format!(
            "{}.corrupt-",
            path.file_name().and_then(|v| v.to_str()).unwrap()
        );
        let backups = std::fs::read_dir(parent)
            .unwrap()
            .filter_map(Result::ok)
            .filter(|entry| {
                entry
                    .file_name()
                    .to_str()
                    .is_some_and(|name| name.starts_with(&prefix))
            })
            .collect::<Vec<_>>();
        assert!(!backups.is_empty());
        for entry in backups {
            let _ = std::fs::remove_file(entry.path());
        }
        remove_event_files(&path);
    }

    fn test_event(timestamp_secs: u64, kind: EventKind, message: &str) -> Event {
        Event::with_timestamp(timestamp_secs, kind, message)
    }

    fn temp_event_path(name: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        std::env::temp_dir().join(format!(
            "openapc-events-{name}-{}-{nanos}.log",
            std::process::id()
        ))
    }

    fn remove_event_files(path: &Path) {
        let _ = std::fs::remove_file(path);
        let _ = std::fs::remove_file(event_read_state_path(path));
    }
}
