use std::collections::HashSet;
use std::fmt;
use std::fs::{File, OpenOptions};
use std::io::{self, BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};
use std::time::{SystemTime, UNIX_EPOCH};

const MAX_EVENT_HISTORY: usize = 500;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EventKind {
    Online,
    OnBattery,
    LowBattery,
    RuntimeLow,
    CommunicationLost,
    ShutdownScheduled,
    ShutdownStarted,
    Info,
}

impl fmt::Display for EventKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            EventKind::Online => "online",
            EventKind::OnBattery => "on_battery",
            EventKind::LowBattery => "low_battery",
            EventKind::RuntimeLow => "runtime_low",
            EventKind::CommunicationLost => "communication_lost",
            EventKind::ShutdownScheduled => "shutdown_scheduled",
            EventKind::ShutdownStarted => "shutdown_started",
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
            "communication_lost" => Some(Self::CommunicationLost),
            "shutdown_scheduled" => Some(Self::ShutdownScheduled),
            "shutdown_started" => Some(Self::ShutdownStarted),
            "info" => Some(Self::Info),
            _ => None,
        }
    }

    pub fn severity(&self) -> &'static str {
        match self {
            EventKind::Online => "success",
            EventKind::OnBattery | EventKind::ShutdownScheduled => "warning",
            EventKind::LowBattery
            | EventKind::RuntimeLow
            | EventKind::CommunicationLost
            | EventKind::ShutdownStarted => "error",
            EventKind::Info => "neutral",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Event {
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

        Self {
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
        Some(Self {
            timestamp_secs,
            kind: EventKind::parse(kind)?,
            message: message.to_string(),
        })
    }

    pub fn id(&self) -> String {
        event_id(self.timestamp_secs, &self.kind.to_string(), &self.message)
    }

    fn log_line(&self) -> String {
        format!("{} [{}] {}\n", self.timestamp_secs, self.kind, self.message)
    }
}

#[derive(Debug, Clone, Default)]
pub struct EventHistory {
    events: Arc<RwLock<Vec<Event>>>,
    read_event_ids: Arc<RwLock<HashSet<String>>>,
}

impl EventHistory {
    pub fn push(&self, event: Event) {
        let mut removed_ids = Vec::new();
        if let Ok(mut guard) = self.events.write() {
            guard.push(event);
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
        if !self.contains_id(id) {
            return false;
        }

        if let Ok(mut guard) = self.read_event_ids.write() {
            if read {
                guard.insert(id.to_string());
            } else {
                guard.remove(id);
            }
        }
        true
    }

    pub fn mark_all_read(&self) -> usize {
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

    pub fn delete(&self, id: &str) -> bool {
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
        let events = self.recent(MAX_EVENT_HISTORY);
        let mut file = File::create(path)?;
        for event in events {
            file.write_all(event.log_line().as_bytes())?;
        }
        Ok(())
    }

    pub fn load_from_file(&self, path: &Path) -> io::Result<usize> {
        let file = match File::open(path) {
            Ok(file) => file,
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(0),
            Err(err) => return Err(err),
        };

        let mut loaded = 0;
        for line in BufReader::new(file).lines() {
            if let Some(event) = Event::parse_log_line(&line?) {
                self.push(event);
                loaded += 1;
            }
        }
        Ok(loaded)
    }
}

fn event_id(timestamp_secs: u64, kind: &str, message: &str) -> String {
    let mut hash = 0xcbf29ce484222325u64;
    for byte in timestamp_secs
        .to_string()
        .bytes()
        .chain([0])
        .chain(kind.bytes())
        .chain([0])
        .chain(message.bytes())
    {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!("{timestamp_secs}-{hash:016x}")
}

#[derive(Debug, Clone)]
pub struct EventLogger {
    path: Option<PathBuf>,
    history: Option<EventHistory>,
}

impl EventLogger {
    pub fn new(path: Option<PathBuf>) -> Self {
        Self {
            path,
            history: None,
        }
    }

    pub fn with_history(mut self, history: EventHistory) -> Self {
        self.history = Some(history);
        self
    }

    pub fn log(&self, event: &Event) -> io::Result<()> {
        if let Some(history) = &self.history {
            history.push(event.clone());
        }

        let line = event.log_line();
        print!("{line}");
        io::stdout().flush()?;

        if let Some(path) = &self.path {
            let mut file = OpenOptions::new().create(true).append(true).open(path)?;
            file.write_all(line.as_bytes())?;
        }

        Ok(())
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
        assert_eq!(EventKind::LowBattery.severity(), "error");
        assert_eq!(EventKind::Info.severity(), "neutral");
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
    fn event_history_rewrites_log_file_after_delete() {
        let path =
            std::env::temp_dir().join(format!("openapc-events-test-{}.log", std::process::id()));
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
        let _ = std::fs::remove_file(path);
    }

    fn test_event(timestamp_secs: u64, kind: EventKind, message: &str) -> Event {
        Event {
            timestamp_secs,
            kind,
            message: message.to_string(),
        }
    }
}
