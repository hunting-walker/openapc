use std::fmt;
use std::fs::OpenOptions;
use std::io::{self, Write};
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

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
}

#[derive(Debug, Clone)]
pub struct EventLogger {
    path: Option<PathBuf>,
}

impl EventLogger {
    pub fn new(path: Option<PathBuf>) -> Self {
        Self { path }
    }

    pub fn log(&self, event: &Event) -> io::Result<()> {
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
