use std::collections::{HashMap, VecDeque};
use std::fs;
use std::io::{self, Write};
use std::panic::{self, AssertUnwindSafe};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::Serialize;

use crate::agent::SharedAgentState;
use crate::config::{
    AgentConfig, CommandNotifyConfig, EmailNotifyConfig, WeComAppNotifyConfig, WebhookNotifyConfig,
};
use crate::events::{Event, EventKind};
use crate::ups::UpsSnapshot;
use crate::{app_error, AppResult};

mod command;
mod email;
mod proxy;
mod webhook;
mod wecom;
mod wecom_app;

const DISPATCH_QUEUE_CAPACITY: usize = 64;
const LOCAL_NOTIFY_TIMEOUT: Duration = Duration::from_secs(5);
const LOCAL_NOTIFY_POLL_INTERVAL: Duration = Duration::from_millis(25);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotifyTarget {
    All,
    Users(Vec<String>),
}

#[derive(Debug, Clone)]
pub struct Notifier {
    enabled: bool,
}

impl Default for Notifier {
    fn default() -> Self {
        Self { enabled: true }
    }
}

impl Notifier {
    pub fn disabled() -> Self {
        Self { enabled: false }
    }

    pub fn notify(&self, target: &NotifyTarget, title: &str, message: &str) -> io::Result<()> {
        if !self.enabled {
            return Ok(());
        }

        let payload = format!("\n\n\t {title}: {message} \n\n");
        match target {
            NotifyTarget::All => run_with_stdin("wall", &[], &payload),
            NotifyTarget::Users(users) => {
                for user in users {
                    validate_local_username(user)?;
                    run_with_stdin("write", &["--", user.as_str()], &payload)?;
                }
                Ok(())
            }
        }
    }
}

fn validate_local_username(user: &str) -> io::Result<()> {
    let trimmed = user.trim();
    if trimmed.is_empty()
        || trimmed.starts_with('-')
        || trimmed
            .chars()
            .any(|ch| ch.is_control() || ch.is_whitespace())
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("invalid target username {user:?}"),
        ));
    }
    Ok(())
}

fn run_with_stdin(program: &str, args: &[&str], payload: &str) -> io::Result<()> {
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;

    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(payload.as_bytes())?;
    }

    let deadline = Instant::now() + LOCAL_NOTIFY_TIMEOUT;
    loop {
        match child.try_wait()? {
            Some(status) => {
                return if status.success() {
                    Ok(())
                } else {
                    Err(io::Error::other(format!("{program} exited with {status}")))
                };
            }
            None => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(io::Error::new(
                        io::ErrorKind::TimedOut,
                        format!("{program} timed out"),
                    ));
                }
                thread::sleep(LOCAL_NOTIFY_POLL_INTERVAL);
            }
        }
    }
}

#[derive(Debug, Clone)]
pub struct NotificationPayload {
    pub event_kind: String,
    pub severity: &'static str,
    pub short_title: String,
    pub title: String,
    pub message: String,
    pub hostname: String,
    pub timestamp_secs: u64,
    pub snapshot: Option<UpsSnapshot>,
}

impl NotificationPayload {
    pub fn from_event(
        event: &Event,
        hostname: impl Into<String>,
        snapshot: Option<&UpsSnapshot>,
    ) -> Self {
        let hostname = hostname.into();
        let label = event_kind_label(&event.kind);
        let short_title = format!("{hostname}: {label}");
        Self {
            event_kind: event.kind.to_string(),
            severity: event.kind.severity(),
            title: format!("[OpenAPC] {short_title}"),
            short_title,
            message: event.message.clone(),
            hostname,
            timestamp_secs: event.timestamp_secs,
            snapshot: snapshot.cloned(),
        }
    }

    pub fn for_test(hostname: impl Into<String>, snapshot: Option<&UpsSnapshot>) -> Self {
        let hostname = hostname.into();
        let timestamp_secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_secs())
            .unwrap_or(0);
        let short_title = format!("{hostname}: Test Notification");
        Self {
            event_kind: "test".to_string(),
            severity: "neutral",
            title: format!("[OpenAPC] {short_title}"),
            short_title,
            message: "This is a test notification from OpenAPC.".to_string(),
            hostname,
            timestamp_secs,
            snapshot: snapshot.cloned(),
        }
    }

    pub fn summary(&self) -> String {
        let mut lines = vec![
            self.message.clone(),
            String::new(),
            format!("Host: {}", self.hostname),
            format!("Event: {} ({})", self.event_kind, self.severity),
        ];

        if let Some(snapshot) = &self.snapshot {
            if let Some(model) = &snapshot.model {
                lines.push(format!("UPS: {model}"));
            }
            lines.push(format!("Line State: {}", snapshot.line_state));
            if let Some(capacity) = snapshot.battery_capacity_percent {
                lines.push(format!("Battery: {capacity}%"));
            }
            if let Some(runtime) = snapshot.runtime_remaining_secs {
                let minutes = runtime / 60;
                let seconds = runtime % 60;
                lines.push(format!("Runtime: {runtime}s ({minutes}m {seconds}s)"));
            }
            if let Some(load) = snapshot.load_percent {
                lines.push(format!("Load: {load}%"));
            }
            if let Some(voltage) = snapshot.battery_voltage_volts {
                lines.push(format!("Battery Voltage: {voltage:.2}V"));
            }
        }

        lines.join("\n")
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct ChannelDeliveryResult {
    pub name: String,
    pub kind: &'static str,
    pub ok: bool,
    pub error: Option<String>,
    pub duration_ms: u64,
}

#[derive(Debug, Clone)]
enum ExternalChannel {
    Webhook(WebhookNotifyConfig),
    WeComApp(WeComAppNotifyConfig),
    Command(CommandNotifyConfig),
    Email(EmailNotifyConfig),
}

impl ExternalChannel {
    fn name(&self) -> &str {
        match self {
            Self::Webhook(cfg) => &cfg.name,
            Self::WeComApp(cfg) => &cfg.name,
            Self::Command(cfg) => &cfg.name,
            Self::Email(cfg) => &cfg.name,
        }
    }

    fn kind(&self) -> &'static str {
        match self {
            Self::Webhook(_) => "webhook",
            Self::WeComApp(_) => "wecom_app",
            Self::Command(_) => "command",
            Self::Email(_) => "email",
        }
    }

    fn enabled(&self) -> bool {
        match self {
            Self::Webhook(cfg) => cfg.enabled,
            Self::WeComApp(cfg) => cfg.enabled,
            Self::Command(cfg) => cfg.enabled,
            Self::Email(cfg) => cfg.enabled,
        }
    }

    fn subscribes_to(&self, kind: &EventKind) -> bool {
        let events = match self {
            Self::Webhook(cfg) => &cfg.events,
            Self::WeComApp(cfg) => &cfg.events,
            Self::Command(cfg) => &cfg.events,
            Self::Email(cfg) => &cfg.events,
        };
        events.contains(kind)
    }

    fn timeout(&self, default_timeout_secs: u64) -> Duration {
        let secs = match self {
            Self::Webhook(cfg) => cfg.timeout_secs,
            Self::WeComApp(cfg) => cfg.timeout_secs,
            Self::Command(cfg) => cfg.timeout_secs,
            Self::Email(cfg) => cfg.timeout_secs,
        }
        .unwrap_or(default_timeout_secs)
        .max(1);
        Duration::from_secs(secs)
    }

    fn cooldown(&self, default_cooldown_secs: u64) -> Duration {
        let secs = match self {
            Self::Webhook(cfg) => cfg.cooldown_secs,
            Self::WeComApp(cfg) => cfg.cooldown_secs,
            Self::Command(cfg) => cfg.cooldown_secs,
            Self::Email(cfg) => cfg.cooldown_secs,
        }
        .unwrap_or(default_cooldown_secs);
        Duration::from_secs(secs)
    }

    fn deliver(
        &self,
        payload: &NotificationPayload,
        default_timeout_secs: u64,
        global_proxy: Option<&str>,
        global_proxy_file: Option<&Path>,
    ) -> ChannelDeliveryResult {
        let started = Instant::now();
        let timeout = self.timeout(default_timeout_secs);
        let outcome = match self {
            Self::Webhook(cfg) => proxy::resolve_effective_proxy(
                &cfg.name,
                cfg.proxy.as_deref(),
                cfg.proxy_file.as_deref(),
                global_proxy,
                global_proxy_file,
            )
            .and_then(|effective| webhook::send_webhook(cfg, payload, timeout, &effective)),
            Self::WeComApp(cfg) => proxy::resolve_effective_proxy(
                &cfg.name,
                cfg.proxy.as_deref(),
                cfg.proxy_file.as_deref(),
                global_proxy,
                global_proxy_file,
            )
            .and_then(|effective| wecom_app::send_wecom_app(cfg, payload, timeout, &effective)),
            Self::Command(cfg) => command::send_command(cfg, payload, timeout),
            Self::Email(cfg) => proxy::resolve_effective_proxy(
                &cfg.name,
                cfg.proxy.as_deref(),
                cfg.proxy_file.as_deref(),
                global_proxy,
                global_proxy_file,
            )
            .and_then(|effective| email::send_email(cfg, payload, timeout, &effective)),
        };
        let duration_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
        match outcome {
            Ok(()) => ChannelDeliveryResult {
                name: self.name().to_string(),
                kind: self.kind(),
                ok: true,
                error: None,
                duration_ms,
            },
            Err(err) => ChannelDeliveryResult {
                name: self.name().to_string(),
                kind: self.kind(),
                ok: false,
                error: Some(err.to_string()),
                duration_ms,
            },
        }
    }
}

struct DispatchJob {
    event: Event,
    snapshot: Option<UpsSnapshot>,
}

enum DispatcherConfigSource {
    Static(Box<AgentConfig>),
    Shared(SharedAgentState),
}

impl DispatcherConfigSource {
    fn current_config(&self) -> AgentConfig {
        match self {
            Self::Static(config) => (**config).clone(),
            Self::Shared(shared) => shared.config(),
        }
    }
}

#[derive(Default)]
struct DispatchQueueState {
    queue: VecDeque<DispatchJob>,
    in_flight: usize,
    closed: bool,
}

#[derive(Clone)]
pub struct NotificationDispatcher {
    shared: Option<Arc<(Mutex<DispatchQueueState>, Condvar)>>,
}

impl Default for NotificationDispatcher {
    fn default() -> Self {
        Self::disabled()
    }
}

fn is_critical_notify_event(kind: &EventKind) -> bool {
    matches!(
        kind,
        EventKind::ShutdownStarted
            | EventKind::ShutdownScheduled
            | EventKind::LowBattery
            | EventKind::RuntimeLow
    )
}

impl NotificationDispatcher {
    pub fn disabled() -> Self {
        Self { shared: None }
    }

    pub fn from_config(config: &AgentConfig) -> Self {
        let channels = collect_external_channels(config);
        if !channels.iter().any(ExternalChannel::enabled) {
            return Self::disabled();
        }
        Self::spawn_worker(DispatcherConfigSource::Static(Box::new(config.clone())))
    }

    pub fn from_shared_state(shared_state: SharedAgentState) -> Self {
        Self::spawn_worker(DispatcherConfigSource::Shared(shared_state))
    }

    fn spawn_worker(source: DispatcherConfigSource) -> Self {
        let shared = Arc::new((Mutex::new(DispatchQueueState::default()), Condvar::new()));
        let worker_shared = Arc::clone(&shared);

        let spawn_result = thread::Builder::new()
            .name("openapc-notify".to_string())
            .spawn(move || {
                let (lock, condvar) = &*worker_shared;
                let mut cooldowns = CooldownTracker::default();
                loop {
                    let job = {
                        let mut state = match lock.lock() {
                            Ok(guard) => guard,
                            Err(poisoned) => poisoned.into_inner(),
                        };
                        loop {
                            if let Some(job) = state.queue.pop_front() {
                                state.in_flight = state.in_flight.saturating_add(1);
                                break job;
                            }
                            if state.closed {
                                return;
                            }
                            state = match condvar.wait(state) {
                                Ok(guard) => guard,
                                Err(poisoned) => poisoned.into_inner(),
                            };
                        }
                    };

                    let config = source.current_config();
                    let channels = collect_external_channels(&config);
                    if channels.iter().any(ExternalChannel::enabled) {
                        let hostname = resolve_hostname(config.notify_hostname.as_deref());
                        let payload = NotificationPayload::from_event(
                            &job.event,
                            hostname,
                            job.snapshot.as_ref(),
                        );
                        let bypass_cooldown = job.event.kind == EventKind::ShutdownStarted;
                        for channel in &channels {
                            if !channel.enabled() || !channel.subscribes_to(&job.event.kind) {
                                continue;
                            }
                            let cooldown = channel.cooldown(config.notify_cooldown_secs);
                            if !bypass_cooldown
                                && !cooldowns.allow(
                                    channel.name(),
                                    &payload.event_kind,
                                    cooldown,
                                    Instant::now(),
                                )
                            {
                                continue;
                            }

                            let outcome = panic::catch_unwind(AssertUnwindSafe(|| {
                                channel.deliver(
                                    &payload,
                                    config.notify_timeout_secs,
                                    config.notify_proxy.as_deref(),
                                    config.notify_proxy_file.as_deref(),
                                )
                            }));
                            match outcome {
                                Ok(result) => {
                                    if let Some(err) = result.error {
                                        eprintln!(
                                            "openapc-notify: {} channel {:?} failed for {}: {err}",
                                            result.kind, result.name, payload.event_kind
                                        );
                                    }
                                }
                                Err(_) => {
                                    eprintln!(
                                        "openapc-notify: {} channel {:?} panicked while delivering {}",
                                        channel.kind(),
                                        channel.name(),
                                        payload.event_kind
                                    );
                                }
                            }
                        }
                    }

                    let mut state = match lock.lock() {
                        Ok(guard) => guard,
                        Err(poisoned) => poisoned.into_inner(),
                    };
                    state.in_flight = state.in_flight.saturating_sub(1);
                    condvar.notify_all();
                }
            });

        match spawn_result {
            Ok(_) => Self {
                shared: Some(shared),
            },
            Err(err) => {
                eprintln!("openapc-notify: failed to spawn notification worker: {err}");
                Self::disabled()
            }
        }
    }

    pub fn dispatch_event(&self, event: &Event, snapshot: Option<&UpsSnapshot>) {
        let Some(shared) = &self.shared else {
            return;
        };
        let job = DispatchJob {
            event: event.clone(),
            snapshot: snapshot.cloned(),
        };
        let (lock, condvar) = &**shared;
        let mut state = match lock.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        if state.closed {
            eprintln!(
                "openapc-notify: notification worker is closed; dropped {} event",
                event.kind
            );
            return;
        }
        if state.queue.len() >= DISPATCH_QUEUE_CAPACITY {
            if is_critical_notify_event(&event.kind) {
                if let Some(evict_index) = state
                    .queue
                    .iter()
                    .position(|queued| !is_critical_notify_event(&queued.event.kind))
                    .or(Some(0))
                {
                    if let Some(dropped) = state.queue.remove(evict_index) {
                        eprintln!(
                            "openapc-notify: external notification queue full; evicted {} event to preserve {}",
                            dropped.event.kind, event.kind
                        );
                    }
                }
            } else {
                eprintln!(
                    "openapc-notify: external notification queue full; dropped {} event",
                    event.kind
                );
                return;
            }
        }
        state.queue.push_back(job);
        condvar.notify_all();
    }

    pub fn flush(&self, timeout: Duration) -> bool {
        let Some(shared) = &self.shared else {
            return true;
        };
        let (lock, condvar) = &**shared;
        let mut state = match lock.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        if state.queue.is_empty() && state.in_flight == 0 {
            return true;
        }
        let Some(deadline) = Instant::now().checked_add(timeout) else {
            return state.queue.is_empty() && state.in_flight == 0;
        };
        while !(state.queue.is_empty() && state.in_flight == 0) {
            let now = Instant::now();
            if now >= deadline || state.closed {
                return state.queue.is_empty() && state.in_flight == 0;
            }
            let wait_for = deadline.saturating_duration_since(now);
            let (next_state, _) = match condvar.wait_timeout(state, wait_for) {
                Ok(res) => res,
                Err(poisoned) => poisoned.into_inner(),
            };
            state = next_state;
        }
        true
    }
}

pub fn send_test_notifications(
    config: &AgentConfig,
    channel_name: Option<&str>,
    snapshot: Option<&UpsSnapshot>,
) -> AppResult<Vec<ChannelDeliveryResult>> {
    let channels = collect_external_channels(config);
    let selected: Vec<ExternalChannel> = match channel_name.map(str::trim).filter(|s| !s.is_empty())
    {
        Some(target) => {
            let found = channels
                .into_iter()
                .find(|channel| channel.name() == target)
                .ok_or_else(|| app_error(format!("unknown notification channel: {target}")))?;
            if !found.enabled() {
                return Err(app_error(format!(
                    "notification channel {target} is disabled"
                )));
            }
            vec![found]
        }
        None => channels
            .into_iter()
            .filter(ExternalChannel::enabled)
            .collect(),
    };

    if selected.is_empty() {
        return Err(app_error(
            "no enabled external notification channels are configured",
        ));
    }

    let hostname = resolve_hostname(config.notify_hostname.as_deref());
    let payload = NotificationPayload::for_test(hostname, snapshot);
    Ok(selected
        .iter()
        .map(|channel| {
            channel.deliver(
                &payload,
                config.notify_timeout_secs,
                config.notify_proxy.as_deref(),
                config.notify_proxy_file.as_deref(),
            )
        })
        .collect())
}

fn collect_external_channels(config: &AgentConfig) -> Vec<ExternalChannel> {
    let mut channels = Vec::with_capacity(
        config.notify_webhooks.len()
            + config.notify_wecom_apps.len()
            + config.notify_commands.len()
            + config.notify_emails.len(),
    );
    channels.extend(
        config
            .notify_webhooks
            .iter()
            .cloned()
            .map(ExternalChannel::Webhook),
    );
    channels.extend(
        config
            .notify_wecom_apps
            .iter()
            .cloned()
            .map(ExternalChannel::WeComApp),
    );
    channels.extend(
        config
            .notify_commands
            .iter()
            .cloned()
            .map(ExternalChannel::Command),
    );
    channels.extend(
        config
            .notify_emails
            .iter()
            .cloned()
            .map(ExternalChannel::Email),
    );
    channels
}

#[derive(Default)]
struct CooldownTracker {
    last_sent: HashMap<(String, String), Instant>,
}

impl CooldownTracker {
    fn allow(&mut self, channel: &str, event_kind: &str, cooldown: Duration, now: Instant) -> bool {
        if cooldown.is_zero() {
            return true;
        }
        let key = (channel.to_string(), event_kind.to_string());
        if let Some(previous) = self.last_sent.get(&key) {
            if now.saturating_duration_since(*previous) < cooldown {
                return false;
            }
        }
        self.last_sent.insert(key, now);
        true
    }
}

pub(super) fn read_secret_file(path: &Path) -> AppResult<String> {
    let contents = fs::read_to_string(path).map_err(|err| {
        app_error(format!(
            "failed to read notification secret file {}: {err}",
            path.display()
        ))
    })?;
    let trimmed = contents.trim().to_string();
    if trimmed.is_empty() {
        Err(app_error(format!(
            "notification secret file {} is empty",
            path.display()
        )))
    } else {
        Ok(trimmed)
    }
}

pub fn resolve_hostname(configured: Option<&str>) -> String {
    if let Some(name) = configured.map(str::trim).filter(|name| !name.is_empty()) {
        return name.to_string();
    }
    if let Ok(contents) = fs::read_to_string("/etc/hostname") {
        let trimmed = contents.trim();
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
    }
    for var in ["HOSTNAME", "COMPUTERNAME"] {
        if let Ok(value) = std::env::var(var) {
            let trimmed = value.trim();
            if !trimmed.is_empty() {
                return trimmed.to_string();
            }
        }
    }
    "openapc-host".to_string()
}

fn event_kind_label(kind: &EventKind) -> &'static str {
    match kind {
        EventKind::Online => "Power Restored",
        EventKind::OnBattery => "On Battery",
        EventKind::LowBattery => "Low Battery",
        EventKind::RuntimeLow => "Low Runtime",
        EventKind::OutputLoadHigh => "High Output Load",
        EventKind::CommunicationLost => "Communication Lost",
        EventKind::DeviceConflict => "Device Conflict",
        EventKind::ShutdownScheduled => "Shutdown Scheduled",
        EventKind::ShutdownStarted => "Shutdown Started",
        EventKind::RuntimeCalibrationStarted => "Calibration Started",
        EventKind::RuntimeCalibrationFinished => "Calibration Finished",
        EventKind::RuntimeCalibrationAborted => "Calibration Aborted",
        EventKind::RuntimeCalibrationFailed => "Calibration Failed",
        EventKind::Info => "Info",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::WebhookPreset;

    #[test]
    fn cooldown_tracker_throttles_repeated_same_channel_event() {
        let mut tracker = CooldownTracker::default();
        let start = Instant::now();
        let cooldown = Duration::from_secs(60);

        assert!(tracker.allow("bark", "on_battery", cooldown, start));
        assert!(!tracker.allow(
            "bark",
            "on_battery",
            cooldown,
            start + Duration::from_secs(30)
        ));
        assert!(tracker.allow(
            "bark",
            "low_battery",
            cooldown,
            start + Duration::from_secs(30)
        ));
        assert!(tracker.allow(
            "ops",
            "on_battery",
            cooldown,
            start + Duration::from_secs(30)
        ));
        assert!(tracker.allow(
            "bark",
            "on_battery",
            cooldown,
            start + Duration::from_secs(60)
        ));
        assert!(tracker.allow(
            "bark",
            "on_battery",
            Duration::ZERO,
            start + Duration::from_secs(61)
        ));
    }

    #[test]
    fn payload_summary_includes_snapshot_context() {
        let event = Event::with_timestamp(1_760_000_000, EventKind::OnBattery, "UPS on battery");
        let snapshot = UpsSnapshot {
            battery_capacity_percent: Some(90),
            runtime_remaining_secs: Some(615),
            load_percent: Some(30),
            model: Some("BK650M2_CH".to_string()),
            ..UpsSnapshot::default()
        };
        let payload = NotificationPayload::from_event(&event, "lab-server", Some(&snapshot));
        let summary = payload.summary();

        assert_eq!(payload.title, "[OpenAPC] lab-server: On Battery");
        assert!(summary.contains("Host: lab-server"));
        assert!(summary.contains("UPS: BK650M2_CH"));
        assert!(summary.contains("Battery: 90%"));
        assert!(summary.contains("Runtime: 615s (10m 15s)"));
        assert!(summary.contains("Load: 30%"));
    }

    #[test]
    fn test_notifications_reject_disabled_channel_and_dispatcher_preserves_critical_events() {
        let config = AgentConfig {
            notify_webhooks: vec![WebhookNotifyConfig {
                name: "disabled-hook".to_string(),
                enabled: false,
                preset: WebhookPreset::Generic,
                url: Some("https://example.com/hook".to_string()),
                url_file: None,
                bearer_token: None,
                bearer_token_file: None,
                chat_id: None,
                card_url: None,
                headers: Default::default(),
                proxy: None,
                proxy_file: None,
                events: vec![EventKind::OnBattery],
                timeout_secs: None,
                cooldown_secs: None,
            }],
            ..AgentConfig::default()
        };
        let err = send_test_notifications(&config, Some("disabled-hook"), None)
            .expect_err("disabled channel should be rejected");
        assert!(err.to_string().contains("is disabled"));

        let shared = Arc::new((Mutex::new(DispatchQueueState::default()), Condvar::new()));
        let dispatcher = NotificationDispatcher {
            shared: Some(Arc::clone(&shared)),
        };
        for idx in 0..DISPATCH_QUEUE_CAPACITY {
            dispatcher.dispatch_event(&Event::new(EventKind::Info, format!("info-{idx}")), None);
        }
        dispatcher.dispatch_event(
            &Event::new(EventKind::ShutdownStarted, "shutdown starting"),
            None,
        );
        let guard = shared.0.lock().unwrap();
        assert_eq!(guard.queue.len(), DISPATCH_QUEUE_CAPACITY);
        assert!(guard
            .queue
            .iter()
            .any(|job| job.event.kind == EventKind::ShutdownStarted));
    }
}
