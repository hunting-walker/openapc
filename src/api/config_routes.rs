use std::fs;
use std::path::{Path as FsPath, PathBuf};
use std::sync::{Arc, Mutex};

use axum::extract::{Extension, Path, State};
use axum::http::StatusCode;
use axum::Json;
use serde::Serialize;

use crate::config::{mask_proxy_url, AgentConfig};
use crate::AppResult;

use super::{require_api_writes, ApiError, ApiState, AuthenticatedKey, WriteSettingRequest};

pub(super) static CONFIG_WRITE_LOCK: Mutex<()> = Mutex::new(());

pub(super) async fn config(State(state): State<Arc<ApiState>>) -> Json<ConfigResponse> {
    Json(ConfigResponse::from_config(&state.config()))
}

pub(super) async fn list_general_config_settings(
    State(state): State<Arc<ApiState>>,
) -> Json<GeneralConfigSettingsResponse> {
    let config = state.config();
    Json(GeneralConfigSettingsResponse {
        settings: GENERAL_CONFIG_SETTINGS
            .iter()
            .map(|setting| general_config_setting_response(setting, &config))
            .collect(),
    })
}

pub(super) async fn read_general_config_setting(
    State(state): State<Arc<ApiState>>,
    Path(name): Path<String>,
) -> Result<Json<GeneralConfigSettingResponse>, ApiError> {
    let setting = find_general_config_setting(&name).ok_or_else(|| {
        ApiError::new(
            StatusCode::NOT_FOUND,
            format!("unknown general OpenAPC setting: {name}"),
        )
    })?;
    Ok(Json(general_config_setting_response(
        setting,
        &state.config(),
    )))
}

pub(super) async fn write_general_config_setting(
    State(state): State<Arc<ApiState>>,
    Extension(key): Extension<AuthenticatedKey>,
    Path(name): Path<String>,
    Json(body): Json<WriteSettingRequest>,
) -> Result<Json<GeneralConfigWriteResponse>, ApiError> {
    require_api_writes(&state.config(), &key)?;
    let _write_guard = CONFIG_WRITE_LOCK.lock().map_err(|_| {
        ApiError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "config write lock is poisoned",
        )
    })?;
    let setting = find_general_config_setting(&name).ok_or_else(|| {
        ApiError::new(
            StatusCode::NOT_FOUND,
            format!("unknown general OpenAPC setting: {name}"),
        )
    })?;

    let input = body.value.trim();
    let mut next_config = state.config();
    let parsed = apply_general_config_value(setting, &mut next_config, input)
        .map_err(|err| ApiError::new(StatusCode::BAD_REQUEST, err))?;
    next_config
        .validate()
        .map_err(|err| ApiError::new(StatusCode::BAD_REQUEST, err.to_string()))?;

    if let Some(path) = &state.config_path {
        write_general_config_value(path, setting, &parsed)
            .map_err(|err| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()))?;
    }

    state
        .shared_state
        .replace_config(next_config)
        .map_err(|err| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()))?;

    super::record_audit_event(
        &state,
        &key,
        format!(
            "updated general setting {} = {}",
            setting.name, parsed.value
        ),
    );

    Ok(Json(GeneralConfigWriteResponse {
        name: setting.name.to_string(),
        input: body.value,
        value: parsed.value,
        decoded: parsed.decoded,
        persisted: state.config_path.is_some(),
    }))
}

#[derive(Debug, Clone, Copy)]
pub(super) struct GeneralConfigSetting {
    name: &'static str,
    section: &'static str,
    key: &'static str,
    label: &'static str,
    description: &'static str,
    value_kind: &'static str,
    unit: Option<&'static str>,
    minimum: Option<u64>,
    maximum: Option<u64>,
    step: Option<u64>,
}

#[derive(Debug, Clone)]
pub(super) struct ParsedGeneralConfigValue {
    pub(super) value: String,
    pub(super) decoded: String,
}

const GENERAL_CONFIG_SETTINGS: &[GeneralConfigSetting] = &[
    GeneralConfigSetting {
        name: "agent.poll_interval_secs",
        section: "agent",
        key: "poll_interval_secs",
        label: "Poll interval",
        description: "How often OpenAPC samples UPS telemetry.",
        value_kind: "integer",
        unit: Some("s"),
        minimum: Some(1),
        maximum: Some(3600),
        step: Some(1),
    },
    GeneralConfigSetting {
        name: "history.retention_hours",
        section: "history",
        key: "retention_hours",
        label: "Telemetry retention",
        description: "How long OpenAPC keeps dashboard telemetry history in memory and on disk.",
        value_kind: "integer",
        unit: Some("h"),
        minimum: Some(1),
        maximum: Some(8760),
        step: Some(1),
    },
    GeneralConfigSetting {
        name: "ups.low_runtime_secs",
        section: "ups",
        key: "low_runtime_secs",
        label: "Low runtime threshold",
        description: "Remaining runtime threshold that can schedule host shutdown.",
        value_kind: "integer",
        unit: Some("s"),
        minimum: Some(0),
        maximum: Some(86400),
        step: Some(1),
    },
    GeneralConfigSetting {
        name: "ups.low_battery_percent",
        section: "ups",
        key: "low_battery_percent",
        label: "Low battery threshold",
        description: "Battery capacity threshold that can schedule host shutdown.",
        value_kind: "integer",
        unit: Some("%"),
        minimum: Some(0),
        maximum: Some(100),
        step: Some(1),
    },
    GeneralConfigSetting {
        name: "ups.output_load_threshold_percent",
        section: "ups",
        key: "output_load_threshold_percent",
        label: "Output load event threshold",
        description:
            "Current UPS output load percentage that causes OpenAPC to record an output-load event.",
        value_kind: "integer",
        unit: Some("%"),
        minimum: Some(20),
        maximum: Some(100),
        step: Some(5),
    },
    GeneralConfigSetting {
        name: "shutdown.delay_secs",
        section: "shutdown",
        key: "delay_secs",
        label: "Shutdown delay",
        description:
            "Delay before OpenAPC starts the host shutdown sequence after thresholds are crossed.",
        value_kind: "integer",
        unit: Some("s"),
        minimum: Some(0),
        maximum: Some(86400),
        step: Some(1),
    },
    GeneralConfigSetting {
        name: "shutdown.grace_secs",
        section: "shutdown",
        key: "grace_secs",
        label: "Shutdown grace",
        description:
            "Additional host shutdown grace interval used before immediate shutdown execution.",
        value_kind: "integer",
        unit: Some("s"),
        minimum: Some(0),
        maximum: Some(86400),
        step: Some(1),
    },
    GeneralConfigSetting {
        name: "notify.all",
        section: "notify",
        key: "all",
        label: "Notify all users",
        description: "Send wall notifications to all logged-in users when power events occur.",
        value_kind: "boolean",
        unit: None,
        minimum: None,
        maximum: None,
        step: None,
    },
];

pub(super) fn find_general_config_setting(name: &str) -> Option<&'static GeneralConfigSetting> {
    let normalized = normalize_general_config_name(name);
    GENERAL_CONFIG_SETTINGS
        .iter()
        .find(|setting| setting.name == normalized)
}

pub(super) fn general_config_setting_response(
    setting: &'static GeneralConfigSetting,
    config: &AgentConfig,
) -> GeneralConfigSettingResponse {
    let value = general_config_value(setting, config);
    GeneralConfigSettingResponse {
        name: setting.name.to_string(),
        section: setting.section.to_string(),
        key: setting.key.to_string(),
        label: setting.label.to_string(),
        description: setting.description.to_string(),
        value_kind: setting.value_kind.to_string(),
        unit: setting.unit.map(str::to_string),
        minimum: setting.minimum,
        maximum: setting.maximum,
        step: setting.step,
        value: value.value,
        decoded: value.decoded,
        writable: true,
    }
}

pub(super) fn general_config_value(
    setting: &'static GeneralConfigSetting,
    config: &AgentConfig,
) -> ParsedGeneralConfigValue {
    let value = match setting.name {
        "agent.poll_interval_secs" => config.poll_interval_secs.to_string(),
        "history.retention_hours" => config.history_retention_hours.to_string(),
        "ups.low_runtime_secs" => config.low_runtime_secs.to_string(),
        "ups.low_battery_percent" => config.low_battery_percent.to_string(),
        "ups.output_load_threshold_percent" => config.output_load_threshold_percent.to_string(),
        "shutdown.delay_secs" => config.shutdown_delay_secs.to_string(),
        "shutdown.grace_secs" => config.shutdown_grace_secs.to_string(),
        "notify.all" => config.notify_all.to_string(),
        _ => String::new(),
    };
    let decoded = decode_general_config_value(setting, &value);
    ParsedGeneralConfigValue { value, decoded }
}

pub(super) fn apply_general_config_value(
    setting: &'static GeneralConfigSetting,
    config: &mut AgentConfig,
    input: &str,
) -> Result<ParsedGeneralConfigValue, String> {
    let value = input.trim();
    if value.is_empty() {
        return Err(format!("{} requires a value", setting.name));
    }

    match setting.name {
        "agent.poll_interval_secs" => {
            let parsed = parse_general_u64(setting, value)?;
            if parsed == 0 {
                return Err("agent.poll_interval_secs must be greater than zero".to_string());
            }
            config.poll_interval_secs = parsed;
            Ok(parsed_general_value(setting, parsed.to_string()))
        }
        "ups.low_runtime_secs" => {
            let parsed = parse_general_u64(setting, value)?;
            config.low_runtime_secs = parsed;
            Ok(parsed_general_value(setting, parsed.to_string()))
        }
        "history.retention_hours" => {
            let parsed = parse_general_u64(setting, value)?;
            if parsed == 0 {
                return Err("history.retention_hours must be greater than zero".to_string());
            }
            config.history_retention_hours = parsed;
            Ok(parsed_general_value(setting, parsed.to_string()))
        }
        "ups.low_battery_percent" => {
            let parsed = parse_general_u8(setting, value)?;
            if parsed > 100 {
                return Err("ups.low_battery_percent must be between 0 and 100".to_string());
            }
            config.low_battery_percent = parsed;
            Ok(parsed_general_value(setting, parsed.to_string()))
        }
        "ups.output_load_threshold_percent" => {
            let parsed = parse_general_u8(setting, value)?;
            if !(20..=100).contains(&parsed) {
                return Err(
                    "ups.output_load_threshold_percent must be between 20 and 100".to_string(),
                );
            }
            config.output_load_threshold_percent = parsed;
            Ok(parsed_general_value(setting, parsed.to_string()))
        }
        "shutdown.delay_secs" => {
            let parsed = parse_general_u64(setting, value)?;
            config.shutdown_delay_secs = parsed;
            Ok(parsed_general_value(setting, parsed.to_string()))
        }
        "shutdown.grace_secs" => {
            let parsed = parse_general_u64(setting, value)?;
            config.shutdown_grace_secs = parsed;
            Ok(parsed_general_value(setting, parsed.to_string()))
        }
        "notify.all" => {
            let parsed = parse_general_bool(setting, value)?;
            config.notify_all = parsed;
            Ok(parsed_general_value(setting, parsed.to_string()))
        }
        _ => Err(format!("{} is not a general setting", setting.name)),
    }
}

pub(super) fn parsed_general_value(
    setting: &'static GeneralConfigSetting,
    value: String,
) -> ParsedGeneralConfigValue {
    ParsedGeneralConfigValue {
        decoded: decode_general_config_value(setting, &value),
        value,
    }
}

pub(super) fn decode_general_config_value(
    setting: &'static GeneralConfigSetting,
    value: &str,
) -> String {
    match setting.unit {
        Some(unit) => format!("{value}{unit}"),
        None => value.to_string(),
    }
}

pub(super) fn parse_general_u64(
    setting: &'static GeneralConfigSetting,
    value: &str,
) -> Result<u64, String> {
    value
        .trim()
        .parse::<u64>()
        .map_err(|_| format!("{} must be a non-negative integer", setting.name))
}

pub(super) fn parse_general_u8(
    setting: &'static GeneralConfigSetting,
    value: &str,
) -> Result<u8, String> {
    value
        .trim()
        .parse::<u8>()
        .map_err(|_| format!("{} must be an integer between 0 and 255", setting.name))
}

pub(super) fn parse_general_bool(
    setting: &'static GeneralConfigSetting,
    value: &str,
) -> Result<bool, String> {
    match value.trim().to_ascii_lowercase().as_str() {
        "1" | "true" | "yes" | "on" => Ok(true),
        "0" | "false" | "no" | "off" => Ok(false),
        _ => Err(format!("{} must be true or false", setting.name)),
    }
}

pub(super) fn write_general_config_value(
    path: &FsPath,
    setting: &'static GeneralConfigSetting,
    value: &ParsedGeneralConfigValue,
) -> AppResult<()> {
    persist_config_file(path, |contents| {
        if path.extension().and_then(|value| value.to_str()) == Some("toml") {
            Ok(rewrite_toml_setting(contents, setting, &value.value))
        } else {
            Ok(rewrite_ini_setting(contents, setting, &value.value))
        }
    })
}

pub(super) fn persist_config_file<F>(path: &FsPath, transform: F) -> AppResult<()>
where
    F: FnOnce(&str) -> AppResult<String>,
{
    persist_config_file_with_permissions(path, None, transform)
}

pub(super) fn persist_config_file_with_permissions<F>(
    path: &FsPath,
    override_permissions: Option<fs::Permissions>,
    transform: F,
) -> AppResult<()>
where
    F: FnOnce(&str) -> AppResult<String>,
{
    let contents = fs::read_to_string(path)?;
    let next = transform(&contents)?;
    validate_config_contents(path, &next)?;

    let permissions = match override_permissions {
        Some(permissions) => permissions,
        None => fs::metadata(path)?.permissions(),
    };
    let backup_path = config_backup_path(path);
    crate::persistence::atomic_write(&backup_path, contents.as_bytes(), Some(permissions.clone()))?;
    crate::persistence::atomic_write(path, next.as_bytes(), Some(permissions))?;
    Ok(())
}

pub(super) fn validate_config_contents(path: &FsPath, contents: &str) -> AppResult<()> {
    if path.extension().and_then(|value| value.to_str()) == Some("toml") {
        AgentConfig::from_toml_str(contents)?;
    } else {
        AgentConfig::from_ini_str(contents)?;
    }
    Ok(())
}

pub(super) fn config_backup_path(path: &FsPath) -> PathBuf {
    let file_name = path
        .file_name()
        .and_then(|value| value.to_str())
        .unwrap_or("openapc.conf");
    path.with_file_name(format!("{file_name}.bak"))
}

pub(super) fn rewrite_toml_setting(
    contents: &str,
    setting: &'static GeneralConfigSetting,
    value: &str,
) -> String {
    rewrite_section_setting(contents, setting.section, setting.key, value)
}

pub(super) fn rewrite_ini_setting(
    contents: &str,
    setting: &'static GeneralConfigSetting,
    value: &str,
) -> String {
    rewrite_section_setting(contents, setting.section, setting.key, value)
}

pub(super) fn strip_toml_inline_comment(line: &str) -> &str {
    let mut in_double = false;
    let mut in_single = false;
    let mut escaped = false;

    for (idx, ch) in line.char_indices() {
        if in_double {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_double = false;
            }
        } else if in_single {
            if ch == '\'' {
                in_single = false;
            }
        } else {
            match ch {
                '"' => in_double = true,
                '\'' => in_single = true,
                '#' => return &line[..idx],
                _ => {}
            }
        }
    }

    line
}

pub(super) fn parse_array_table_header(line: &str) -> Option<String> {
    let trimmed = strip_toml_inline_comment(line).trim();
    let inner = trimmed.strip_prefix("[[")?.strip_suffix("]]")?;
    Some(inner.trim().to_ascii_lowercase())
}

pub(super) fn parse_standard_table_header(line: &str) -> Option<String> {
    let trimmed = strip_toml_inline_comment(line).trim();
    if trimmed.starts_with("[[") {
        return None;
    }
    let inner = trimmed.strip_prefix('[')?.strip_suffix(']')?;
    Some(inner.trim().to_ascii_lowercase())
}

pub(super) fn rewrite_section_setting(
    contents: &str,
    section: &str,
    key: &str,
    value: &str,
) -> String {
    let had_trailing_newline = contents.ends_with('\n');
    let mut lines = contents.lines().map(str::to_string).collect::<Vec<_>>();
    let mut current_section = String::new();
    let mut section_start = None;
    let mut section_end = lines.len();

    for index in 0..lines.len() {
        if let Some(header) = parse_standard_table_header(&lines[index]) {
            if section_start.is_some() {
                section_end = index;
                break;
            }
            current_section = header;
            if current_section == section {
                section_start = Some(index);
            }
            continue;
        }
        if parse_array_table_header(&lines[index]).is_some() {
            if section_start.is_some() {
                section_end = index;
                break;
            }
            current_section.clear();
            continue;
        }

        let trimmed = lines[index].trim();
        if section_start.is_some()
            && current_section == section
            && setting_line_key(trimmed).as_deref() == Some(key)
        {
            lines[index] = format!("{key} = {value}");
            return join_config_lines(lines, had_trailing_newline);
        }
    }

    if section_start.is_some() {
        lines.insert(section_end, format!("{key} = {value}"));
        return join_config_lines(lines, had_trailing_newline);
    }

    if !lines.is_empty() && !lines.last().is_some_and(|line| line.trim().is_empty()) {
        lines.push(String::new());
    }
    lines.push(format!("[{section}]"));
    lines.push(format!("{key} = {value}"));
    join_config_lines(lines, true)
}

pub(super) fn remove_section_setting(contents: &str, section: &str, key: &str) -> String {
    let had_trailing_newline = contents.ends_with('\n');
    let mut lines = Vec::new();
    let mut current_section = String::new();

    for line in contents.lines() {
        if let Some(header) = parse_standard_table_header(line) {
            current_section = header;
            lines.push(line.to_string());
            continue;
        }
        if parse_array_table_header(line).is_some() {
            current_section.clear();
            lines.push(line.to_string());
            continue;
        }
        let trimmed = line.trim();
        if current_section == section && setting_line_key(trimmed).as_deref() == Some(key) {
            continue;
        }
        lines.push(line.to_string());
    }

    join_config_lines(lines, had_trailing_newline)
}

pub(super) fn setting_line_key(trimmed: &str) -> Option<String> {
    if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with(';') {
        return None;
    }
    trimmed
        .split_once('=')
        .map(|(key, _)| key.trim().to_ascii_lowercase().replace('-', "_"))
}

pub(super) fn join_config_lines(lines: Vec<String>, trailing_newline: bool) -> String {
    let mut contents = lines.join("\n");
    if trailing_newline && !contents.ends_with('\n') {
        contents.push('\n');
    }
    contents
}

pub(super) fn normalize_general_config_name(name: &str) -> String {
    name.trim().to_ascii_lowercase().replace('-', "_")
}

#[derive(Debug, Serialize)]
pub(super) struct GeneralConfigSettingsResponse {
    settings: Vec<GeneralConfigSettingResponse>,
}

#[derive(Debug, Serialize)]
pub(super) struct GeneralConfigSettingResponse {
    name: String,
    section: String,
    key: String,
    label: String,
    description: String,
    value_kind: String,
    unit: Option<String>,
    minimum: Option<u64>,
    maximum: Option<u64>,
    step: Option<u64>,
    value: String,
    decoded: String,
    writable: bool,
}

#[derive(Debug, Serialize)]
pub(super) struct GeneralConfigWriteResponse {
    pub(super) name: String,
    pub(super) input: String,
    pub(super) value: String,
    pub(super) decoded: String,
    pub(super) persisted: bool,
}

#[derive(Debug, Serialize)]
pub(super) struct ConfigResponse {
    agent: AgentConfigResponse,
    history: HistoryConfigResponse,
    ups: UpsConfigResponse,
    shutdown: ShutdownConfigResponse,
    notify: NotifyConfigResponse,
    web: WebConfigResponse,
}

impl ConfigResponse {
    pub(super) fn from_config(config: &AgentConfig) -> Self {
        Self {
            agent: AgentConfigResponse {
                poll_interval_secs: config.poll_interval_secs,
            },
            history: HistoryConfigResponse {
                retention_hours: config.history_retention_hours,
                log_file: display_path(config.telemetry_history_log().as_ref()),
            },
            ups: UpsConfigResponse {
                driver: config.ups_driver.as_str().to_string(),
                low_runtime_secs: config.low_runtime_secs,
                low_battery_percent: config.low_battery_percent,
                output_load_threshold_percent: config.output_load_threshold_percent,
                turn_off_on_shutdown: config.ups_turn_off_on_shutdown,
                turn_off_delay_secs: config.ups_turn_off_delay_secs,
                mock_state_file: display_path(config.mock_state_file.as_ref()),
                serial_port: display_path(config.serial_port.as_ref()),
                serial_baud_rate: config.serial_baud_rate,
                usb_device: display_path(config.usb_hidraw_path.as_ref()),
                usb_report_id: config.usb_report_id,
                usb_report_size: config.usb_report_size,
            },
            shutdown: ShutdownConfigResponse {
                execute: config.execute_shutdown,
                delay_secs: config.shutdown_delay_secs,
                grace_secs: config.shutdown_grace_secs,
            },
            notify: NotifyConfigResponse {
                all: config.notify_all,
                config_file: display_path(config.notify_config_file.as_ref()),
                hostname: config.notify_hostname.clone(),
                timeout_secs: config.notify_timeout_secs,
                cooldown_secs: config.notify_cooldown_secs,
                proxy: config
                    .notify_proxy_file
                    .as_ref()
                    .map(|path| format!("file:{}", path.display()))
                    .or_else(|| config.notify_proxy.as_deref().map(mask_proxy_url)),
                channels: notify_channels_from_config(config),
            },
            web: WebConfigResponse {
                enabled: config.web_enabled,
                bind: config.web_bind.clone(),
                binds: config.web_bind_strings(),
                ui_mode: super::ui::configured_ui_mode(config),
                static_dir: display_path(config.web_static_dir.as_ref()),
                token_configured: std::env::var_os("OPENAPC_API_TOKEN_FILE").is_some()
                    || config.web_token_file.is_some()
                    || !config.web_keys.is_empty(),
                allow_writes: config.web_allow_writes,
                allow_power_off: config.web_allow_power_off,
            },
        }
    }
}

#[derive(Debug, Serialize)]
pub(super) struct AgentConfigResponse {
    poll_interval_secs: u64,
}

#[derive(Debug, Serialize)]
pub(super) struct HistoryConfigResponse {
    retention_hours: u64,
    log_file: Option<String>,
}

#[derive(Debug, Serialize)]
pub(super) struct UpsConfigResponse {
    driver: String,
    low_runtime_secs: u64,
    low_battery_percent: u8,
    output_load_threshold_percent: u8,
    turn_off_on_shutdown: bool,
    turn_off_delay_secs: u64,
    mock_state_file: Option<String>,
    serial_port: Option<String>,
    serial_baud_rate: Option<u32>,
    usb_device: Option<String>,
    usb_report_id: u8,
    usb_report_size: usize,
}

#[derive(Debug, Serialize)]
pub(super) struct ShutdownConfigResponse {
    execute: bool,
    delay_secs: u64,
    grace_secs: u64,
}

#[derive(Debug, Serialize)]
pub(super) struct NotifyConfigResponse {
    all: bool,
    config_file: Option<String>,
    hostname: Option<String>,
    timeout_secs: u64,
    cooldown_secs: u64,
    proxy: Option<String>,
    channels: Vec<NotifyChannelConfigResponse>,
}

#[derive(Debug, Serialize)]
pub(super) struct NotifyChannelConfigResponse {
    name: String,
    kind: &'static str,
    enabled: bool,
    detail: String,
    events: Vec<String>,
    cooldown_secs: u64,
}

fn notify_channels_from_config(config: &AgentConfig) -> Vec<NotifyChannelConfigResponse> {
    let mut channels = Vec::with_capacity(
        config.notify_webhooks.len()
            + config.notify_wecom_apps.len()
            + config.notify_commands.len()
            + config.notify_emails.len(),
    );

    for webhook in &config.notify_webhooks {
        channels.push(NotifyChannelConfigResponse {
            name: webhook.name.clone(),
            kind: "webhook",
            enabled: webhook.enabled,
            detail: format!("preset={}", webhook.preset.as_str()),
            events: webhook.events.iter().map(ToString::to_string).collect(),
            cooldown_secs: webhook.cooldown_secs.unwrap_or(config.notify_cooldown_secs),
        });
    }

    for app in &config.notify_wecom_apps {
        channels.push(NotifyChannelConfigResponse {
            name: app.name.clone(),
            kind: "wecom_app",
            enabled: app.enabled,
            detail: format!("agentid={} ({})", app.agentid, app.msgtype.as_str()),
            events: app.events.iter().map(ToString::to_string).collect(),
            cooldown_secs: app.cooldown_secs.unwrap_or(config.notify_cooldown_secs),
        });
    }

    for command in &config.notify_commands {
        channels.push(NotifyChannelConfigResponse {
            name: command.name.clone(),
            kind: "command",
            enabled: command.enabled,
            detail: command.program.clone(),
            events: command.events.iter().map(ToString::to_string).collect(),
            cooldown_secs: command.cooldown_secs.unwrap_or(config.notify_cooldown_secs),
        });
    }

    for email in &config.notify_emails {
        channels.push(NotifyChannelConfigResponse {
            name: email.name.clone(),
            kind: "email",
            enabled: email.enabled,
            detail: format!(
                "{}:{} ({}, {} recipient(s))",
                email.host,
                email.effective_port(),
                email.security.as_str(),
                email.to.len()
            ),
            events: email.events.iter().map(ToString::to_string).collect(),
            cooldown_secs: email.cooldown_secs.unwrap_or(config.notify_cooldown_secs),
        });
    }

    channels
}

#[derive(Debug, Serialize)]
pub(super) struct WebConfigResponse {
    enabled: bool,
    bind: String,
    binds: Vec<String>,
    ui_mode: &'static str,
    static_dir: Option<String>,
    token_configured: bool,
    allow_writes: bool,
    allow_power_off: bool,
}

pub(super) fn display_path(path: Option<&PathBuf>) -> Option<String> {
    path.map(|path| path.display().to_string())
}
