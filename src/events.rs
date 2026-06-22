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
}

#[derive(Debug, Clone, Default)]
pub struct EventHistory {
    events: Arc<RwLock<Vec<Event>>>,
}

impl EventHistory {
    pub fn push(&self, event: Event) {
        if let Ok(mut guard) = self.events.write() {
            guard.push(event);
            let len = guard.len();
            if len > MAX_EVENT_HISTORY {
                guard.drain(0..(len - MAX_EVENT_HISTORY));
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

        let line = format!(
            "{} [{}] {}\n",
            event.timestamp_secs, event.kind, event.message
        );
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
        history.push(Event {
            timestamp_secs: 1,
            kind: EventKind::Info,
            message: "first".to_string(),
        });
        history.push(Event {
            timestamp_secs: 2,
            kind: EventKind::OnBattery,
            message: "second".to_string(),
        });
        history.push(Event {
            timestamp_secs: 3,
            kind: EventKind::Online,
            message: "third".to_string(),
        });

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
}
