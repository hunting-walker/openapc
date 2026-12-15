use std::collections::BTreeMap;
use std::fs;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};

use crate::{app_error, AppResult};

mod notify;

pub use notify::{
    default_external_notify_events, is_direct_proxy, mask_proxy_url, normalize_channel_proxy_value,
    validate_socks5_proxy_url, CommandNotifyConfig, EmailNotifyConfig, EmailSecurity,
    NotificationsFileConfig, WeComAppMsgType, WeComAppNotifyConfig, WebhookNotifyConfig,
    WebhookPreset, DEFAULT_NOTIFY_COOLDOWN_SECS, DEFAULT_NOTIFY_TIMEOUT_SECS, DEFAULT_SOCKS5_PORT,
    DEFAULT_WECOM_API_BASE_URL, DEFAULT_WECOM_TOUSER, NOTIFY_PROXY_DIRECT,
};
pub(crate) use notify::{
    parse_socks5_proxy_url, validate_http_url, validate_non_metadata_host, ParsedSocks5Proxy,
};

pub const DEFAULT_HISTORY_RETENTION_HOURS: u64 = 24;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpsDriverKind {
    Mock,
    Serial,
    Usb,
}

impl UpsDriverKind {
    pub fn parse(value: &str) -> AppResult<Self> {
        match value.trim().to_ascii_lowercase().replace('-', "_").as_str() {
            "mock" => Ok(Self::Mock),
            "serial" | "microlink_serial" => Ok(Self::Serial),
            "usb" | "hidraw" | "microlink_usb" => Ok(Self::Usb),
            _ => Err(app_error("expected UPS driver mock/serial/usb")),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Mock => "mock",
            Self::Serial => "serial",
            Self::Usb => "usb",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum WebKeyAccess {
    #[default]
    ReadOnly,
    Write,
    PowerOff,
}

impl WebKeyAccess {
    pub fn parse(value: &str) -> AppResult<Self> {
        match value.trim().to_ascii_lowercase().replace('_', "-").as_str() {
            "read" | "read-only" | "readonly" => Ok(Self::ReadOnly),
            "write" | "read-write" | "writable" => Ok(Self::Write),
            "power-off" | "shutdown" | "full" => Ok(Self::PowerOff),
            _ => Err(app_error(
                "expected key access read-only, write, or power-off",
            )),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::ReadOnly => "read-only",
            Self::Write => "write",
            Self::PowerOff => "power-off",
        }
    }

    pub fn allows_writes(self) -> bool {
        matches!(self, Self::Write | Self::PowerOff)
    }

    pub fn allows_power_off(self) -> bool {
        self == Self::PowerOff
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WebKeyConfig {
    pub token_file: Option<PathBuf>,
    pub access: WebKeyAccess,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentConfig {
    pub ups_driver: UpsDriverKind,
    pub poll_interval_secs: u64,
    pub shutdown_delay_secs: u64,
    pub shutdown_grace_secs: u64,
    pub low_runtime_secs: u64,
    pub low_battery_percent: u8,
    pub output_load_threshold_percent: u8,
    pub ups_turn_off_on_shutdown: bool,
    pub ups_turn_off_delay_secs: u64,
    pub event_log: Option<PathBuf>,
    pub history_log: Option<PathBuf>,
    pub history_retention_hours: u64,
    pub mock_state_file: Option<PathBuf>,
    pub serial_port: Option<PathBuf>,
    pub serial_baud_rate: Option<u32>,
    pub usb_hidraw_path: Option<PathBuf>,
    pub usb_report_id: u8,
    pub usb_report_size: usize,
    pub notify_all: bool,
    pub notify_config_file: Option<PathBuf>,
    pub notify_hostname: Option<String>,
    pub notify_timeout_secs: u64,
    pub notify_cooldown_secs: u64,
    pub notify_proxy: Option<String>,
    pub notify_proxy_file: Option<PathBuf>,
    pub notify_webhooks: Vec<WebhookNotifyConfig>,
    pub notify_wecom_apps: Vec<WeComAppNotifyConfig>,
    pub notify_commands: Vec<CommandNotifyConfig>,
    pub notify_emails: Vec<EmailNotifyConfig>,
    pub execute_shutdown: bool,
    pub web_enabled: bool,
    pub web_bind: String,
    pub web_static_dir: Option<PathBuf>,
    pub web_token_file: Option<PathBuf>,
    pub web_token_access: Option<WebKeyAccess>,
    pub web_allow_writes: bool,
    pub web_allow_power_off: bool,
    pub web_keys: BTreeMap<String, WebKeyConfig>,
}

impl Default for AgentConfig {
    fn default() -> Self {
        Self {
            ups_driver: UpsDriverKind::Mock,
            poll_interval_secs: 5,
            shutdown_delay_secs: 60,
            shutdown_grace_secs: 10,
            low_runtime_secs: 300,
            low_battery_percent: 15,
            output_load_threshold_percent: 100,
            ups_turn_off_on_shutdown: false,
            ups_turn_off_delay_secs: 120,
            event_log: None,
            history_log: None,
            history_retention_hours: DEFAULT_HISTORY_RETENTION_HOURS,
            mock_state_file: None,
            serial_port: None,
            serial_baud_rate: None,
            usb_hidraw_path: None,
            usb_report_id: 0,
            usb_report_size: 64,
            notify_all: false,
            notify_config_file: None,
            notify_hostname: None,
            notify_timeout_secs: DEFAULT_NOTIFY_TIMEOUT_SECS,
            notify_cooldown_secs: DEFAULT_NOTIFY_COOLDOWN_SECS,
            notify_proxy: None,
            notify_proxy_file: None,
            notify_webhooks: Vec::new(),
            notify_wecom_apps: Vec::new(),
            notify_commands: Vec::new(),
            notify_emails: Vec::new(),
            execute_shutdown: false,
            web_enabled: false,
            web_bind: "127.0.0.1:6547".to_string(),
            web_static_dir: None,
            web_token_file: None,
            web_token_access: None,
            web_allow_writes: false,
            web_allow_power_off: false,
            web_keys: BTreeMap::new(),
        }
    }
}

impl AgentConfig {
    pub fn from_optional_file(path: Option<&Path>) -> AppResult<Self> {
        match path {
            Some(path) => Self::from_file(path),
            None => Ok(Self::default()),
        }
    }

    pub fn from_file(path: &Path) -> AppResult<Self> {
        let contents = fs::read_to_string(path)?;
        let mut config = if path.extension().and_then(|value| value.to_str()) == Some("toml") {
            Self::from_toml_str(&contents)?
        } else {
            Self::from_ini_str(&contents)?
        };
        if let Some(raw_notify_path) = config.notify_config_file.clone() {
            let resolved = resolve_relative_config_path(path, &raw_notify_path);
            config.notify_config_file = Some(resolved.clone());
            config.load_notifications_file(&resolved)?;
        }
        Ok(config)
    }

    pub fn from_toml_str(contents: &str) -> AppResult<Self> {
        let value = contents
            .parse::<toml::Value>()
            .map_err(|err| app_error(format!("invalid TOML config: {err}")))?;
        let mut config = Self::default();
        let mut has_inline_external_notify = false;
        apply_toml_value(&mut config, "", &value, &mut has_inline_external_notify)?;
        if config.notify_config_file.is_some() && has_inline_external_notify {
            return Err(app_error(
                "notify.config_file cannot be combined with inline external notification settings or channels in openapc.toml; move them into the notification config file",
            ));
        }
        config.validate()?;
        Ok(config)
    }

    pub fn from_ini_str(contents: &str) -> AppResult<Self> {
        let mut config = Self::default();
        let mut has_inline_external_notify = false;
        let mut section = String::new();

        for (index, raw_line) in contents.lines().enumerate() {
            let line = raw_line.trim();
            if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
                continue;
            }

            if line.starts_with('[') && line.ends_with(']') {
                section = line[1..line.len() - 1].trim().to_ascii_lowercase();
                continue;
            }

            let Some((raw_key, raw_value)) = line.split_once('=') else {
                return Err(app_error(format!(
                    "invalid config line {}: expected key=value",
                    index + 1
                )));
            };

            let key = normalize_key(&section, raw_key);
            if is_inline_external_notify_key(&key) {
                has_inline_external_notify = true;
            }
            let value = clean_value(raw_value);
            config.apply(&key, &value).map_err(|err| {
                app_error(format!(
                    "invalid config line {} for {key}: {err}",
                    index + 1
                ))
            })?;
        }

        if config.notify_config_file.is_some() && has_inline_external_notify {
            return Err(app_error(
                "notify.config_file cannot be combined with inline external notification settings or channels in openapc.toml; move them into the notification config file",
            ));
        }

        config.validate()?;
        Ok(config)
    }

    fn load_notifications_file(&mut self, path: &Path) -> AppResult<()> {
        let contents = match fs::read_to_string(path) {
            Ok(contents) => contents,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(err) => {
                return Err(app_error(format!(
                    "failed to read notification config {}: {err}",
                    path.display()
                )));
            }
        };
        let notify_config = NotificationsFileConfig::from_toml_str(&contents).map_err(|err| {
            app_error(format!(
                "invalid notification config {}: {err}",
                path.display()
            ))
        })?;
        notify_config.apply_to(self);
        self.validate()?;
        Ok(())
    }

    pub fn validate(&self) -> AppResult<()> {
        if self.poll_interval_secs == 0 {
            return Err(app_error(
                "agent.poll_interval_secs must be greater than zero",
            ));
        }
        if self.poll_interval_secs > 3_600 {
            return Err(app_error("agent.poll_interval_secs must be at most 3600"));
        }
        if self.history_retention_hours == 0 {
            return Err(app_error(
                "history.retention_hours must be greater than zero",
            ));
        }
        if self.history_retention_hours > 8_760 {
            return Err(app_error("history.retention_hours must be at most 8760"));
        }
        if self.shutdown_delay_secs > 86_400 {
            return Err(app_error("shutdown.delay_secs must be at most 86400"));
        }
        if self.shutdown_grace_secs > 86_400 {
            return Err(app_error("shutdown.grace_secs must be at most 86400"));
        }
        if self.low_runtime_secs > 86_400 {
            return Err(app_error("ups.low_runtime_secs must be at most 86400"));
        }
        if self.ups_turn_off_on_shutdown && self.execute_shutdown {
            let queued_host_shutdown_secs = self.shutdown_grace_secs.div_ceil(60).max(1) * 60;
            if self.ups_turn_off_delay_secs <= queued_host_shutdown_secs {
                return Err(app_error(format!(
                    "ups.turn_off_delay_secs ({}) must be greater than queued host shutdown grace window ({queued_host_shutdown_secs}s)",
                    self.ups_turn_off_delay_secs
                )));
            }
        }

        if self.web_enabled {
            self.web_bind_addrs()?;
        }

        for (name, key) in &self.web_keys {
            if name.is_empty()
                || !name
                    .chars()
                    .all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '_')
            {
                return Err(app_error(format!(
                    "web auth key name {name:?} must contain only letters, numbers, '-' or '_'"
                )));
            }
            if key.token_file.is_none() {
                return Err(app_error(format!(
                    "web.auth.keys.{name}.token_file is required"
                )));
            }
        }

        notify::validate_notify_config(self)?;

        Ok(())
    }

    fn apply(&mut self, key: &str, value: &str) -> AppResult<()> {
        if let Some(key) = key.strip_prefix("web.auth.keys.") {
            return self.apply_web_key(key, value);
        }

        match key {
            "ups.driver" | "agent.driver" | "driver" => {
                self.ups_driver = UpsDriverKind::parse(value)?
            }
            "agent.poll_interval_secs"
            | "agent.poll_interval"
            | "poll_interval_secs"
            | "poll_interval" => self.poll_interval_secs = parse_u64(value)?,
            "shutdown.delay_secs"
            | "shutdown.shutdown_delay_secs"
            | "shutdown_delay_secs"
            | "shutdown_delay" => self.shutdown_delay_secs = parse_u64(value)?,
            "shutdown.grace_secs"
            | "shutdown.shutdown_grace_secs"
            | "shutdown_grace_secs"
            | "shutdown_grace" => self.shutdown_grace_secs = parse_u64(value)?,
            "shutdown.execute" | "shutdown.execute_shutdown" | "execute_shutdown" => {
                self.execute_shutdown = parse_bool(value)?
            }
            "ups.low_runtime_secs" | "low_runtime_secs" | "low_runtime" => {
                self.low_runtime_secs = parse_u64(value)?
            }
            "ups.low_battery_percent" | "low_battery_percent" | "low_battery" => {
                self.low_battery_percent = parse_percent(value)?
            }
            "ups.output_load_threshold_percent"
            | "ups.output_load_threshold"
            | "ups.output_load"
            | "output_load_threshold_percent"
            | "output_load_threshold" => {
                self.output_load_threshold_percent = parse_output_load_threshold(value)?
            }
            "ups.turn_off_on_shutdown"
            | "ups.power_off_on_shutdown"
            | "shutdown.turn_off_ups"
            | "shutdown.power_off_ups"
            | "turn_off_ups_on_shutdown"
            | "power_off_ups_on_shutdown" => self.ups_turn_off_on_shutdown = parse_bool(value)?,
            "ups.turn_off_delay_secs"
            | "ups.power_off_delay_secs"
            | "shutdown.ups_turn_off_delay_secs"
            | "shutdown.ups_power_off_delay_secs"
            | "ups_turn_off_delay_secs"
            | "ups_power_off_delay_secs" => self.ups_turn_off_delay_secs = parse_u64(value)?,
            "events.event_log" | "event_log" | "log_file" => self.event_log = non_empty_path(value),
            "history.log"
            | "history.log_file"
            | "history.history_log"
            | "history_log"
            | "telemetry.log"
            | "telemetry.log_file"
            | "telemetry.history_log"
            | "telemetry_log" => self.history_log = non_empty_path(value),
            "history.retention_hours"
            | "history.history_retention_hours"
            | "history_retention_hours"
            | "telemetry.retention_hours"
            | "telemetry.history_retention_hours"
            | "telemetry_retention_hours" => self.history_retention_hours = parse_u64(value)?,
            "history.retention_secs"
            | "history.history_retention_secs"
            | "history_retention_secs"
            | "telemetry.retention_secs"
            | "telemetry.history_retention_secs"
            | "telemetry_retention_secs" => {
                self.history_retention_hours = parse_u64(value)?.div_ceil(60 * 60)
            }
            "ups.mock_state_file" | "mock_state_file" | "mock_state" => {
                self.mock_state_file = non_empty_path(value)
            }
            "ups.serial_port" | "ups.serial_path" | "serial.port" | "serial.path"
            | "serial_port" | "serial_path" => self.serial_port = non_empty_path(value),
            "ups.serial_baud"
            | "ups.serial_baud_rate"
            | "serial.baud"
            | "serial.baud_rate"
            | "serial_baud"
            | "serial_baud_rate" => self.serial_baud_rate = non_empty_u32(value)?,
            "ups.usb_hidraw_path"
            | "ups.usb_hidraw"
            | "ups.usb_device"
            | "ups.usb_device_path"
            | "ups.usb_hiddev"
            | "ups.usb_hiddev_path"
            | "usb.device"
            | "usb.device_path"
            | "usb.hidraw_path"
            | "usb.hidraw"
            | "usb.hiddev_path"
            | "usb.hiddev"
            | "usb.path"
            | "usb_hidraw_path"
            | "usb_hidraw"
            | "usb_hiddev_path"
            | "usb_hiddev"
            | "usb_device"
            | "usb_device_path" => self.usb_hidraw_path = non_empty_path(value),
            "ups.usb_report_id" | "usb.report_id" | "usb_report_id" => {
                self.usb_report_id = parse_u8(value)?
            }
            "ups.usb_report_size" | "usb.report_size" | "usb_report_size" => {
                self.usb_report_size = parse_usize(value)?
            }
            "notify.all" | "notify_all" => self.notify_all = parse_bool(value)?,
            "notify.config_file" | "notify.file" | "notify_config_file" => {
                self.notify_config_file = non_empty_path(value)
            }
            "notify.hostname" | "notify_hostname" => {
                self.notify_hostname = non_empty_string_option(value)
            }
            "notify.timeout_secs" | "notify.timeout" | "notify_timeout_secs" => {
                self.notify_timeout_secs = parse_u64(value)?
            }
            "notify.cooldown_secs" | "notify.cooldown" | "notify_cooldown_secs" => {
                self.notify_cooldown_secs = parse_u64(value)?
            }
            "notify.proxy" | "notify.socks5_proxy" | "notify_proxy" => {
                self.notify_proxy = non_empty_string_option(value)
            }
            "notify.proxy_file" | "notify.socks5_proxy_file" | "notify_proxy_file" => {
                self.notify_proxy_file = non_empty_path(value)
            }
            "web.enabled" | "web_enable" | "web_enabled" => self.web_enabled = parse_bool(value)?,
            "web.bind" | "web_bind" | "web.binds" | "web_binds" => {
                self.web_bind = parse_web_bind_list(value)?
            }
            "web.static_dir" | "web.ui_dir" | "web_static_dir" | "web_ui_dir" => {
                self.web_static_dir = non_empty_path(value)
            }
            "web.auth.token_file" | "web.token_file" | "web_token_file" => {
                self.web_token_file = non_empty_path(value)
            }
            "web.auth.access" | "web.auth.permission" | "web.auth.permissions" => {
                self.web_token_access = Some(WebKeyAccess::parse(value)?)
            }
            "web.allow_writes" | "web.allow_write" | "web_allow_writes" | "web_allow_write" => {
                self.web_allow_writes = parse_bool(value)?
            }
            "web.allow_power_off"
            | "web.allow_shutdown"
            | "web_allow_power_off"
            | "web_allow_shutdown" => self.web_allow_power_off = parse_bool(value)?,
            "web.auth.mode" | "web.auth_mode" => {
                if value.trim() != "bearer" {
                    return Err(app_error("web.auth.mode only supports bearer"));
                }
            }
            _ => return Err(app_error(format!("unknown config key: {key}"))),
        }

        Ok(())
    }

    fn apply_web_key(&mut self, key: &str, value: &str) -> AppResult<()> {
        let (name, field) = key.rsplit_once('.').ok_or_else(|| {
            app_error(format!(
                "invalid web auth key setting web.auth.keys.{key}: expected a key name and field"
            ))
        })?;
        let entry = self.web_keys.entry(name.to_string()).or_default();
        match field {
            "token_file" => entry.token_file = non_empty_path(value),
            "access" | "permission" | "permissions" => entry.access = WebKeyAccess::parse(value)?,
            _ => {
                return Err(app_error(format!(
                    "unknown web auth key setting: web.auth.keys.{key}"
                )))
            }
        }
        Ok(())
    }

    pub fn telemetry_history_log(&self) -> Option<PathBuf> {
        self.history_log.clone().or_else(|| {
            self.event_log.as_ref().map(|path| {
                path.parent()
                    .map(|parent| parent.join("history.jsonl"))
                    .unwrap_or_else(|| PathBuf::from("history.jsonl"))
            })
        })
    }

    pub fn history_retention_secs(&self) -> u64 {
        self.history_retention_hours.saturating_mul(60 * 60)
    }

    pub fn web_bind_strings(&self) -> Vec<String> {
        self.web_bind
            .split(',')
            .map(str::trim)
            .filter(|entry| !entry.is_empty())
            .map(str::to_string)
            .collect()
    }

    pub fn web_bind_addrs(&self) -> AppResult<Vec<SocketAddr>> {
        let mut addrs = Vec::new();
        for raw in self.web_bind.split(',') {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                return Err(app_error(
                    "web.bind must contain non-empty IP:port addresses",
                ));
            }
            let addr = trimmed
                .parse::<SocketAddr>()
                .map_err(|err| app_error(format!("invalid web.bind address {trimmed}: {err}")))?;
            if addr.port() != 0 && addrs.contains(&addr) {
                return Err(app_error(format!("duplicate web.bind address {addr}")));
            }
            addrs.push(addr);
        }
        if addrs.is_empty() {
            return Err(app_error(
                "web.bind must specify at least one IP:port address",
            ));
        }
        Ok(addrs)
    }
}

fn apply_toml_value(
    config: &mut AgentConfig,
    prefix: &str,
    value: &toml::Value,
    has_inline_external_notify: &mut bool,
) -> AppResult<()> {
    match value {
        toml::Value::Table(table) => {
            for (key, value) in table {
                let normalized = normalize_key(prefix, key);
                apply_toml_value(config, &normalized, value, has_inline_external_notify)?;
            }
            Ok(())
        }
        toml::Value::String(value) => {
            if is_inline_external_notify_key(prefix) {
                *has_inline_external_notify = true;
            }
            config.apply(prefix, value)
        }
        toml::Value::Integer(value) => {
            if *value < 0 {
                return Err(app_error(format!(
                    "invalid config value for {prefix}: expected non-negative integer"
                )));
            }
            if is_inline_external_notify_key(prefix) {
                *has_inline_external_notify = true;
            }
            config.apply(prefix, &value.to_string())
        }
        toml::Value::Boolean(value) => {
            if is_inline_external_notify_key(prefix) {
                *has_inline_external_notify = true;
            }
            config.apply(prefix, if *value { "true" } else { "false" })
        }
        toml::Value::Array(items) if prefix == "notify.webhooks" => {
            *has_inline_external_notify = true;
            config.notify_webhooks = notify::parse_webhooks_toml(items)?;
            Ok(())
        }
        toml::Value::Array(items)
            if prefix == "notify.wecom_apps" || prefix == "notify.wecom_app" =>
        {
            *has_inline_external_notify = true;
            config.notify_wecom_apps = notify::parse_wecom_apps_toml(items)?;
            Ok(())
        }
        toml::Value::Array(items) if prefix == "notify.commands" => {
            *has_inline_external_notify = true;
            config.notify_commands = notify::parse_commands_toml(items)?;
            Ok(())
        }
        toml::Value::Array(items) if prefix == "notify.emails" => {
            *has_inline_external_notify = true;
            config.notify_emails = notify::parse_emails_toml(items)?;
            Ok(())
        }
        toml::Value::Array(items)
            if matches!(prefix, "web.bind" | "web_bind" | "web.binds" | "web_binds") =>
        {
            if items.is_empty() {
                return Err(app_error(format!(
                    "invalid config value for {prefix}: expected at least one IP:port string"
                )));
            }
            let mut values = Vec::with_capacity(items.len());
            for item in items {
                let Some(text) = item.as_str() else {
                    return Err(app_error(format!(
                        "invalid config value for {prefix}: array entries must be strings"
                    )));
                };
                let trimmed = text.trim();
                if trimmed.is_empty() || trimmed.contains(',') {
                    return Err(app_error(format!(
                        "invalid config value for {prefix}: array entries must be single non-empty IP:port strings"
                    )));
                }
                values.push(trimmed);
            }
            config.apply(prefix, &values.join(", "))
        }
        toml::Value::Float(_) | toml::Value::Datetime(_) | toml::Value::Array(_) => Err(app_error(
            format!("invalid config value for {prefix}: expected string, integer, or boolean"),
        )),
    }
}

fn is_inline_external_notify_key(key: &str) -> bool {
    matches!(
        key,
        "notify.hostname"
            | "notify_hostname"
            | "notify.timeout_secs"
            | "notify.timeout"
            | "notify_timeout_secs"
            | "notify.cooldown_secs"
            | "notify.cooldown"
            | "notify_cooldown_secs"
            | "notify.proxy"
            | "notify.socks5_proxy"
            | "notify_proxy"
            | "notify.proxy_file"
            | "notify.socks5_proxy_file"
            | "notify_proxy_file"
    )
}

fn resolve_relative_config_path(base_config_path: &Path, target: &Path) -> PathBuf {
    if target.is_absolute() {
        target.to_path_buf()
    } else {
        base_config_path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .map(|parent| parent.join(target))
            .unwrap_or_else(|| target.to_path_buf())
    }
}

fn parse_web_bind_list(value: &str) -> AppResult<String> {
    let mut entries = Vec::new();
    for raw in value.split(',') {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Err(app_error(
                "expected non-empty IP:port value(s) for web.bind",
            ));
        }
        entries.push(trimmed);
    }
    if entries.is_empty() {
        return Err(app_error("expected non-empty value"));
    }
    Ok(entries.join(", "))
}

fn normalize_key(section: &str, raw_key: &str) -> String {
    let key = if section == "web.auth.keys" {
        raw_key.trim().to_string()
    } else {
        raw_key.trim().to_ascii_lowercase().replace('-', "_")
    };
    if section.is_empty() || key.contains('.') {
        key
    } else {
        format!("{section}.{key}")
    }
}

fn clean_value(raw_value: &str) -> String {
    let value = raw_value.trim();
    if value.len() >= 2 {
        let bytes = value.as_bytes();
        if (bytes[0] == b'"' && bytes[value.len() - 1] == b'"')
            || (bytes[0] == b'\'' && bytes[value.len() - 1] == b'\'')
        {
            return value[1..value.len() - 1].to_string();
        }
    }
    value.to_string()
}

fn non_empty_path(value: &str) -> Option<PathBuf> {
    if value.trim().is_empty() {
        None
    } else {
        Some(PathBuf::from(value))
    }
}

fn non_empty_string_option(value: &str) -> Option<String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

fn parse_u64(value: &str) -> AppResult<u64> {
    Ok(value.parse::<u64>()?)
}

fn parse_u8(value: &str) -> AppResult<u8> {
    Ok(value.parse::<u8>()?)
}

fn parse_u32(value: &str) -> AppResult<u32> {
    Ok(value.parse::<u32>()?)
}

fn parse_usize(value: &str) -> AppResult<usize> {
    Ok(value.parse::<usize>()?)
}

fn non_empty_u32(value: &str) -> AppResult<Option<u32>> {
    if value.trim().is_empty() {
        Ok(None)
    } else {
        Ok(Some(parse_u32(value)?))
    }
}

fn parse_percent(value: &str) -> AppResult<u8> {
    let parsed = value.parse::<u8>()?;
    if parsed > 100 {
        return Err(app_error("percent must be between 0 and 100"));
    }
    Ok(parsed)
}

fn parse_output_load_threshold(value: &str) -> AppResult<u8> {
    let parsed = parse_percent(value)?;
    if parsed < 20 {
        return Err(app_error(
            "output load threshold percent must be between 20 and 100",
        ));
    }
    Ok(parsed)
}

fn parse_bool(value: &str) -> AppResult<bool> {
    match value.trim().to_ascii_lowercase().as_str() {
        "1" | "true" | "yes" | "on" => Ok(true),
        "0" | "false" | "no" | "off" => Ok(false),
        _ => Err(app_error("expected boolean value")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_grouped_agent_config() {
        let config = AgentConfig::from_ini_str(
            r#"
            [agent]
            poll_interval_secs = 2

            [ups]
            low_runtime_secs = 120
            low_battery_percent = 20
            output_load_threshold_percent = 95
            mock_state_file = "/tmp/openapc-state.ini"

            [shutdown]
            delay_secs = 30
            execute = yes
            turn_off_ups = yes
            ups_turn_off_delay_secs = 180

            [notify]
            all = true

            [history]
            log_file = "/tmp/openapc-history.jsonl"
            retention_hours = 48

            [web]
            enabled = true
            bind = "127.0.0.1:6547"
            static_dir = "/usr/share/openapc/frontend"
            allow_writes = true
            allow_power_off = false

            [web.auth]
            token_file = "/etc/openapc/api.token"
            "#,
        )
        .unwrap();

        assert_eq!(config.poll_interval_secs, 2);
        assert_eq!(config.ups_driver, UpsDriverKind::Mock);
        assert_eq!(config.low_runtime_secs, 120);
        assert_eq!(config.low_battery_percent, 20);
        assert_eq!(config.output_load_threshold_percent, 95);
        assert_eq!(config.shutdown_delay_secs, 30);
        assert!(config.ups_turn_off_on_shutdown);
        assert_eq!(config.ups_turn_off_delay_secs, 180);
        assert_eq!(
            config.mock_state_file,
            Some(PathBuf::from("/tmp/openapc-state.ini"))
        );
        assert!(config.execute_shutdown);
        assert!(config.notify_all);
        assert!(config.web_enabled);
        assert_eq!(config.web_bind, "127.0.0.1:6547");
        assert_eq!(
            config.web_static_dir,
            Some(PathBuf::from("/usr/share/openapc/frontend"))
        );
        assert_eq!(
            config.web_token_file,
            Some(PathBuf::from("/etc/openapc/api.token"))
        );
        assert_eq!(
            config.history_log,
            Some(PathBuf::from("/tmp/openapc-history.jsonl"))
        );
        assert_eq!(
            config.telemetry_history_log(),
            Some(PathBuf::from("/tmp/openapc-history.jsonl"))
        );
        assert_eq!(config.history_retention_hours, 48);
        assert_eq!(config.history_retention_secs(), 48 * 60 * 60);
        assert!(config.web_allow_writes);
        assert!(!config.web_allow_power_off);
    }

    #[test]
    fn parses_native_device_config() {
        let config = AgentConfig::from_ini_str(
            r#"
            [ups]
            driver = usb

            [serial]
            port = /dev/ttyUSB0
            baud_rate = 57600

            [usb]
            hidraw = /dev/hidraw2
            report_id = 1
            report_size = 128
            "#,
        )
        .unwrap();

        assert_eq!(config.ups_driver, UpsDriverKind::Usb);
        assert_eq!(config.serial_port, Some(PathBuf::from("/dev/ttyUSB0")));
        assert_eq!(config.serial_baud_rate, Some(57_600));
        assert_eq!(config.usb_hidraw_path, Some(PathBuf::from("/dev/hidraw2")));
        assert_eq!(config.usb_report_id, 1);
        assert_eq!(config.usb_report_size, 128);
    }

    #[test]
    fn parses_toml_agent_config() {
        let config = AgentConfig::from_toml_str(
            r#"
            [ups]
            driver = "usb"
            low_runtime_secs = 120
            low_battery_percent = 20
            output_load_threshold_percent = 95
            mock_state_file = "/tmp/openapc-state.toml"
            turn_off_on_shutdown = true
            turn_off_delay_secs = 180

            [serial]
            port = "/dev/ttyUSB0"
            baud_rate = 57600

            [usb]
            hiddev = "/dev/usb/hiddev0"

            [shutdown]
            delay_secs = 30
            execute = true

            [notify]
            all = true

            [events]
            event_log = "/tmp/openapc/events.log"

            [history]
            retention_hours = 72

            [web]
            enabled = true
            bind = "127.0.0.1:6547"
            static_dir = "/usr/share/openapc/frontend"
            allow_writes = true
            allow_power_off = false

            [web.auth]
            token_file = "/etc/openapc/api.token"
            "#,
        )
        .unwrap();

        assert_eq!(config.ups_driver, UpsDriverKind::Usb);
        assert_eq!(config.poll_interval_secs, 5);
        assert_eq!(config.low_runtime_secs, 120);
        assert_eq!(config.low_battery_percent, 20);
        assert_eq!(config.output_load_threshold_percent, 95);
        assert_eq!(
            config.mock_state_file,
            Some(PathBuf::from("/tmp/openapc-state.toml"))
        );
        assert!(config.ups_turn_off_on_shutdown);
        assert_eq!(config.ups_turn_off_delay_secs, 180);
        assert_eq!(config.serial_port, Some(PathBuf::from("/dev/ttyUSB0")));
        assert_eq!(config.serial_baud_rate, Some(57_600));
        assert_eq!(
            config.usb_hidraw_path,
            Some(PathBuf::from("/dev/usb/hiddev0"))
        );
        assert_eq!(config.shutdown_delay_secs, 30);
        assert!(config.execute_shutdown);
        assert!(config.notify_all);
        assert!(config.web_enabled);
        assert_eq!(config.web_bind, "127.0.0.1:6547");
        assert_eq!(
            config.web_static_dir,
            Some(PathBuf::from("/usr/share/openapc/frontend"))
        );
        assert_eq!(
            config.web_token_file,
            Some(PathBuf::from("/etc/openapc/api.token"))
        );
        assert_eq!(
            config.telemetry_history_log(),
            Some(PathBuf::from("/tmp/openapc/history.jsonl"))
        );
        assert_eq!(config.history_retention_hours, 72);
        assert!(config.web_allow_writes);
        assert!(!config.web_allow_power_off);
    }

    #[test]
    fn rejects_zero_poll_interval() {
        let err = AgentConfig::from_toml_str(
            r#"
            [agent]
            poll_interval_secs = 0
            "#,
        )
        .unwrap_err();

        assert!(err.to_string().contains("poll_interval_secs"));
    }

    #[test]
    fn rejects_zero_history_retention() {
        let err = AgentConfig::from_toml_str(
            r#"
            [history]
            retention_hours = 0
            "#,
        )
        .unwrap_err();

        assert!(err.to_string().contains("history.retention_hours"));
    }

    #[test]
    fn rejects_too_low_output_load_threshold() {
        let err = AgentConfig::from_toml_str(
            r#"
            [ups]
            output_load_threshold_percent = 19
            "#,
        )
        .unwrap_err();

        assert!(err.to_string().contains("output load threshold"));
    }

    #[test]
    fn rejects_unknown_config_key() {
        let err = AgentConfig::from_toml_str(
            r#"
            [shutdown]
            excute = true
            "#,
        )
        .unwrap_err();

        assert!(err.to_string().contains("unknown config key"));
    }

    #[test]
    fn accepts_bearer_auth_mode_declaration() {
        let config = AgentConfig::from_toml_str(
            r#"
            [web.auth]
            mode = "bearer"
            token_file = "/tmp/default.token"
            access = "write"
            "#,
        )
        .unwrap();

        assert!(!config.web_enabled);
        assert_eq!(config.web_token_access, Some(WebKeyAccess::Write));
    }

    #[test]
    fn parses_packaged_example_config() {
        let config = AgentConfig::from_toml_str(include_str!("../packaging/openapc.toml.example"))
            .expect("packaged example config");

        assert_eq!(config.ups_driver, UpsDriverKind::Usb);
        assert!(!config.execute_shutdown);
        assert!(config.web_enabled);
        assert_eq!(config.web_token_access, Some(WebKeyAccess::ReadOnly));
        assert!(config.web_keys.is_empty());
        assert_eq!(
            config.notify_config_file,
            Some(PathBuf::from("/etc/openapc/notifications.toml"))
        );
    }

    #[test]
    fn parses_packaged_notifications_example_config() {
        let notify = NotificationsFileConfig::from_toml_str(include_str!(
            "../packaging/notifications.toml.example"
        ))
        .expect("packaged notifications example config");

        assert_eq!(notify.hostname, None);
        assert_eq!(notify.timeout_secs, 8);
        assert_eq!(notify.cooldown_secs, 60);
        assert!(notify.webhooks.is_empty());
        assert!(notify.commands.is_empty());
        assert!(notify.emails.is_empty());
    }

    #[test]
    fn parses_named_web_keys_with_independent_access() {
        let config = AgentConfig::from_toml_str(
            r#"
            [web.auth.keys.viewer]
            token_file = "/etc/openapc/keys/viewer.token"
            access = "read-only"

            [web.auth.keys.operator]
            token_file = "/etc/openapc/keys/operator.token"
            access = "write"

            [web.auth.keys.admin]
            token_file = "/etc/openapc/keys/admin.token"
            access = "power-off"

            [web.auth.keys.maintenance-admin]
            token_file = "/etc/openapc/keys/maintenance-admin.token"
            access = "write"
            "#,
        )
        .unwrap();

        assert_eq!(config.web_keys.len(), 4);
        assert_eq!(config.web_keys["viewer"].access, WebKeyAccess::ReadOnly);
        assert_eq!(config.web_keys["operator"].access, WebKeyAccess::Write);
        assert_eq!(config.web_keys["admin"].access, WebKeyAccess::PowerOff);
        assert_eq!(
            config.web_keys["maintenance-admin"].access,
            WebKeyAccess::Write
        );
        assert_eq!(
            config.web_keys["admin"].token_file,
            Some(PathBuf::from("/etc/openapc/keys/admin.token"))
        );
    }

    #[test]
    fn rejects_incomplete_or_invalid_web_keys() {
        let missing_file = AgentConfig::from_toml_str(
            r#"
            [web.auth.keys.viewer]
            access = "read-only"
            "#,
        )
        .unwrap_err();
        assert!(missing_file.to_string().contains("token_file is required"));

        let invalid_access = AgentConfig::from_toml_str(
            r#"
            [web.auth.keys.viewer]
            token_file = "/tmp/viewer.token"
            access = "owner"
            "#,
        )
        .unwrap_err();
        assert!(invalid_access
            .to_string()
            .contains("read-only, write, or power-off"));
    }

    #[test]
    fn parses_multiple_web_bind_addresses_from_toml_array_and_ini() {
        let toml_config = AgentConfig::from_toml_str(
            r#"
            [web]
            enabled = true
            bind = ["127.0.0.1:6547", "10.0.0.3:6547"]
            "#,
        )
        .unwrap();
        assert_eq!(toml_config.web_bind, "127.0.0.1:6547, 10.0.0.3:6547");
        assert_eq!(
            toml_config.web_bind_strings(),
            vec!["127.0.0.1:6547", "10.0.0.3:6547"]
        );
        assert_eq!(toml_config.web_bind_addrs().unwrap().len(), 2);

        let ini_config = AgentConfig::from_ini_str(
            r#"
            [web]
            enabled = true
            bind = 127.0.0.1:6547, 10.0.0.3:6547
            "#,
        )
        .unwrap();
        assert_eq!(ini_config.web_bind_addrs().unwrap().len(), 2);

        let duplicate = AgentConfig::from_toml_str(
            r#"
            [web]
            enabled = true
            bind = ["127.0.0.1:6547", "127.0.0.1:6547"]
            "#,
        )
        .unwrap_err();
        assert!(duplicate.to_string().contains("duplicate web.bind address"));

        let empty = AgentConfig::from_toml_str(
            r#"
            [web]
            enabled = true
            bind = []
            "#,
        )
        .unwrap_err();
        assert!(empty.to_string().contains("at least one IP:port"));
    }

    #[test]
    fn parses_external_notification_channels_from_toml() {
        let config = AgentConfig::from_toml_str(
            r#"
            [notify]
            all = false
            hostname = "nas-01"
            timeout_secs = 10
            cooldown_secs = 30

            [[notify.webhooks]]
            name = "bark"
            preset = "bark"
            url_file = "/etc/openapc/notify/bark.url"
            events = ["on_battery", "online", "shutdown_started"]
            cooldown_secs = 15

            [[notify.webhooks]]
            name = "tg"
            preset = "telegram"
            url = "https://api.telegram.org/bot123/sendMessage"
            chat_id = "987654"
            headers = { X-Custom = "ok" }

            [[notify.commands]]
            name = "hook"
            program = "/usr/local/bin/notify.sh"
            args = ["--urgent"]
            timeout_secs = 12

            [[notify.emails]]
            name = "ops"
            host = "smtp.example.com"
            port = 465
            security = "tls"
            username = "alerts@example.com"
            password_file = "/etc/openapc/notify/smtp.pass"
            from = "OpenAPC <alerts@example.com>"
            to = ["admin@example.com", "backup@example.com"]
            subject_prefix = "[NAS]"
            "#,
        )
        .unwrap();

        assert_eq!(config.notify_hostname.as_deref(), Some("nas-01"));
        assert_eq!(config.notify_timeout_secs, 10);
        assert_eq!(config.notify_cooldown_secs, 30);
        assert_eq!(config.notify_webhooks.len(), 2);
        assert_eq!(config.notify_webhooks[0].preset, WebhookPreset::Bark);
        assert_eq!(config.notify_webhooks[0].cooldown_secs, Some(15));
        assert_eq!(config.notify_webhooks[0].events.len(), 3);
        assert_eq!(config.notify_webhooks[1].preset, WebhookPreset::Telegram);
        assert_eq!(config.notify_webhooks[1].chat_id.as_deref(), Some("987654"));
        assert_eq!(config.notify_webhooks[1].headers["X-Custom"], "ok");
        assert_eq!(config.notify_commands.len(), 1);
        assert_eq!(
            config.notify_commands[0].program,
            "/usr/local/bin/notify.sh"
        );
        assert_eq!(config.notify_commands[0].args, vec!["--urgent"]);
        assert_eq!(config.notify_emails.len(), 1);
        assert_eq!(config.notify_emails[0].security, EmailSecurity::Tls);
        assert_eq!(config.notify_emails[0].effective_port(), 465);
        assert_eq!(config.notify_emails[0].to.len(), 2);
    }

    #[test]
    fn rejects_invalid_external_notification_configs() {
        let dup = AgentConfig::from_toml_str(
            r#"
            [[notify.webhooks]]
            name = "alerts"
            url = "https://example.invalid/hook"

            [[notify.commands]]
            name = "alerts"
            program = "/bin/true"
            "#,
        )
        .unwrap_err();
        assert!(dup
            .to_string()
            .contains("duplicate notification channel name"));

        let bad_tg = AgentConfig::from_toml_str(
            r#"
            [[notify.webhooks]]
            name = "tg"
            preset = "telegram"
            url = "https://api.telegram.org/bot123/sendMessage"
            "#,
        )
        .unwrap_err();
        assert!(bad_tg.to_string().contains("chat_id is required"));

        let bad_email = AgentConfig::from_toml_str(
            r#"
            [[notify.emails]]
            name = "ops"
            host = "smtp.example.com"
            from = "alerts@example.com"
            to = ["admin@example.com"]
            password_file = "/tmp/pass"
            "#,
        )
        .unwrap_err();
        assert!(bad_email.to_string().contains("username is required"));

        let bad_event = AgentConfig::from_toml_str(
            r#"
            [[notify.commands]]
            name = "hook"
            program = "/bin/true"
            events = ["nonexistent_event"]
            "#,
        )
        .unwrap_err();
        assert!(bad_event.to_string().contains("unknown event kind"));
    }

    #[test]
    fn loads_external_notifications_from_separate_file_and_rejects_mixed_inline() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "openapc-notify-split-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).expect("create temp dir");
        let main_path = dir.join("openapc.toml");
        let notify_path = dir.join("notifications.toml");

        fs::write(
            &main_path,
            "[ups]\ndriver = \"mock\"\n\n[notify]\nall = false\nconfig_file = \"notifications.toml\"\n",
        )
        .expect("write main config");

        // Missing notifications.toml succeeds with default external settings.
        let missing_ok = AgentConfig::from_file(&main_path).expect("missing notify file ok");
        assert_eq!(missing_ok.notify_config_file, Some(notify_path.clone()));
        assert_eq!(missing_ok.notify_timeout_secs, DEFAULT_NOTIFY_TIMEOUT_SECS);
        assert!(missing_ok.notify_webhooks.is_empty());

        fs::write(
            &notify_path,
            r#"
hostname = "lab-nas"
timeout_secs = 12
cooldown_secs = 30

[[webhooks]]
name = "feishu"
preset = "feishu"
url = "https://open.feishu.cn/open-apis/bot/v2/hook/secret"

[[commands]]
name = "local-script"
program = "/bin/true"

[[emails]]
name = "ops"
host = "smtp.example.com"
from = "OpenAPC <alerts@example.com>"
to = ["admin@example.com"]
"#,
        )
        .expect("write notifications.toml");

        let loaded = AgentConfig::from_file(&main_path).expect("load split config");
        assert_eq!(loaded.notify_hostname.as_deref(), Some("lab-nas"));
        assert_eq!(loaded.notify_timeout_secs, 12);
        assert_eq!(loaded.notify_cooldown_secs, 30);
        assert_eq!(loaded.notify_webhooks.len(), 1);
        assert_eq!(loaded.notify_webhooks[0].name, "feishu");
        assert_eq!(loaded.notify_commands.len(), 1);
        assert_eq!(loaded.notify_emails.len(), 1);

        // Wrapped [notify] syntax copied from legacy openapc.toml is also accepted.
        let wrapped = NotificationsFileConfig::from_toml_str(
            r#"
[notify]
hostname = "copied-host"
timeout_secs = 9

[[notify.webhooks]]
name = "bark"
preset = "bark"
url = "https://api.day.app/key"
"#,
        )
        .expect("parse wrapped notifications toml");
        assert_eq!(wrapped.hostname.as_deref(), Some("copied-host"));
        assert_eq!(wrapped.timeout_secs, 9);
        assert_eq!(wrapped.webhooks.len(), 1);

        // Reject notify.all inside notifications.toml.
        let err_all = NotificationsFileConfig::from_toml_str("all = true\n").unwrap_err();
        assert!(err_all.to_string().contains("openapc.toml"));

        // Reject combining notify.config_file with inline external settings/channels in openapc.toml.
        let mixed = AgentConfig::from_toml_str(
            r#"
[notify]
all = false
config_file = "/etc/openapc/notifications.toml"

[[notify.webhooks]]
name = "dup"
url = "https://example.invalid/hook"
"#,
        )
        .unwrap_err();
        assert!(mixed.to_string().contains("cannot be combined"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn parses_wecom_webhook_presets_and_wecom_apps_toml() {
        let config = AgentConfig::from_toml_str(
            r#"
            [[notify.webhooks]]
            name = "wecom-text"
            preset = "wecom"
            url = "https://qyapi.weixin.qq.com/cgi-bin/webhook/send?key=k1"

            [[notify.webhooks]]
            name = "wecom-md"
            preset = "wecom_markdown"
            url = "https://qyapi.weixin.qq.com/cgi-bin/webhook/send?key=k2"

            [[notify.webhooks]]
            name = "wecom-md-v2"
            preset = "wecom_markdown_v2"
            url = "https://qyapi.weixin.qq.com/cgi-bin/webhook/send?key=k3"

            [[notify.webhooks]]
            name = "wecom-news"
            preset = "wecom_news"
            url = "https://qyapi.weixin.qq.com/cgi-bin/webhook/send?key=k4"
            card_url = "https://nas.example.com/ups"

            [[notify.webhooks]]
            name = "wecom-card"
            preset = "wecom_template_card"
            url = "https://qyapi.weixin.qq.com/cgi-bin/webhook/send?key=k5"
            card_url = "https://nas.example.com/ups"

            [[notify.wecom_apps]]
            name = "ops-app"
            corpid = "ww123456"
            corpsecret = "app-secret"
            agentid = 1000002
            msgtype = "textcard"
            touser = "alice|bob"
            toparty = "1"
            totag = "2"
            safe = true
            enable_duplicate_check = true
            duplicate_check_interval = 300
            card_url = "https://nas.example.com/ups"
            api_base_url = "https://wecom-proxy.example.com"
            events = ["on_battery", "online"]
            timeout_secs = 10
            cooldown_secs = 30
            "#,
        )
        .expect("parse wecom webhook presets and wecom_apps");

        assert_eq!(config.notify_webhooks.len(), 5);
        assert_eq!(config.notify_webhooks[0].preset, WebhookPreset::WeCom);
        assert_eq!(
            config.notify_webhooks[1].preset,
            WebhookPreset::WeComMarkdown
        );
        assert_eq!(
            config.notify_webhooks[2].preset,
            WebhookPreset::WeComMarkdownV2
        );
        assert_eq!(config.notify_webhooks[3].preset, WebhookPreset::WeComNews);
        assert_eq!(
            config.notify_webhooks[3].card_url.as_deref(),
            Some("https://nas.example.com/ups")
        );
        assert_eq!(
            config.notify_webhooks[4].preset,
            WebhookPreset::WeComTemplateCard
        );

        assert_eq!(config.notify_wecom_apps.len(), 1);
        let app = &config.notify_wecom_apps[0];
        assert_eq!(app.name, "ops-app");
        assert_eq!(app.corpid, "ww123456");
        assert_eq!(app.corpsecret.as_deref(), Some("app-secret"));
        assert_eq!(app.agentid, 1000002);
        assert_eq!(app.msgtype, WeComAppMsgType::TextCard);
        assert_eq!(app.touser.as_deref(), Some("alice|bob"));
        assert_eq!(app.toparty.as_deref(), Some("1"));
        assert_eq!(app.totag.as_deref(), Some("2"));
        assert!(app.safe);
        assert!(app.enable_duplicate_check);
        assert_eq!(app.duplicate_check_interval, Some(300));
        assert_eq!(app.card_url.as_deref(), Some("https://nas.example.com/ups"));
        assert_eq!(
            app.api_base_url.as_deref(),
            Some("https://wecom-proxy.example.com")
        );
        assert_eq!(app.events.len(), 2);
        assert_eq!(app.timeout_secs, Some(10));
        assert_eq!(app.cooldown_secs, Some(30));

        let standalone = NotificationsFileConfig::from_toml_str(
            r#"
            [[wecom_apps]]
            name = "wechat-app"
            corpid = "ww999"
            corpsecret_file = "/etc/openapc/notify/wecom.secret"
            agentid = 1000005
            "#,
        )
        .expect("parse standalone notifications.toml with wecom_apps");
        assert_eq!(standalone.wecom_apps.len(), 1);
        assert_eq!(standalone.wecom_apps[0].msgtype, WeComAppMsgType::Text);
        assert_eq!(standalone.wecom_apps[0].effective_touser(), Some("@all"));
    }

    #[test]
    fn rejects_invalid_wecom_configs() {
        let missing_corpid = AgentConfig::from_toml_str(
            r#"
            [[notify.wecom_apps]]
            name = "app"
            corpsecret = "sec"
            agentid = 1000002
            "#,
        )
        .unwrap_err();
        assert!(missing_corpid.to_string().contains("corpid is required"));

        let missing_secret = AgentConfig::from_toml_str(
            r#"
            [[notify.wecom_apps]]
            name = "app"
            corpid = "ww123"
            agentid = 1000002
            "#,
        )
        .unwrap_err();
        assert!(missing_secret
            .to_string()
            .contains("corpsecret or corpsecret_file"));

        let zero_agentid = AgentConfig::from_toml_str(
            r#"
            [[notify.wecom_apps]]
            name = "app"
            corpid = "ww123"
            corpsecret = "sec"
            agentid = 0
            "#,
        )
        .unwrap_err();
        assert!(zero_agentid
            .to_string()
            .contains("agentid must be greater than zero"));

        let dup_name = AgentConfig::from_toml_str(
            r#"
            [[notify.webhooks]]
            name = "dup-channel"
            preset = "wecom"
            url = "https://qyapi.weixin.qq.com/cgi-bin/webhook/send?key=k1"

            [[notify.wecom_apps]]
            name = "dup-channel"
            corpid = "ww123"
            corpsecret = "sec"
            agentid = 1000002
            "#,
        )
        .unwrap_err();
        assert!(dup_name
            .to_string()
            .contains("duplicate notification channel name"));

        let bad_card_url = AgentConfig::from_toml_str(
            r#"
            [[notify.webhooks]]
            name = "hook"
            preset = "wecom_news"
            url = "https://qyapi.weixin.qq.com/cgi-bin/webhook/send?key=k1"
            card_url = "ftp://invalid.example"
            "#,
        )
        .unwrap_err();
        assert!(bad_card_url
            .to_string()
            .contains("card_url must start with http:// or https://"));

        let bad_base_url = AgentConfig::from_toml_str(
            r#"
            [[notify.wecom_apps]]
            name = "app"
            corpid = "ww123"
            corpsecret = "sec"
            agentid = 1000002
            api_base_url = "qyapi.weixin.qq.com"
            "#,
        )
        .unwrap_err();
        assert!(bad_base_url
            .to_string()
            .contains("api_base_url must start with http:// or https://"));

        let bad_interval = AgentConfig::from_toml_str(
            r#"
            [[notify.wecom_apps]]
            name = "app"
            corpid = "ww123"
            corpsecret = "sec"
            agentid = 1000002
            duplicate_check_interval = 20000
            "#,
        )
        .unwrap_err();
        assert!(bad_interval
            .to_string()
            .contains("duplicate_check_interval must be between 1 and 14400"));
    }

    #[test]
    fn parses_and_validates_socks5_proxy_configs() {
        let inline = AgentConfig::from_toml_str(
            r#"
            [notify]
            proxy = "socks5h://user%40lab:p%40ss@127.0.0.1"

            [[notify.webhooks]]
            name = "feishu"
            url = "https://open.feishu.cn/open-apis/bot/v2/hook/abc"
            proxy = "none"

            [[notify.wecom_apps]]
            name = "ops-app"
            corpid = "ww123"
            corpsecret = "sec"
            agentid = 1000002
            proxy = "socks5://[::1]:10808"

            [[notify.emails]]
            name = "ops-mail"
            host = "smtp.example.com"
            from = "alerts@example.com"
            to = ["admin@example.com"]
            proxy_file = "/etc/openapc/notify/mail.proxy"
            "#,
        )
        .expect("parse inline socks5 proxy config");
        assert_eq!(
            inline.notify_proxy.as_deref(),
            Some("socks5h://user%40lab:p%40ss@127.0.0.1")
        );
        assert_eq!(inline.notify_webhooks[0].proxy.as_deref(), Some("direct"));
        assert_eq!(
            inline.notify_wecom_apps[0].proxy.as_deref(),
            Some("socks5://[::1]:10808")
        );
        assert_eq!(
            inline.notify_emails[0].proxy_file.as_deref(),
            Some(Path::new("/etc/openapc/notify/mail.proxy"))
        );

        let standalone = NotificationsFileConfig::from_toml_str(
            r#"
            proxy = "socks5://127.0.0.1:1080"

            [[webhooks]]
            name = "tg"
            preset = "telegram"
            url = "https://api.telegram.org/bot123/sendMessage"
            chat_id = "12345"
            proxy = "direct"
            "#,
        )
        .expect("parse standalone socks5 proxy");
        assert_eq!(standalone.proxy.as_deref(), Some("socks5://127.0.0.1:1080"));
        assert_eq!(standalone.webhooks[0].proxy.as_deref(), Some("direct"));

        assert!(AgentConfig::from_toml_str(
            r#"
            [notify]
            config_file = "/etc/openapc/notifications.toml"
            proxy = "socks5h://127.0.0.1:1080"
            "#,
        )
        .is_err());

        assert!(NotificationsFileConfig::from_toml_str("proxy = \"direct\"\n").is_err());
        assert!(
            NotificationsFileConfig::from_toml_str("proxy = \"http://127.0.0.1:8080\"\n").is_err()
        );
        assert!(
            NotificationsFileConfig::from_toml_str("proxy = \"socks5://127.0.0.1:0\"\n").is_err()
        );
        assert!(NotificationsFileConfig::from_toml_str(
            "proxy = \"socks5://127.0.0.1:1080/path\"\n"
        )
        .is_err());

        let too_long_user = "a".repeat(256);
        let too_long_cfg = format!("proxy = \"socks5://{too_long_user}:pw@127.0.0.1:1080\"\n");
        assert!(NotificationsFileConfig::from_toml_str(&too_long_cfg).is_err());
    }

    #[test]
    fn validates_timing_upper_bounds_and_ups_power_off_margin() {
        assert!(AgentConfig {
            poll_interval_secs: 3601,
            ..AgentConfig::default()
        }
        .validate()
        .is_err());
        assert!(AgentConfig {
            history_retention_hours: 8761,
            ..AgentConfig::default()
        }
        .validate()
        .is_err());
        assert!(AgentConfig {
            shutdown_delay_secs: 86_401,
            ..AgentConfig::default()
        }
        .validate()
        .is_err());
        assert!(AgentConfig {
            shutdown_grace_secs: 86_401,
            ..AgentConfig::default()
        }
        .validate()
        .is_err());
        assert!(AgentConfig {
            low_runtime_secs: 86_401,
            ..AgentConfig::default()
        }
        .validate()
        .is_err());

        let too_short_ups_delay = AgentConfig {
            execute_shutdown: true,
            ups_turn_off_on_shutdown: true,
            shutdown_grace_secs: 70,
            ups_turn_off_delay_secs: 120,
            ..AgentConfig::default()
        };
        assert!(too_short_ups_delay.validate().is_err());

        let valid_ups_delay = AgentConfig {
            execute_shutdown: true,
            ups_turn_off_on_shutdown: true,
            shutdown_grace_secs: 70,
            ups_turn_off_delay_secs: 180,
            ..AgentConfig::default()
        };
        assert!(valid_ups_delay.validate().is_ok());
    }

    #[test]
    fn rejects_metadata_ssrf_targets_and_excessive_notify_timeouts_while_allowing_lan() {
        assert!(AgentConfig::from_toml_str(
            r#"
            [notify]
            timeout_secs = 301
            "#,
        )
        .is_err());

        for blocked in [
            "http://169.254.169.254/latest/meta-data/",
            "http://[::ffff:169.254.169.254]/latest/meta-data/",
            "http://100.100.100.200/latest/meta-data/",
            "http://metadata.google.internal/computeMetadata/v1/",
        ] {
            let toml = format!(
                r#"
                [[notify.webhooks]]
                name = "ssrf"
                url = "{blocked}"
                "#
            );
            assert!(
                AgentConfig::from_toml_str(&toml).is_err(),
                "expected metadata target {blocked} to be rejected"
            );
        }

        let lan = AgentConfig::from_toml_str(
            r#"
            [[notify.webhooks]]
            name = "ntfy-lan"
            preset = "ntfy"
            url = "http://192.168.1.10:8080/ups"
            "#,
        );
        assert!(lan.is_ok());
    }
}
