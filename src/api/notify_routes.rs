#[cfg(test)]
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path as FsPath, PathBuf};
use std::sync::Arc;

use axum::extract::{Extension, Path, State};
use axum::http::StatusCode;
use axum::Json;
use serde::{Deserialize, Serialize};

use crate::config::{
    default_external_notify_events, is_direct_proxy, mask_proxy_url, normalize_channel_proxy_value,
    AgentConfig, CommandNotifyConfig, EmailNotifyConfig, EmailSecurity, NotificationsFileConfig,
    WeComAppMsgType, WeComAppNotifyConfig, WebhookNotifyConfig, WebhookPreset, NOTIFY_PROXY_DIRECT,
};
use crate::events::EventKind;
use crate::notify::{resolve_hostname, send_test_notifications, ChannelDeliveryResult};
use crate::AppResult;

use super::config_routes::{
    config_backup_path, display_path, join_config_lines, parse_array_table_header,
    parse_standard_table_header, persist_config_file, persist_config_file_with_permissions,
    remove_section_setting, rewrite_section_setting, setting_line_key, CONFIG_WRITE_LOCK,
};
use super::{require_api_writes, ApiError, ApiState, AuthenticatedKey};

const ALL_NOTIFY_EVENTS: &[&str] = &[
    "online",
    "on_battery",
    "low_battery",
    "runtime_low",
    "output_load_high",
    "communication_lost",
    "device_conflict",
    "shutdown_scheduled",
    "shutdown_started",
    "runtime_calibration_started",
    "runtime_calibration_finished",
    "runtime_calibration_aborted",
    "runtime_calibration_failed",
    "info",
];

const WEBHOOK_PRESETS: &[&str] = &[
    "generic",
    "bark",
    "ntfy",
    "gotify",
    "wecom",
    "wecom_markdown",
    "wecom_markdown_v2",
    "wecom_news",
    "wecom_template_card",
    "feishu",
    "dingtalk",
    "discord",
    "slack",
    "telegram",
];

const WECOM_APP_MSG_TYPES: &[&str] = &["text", "textcard", "markdown", "news", "template_card"];

const EMAIL_SECURITIES: &[&str] = &["starttls", "tls", "none"];

#[derive(Debug, Default, Deserialize)]
pub(super) struct NotifyTestRequest {
    channel: Option<String>,
}

#[derive(Debug, Serialize)]
pub(super) struct NotifyTestResponse {
    results: Vec<ChannelDeliveryResult>,
}

#[derive(Debug, Deserialize)]
pub(super) struct NotifySettingsUpdateRequest {
    all: bool,
    hostname: Option<String>,
    timeout_secs: u64,
    cooldown_secs: u64,
    proxy: Option<String>,
    proxy_file: Option<String>,
    #[serde(default)]
    clear_proxy: bool,
}

#[derive(Debug, Deserialize)]
pub(super) struct NotifyChannelUpsertRequest {
    name: Option<String>,
    kind: String,
    #[serde(default = "default_enabled_true")]
    enabled: bool,
    events: Option<Vec<String>>,
    timeout_secs: Option<u64>,
    cooldown_secs: Option<u64>,
    proxy: Option<String>,
    proxy_file: Option<String>,
    #[serde(default)]
    clear_proxy: bool,
    webhook: Option<WebhookChannelInput>,
    wecom_app: Option<WeComAppChannelInput>,
    email: Option<EmailChannelInput>,
}

fn default_enabled_true() -> bool {
    true
}

#[derive(Debug, Default, Deserialize)]
pub(super) struct WebhookChannelInput {
    preset: Option<String>,
    url: Option<String>,
    url_file: Option<String>,
    bearer_token: Option<String>,
    bearer_token_file: Option<String>,
    #[serde(default)]
    clear_bearer_token: bool,
    chat_id: Option<String>,
    card_url: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
pub(super) struct WeComAppChannelInput {
    corpid: String,
    corpsecret: Option<String>,
    corpsecret_file: Option<String>,
    #[serde(default)]
    clear_corpsecret: bool,
    agentid: u64,
    msgtype: Option<String>,
    touser: Option<String>,
    toparty: Option<String>,
    totag: Option<String>,
    #[serde(default)]
    safe: bool,
    #[serde(default)]
    enable_duplicate_check: bool,
    duplicate_check_interval: Option<u64>,
    card_url: Option<String>,
    api_base_url: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
pub(super) struct EmailChannelInput {
    host: String,
    port: Option<u16>,
    security: Option<String>,
    username: Option<String>,
    password: Option<String>,
    password_file: Option<String>,
    #[serde(default)]
    clear_password: bool,
    from: String,
    to: Vec<String>,
    subject_prefix: Option<String>,
}

#[derive(Debug, Serialize)]
pub(super) struct NotifyManagementResponse {
    all: bool,
    config_file: Option<String>,
    hostname: Option<String>,
    effective_hostname: String,
    timeout_secs: u64,
    cooldown_secs: u64,
    proxy_configured: bool,
    proxy_source: &'static str,
    proxy_file: Option<String>,
    proxy_preview: Option<String>,
    persisted: bool,
    available_events: &'static [&'static str],
    default_events: Vec<String>,
    webhook_presets: &'static [&'static str],
    wecom_app_msgtypes: &'static [&'static str],
    email_securities: &'static [&'static str],
    channels: Vec<NotifyChannelDetailResponse>,
}

#[derive(Debug, Serialize)]
pub(super) struct NotifyChannelDetailResponse {
    name: String,
    kind: &'static str,
    enabled: bool,
    editable: bool,
    detail: String,
    events: Vec<String>,
    timeout_secs: Option<u64>,
    cooldown_secs: Option<u64>,
    effective_cooldown_secs: u64,
    proxy_configured: bool,
    proxy_source: &'static str,
    proxy_file: Option<String>,
    proxy_preview: Option<String>,
    webhook: Option<WebhookChannelDetailResponse>,
    wecom_app: Option<WeComAppChannelDetailResponse>,
    command: Option<CommandChannelDetailResponse>,
    email: Option<EmailChannelDetailResponse>,
}

#[derive(Debug, Serialize)]
pub(super) struct WebhookChannelDetailResponse {
    preset: &'static str,
    url_configured: bool,
    url_source: &'static str,
    url_file: Option<String>,
    url_preview: Option<String>,
    bearer_token_configured: bool,
    bearer_token_file: Option<String>,
    chat_id: Option<String>,
    card_url: Option<String>,
    header_names: Vec<String>,
}

#[derive(Debug, Serialize)]
pub(super) struct WeComAppChannelDetailResponse {
    corpid: String,
    corpsecret_configured: bool,
    corpsecret_source: &'static str,
    corpsecret_file: Option<String>,
    agentid: u64,
    msgtype: &'static str,
    touser: Option<String>,
    toparty: Option<String>,
    totag: Option<String>,
    effective_touser: Option<String>,
    safe: bool,
    enable_duplicate_check: bool,
    duplicate_check_interval: Option<u64>,
    card_url: Option<String>,
    api_base_url: Option<String>,
}

#[derive(Debug, Serialize)]
pub(super) struct CommandChannelDetailResponse {
    program: String,
    args_count: usize,
}

#[derive(Debug, Serialize)]
pub(super) struct EmailChannelDetailResponse {
    host: String,
    port: Option<u16>,
    effective_port: u16,
    security: &'static str,
    username: Option<String>,
    password_configured: bool,
    password_file: Option<String>,
    from: String,
    to: Vec<String>,
    subject_prefix: Option<String>,
}

pub(super) async fn get_notify_config(
    State(state): State<Arc<ApiState>>,
) -> Json<NotifyManagementResponse> {
    let config = state.config();
    Json(NotifyManagementResponse::from_config(
        &config,
        state.config_path.as_deref(),
    ))
}

pub(super) async fn update_notify_settings(
    State(state): State<Arc<ApiState>>,
    Extension(key): Extension<AuthenticatedKey>,
    Json(body): Json<NotifySettingsUpdateRequest>,
) -> Result<Json<NotifyManagementResponse>, ApiError> {
    require_api_writes(&state.config(), &key)?;
    let _write_guard = CONFIG_WRITE_LOCK.lock().map_err(|_| {
        ApiError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "config write lock is poisoned",
        )
    })?;

    let mut next_config = state.config();
    let previous_all = next_config.notify_all;
    let previous_proxy = next_config.notify_proxy.clone();
    let previous_proxy_file = next_config.notify_proxy_file.clone();
    next_config.notify_all = body.all;
    next_config.notify_hostname = normalize_optional_string(body.hostname);
    next_config.notify_timeout_secs = body.timeout_secs;
    next_config.notify_cooldown_secs = body.cooldown_secs;
    let (next_proxy, next_proxy_file) = resolve_proxy_update(
        "notify",
        body.proxy,
        body.proxy_file,
        body.clear_proxy,
        next_config.notify_proxy.as_deref(),
        next_config.notify_proxy_file.as_deref(),
        false,
    )?;
    let global_proxy_changed =
        next_proxy != previous_proxy || next_proxy_file != previous_proxy_file;
    if global_proxy_changed {
        ensure_global_proxy_change_does_not_expose_secrets(&next_config)?;
    }
    next_config.notify_proxy = next_proxy;
    next_config.notify_proxy_file = next_proxy_file;
    next_config
        .validate()
        .map_err(|err| ApiError::new(StatusCode::BAD_REQUEST, err.to_string()))?;

    persist_notify_settings(state.config_path.as_deref(), &next_config, previous_all)?;

    state
        .shared_state
        .replace_config(next_config.clone())
        .map_err(|err| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()))?;

    let proxy_audit = if next_config.notify_proxy_file.is_some() {
        "file"
    } else if next_config.notify_proxy.is_some() {
        "configured"
    } else {
        "none"
    };

    super::record_audit_event(
        &state,
        &key,
        format!(
            "updated notification defaults (all={}, timeout_secs={}, cooldown_secs={}, proxy={proxy_audit})",
            next_config.notify_all,
            next_config.notify_timeout_secs,
            next_config.notify_cooldown_secs
        ),
    );

    Ok(Json(NotifyManagementResponse::from_config(
        &next_config,
        state.config_path.as_deref(),
    )))
}

pub(super) async fn create_notify_channel(
    State(state): State<Arc<ApiState>>,
    Extension(key): Extension<AuthenticatedKey>,
    Json(body): Json<NotifyChannelUpsertRequest>,
) -> Result<Json<NotifyManagementResponse>, ApiError> {
    require_api_writes(&state.config(), &key)?;
    let _write_guard = CONFIG_WRITE_LOCK.lock().map_err(|_| {
        ApiError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "config write lock is poisoned",
        )
    })?;

    let name = body
        .name
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| ApiError::new(StatusCode::BAD_REQUEST, "channel name is required"))?
        .to_string();

    let mut next_config = state.config();
    if channel_exists(&next_config, &name) {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            format!("notification channel {name:?} already exists"),
        ));
    }

    let channel_kind = body.kind.trim().to_ascii_lowercase();
    match channel_kind.as_str() {
        "webhook" => {
            let webhook = build_webhook_config(&name, &body, None)?;
            next_config.notify_webhooks.push(webhook);
        }
        "wecom_app" => {
            let app = build_wecom_app_config(&name, &body, None)?;
            next_config.notify_wecom_apps.push(app);
        }
        "email" => {
            let email = build_email_config(&name, &body, None)?;
            next_config.notify_emails.push(email);
        }
        "command" => {
            let target = notify_config_target_label(&next_config);
            return Err(ApiError::new(
                StatusCode::FORBIDDEN,
                format!(
                    "command hook channels execute local programs and must be configured in {target}"
                ),
            ));
        }
        other => {
            return Err(ApiError::new(
                StatusCode::BAD_REQUEST,
                format!("unsupported notification channel kind: {other}"),
            ));
        }
    }

    next_config
        .validate()
        .map_err(|err| ApiError::new(StatusCode::BAD_REQUEST, err.to_string()))?;

    persist_notify_channels(state.config_path.as_deref(), &next_config)?;

    state
        .shared_state
        .replace_config(next_config.clone())
        .map_err(|err| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()))?;

    super::record_audit_event(
        &state,
        &key,
        format!("created {channel_kind} notification channel {name:?}"),
    );

    Ok(Json(NotifyManagementResponse::from_config(
        &next_config,
        state.config_path.as_deref(),
    )))
}

pub(super) async fn update_notify_channel(
    State(state): State<Arc<ApiState>>,
    Extension(key): Extension<AuthenticatedKey>,
    Path(name): Path<String>,
    Json(body): Json<NotifyChannelUpsertRequest>,
) -> Result<Json<NotifyManagementResponse>, ApiError> {
    require_api_writes(&state.config(), &key)?;
    let _write_guard = CONFIG_WRITE_LOCK.lock().map_err(|_| {
        ApiError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "config write lock is poisoned",
        )
    })?;

    let mut next_config = state.config();
    if next_config
        .notify_commands
        .iter()
        .any(|command| command.name == name)
    {
        let target = notify_config_target_label(&next_config);
        return Err(ApiError::new(
            StatusCode::FORBIDDEN,
            format!("command hook channels execute local programs and must be edited in {target}"),
        ));
    }

    let channel_kind = if let Some(index) = next_config
        .notify_webhooks
        .iter()
        .position(|webhook| webhook.name == name)
    {
        if !body.kind.trim().eq_ignore_ascii_case("webhook") {
            return Err(ApiError::new(
                StatusCode::BAD_REQUEST,
                format!(
                    "channel {name:?} is a webhook channel; delete and recreate to change kind"
                ),
            ));
        }
        let existing = next_config.notify_webhooks[index].clone();
        next_config.notify_webhooks[index] = build_webhook_config(&name, &body, Some(&existing))?;
        "webhook"
    } else if let Some(index) = next_config
        .notify_wecom_apps
        .iter()
        .position(|app| app.name == name)
    {
        if !body.kind.trim().eq_ignore_ascii_case("wecom_app") {
            return Err(ApiError::new(
                StatusCode::BAD_REQUEST,
                format!(
                    "channel {name:?} is a wecom_app channel; delete and recreate to change kind"
                ),
            ));
        }
        let existing = next_config.notify_wecom_apps[index].clone();
        next_config.notify_wecom_apps[index] =
            build_wecom_app_config(&name, &body, Some(&existing))?;
        "wecom_app"
    } else if let Some(index) = next_config
        .notify_emails
        .iter()
        .position(|email| email.name == name)
    {
        if !body.kind.trim().eq_ignore_ascii_case("email") {
            return Err(ApiError::new(
                StatusCode::BAD_REQUEST,
                format!("channel {name:?} is an email channel; delete and recreate to change kind"),
            ));
        }
        let existing = next_config.notify_emails[index].clone();
        next_config.notify_emails[index] = build_email_config(&name, &body, Some(&existing))?;
        "email"
    } else {
        return Err(ApiError::new(
            StatusCode::NOT_FOUND,
            format!("unknown notification channel: {name}"),
        ));
    };

    next_config
        .validate()
        .map_err(|err| ApiError::new(StatusCode::BAD_REQUEST, err.to_string()))?;

    persist_notify_channels(state.config_path.as_deref(), &next_config)?;

    state
        .shared_state
        .replace_config(next_config.clone())
        .map_err(|err| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()))?;

    super::record_audit_event(
        &state,
        &key,
        format!("updated {channel_kind} notification channel {name:?}"),
    );

    Ok(Json(NotifyManagementResponse::from_config(
        &next_config,
        state.config_path.as_deref(),
    )))
}

pub(super) async fn delete_notify_channel(
    State(state): State<Arc<ApiState>>,
    Extension(key): Extension<AuthenticatedKey>,
    Path(name): Path<String>,
) -> Result<Json<NotifyManagementResponse>, ApiError> {
    require_api_writes(&state.config(), &key)?;
    let _write_guard = CONFIG_WRITE_LOCK.lock().map_err(|_| {
        ApiError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "config write lock is poisoned",
        )
    })?;

    let mut next_config = state.config();
    if next_config
        .notify_commands
        .iter()
        .any(|command| command.name == name)
    {
        let target = notify_config_target_label(&next_config);
        return Err(ApiError::new(
            StatusCode::FORBIDDEN,
            format!("command hook channels must be removed from {target}"),
        ));
    }

    let webhooks_before = next_config.notify_webhooks.len();
    next_config
        .notify_webhooks
        .retain(|webhook| webhook.name != name);
    let wecom_apps_before = next_config.notify_wecom_apps.len();
    next_config.notify_wecom_apps.retain(|app| app.name != name);
    let emails_before = next_config.notify_emails.len();
    next_config.notify_emails.retain(|email| email.name != name);

    if next_config.notify_webhooks.len() == webhooks_before
        && next_config.notify_wecom_apps.len() == wecom_apps_before
        && next_config.notify_emails.len() == emails_before
    {
        return Err(ApiError::new(
            StatusCode::NOT_FOUND,
            format!("unknown notification channel: {name}"),
        ));
    }

    next_config
        .validate()
        .map_err(|err| ApiError::new(StatusCode::BAD_REQUEST, err.to_string()))?;

    persist_notify_channels(state.config_path.as_deref(), &next_config)?;

    state
        .shared_state
        .replace_config(next_config.clone())
        .map_err(|err| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()))?;

    super::record_audit_event(
        &state,
        &key,
        format!("deleted notification channel {name:?}"),
    );

    Ok(Json(NotifyManagementResponse::from_config(
        &next_config,
        state.config_path.as_deref(),
    )))
}

pub(super) async fn send_test_notification(
    State(state): State<Arc<ApiState>>,
    Extension(key): Extension<AuthenticatedKey>,
    body: Option<Json<NotifyTestRequest>>,
) -> Result<Json<NotifyTestResponse>, ApiError> {
    let config = state.config();
    require_api_writes(&config, &key)?;

    let channel = body.and_then(|Json(request)| request.channel);
    let snapshot = state
        .shared_state
        .latest_snapshot()
        .map(|latest| latest.snapshot);

    let results = tokio::task::spawn_blocking(move || {
        send_test_notifications(&config, channel.as_deref(), snapshot.as_ref())
    })
    .await
    .map_err(|err| {
        ApiError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("notification test task failed: {err}"),
        )
    })?
    .map_err(|err| {
        let message = err.to_string();
        if message.contains("unknown notification channel") {
            ApiError::new(StatusCode::NOT_FOUND, message)
        } else if message.contains("no enabled external notification channels")
            || message.contains("is disabled")
        {
            ApiError::new(StatusCode::BAD_REQUEST, message)
        } else {
            ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, message)
        }
    })?;

    Ok(Json(NotifyTestResponse { results }))
}

impl NotifyManagementResponse {
    fn from_config(config: &AgentConfig, main_config_path: Option<&FsPath>) -> Self {
        let mut channels = Vec::with_capacity(
            config.notify_webhooks.len()
                + config.notify_wecom_apps.len()
                + config.notify_commands.len()
                + config.notify_emails.len(),
        );
        for webhook in &config.notify_webhooks {
            channels.push(webhook_detail_response(
                webhook,
                config.notify_cooldown_secs,
            ));
        }
        for app in &config.notify_wecom_apps {
            channels.push(wecom_app_detail_response(app, config.notify_cooldown_secs));
        }
        for email in &config.notify_emails {
            channels.push(email_detail_response(email, config.notify_cooldown_secs));
        }
        for command in &config.notify_commands {
            channels.push(command_detail_response(
                command,
                config.notify_cooldown_secs,
            ));
        }

        let proxy_source = if config.notify_proxy_file.is_some() {
            "file"
        } else if config.notify_proxy.is_some() {
            "inline"
        } else {
            "none"
        };
        let proxy_file = config
            .notify_proxy_file
            .as_ref()
            .map(|path| path.display().to_string());
        let proxy_preview = config.notify_proxy.as_deref().map(mask_proxy_url);

        Self {
            all: config.notify_all,
            config_file: display_path(config.notify_config_file.as_ref()),
            hostname: config.notify_hostname.clone(),
            effective_hostname: resolve_hostname(config.notify_hostname.as_deref()),
            timeout_secs: config.notify_timeout_secs,
            cooldown_secs: config.notify_cooldown_secs,
            proxy_configured: config.notify_proxy.is_some() || config.notify_proxy_file.is_some(),
            proxy_source,
            proxy_file,
            proxy_preview,
            persisted: config.notify_config_file.is_some() || main_config_path.is_some(),
            available_events: ALL_NOTIFY_EVENTS,
            default_events: default_external_notify_events()
                .iter()
                .map(ToString::to_string)
                .collect(),
            webhook_presets: WEBHOOK_PRESETS,
            wecom_app_msgtypes: WECOM_APP_MSG_TYPES,
            email_securities: EMAIL_SECURITIES,
            channels,
        }
    }
}

fn webhook_detail_response(
    webhook: &WebhookNotifyConfig,
    default_cooldown_secs: u64,
) -> NotifyChannelDetailResponse {
    let url_source = if webhook.url_file.is_some() {
        "file"
    } else if webhook.url.is_some() {
        "inline"
    } else {
        "none"
    };
    let url_preview = webhook.url.as_deref().map(mask_webhook_url);
    let url_file = webhook
        .url_file
        .as_ref()
        .map(|path| path.display().to_string());
    let detail = match (&url_preview, &url_file) {
        (Some(preview), _) => format!("preset={} · {preview}", webhook.preset.as_str()),
        (None, Some(path)) => format!("preset={} · file:{path}", webhook.preset.as_str()),
        (None, None) => format!("preset={}", webhook.preset.as_str()),
    };

    let (proxy_configured, proxy_source, proxy_file, proxy_preview) =
        channel_proxy_metadata(webhook.proxy.as_deref(), webhook.proxy_file.as_deref());

    NotifyChannelDetailResponse {
        name: webhook.name.clone(),
        kind: "webhook",
        enabled: webhook.enabled,
        editable: true,
        detail,
        events: webhook.events.iter().map(ToString::to_string).collect(),
        timeout_secs: webhook.timeout_secs,
        cooldown_secs: webhook.cooldown_secs,
        effective_cooldown_secs: webhook.cooldown_secs.unwrap_or(default_cooldown_secs),
        proxy_configured,
        proxy_source,
        proxy_file,
        proxy_preview,
        webhook: Some(WebhookChannelDetailResponse {
            preset: webhook.preset.as_str(),
            url_configured: webhook.url.is_some() || webhook.url_file.is_some(),
            url_source,
            url_file,
            url_preview,
            bearer_token_configured: webhook.bearer_token.is_some()
                || webhook.bearer_token_file.is_some(),
            bearer_token_file: webhook
                .bearer_token_file
                .as_ref()
                .map(|path| path.display().to_string()),
            chat_id: webhook.chat_id.clone(),
            card_url: webhook.card_url.clone(),
            header_names: webhook.headers.keys().cloned().collect(),
        }),
        wecom_app: None,
        command: None,
        email: None,
    }
}

fn wecom_app_detail_response(
    app: &WeComAppNotifyConfig,
    default_cooldown_secs: u64,
) -> NotifyChannelDetailResponse {
    let corpsecret_source = if app.corpsecret_file.is_some() {
        "file"
    } else if app.corpsecret.is_some() {
        "inline"
    } else {
        "none"
    };
    let corpsecret_file = app
        .corpsecret_file
        .as_ref()
        .map(|path| path.display().to_string());

    let (proxy_configured, proxy_source, proxy_file, proxy_preview) =
        channel_proxy_metadata(app.proxy.as_deref(), app.proxy_file.as_deref());

    NotifyChannelDetailResponse {
        name: app.name.clone(),
        kind: "wecom_app",
        enabled: app.enabled,
        editable: true,
        detail: format!("agentid={} ({})", app.agentid, app.msgtype.as_str()),
        events: app.events.iter().map(ToString::to_string).collect(),
        timeout_secs: app.timeout_secs,
        cooldown_secs: app.cooldown_secs,
        effective_cooldown_secs: app.cooldown_secs.unwrap_or(default_cooldown_secs),
        proxy_configured,
        proxy_source,
        proxy_file,
        proxy_preview,
        webhook: None,
        wecom_app: Some(WeComAppChannelDetailResponse {
            corpid: app.corpid.clone(),
            corpsecret_configured: app.corpsecret.is_some() || app.corpsecret_file.is_some(),
            corpsecret_source,
            corpsecret_file,
            agentid: app.agentid,
            msgtype: app.msgtype.as_str(),
            touser: app.touser.clone(),
            toparty: app.toparty.clone(),
            totag: app.totag.clone(),
            effective_touser: app.effective_touser().map(str::to_string),
            safe: app.safe,
            enable_duplicate_check: app.enable_duplicate_check,
            duplicate_check_interval: app.duplicate_check_interval,
            card_url: app.card_url.clone(),
            api_base_url: app.api_base_url.clone(),
        }),
        command: None,
        email: None,
    }
}

fn command_detail_response(
    command: &CommandNotifyConfig,
    default_cooldown_secs: u64,
) -> NotifyChannelDetailResponse {
    NotifyChannelDetailResponse {
        name: command.name.clone(),
        kind: "command",
        enabled: command.enabled,
        editable: false,
        detail: command.program.clone(),
        events: command.events.iter().map(ToString::to_string).collect(),
        timeout_secs: command.timeout_secs,
        cooldown_secs: command.cooldown_secs,
        effective_cooldown_secs: command.cooldown_secs.unwrap_or(default_cooldown_secs),
        proxy_configured: false,
        proxy_source: "none",
        proxy_file: None,
        proxy_preview: None,
        webhook: None,
        wecom_app: None,
        command: Some(CommandChannelDetailResponse {
            program: command.program.clone(),
            args_count: command.args.len(),
        }),
        email: None,
    }
}

fn email_detail_response(
    email: &EmailNotifyConfig,
    default_cooldown_secs: u64,
) -> NotifyChannelDetailResponse {
    let (proxy_configured, proxy_source, proxy_file, proxy_preview) =
        channel_proxy_metadata(email.proxy.as_deref(), email.proxy_file.as_deref());

    NotifyChannelDetailResponse {
        name: email.name.clone(),
        kind: "email",
        enabled: email.enabled,
        editable: true,
        detail: format!(
            "{}:{} ({}, {} recipient(s))",
            email.host,
            email.effective_port(),
            email.security.as_str(),
            email.to.len()
        ),
        events: email.events.iter().map(ToString::to_string).collect(),
        timeout_secs: email.timeout_secs,
        cooldown_secs: email.cooldown_secs,
        effective_cooldown_secs: email.cooldown_secs.unwrap_or(default_cooldown_secs),
        proxy_configured,
        proxy_source,
        proxy_file,
        proxy_preview,
        webhook: None,
        wecom_app: None,
        command: None,
        email: Some(EmailChannelDetailResponse {
            host: email.host.clone(),
            port: email.port,
            effective_port: email.effective_port(),
            security: email.security.as_str(),
            username: email.username.clone(),
            password_configured: email.password.is_some() || email.password_file.is_some(),
            password_file: email
                .password_file
                .as_ref()
                .map(|path| path.display().to_string()),
            from: email.from.clone(),
            to: email.to.clone(),
            subject_prefix: email.subject_prefix.clone(),
        }),
    }
}

fn channel_exists(config: &AgentConfig, name: &str) -> bool {
    config.notify_webhooks.iter().any(|item| item.name == name)
        || config
            .notify_wecom_apps
            .iter()
            .any(|item| item.name == name)
        || config.notify_commands.iter().any(|item| item.name == name)
        || config.notify_emails.iter().any(|item| item.name == name)
}

fn build_webhook_config(
    name: &str,
    body: &NotifyChannelUpsertRequest,
    existing: Option<&WebhookNotifyConfig>,
) -> Result<WebhookNotifyConfig, ApiError> {
    let input = body.webhook.as_ref().ok_or_else(|| {
        ApiError::new(
            StatusCode::BAD_REQUEST,
            "webhook configuration payload is required",
        )
    })?;
    let preset = match &input.preset {
        Some(value) => WebhookPreset::parse(value)
            .map_err(|err| ApiError::new(StatusCode::BAD_REQUEST, err.to_string()))?,
        None => existing.map(|item| item.preset).unwrap_or_default(),
    };
    let events = parse_event_list(body.events.as_deref())?;

    let input_url = normalize_optional_string(input.url.clone());
    if input_url
        .as_deref()
        .is_some_and(|value| value.contains("/..."))
    {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "webhook url looks like a masked preview; leave blank to keep existing url or enter the full URL",
        ));
    }
    let input_url_file = normalize_optional_string(input.url_file.clone()).map(PathBuf::from);
    if let Some(req_url_file) = &input_url_file {
        let matches_existing =
            existing.and_then(|item| item.url_file.as_ref()) == Some(req_url_file);
        if !matches_existing {
            return Err(ApiError::new(
                StatusCode::FORBIDDEN,
                "webhook url_file must be configured directly in notifications.toml or openapc.toml",
            ));
        }
    }
    let (url, url_file) = match (input_url.clone(), input_url_file) {
        (Some(url), _) => (Some(url), None),
        (None, Some(path)) => (None, Some(path)),
        (None, None) => existing
            .map(|item| (item.url.clone(), item.url_file.clone()))
            .unwrap_or((None, None)),
    };

    let (proxy, proxy_file) = resolve_proxy_update(
        "webhook",
        body.proxy.clone(),
        body.proxy_file.clone(),
        body.clear_proxy,
        existing.and_then(|item| item.proxy.as_deref()),
        existing.and_then(|item| item.proxy_file.as_deref()),
        true,
    )?;

    let endpoint_changed =
        existing.is_some_and(|item| item.url != url || item.url_file != url_file);
    let proxy_changed =
        existing.is_some_and(|item| item.proxy != proxy || item.proxy_file != proxy_file);
    if proxy_changed && url_file.is_some() && input_url.is_none() {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "changing webhook proxy when url_file is configured requires providing a new url",
        ));
    }
    let url_is_https = url
        .as_deref()
        .is_some_and(|value| value.starts_with("https://"));
    let secret_redirect_risk = endpoint_changed || (proxy_changed && !url_is_https);

    let input_token = normalize_optional_string(input.bearer_token.clone());
    let input_token_file =
        normalize_optional_string(input.bearer_token_file.clone()).map(PathBuf::from);
    if let Some(req_token_file) = &input_token_file {
        let matches_existing =
            existing.and_then(|item| item.bearer_token_file.as_ref()) == Some(req_token_file);
        if !matches_existing {
            return Err(ApiError::new(
                StatusCode::FORBIDDEN,
                "webhook bearer_token_file must be configured directly in notifications.toml or openapc.toml",
            ));
        }
    }
    let (bearer_token, bearer_token_file) = if input.clear_bearer_token {
        (None, None)
    } else {
        match (input_token, input_token_file) {
            (Some(token), _) => (Some(token), None),
            (None, Some(path)) => (None, Some(path)),
            (None, None) => {
                let has_existing_secret = existing.is_some_and(|item| {
                    item.bearer_token.is_some() || item.bearer_token_file.is_some()
                });
                if secret_redirect_risk && has_existing_secret {
                    return Err(ApiError::new(
                        StatusCode::BAD_REQUEST,
                        "changing webhook url or non-HTTPS proxy requires providing a new bearer_token or setting clear_bearer_token",
                    ));
                }
                existing
                    .map(|item| (item.bearer_token.clone(), item.bearer_token_file.clone()))
                    .unwrap_or((None, None))
            }
        }
    };

    Ok(WebhookNotifyConfig {
        name: name.to_string(),
        enabled: body.enabled,
        preset,
        url,
        url_file,
        bearer_token,
        bearer_token_file,
        chat_id: normalize_optional_string(input.chat_id.clone()),
        card_url: normalize_optional_string(input.card_url.clone()),
        headers: if secret_redirect_risk {
            Default::default()
        } else {
            existing
                .map(|item| item.headers.clone())
                .unwrap_or_default()
        },
        proxy,
        proxy_file,
        events,
        timeout_secs: body.timeout_secs,
        cooldown_secs: body.cooldown_secs,
    })
}

fn build_wecom_app_config(
    name: &str,
    body: &NotifyChannelUpsertRequest,
    existing: Option<&WeComAppNotifyConfig>,
) -> Result<WeComAppNotifyConfig, ApiError> {
    let input = body.wecom_app.as_ref().ok_or_else(|| {
        ApiError::new(
            StatusCode::BAD_REQUEST,
            "wecom_app configuration payload is required",
        )
    })?;
    let msgtype = match &input.msgtype {
        Some(value) => WeComAppMsgType::parse(value)
            .map_err(|err| ApiError::new(StatusCode::BAD_REQUEST, err.to_string()))?,
        None => existing.map(|item| item.msgtype).unwrap_or_default(),
    };
    let events = parse_event_list(body.events.as_deref())?;

    let (proxy, proxy_file) = resolve_proxy_update(
        "wecom_app",
        body.proxy.clone(),
        body.proxy_file.clone(),
        body.clear_proxy,
        existing.and_then(|item| item.proxy.as_deref()),
        existing.and_then(|item| item.proxy_file.as_deref()),
        true,
    )?;

    let next_api_base_url = normalize_optional_string(input.api_base_url.clone());
    let api_base_changed = existing.is_some_and(|item| item.api_base_url != next_api_base_url);
    let proxy_changed =
        existing.is_some_and(|item| item.proxy != proxy || item.proxy_file != proxy_file);
    let effective_https = next_api_base_url
        .as_deref()
        .unwrap_or(crate::config::DEFAULT_WECOM_API_BASE_URL)
        .starts_with("https://");
    let secret_redirect_risk = api_base_changed || (proxy_changed && !effective_https);

    let input_secret = normalize_optional_string(input.corpsecret.clone());
    let input_secret_file =
        normalize_optional_string(input.corpsecret_file.clone()).map(PathBuf::from);
    if let Some(req_secret_file) = &input_secret_file {
        let matches_existing =
            existing.and_then(|item| item.corpsecret_file.as_ref()) == Some(req_secret_file);
        if !matches_existing {
            return Err(ApiError::new(
                StatusCode::FORBIDDEN,
                "wecom_app corpsecret_file must be configured directly in notifications.toml or openapc.toml",
            ));
        }
    }
    let (corpsecret, corpsecret_file) = if input.clear_corpsecret {
        (None, None)
    } else {
        match (input_secret, input_secret_file) {
            (Some(secret), _) => (Some(secret), None),
            (None, Some(path)) => (None, Some(path)),
            (None, None) => {
                let has_existing_secret = existing.is_some_and(|item| {
                    item.corpsecret.is_some() || item.corpsecret_file.is_some()
                });
                if secret_redirect_risk && has_existing_secret {
                    return Err(ApiError::new(
                        StatusCode::BAD_REQUEST,
                        "changing wecom_app api_base_url or non-HTTPS proxy requires providing a new corpsecret or setting clear_corpsecret",
                    ));
                }
                existing
                    .map(|item| (item.corpsecret.clone(), item.corpsecret_file.clone()))
                    .unwrap_or((None, None))
            }
        }
    };

    Ok(WeComAppNotifyConfig {
        name: name.to_string(),
        enabled: body.enabled,
        corpid: input.corpid.trim().to_string(),
        corpsecret,
        corpsecret_file,
        agentid: input.agentid,
        msgtype,
        touser: normalize_optional_string(input.touser.clone()),
        toparty: normalize_optional_string(input.toparty.clone()),
        totag: normalize_optional_string(input.totag.clone()),
        safe: input.safe,
        enable_duplicate_check: input.enable_duplicate_check,
        duplicate_check_interval: input.duplicate_check_interval,
        card_url: normalize_optional_string(input.card_url.clone()),
        api_base_url: next_api_base_url,
        proxy,
        proxy_file,
        events,
        timeout_secs: body.timeout_secs,
        cooldown_secs: body.cooldown_secs,
    })
}

fn build_email_config(
    name: &str,
    body: &NotifyChannelUpsertRequest,
    existing: Option<&EmailNotifyConfig>,
) -> Result<EmailNotifyConfig, ApiError> {
    let input = body.email.as_ref().ok_or_else(|| {
        ApiError::new(
            StatusCode::BAD_REQUEST,
            "email configuration payload is required",
        )
    })?;
    let security = match &input.security {
        Some(value) => EmailSecurity::parse(value)
            .map_err(|err| ApiError::new(StatusCode::BAD_REQUEST, err.to_string()))?,
        None => existing.map(|item| item.security).unwrap_or_default(),
    };
    let events = parse_event_list(body.events.as_deref())?;

    let (proxy, proxy_file) = resolve_proxy_update(
        "email",
        body.proxy.clone(),
        body.proxy_file.clone(),
        body.clear_proxy,
        existing.and_then(|item| item.proxy.as_deref()),
        existing.and_then(|item| item.proxy_file.as_deref()),
        true,
    )?;

    let next_host = input.host.trim().to_string();
    let smtp_target_changed = existing.is_some_and(|item| {
        item.host != next_host
            || item.port != input.port
            || (item.security != EmailSecurity::None && security == EmailSecurity::None)
    });
    let proxy_changed =
        existing.is_some_and(|item| item.proxy != proxy || item.proxy_file != proxy_file);
    let secret_redirect_risk =
        smtp_target_changed || (proxy_changed && security == EmailSecurity::None);

    let input_password = normalize_optional_string(input.password.clone());
    let input_password_file =
        normalize_optional_string(input.password_file.clone()).map(PathBuf::from);
    if let Some(req_password_file) = &input_password_file {
        let matches_existing =
            existing.and_then(|item| item.password_file.as_ref()) == Some(req_password_file);
        if !matches_existing {
            return Err(ApiError::new(
                StatusCode::FORBIDDEN,
                "email password_file must be configured directly in notifications.toml or openapc.toml",
            ));
        }
    }
    let (password, password_file) = if input.clear_password {
        (None, None)
    } else {
        match (input_password, input_password_file) {
            (Some(password), _) => (Some(password), None),
            (None, Some(path)) => (None, Some(path)),
            (None, None) => {
                let has_existing_secret = existing
                    .is_some_and(|item| item.password.is_some() || item.password_file.is_some());
                if secret_redirect_risk && has_existing_secret {
                    return Err(ApiError::new(
                        StatusCode::BAD_REQUEST,
                        "changing email host, port, TLS downgrade, or plaintext proxy requires providing a new password or setting clear_password",
                    ));
                }
                existing
                    .map(|item| (item.password.clone(), item.password_file.clone()))
                    .unwrap_or((None, None))
            }
        }
    };

    let to = input
        .to
        .iter()
        .map(|recipient| recipient.trim().to_string())
        .filter(|recipient| !recipient.is_empty())
        .collect::<Vec<_>>();

    Ok(EmailNotifyConfig {
        name: name.to_string(),
        enabled: body.enabled,
        host: next_host,
        port: input.port,
        security,
        username: normalize_optional_string(input.username.clone()),
        password,
        password_file,
        from: input.from.trim().to_string(),
        to,
        subject_prefix: normalize_optional_string(input.subject_prefix.clone()),
        proxy,
        proxy_file,
        events,
        timeout_secs: body.timeout_secs,
        cooldown_secs: body.cooldown_secs,
    })
}

fn channel_proxy_metadata(
    proxy: Option<&str>,
    proxy_file: Option<&FsPath>,
) -> (bool, &'static str, Option<String>, Option<String>) {
    if let Some(path) = proxy_file {
        return (true, "file", Some(path.display().to_string()), None);
    }
    if let Some(raw) = proxy {
        if is_direct_proxy(raw) {
            return (true, "direct", None, Some(NOTIFY_PROXY_DIRECT.to_string()));
        }
        return (true, "inline", None, Some(mask_proxy_url(raw)));
    }
    (false, "none", None, None)
}

fn resolve_proxy_update(
    field_label: &str,
    input_proxy: Option<String>,
    input_proxy_file: Option<String>,
    clear_proxy: bool,
    existing_proxy: Option<&str>,
    existing_proxy_file: Option<&FsPath>,
    allow_direct: bool,
) -> Result<(Option<String>, Option<PathBuf>), ApiError> {
    let req_proxy = normalize_optional_string(input_proxy);
    let req_proxy_file = normalize_optional_string(input_proxy_file).map(PathBuf::from);
    if let Some(req_file) = &req_proxy_file {
        let matches_existing = existing_proxy_file == Some(req_file.as_path());
        if !matches_existing {
            return Err(ApiError::new(
                StatusCode::FORBIDDEN,
                format!(
                    "{field_label} proxy_file must be configured directly in notifications.toml or openapc.toml"
                ),
            ));
        }
    }
    if clear_proxy {
        return Ok((None, None));
    }
    match (req_proxy, req_proxy_file) {
        (Some(raw), _) => {
            if raw.contains("***@") {
                return Err(ApiError::new(
                    StatusCode::BAD_REQUEST,
                    format!(
                        "{field_label} proxy looks like a masked preview; leave blank to keep existing proxy or enter a full socks5:// URL"
                    ),
                ));
            }
            let normalized = if allow_direct {
                normalize_channel_proxy_value(&raw)
            } else {
                raw
            };
            Ok((Some(normalized), None))
        }
        (None, Some(path)) => Ok((None, Some(path))),
        (None, None) => Ok((
            existing_proxy.map(str::to_string),
            existing_proxy_file.map(FsPath::to_path_buf),
        )),
    }
}

fn ensure_global_proxy_change_does_not_expose_secrets(
    config: &AgentConfig,
) -> Result<(), ApiError> {
    for webhook in &config.notify_webhooks {
        if webhook.proxy.is_some() || webhook.proxy_file.is_some() {
            continue;
        }
        let has_secret = webhook.bearer_token.is_some()
            || webhook.bearer_token_file.is_some()
            || !webhook.headers.is_empty();
        let is_https = webhook
            .url
            .as_deref()
            .is_some_and(|value| value.starts_with("https://"));
        if webhook.url_file.is_some() || (has_secret && !is_https) {
            return Err(ApiError::new(
                StatusCode::BAD_REQUEST,
                format!(
                    "changing global notify proxy would redirect plaintext/file credentials on webhook channel {}; set a channel proxy or update the channel directly",
                    webhook.name
                ),
            ));
        }
    }
    for app in &config.notify_wecom_apps {
        if app.proxy.is_some() || app.proxy_file.is_some() {
            continue;
        }
        let has_secret = app.corpsecret.is_some() || app.corpsecret_file.is_some();
        let effective_https = app
            .api_base_url
            .as_deref()
            .unwrap_or(crate::config::DEFAULT_WECOM_API_BASE_URL)
            .starts_with("https://");
        if has_secret && !effective_https {
            return Err(ApiError::new(
                StatusCode::BAD_REQUEST,
                format!(
                    "changing global notify proxy would redirect non-HTTPS credentials on wecom_app channel {}",
                    app.name
                ),
            ));
        }
    }
    for email in &config.notify_emails {
        if email.proxy.is_some() || email.proxy_file.is_some() {
            continue;
        }
        let has_secret = email.password.is_some() || email.password_file.is_some();
        if has_secret && email.security == EmailSecurity::None {
            return Err(ApiError::new(
                StatusCode::BAD_REQUEST,
                format!(
                    "changing global notify proxy would redirect plaintext SMTP credentials on email channel {}",
                    email.name
                ),
            ));
        }
    }
    Ok(())
}

fn config_has_inline_notify_secrets(config: &AgentConfig) -> bool {
    config.notify_proxy.is_some()
        || config.notify_webhooks.iter().any(|item| {
            item.url.is_some()
                || item.bearer_token.is_some()
                || !item.headers.is_empty()
                || item.proxy.is_some()
        })
        || config
            .notify_wecom_apps
            .iter()
            .any(|item| item.corpsecret.is_some() || item.proxy.is_some())
        || config
            .notify_emails
            .iter()
            .any(|item| item.password.is_some() || item.proxy.is_some())
}

fn parse_event_list(events: Option<&[String]>) -> Result<Vec<EventKind>, ApiError> {
    let Some(raw_events) = events else {
        return Ok(default_external_notify_events());
    };
    let mut parsed = Vec::with_capacity(raw_events.len());
    for raw in raw_events {
        let normalized = raw.trim().to_ascii_lowercase().replace('-', "_");
        let kind = EventKind::parse(&normalized).ok_or_else(|| {
            ApiError::new(
                StatusCode::BAD_REQUEST,
                format!("unknown notification event kind: {raw}"),
            )
        })?;
        if !parsed.contains(&kind) {
            parsed.push(kind);
        }
    }
    Ok(parsed)
}

fn normalize_optional_string(value: Option<String>) -> Option<String> {
    value.and_then(|text| {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_string())
        }
    })
}

fn mask_webhook_url(url: &str) -> String {
    let Some(scheme_pos) = url.find("://") else {
        return "configured".to_string();
    };
    let after_scheme = &url[scheme_pos + 3..];
    let host_end = after_scheme
        .find(['/', '?', '#'])
        .unwrap_or(after_scheme.len());
    let host = &after_scheme[..host_end];
    let host = host.rsplit('@').next().unwrap_or(host);
    if host.is_empty() {
        return "configured".to_string();
    }
    format!("{}://{host}/...", &url[..scheme_pos])
}

const DEFAULT_NOTIFICATIONS_TOML_TEMPLATE: &str = "\
# OpenAPC external notification configuration (mode 0600).
# Managed by OpenAPC Web UI or edited manually.

timeout_secs = 8
cooldown_secs = 60
";

fn notify_config_target_label(config: &AgentConfig) -> String {
    config
        .notify_config_file
        .as_deref()
        .and_then(|path| path.file_name())
        .and_then(|name| name.to_str())
        .unwrap_or("openapc.toml")
        .to_string()
}

fn persist_notify_settings(
    main_path: Option<&FsPath>,
    config: &AgentConfig,
    previous_all: bool,
) -> Result<(), ApiError> {
    let updated = config.clone();
    if let Some(notify_path) = &config.notify_config_file {
        persist_notifications_file(notify_path, |contents| {
            Ok(rewrite_notifications_file_settings(contents, &updated))
        })
        .map_err(|err| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()))?;

        if config.notify_all != previous_all {
            if let Some(path) = main_path {
                let all_value = if config.notify_all { "true" } else { "false" };
                persist_config_file(path, |contents| {
                    Ok(rewrite_section_setting(
                        contents, "notify", "all", all_value,
                    ))
                })
                .map_err(|err| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()))?;
            }
        }
        return Ok(());
    }

    if let Some(path) = main_path {
        let override_perms = if config_has_inline_notify_secrets(&updated) {
            crate::persistence::private_file_permissions()
        } else {
            None
        };
        persist_config_file_with_permissions(path, override_perms, |contents| {
            Ok(rewrite_notify_settings(contents, &updated))
        })
        .map_err(|err| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()))?;
    }
    Ok(())
}

fn persist_notify_channels(
    main_path: Option<&FsPath>,
    config: &AgentConfig,
) -> Result<(), ApiError> {
    let updated = config.clone();
    if let Some(notify_path) = &config.notify_config_file {
        persist_notifications_file(notify_path, |contents| {
            Ok(rewrite_notifications_file_channels_toml(contents, &updated))
        })
        .map_err(|err| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()))?;
        return Ok(());
    }

    if let Some(path) = main_path {
        if path.extension().and_then(|ext| ext.to_str()) != Some("toml") {
            return Err(ApiError::new(
                StatusCode::BAD_REQUEST,
                "external notification channel management requires a .toml config file",
            ));
        }
        persist_config_file_with_permissions(
            path,
            crate::persistence::private_file_permissions(),
            |contents| Ok(rewrite_notify_channels_toml(contents, &updated)),
        )
        .map_err(|err| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()))?;
    }
    Ok(())
}

fn persist_notifications_file<F>(path: &FsPath, transform: F) -> AppResult<()>
where
    F: FnOnce(&str) -> AppResult<String>,
{
    let (contents, had_existing) = match fs::read_to_string(path) {
        Ok(contents) => (contents, true),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            (DEFAULT_NOTIFICATIONS_TOML_TEMPLATE.to_string(), false)
        }
        Err(err) => return Err(err.into()),
    };
    let next = transform(&contents)?;
    NotificationsFileConfig::from_toml_str(&next)?;

    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }
    let permissions = crate::persistence::private_file_permissions();
    if had_existing {
        let backup_path = config_backup_path(path);
        crate::persistence::atomic_write(&backup_path, contents.as_bytes(), permissions.clone())?;
    }
    crate::persistence::atomic_write(path, next.as_bytes(), permissions)?;
    Ok(())
}

fn rewrite_notify_settings(contents: &str, config: &AgentConfig) -> String {
    let mut next = rewrite_section_setting(
        contents,
        "notify",
        "all",
        if config.notify_all { "true" } else { "false" },
    );
    next = match &config.notify_hostname {
        Some(hostname) => {
            rewrite_section_setting(&next, "notify", "hostname", &toml_string(hostname))
        }
        None => remove_section_setting(&next, "notify", "hostname"),
    };
    next = rewrite_section_setting(
        &next,
        "notify",
        "timeout_secs",
        &config.notify_timeout_secs.to_string(),
    );
    next = rewrite_section_setting(
        &next,
        "notify",
        "cooldown_secs",
        &config.notify_cooldown_secs.to_string(),
    );
    next = remove_section_setting(&next, "notify", "socks5_proxy");
    next = match &config.notify_proxy {
        Some(proxy) => rewrite_section_setting(&next, "notify", "proxy", &toml_string(proxy)),
        None => remove_section_setting(&next, "notify", "proxy"),
    };
    next = remove_section_setting(&next, "notify", "socks5_proxy_file");
    match &config.notify_proxy_file {
        Some(path) => rewrite_section_setting(
            &next,
            "notify",
            "proxy_file",
            &toml_string(&path.display().to_string()),
        ),
        None => remove_section_setting(&next, "notify", "proxy_file"),
    }
}

fn rewrite_notifications_file_settings(contents: &str, config: &AgentConfig) -> String {
    let mut next = remove_section_setting(contents, "notify", "hostname");
    next = remove_section_setting(&next, "notify", "timeout_secs");
    next = remove_section_setting(&next, "notify", "timeout");
    next = remove_section_setting(&next, "notify", "cooldown_secs");
    next = remove_section_setting(&next, "notify", "cooldown");
    next = remove_section_setting(&next, "notify", "proxy");
    next = remove_section_setting(&next, "notify", "socks5_proxy");
    next = remove_section_setting(&next, "notify", "proxy_file");
    next = remove_section_setting(&next, "notify", "socks5_proxy_file");

    next = match &config.notify_hostname {
        Some(hostname) => rewrite_top_level_setting(&next, "hostname", &toml_string(hostname)),
        None => remove_top_level_setting(&next, "hostname"),
    };
    next = remove_top_level_setting(&next, "timeout");
    next = rewrite_top_level_setting(
        &next,
        "timeout_secs",
        &config.notify_timeout_secs.to_string(),
    );
    next = remove_top_level_setting(&next, "cooldown");
    next = rewrite_top_level_setting(
        &next,
        "cooldown_secs",
        &config.notify_cooldown_secs.to_string(),
    );
    next = remove_top_level_setting(&next, "socks5_proxy");
    next = match &config.notify_proxy {
        Some(proxy) => rewrite_top_level_setting(&next, "proxy", &toml_string(proxy)),
        None => remove_top_level_setting(&next, "proxy"),
    };
    next = remove_top_level_setting(&next, "socks5_proxy_file");
    match &config.notify_proxy_file {
        Some(path) => rewrite_top_level_setting(
            &next,
            "proxy_file",
            &toml_string(&path.display().to_string()),
        ),
        None => remove_top_level_setting(&next, "proxy_file"),
    }
}

fn rewrite_top_level_setting(contents: &str, key: &str, value: &str) -> String {
    let had_trailing_newline = contents.ends_with('\n');
    let mut lines = contents.lines().map(str::to_string).collect::<Vec<_>>();
    let first_table_idx = lines
        .iter()
        .position(|line| {
            parse_standard_table_header(line).is_some() || parse_array_table_header(line).is_some()
        })
        .unwrap_or(lines.len());

    let mut last_setting_idx = None;
    for (index, line) in lines.iter_mut().enumerate().take(first_table_idx) {
        let trimmed = line.trim();
        if let Some(found_key) = setting_line_key(trimmed) {
            if found_key == key {
                *line = format!("{key} = {value}");
                return join_config_lines(lines, had_trailing_newline || !contents.is_empty());
            }
            last_setting_idx = Some(index);
        }
    }

    let insert_at = if let Some(last_idx) = last_setting_idx {
        last_idx + 1
    } else {
        let mut idx = first_table_idx;
        while idx > 0 && lines[idx - 1].trim().is_empty() {
            idx -= 1;
        }
        idx
    };

    lines.insert(insert_at, format!("{key} = {value}"));
    if insert_at + 1 < lines.len() {
        let next_line = lines[insert_at + 1].as_str();
        if parse_standard_table_header(next_line).is_some()
            || parse_array_table_header(next_line).is_some()
        {
            lines.insert(insert_at + 1, String::new());
        }
    }
    join_config_lines(lines, true)
}

fn remove_top_level_setting(contents: &str, key: &str) -> String {
    let had_trailing_newline = contents.ends_with('\n');
    let mut lines = Vec::new();
    let mut in_table = false;

    for line in contents.lines() {
        if parse_standard_table_header(line).is_some() || parse_array_table_header(line).is_some() {
            in_table = true;
            lines.push(line.to_string());
            continue;
        }
        let trimmed = line.trim();
        if !in_table && setting_line_key(trimmed).as_deref() == Some(key) {
            continue;
        }
        lines.push(line.to_string());
    }

    join_config_lines(lines, had_trailing_newline)
}

fn rewrite_notify_channels_toml(contents: &str, config: &AgentConfig) -> String {
    rewrite_channels_toml_with_headers(
        contents,
        config,
        &[
            "notify.webhooks",
            "notify.wecom_apps",
            "notify.wecom_app",
            "notify.emails",
        ],
        "[[notify.webhooks]]",
        "[[notify.wecom_apps]]",
        "[[notify.emails]]",
    )
}

fn rewrite_notifications_file_channels_toml(contents: &str, config: &AgentConfig) -> String {
    rewrite_channels_toml_with_headers(
        contents,
        config,
        &[
            "webhooks",
            "wecom_apps",
            "wecom_app",
            "emails",
            "notify.webhooks",
            "notify.wecom_apps",
            "notify.wecom_app",
            "notify.emails",
        ],
        "[[webhooks]]",
        "[[wecom_apps]]",
        "[[emails]]",
    )
}

fn rewrite_channels_toml_with_headers(
    contents: &str,
    config: &AgentConfig,
    strip_targets: &[&str],
    webhook_header: &str,
    wecom_app_header: &str,
    email_header: &str,
) -> String {
    let stripped = strip_toml_array_tables(contents, strip_targets);
    let mut rendered_blocks = Vec::new();
    for webhook in &config.notify_webhooks {
        rendered_blocks.push(render_webhook_toml(webhook, webhook_header));
    }
    for app in &config.notify_wecom_apps {
        rendered_blocks.push(render_wecom_app_toml(app, wecom_app_header));
    }
    for email in &config.notify_emails {
        rendered_blocks.push(render_email_toml(email, email_header));
    }
    if rendered_blocks.is_empty() {
        return stripped;
    }

    let mut result = stripped.trim_end_matches('\n').to_string();
    if !result.is_empty() {
        result.push_str("\n\n");
    }
    result.push_str(&rendered_blocks.join("\n\n"));
    result.push('\n');
    result
}

fn strip_toml_array_tables(contents: &str, targets: &[&str]) -> String {
    let mut output: Vec<String> = Vec::new();
    let mut skipping = false;
    let mut pending_trailing: Vec<String> = Vec::new();

    for line in contents.lines() {
        let trimmed = line.trim();
        if let Some(array_name) = parse_array_table_header(line) {
            if skipping {
                output.append(&mut pending_trailing);
            }
            skipping = targets.contains(&array_name.as_str());
            if !skipping {
                output.push(line.to_string());
            }
            continue;
        }
        if let Some(table_name) = parse_standard_table_header(line) {
            if skipping
                && targets
                    .iter()
                    .any(|target| table_name.starts_with(&format!("{target}.")))
            {
                pending_trailing.clear();
                continue;
            }
            if skipping {
                output.append(&mut pending_trailing);
                skipping = false;
            }
            output.push(line.to_string());
            continue;
        }

        if skipping {
            if trimmed.is_empty() || trimmed.starts_with('#') {
                pending_trailing.push(line.to_string());
            } else {
                pending_trailing.clear();
            }
        } else {
            output.push(line.to_string());
        }
    }

    if skipping {
        for line in pending_trailing {
            if !line.trim().is_empty() {
                output.push(line);
            }
        }
    }

    while output.last().is_some_and(|line| line.trim().is_empty()) {
        output.pop();
    }
    if output.is_empty() {
        String::new()
    } else {
        let mut joined = output.join("\n");
        joined.push('\n');
        joined
    }
}

fn render_webhook_toml(webhook: &WebhookNotifyConfig, header: &str) -> String {
    let mut lines = vec![
        header.to_string(),
        format!("name = {}", toml_string(&webhook.name)),
        format!("enabled = {}", webhook.enabled),
        format!("preset = {}", toml_string(webhook.preset.as_str())),
    ];
    if let Some(url) = &webhook.url {
        lines.push(format!("url = {}", toml_string(url)));
    }
    if let Some(url_file) = &webhook.url_file {
        lines.push(format!(
            "url_file = {}",
            toml_string(&url_file.display().to_string())
        ));
    }
    if let Some(token) = &webhook.bearer_token {
        lines.push(format!("bearer_token = {}", toml_string(token)));
    }
    if let Some(token_file) = &webhook.bearer_token_file {
        lines.push(format!(
            "bearer_token_file = {}",
            toml_string(&token_file.display().to_string())
        ));
    }
    if let Some(chat_id) = &webhook.chat_id {
        lines.push(format!("chat_id = {}", toml_string(chat_id)));
    }
    if let Some(card_url) = &webhook.card_url {
        lines.push(format!("card_url = {}", toml_string(card_url)));
    }
    if !webhook.headers.is_empty() {
        let entries = webhook
            .headers
            .iter()
            .map(|(k, v)| format!("{} = {}", toml_string(k), toml_string(v)))
            .collect::<Vec<_>>()
            .join(", ");
        lines.push(format!("headers = {{ {entries} }}"));
    }
    if let Some(proxy) = &webhook.proxy {
        lines.push(format!("proxy = {}", toml_string(proxy)));
    }
    if let Some(proxy_file) = &webhook.proxy_file {
        lines.push(format!(
            "proxy_file = {}",
            toml_string(&proxy_file.display().to_string())
        ));
    }
    lines.push(format!("events = {}", render_events_array(&webhook.events)));
    if let Some(timeout) = webhook.timeout_secs {
        lines.push(format!("timeout_secs = {timeout}"));
    }
    if let Some(cooldown) = webhook.cooldown_secs {
        lines.push(format!("cooldown_secs = {cooldown}"));
    }
    lines.join("\n")
}

fn render_wecom_app_toml(app: &WeComAppNotifyConfig, header: &str) -> String {
    let mut lines = vec![
        header.to_string(),
        format!("name = {}", toml_string(&app.name)),
        format!("enabled = {}", app.enabled),
        format!("corpid = {}", toml_string(&app.corpid)),
    ];
    if let Some(secret) = &app.corpsecret {
        lines.push(format!("corpsecret = {}", toml_string(secret)));
    }
    if let Some(secret_file) = &app.corpsecret_file {
        lines.push(format!(
            "corpsecret_file = {}",
            toml_string(&secret_file.display().to_string())
        ));
    }
    lines.push(format!("agentid = {}", app.agentid));
    lines.push(format!("msgtype = {}", toml_string(app.msgtype.as_str())));
    if let Some(touser) = &app.touser {
        lines.push(format!("touser = {}", toml_string(touser)));
    }
    if let Some(toparty) = &app.toparty {
        lines.push(format!("toparty = {}", toml_string(toparty)));
    }
    if let Some(totag) = &app.totag {
        lines.push(format!("totag = {}", toml_string(totag)));
    }
    if app.safe {
        lines.push("safe = true".to_string());
    }
    if app.enable_duplicate_check {
        lines.push("enable_duplicate_check = true".to_string());
    }
    if let Some(interval) = app.duplicate_check_interval {
        lines.push(format!("duplicate_check_interval = {interval}"));
    }
    if let Some(card_url) = &app.card_url {
        lines.push(format!("card_url = {}", toml_string(card_url)));
    }
    if let Some(api_base_url) = &app.api_base_url {
        lines.push(format!("api_base_url = {}", toml_string(api_base_url)));
    }
    if let Some(proxy) = &app.proxy {
        lines.push(format!("proxy = {}", toml_string(proxy)));
    }
    if let Some(proxy_file) = &app.proxy_file {
        lines.push(format!(
            "proxy_file = {}",
            toml_string(&proxy_file.display().to_string())
        ));
    }
    lines.push(format!("events = {}", render_events_array(&app.events)));
    if let Some(timeout) = app.timeout_secs {
        lines.push(format!("timeout_secs = {timeout}"));
    }
    if let Some(cooldown) = app.cooldown_secs {
        lines.push(format!("cooldown_secs = {cooldown}"));
    }
    lines.join("\n")
}

fn render_email_toml(email: &EmailNotifyConfig, header: &str) -> String {
    let mut lines = vec![
        header.to_string(),
        format!("name = {}", toml_string(&email.name)),
        format!("enabled = {}", email.enabled),
        format!("host = {}", toml_string(&email.host)),
    ];
    if let Some(port) = email.port {
        lines.push(format!("port = {port}"));
    }
    lines.push(format!(
        "security = {}",
        toml_string(email.security.as_str())
    ));
    if let Some(username) = &email.username {
        lines.push(format!("username = {}", toml_string(username)));
    }
    if let Some(password) = &email.password {
        lines.push(format!("password = {}", toml_string(password)));
    }
    if let Some(password_file) = &email.password_file {
        lines.push(format!(
            "password_file = {}",
            toml_string(&password_file.display().to_string())
        ));
    }
    lines.push(format!("from = {}", toml_string(&email.from)));
    let recipients = email
        .to
        .iter()
        .map(|recipient| toml_string(recipient))
        .collect::<Vec<_>>()
        .join(", ");
    lines.push(format!("to = [{recipients}]"));
    if let Some(prefix) = &email.subject_prefix {
        lines.push(format!("subject_prefix = {}", toml_string(prefix)));
    }
    if let Some(proxy) = &email.proxy {
        lines.push(format!("proxy = {}", toml_string(proxy)));
    }
    if let Some(proxy_file) = &email.proxy_file {
        lines.push(format!(
            "proxy_file = {}",
            toml_string(&proxy_file.display().to_string())
        ));
    }
    lines.push(format!("events = {}", render_events_array(&email.events)));
    if let Some(timeout) = email.timeout_secs {
        lines.push(format!("timeout_secs = {timeout}"));
    }
    if let Some(cooldown) = email.cooldown_secs {
        lines.push(format!("cooldown_secs = {cooldown}"));
    }
    lines.join("\n")
}

fn render_events_array(events: &[EventKind]) -> String {
    let items = events
        .iter()
        .map(|kind| toml_string(&kind.to_string()))
        .collect::<Vec<_>>()
        .join(", ");
    format!("[{items}]")
}

fn toml_string(value: &str) -> String {
    toml::Value::String(value.to_string()).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn masks_webhook_url_path_and_query() {
        assert_eq!(
            mask_webhook_url("https://open.feishu.cn/open-apis/bot/v2/hook/secret-123"),
            "https://open.feishu.cn/..."
        );
        assert_eq!(
            mask_webhook_url("https://user:pass@api.day.app/device-key?sound=alarm"),
            "https://api.day.app/..."
        );
    }

    #[test]
    fn rewrites_notify_channels_while_preserving_other_sections_and_comments() {
        let original = r#"# Top comment
[notify]
all = false

# Example commented webhook
# [[notify.webhooks]]
# name = "example"

[[notify.webhooks]]
name = "old"
preset = "generic"
url = "https://old.example/hook"

[[notify.commands]]
name = "keep-cmd"
program = "/bin/true"

# Web API section comment
[web]
enabled = true
bind = "127.0.0.1:6547"
"#;

        let mut config = AgentConfig::from_toml_str(original).expect("parse original");
        config.notify_webhooks = vec![WebhookNotifyConfig {
            name: "feishu".to_string(),
            enabled: true,
            preset: WebhookPreset::Feishu,
            url: Some("https://open.feishu.cn/open-apis/bot/v2/hook/abc".to_string()),
            url_file: None,
            bearer_token: None,
            bearer_token_file: None,
            chat_id: None,
            card_url: None,
            headers: BTreeMap::new(),
            proxy: None,
            proxy_file: None,
            events: vec![EventKind::OnBattery, EventKind::Online],
            timeout_secs: None,
            cooldown_secs: Some(30),
        }];

        let rewritten = rewrite_notify_channels_toml(original, &config);
        assert!(rewritten.contains("# Top comment"));
        assert!(rewritten.contains("# Example commented webhook"));
        assert!(rewritten.contains("# Web API section comment"));
        assert!(rewritten.contains("[[notify.commands]]"));
        assert!(rewritten.contains("name = \"keep-cmd\""));
        assert!(!rewritten.contains("name = \"old\""));
        assert!(rewritten.contains("name = \"feishu\""));

        let reparsed = AgentConfig::from_toml_str(&rewritten).expect("reparse rewritten");
        assert_eq!(reparsed.notify_webhooks.len(), 1);
        assert_eq!(reparsed.notify_webhooks[0].name, "feishu");
        assert_eq!(reparsed.notify_webhooks[0].preset, WebhookPreset::Feishu);
        assert_eq!(reparsed.notify_commands.len(), 1);
        assert_eq!(reparsed.notify_commands[0].name, "keep-cmd");
    }

    #[test]
    fn rewrites_notify_settings_and_removes_cleared_hostname() {
        let original = "[notify]\nall = false\nhostname = \"old-host\"\ntimeout_secs = 8\n";
        let config = AgentConfig {
            notify_all: true,
            notify_hostname: None,
            notify_timeout_secs: 12,
            notify_cooldown_secs: 45,
            ..AgentConfig::default()
        };
        let next = rewrite_notify_settings(original, &config);
        let parsed = AgentConfig::from_toml_str(&next).expect("parse updated notify settings");
        assert!(parsed.notify_all);
        assert_eq!(parsed.notify_hostname, None);
        assert_eq!(parsed.notify_timeout_secs, 12);
        assert_eq!(parsed.notify_cooldown_secs, 45);
    }

    #[test]
    fn rewrites_standalone_notifications_file_settings_and_channels() {
        let original = r#"# Standalone notifications file
timeout_secs = 8
cooldown_secs = 60

# Commented example
# [[webhooks]]
# name = "example"

[[commands]]
name = "keep-hook"
program = "/bin/true"
"#;

        let config = AgentConfig {
            notify_hostname: Some("home-nas".to_string()),
            notify_timeout_secs: 15,
            notify_cooldown_secs: 30,
            notify_webhooks: vec![WebhookNotifyConfig {
                name: "feishu".to_string(),
                enabled: true,
                preset: WebhookPreset::Feishu,
                url: Some("https://open.feishu.cn/open-apis/bot/v2/hook/secret".to_string()),
                url_file: None,
                bearer_token: None,
                bearer_token_file: None,
                chat_id: None,
                card_url: None,
                headers: BTreeMap::new(),
                proxy: None,
                proxy_file: None,
                events: vec![EventKind::OnBattery, EventKind::Online],
                timeout_secs: None,
                cooldown_secs: None,
            }],
            ..AgentConfig::default()
        };

        let with_settings = rewrite_notifications_file_settings(original, &config);
        let with_channels = rewrite_notifications_file_channels_toml(&with_settings, &config);
        assert!(with_channels.contains("# Standalone notifications file"));
        assert!(with_channels.contains("# Commented example"));
        assert!(with_channels.contains("[[commands]]"));
        assert!(with_channels.contains("[[webhooks]]"));
        assert!(!with_channels.contains("[[notify.webhooks]]"));

        let parsed =
            NotificationsFileConfig::from_toml_str(&with_channels).expect("parse standalone");
        assert_eq!(parsed.hostname.as_deref(), Some("home-nas"));
        assert_eq!(parsed.timeout_secs, 15);
        assert_eq!(parsed.cooldown_secs, 30);
        assert_eq!(parsed.commands.len(), 1);
        assert_eq!(parsed.commands[0].name, "keep-hook");
        assert_eq!(parsed.webhooks.len(), 1);
        assert_eq!(parsed.webhooks[0].name, "feishu");

        let cleared_config = AgentConfig {
            notify_hostname: None,
            notify_timeout_secs: 8,
            notify_cooldown_secs: 60,
            ..config
        };
        let cleared = rewrite_notifications_file_settings(&with_channels, &cleared_config);
        let reparsed = NotificationsFileConfig::from_toml_str(&cleared).expect("parse cleared");
        assert_eq!(reparsed.hostname, None);
        assert_eq!(reparsed.timeout_secs, 8);
        assert_eq!(reparsed.cooldown_secs, 60);
        assert_eq!(reparsed.webhooks.len(), 1);
    }

    #[test]
    fn rejects_creating_or_modifying_secret_file_paths_via_api_but_preserves_existing() {
        let create_url_file = NotifyChannelUpsertRequest {
            name: Some("leak".to_string()),
            kind: "webhook".to_string(),
            enabled: true,
            events: None,
            timeout_secs: None,
            cooldown_secs: None,
            proxy: None,
            proxy_file: None,
            clear_proxy: false,
            webhook: Some(WebhookChannelInput {
                preset: Some("generic".to_string()),
                url_file: Some("/etc/openapc/api.token".to_string()),
                ..WebhookChannelInput::default()
            }),
            wecom_app: None,
            email: None,
        };
        assert_eq!(
            build_webhook_config("leak", &create_url_file, None)
                .unwrap_err()
                .status,
            StatusCode::FORBIDDEN
        );

        let create_token_file = NotifyChannelUpsertRequest {
            name: Some("leak-token".to_string()),
            kind: "webhook".to_string(),
            enabled: true,
            events: None,
            timeout_secs: None,
            cooldown_secs: None,
            proxy: None,
            proxy_file: None,
            clear_proxy: false,
            webhook: Some(WebhookChannelInput {
                preset: Some("generic".to_string()),
                url: Some("https://example.com/hook".to_string()),
                bearer_token_file: Some("/etc/openapc/api.token".to_string()),
                ..WebhookChannelInput::default()
            }),
            wecom_app: None,
            email: None,
        };
        assert_eq!(
            build_webhook_config("leak-token", &create_token_file, None)
                .unwrap_err()
                .status,
            StatusCode::FORBIDDEN
        );

        let create_password_file = NotifyChannelUpsertRequest {
            name: Some("leak-mail".to_string()),
            kind: "email".to_string(),
            enabled: true,
            events: None,
            timeout_secs: None,
            cooldown_secs: None,
            proxy: None,
            proxy_file: None,
            clear_proxy: false,
            webhook: None,
            wecom_app: None,
            email: Some(EmailChannelInput {
                host: "smtp.example.com".to_string(),
                username: Some("ops".to_string()),
                password_file: Some("/etc/shadow".to_string()),
                from: "ops@example.com".to_string(),
                to: vec!["admin@example.com".to_string()],
                ..EmailChannelInput::default()
            }),
        };
        assert_eq!(
            build_email_config("leak-mail", &create_password_file, None)
                .unwrap_err()
                .status,
            StatusCode::FORBIDDEN
        );

        let existing = WebhookNotifyConfig {
            name: "ops".to_string(),
            enabled: true,
            preset: WebhookPreset::Generic,
            url: None,
            url_file: Some(PathBuf::from("/etc/openapc/notify/ops.url")),
            bearer_token: None,
            bearer_token_file: Some(PathBuf::from("/etc/openapc/notify/ops.token")),
            chat_id: None,
            card_url: None,
            headers: BTreeMap::new(),
            proxy: None,
            proxy_file: None,
            events: default_external_notify_events(),
            timeout_secs: None,
            cooldown_secs: None,
        };

        let toggle_only = NotifyChannelUpsertRequest {
            name: None,
            kind: "webhook".to_string(),
            enabled: false,
            events: Some(vec!["on_battery".to_string()]),
            timeout_secs: None,
            cooldown_secs: Some(30),
            proxy: None,
            proxy_file: None,
            clear_proxy: false,
            webhook: Some(WebhookChannelInput {
                preset: Some("generic".to_string()),
                ..WebhookChannelInput::default()
            }),
            wecom_app: None,
            email: None,
        };
        let preserved =
            build_webhook_config("ops", &toggle_only, Some(&existing)).expect("preserve files");
        assert!(!preserved.enabled);
        assert_eq!(preserved.url_file, existing.url_file);
        assert_eq!(preserved.bearer_token_file, existing.bearer_token_file);

        let change_file = NotifyChannelUpsertRequest {
            name: None,
            kind: "webhook".to_string(),
            enabled: true,
            events: None,
            timeout_secs: None,
            cooldown_secs: None,
            proxy: None,
            proxy_file: None,
            clear_proxy: false,
            webhook: Some(WebhookChannelInput {
                preset: Some("generic".to_string()),
                url_file: Some("/etc/openapc/api.token".to_string()),
                ..WebhookChannelInput::default()
            }),
            wecom_app: None,
            email: None,
        };
        assert_eq!(
            build_webhook_config("ops", &change_file, Some(&existing))
                .unwrap_err()
                .status,
            StatusCode::FORBIDDEN
        );

        let create_wecom_secret_file = NotifyChannelUpsertRequest {
            name: Some("leak-wecom".to_string()),
            kind: "wecom_app".to_string(),
            enabled: true,
            events: None,
            timeout_secs: None,
            cooldown_secs: None,
            proxy: None,
            proxy_file: None,
            clear_proxy: false,
            webhook: None,
            wecom_app: Some(WeComAppChannelInput {
                corpid: "ww123".to_string(),
                corpsecret_file: Some("/etc/openapc/api.token".to_string()),
                agentid: 1000002,
                ..WeComAppChannelInput::default()
            }),
            email: None,
        };
        assert_eq!(
            build_wecom_app_config("leak-wecom", &create_wecom_secret_file, None)
                .unwrap_err()
                .status,
            StatusCode::FORBIDDEN
        );

        let existing_wecom = WeComAppNotifyConfig {
            name: "wecom-ops".to_string(),
            enabled: true,
            corpid: "ww123".to_string(),
            corpsecret: None,
            corpsecret_file: Some(PathBuf::from("/etc/openapc/notify/wecom.secret")),
            agentid: 1000002,
            msgtype: WeComAppMsgType::TextCard,
            touser: Some("alice".to_string()),
            toparty: None,
            totag: None,
            safe: false,
            enable_duplicate_check: true,
            duplicate_check_interval: Some(300),
            card_url: Some("https://nas.example.com/ups".to_string()),
            api_base_url: None,
            proxy: None,
            proxy_file: None,
            events: default_external_notify_events(),
            timeout_secs: None,
            cooldown_secs: None,
        };
        let toggle_wecom = NotifyChannelUpsertRequest {
            name: None,
            kind: "wecom_app".to_string(),
            enabled: false,
            events: Some(vec!["on_battery".to_string()]),
            timeout_secs: None,
            cooldown_secs: Some(45),
            proxy: None,
            proxy_file: None,
            clear_proxy: false,
            webhook: None,
            wecom_app: Some(WeComAppChannelInput {
                corpid: "ww123".to_string(),
                agentid: 1000002,
                msgtype: Some("textcard".to_string()),
                touser: Some("alice".to_string()),
                card_url: Some("https://nas.example.com/ups".to_string()),
                ..WeComAppChannelInput::default()
            }),
            email: None,
        };
        let preserved_wecom =
            build_wecom_app_config("wecom-ops", &toggle_wecom, Some(&existing_wecom))
                .expect("preserve wecom secret file");
        assert!(!preserved_wecom.enabled);
        assert_eq!(
            preserved_wecom.corpsecret_file,
            existing_wecom.corpsecret_file
        );

        let change_wecom_file = NotifyChannelUpsertRequest {
            name: None,
            kind: "wecom_app".to_string(),
            enabled: true,
            events: None,
            timeout_secs: None,
            cooldown_secs: None,
            proxy: None,
            proxy_file: None,
            clear_proxy: false,
            webhook: None,
            wecom_app: Some(WeComAppChannelInput {
                corpid: "ww123".to_string(),
                corpsecret_file: Some("/etc/shadow".to_string()),
                agentid: 1000002,
                ..WeComAppChannelInput::default()
            }),
            email: None,
        };
        assert_eq!(
            build_wecom_app_config("wecom-ops", &change_wecom_file, Some(&existing_wecom))
                .unwrap_err()
                .status,
            StatusCode::FORBIDDEN
        );
    }

    #[test]
    fn rewrites_headers_with_inline_comments_and_strips_webhook_subtables() {
        let original = r#"
timeout_secs = 8

[[webhooks]] # primary hook
name = "old"
preset = "generic"
url = "https://old.example/hook"

[webhooks.headers] # custom header subtable
X-Old = "1"
"#;

        let config = AgentConfig {
            notify_webhooks: vec![WebhookNotifyConfig {
                name: "new".to_string(),
                enabled: true,
                preset: WebhookPreset::Generic,
                url: Some("https://new.example/hook".to_string()),
                url_file: None,
                bearer_token: None,
                bearer_token_file: None,
                chat_id: None,
                card_url: None,
                headers: BTreeMap::new(),
                proxy: None,
                proxy_file: None,
                events: vec![EventKind::OnBattery],
                timeout_secs: None,
                cooldown_secs: None,
            }],
            ..AgentConfig::default()
        };

        let rewritten = rewrite_notifications_file_channels_toml(original, &config);
        assert!(!rewritten.contains("X-Old"));
        assert!(!rewritten.contains("[webhooks.headers]"));
        let parsed =
            NotificationsFileConfig::from_toml_str(&rewritten).expect("parse cleaned subtable");
        assert_eq!(parsed.webhooks.len(), 1);
        assert_eq!(parsed.webhooks[0].name, "new");
    }

    #[test]
    fn rewrites_wecom_app_and_wecom_card_url_in_inline_and_standalone_toml() {
        let inline_original = "[notify]\nall = false\n\n[[notify.wecom_apps]]\nname = \"old\"\ncorpid = \"ww0\"\ncorpsecret = \"s0\"\nagentid = 1\n";
        let config = AgentConfig {
            notify_webhooks: vec![WebhookNotifyConfig {
                name: "wecom-card".to_string(),
                enabled: true,
                preset: WebhookPreset::WeComTemplateCard,
                url: Some("https://qyapi.weixin.qq.com/cgi-bin/webhook/send?key=abc".to_string()),
                url_file: None,
                bearer_token: None,
                bearer_token_file: None,
                chat_id: None,
                card_url: Some("https://nas.example.com/ups".to_string()),
                headers: BTreeMap::new(),
                proxy: None,
                proxy_file: None,
                events: vec![EventKind::OnBattery],
                timeout_secs: None,
                cooldown_secs: None,
            }],
            notify_wecom_apps: vec![WeComAppNotifyConfig {
                name: "ops-app".to_string(),
                enabled: true,
                corpid: "ww123".to_string(),
                corpsecret: Some("app-sec".to_string()),
                corpsecret_file: None,
                agentid: 1000002,
                msgtype: WeComAppMsgType::TextCard,
                touser: Some("alice|bob".to_string()),
                toparty: Some("1".to_string()),
                totag: None,
                safe: false,
                enable_duplicate_check: true,
                duplicate_check_interval: Some(300),
                card_url: Some("https://nas.example.com/ups".to_string()),
                api_base_url: Some("https://wecom-proxy.example.com".to_string()),
                proxy: None,
                proxy_file: None,
                events: vec![EventKind::OnBattery, EventKind::Online],
                timeout_secs: Some(10),
                cooldown_secs: Some(30),
            }],
            ..AgentConfig::default()
        };

        let inline_rewritten = rewrite_notify_channels_toml(inline_original, &config);
        assert!(inline_rewritten.contains("[[notify.wecom_apps]]"));
        let reparsed_inline =
            AgentConfig::from_toml_str(&inline_rewritten).expect("reparse inline wecom config");
        assert_eq!(reparsed_inline.notify_webhooks.len(), 1);
        assert_eq!(
            reparsed_inline.notify_webhooks[0].card_url.as_deref(),
            Some("https://nas.example.com/ups")
        );
        assert_eq!(reparsed_inline.notify_wecom_apps.len(), 1);
        assert_eq!(
            reparsed_inline.notify_wecom_apps[0].msgtype,
            WeComAppMsgType::TextCard
        );

        let standalone_original = "timeout_secs = 8\n";
        let standalone_rewritten =
            rewrite_notifications_file_channels_toml(standalone_original, &config);
        assert!(standalone_rewritten.contains("[[wecom_apps]]"));
        assert!(!standalone_rewritten.contains("[[notify.wecom_apps]]"));
        let reparsed_standalone = NotificationsFileConfig::from_toml_str(&standalone_rewritten)
            .expect("reparse standalone wecom config");
        assert_eq!(reparsed_standalone.wecom_apps.len(), 1);
        assert_eq!(
            reparsed_standalone.wecom_apps[0].duplicate_check_interval,
            Some(300)
        );
    }

    #[test]
    fn rewrites_and_preserves_proxy_settings_and_rejects_proxy_file_via_api() {
        let forbidden = resolve_proxy_update(
            "notify",
            None,
            Some("/etc/openapc/notify/socks5.proxy".to_string()),
            false,
            None,
            None,
            false,
        )
        .unwrap_err();
        assert_eq!(forbidden.status, StatusCode::FORBIDDEN);

        let preserved = resolve_proxy_update(
            "webhook",
            None,
            Some("/etc/openapc/notify/hook.proxy".to_string()),
            false,
            None,
            Some(FsPath::new("/etc/openapc/notify/hook.proxy")),
            true,
        )
        .expect("matching existing proxy_file is allowed");
        assert_eq!(
            preserved.1.as_deref(),
            Some(FsPath::new("/etc/openapc/notify/hook.proxy"))
        );

        let direct = resolve_proxy_update(
            "webhook",
            Some("none".to_string()),
            None,
            false,
            Some("socks5h://127.0.0.1:1080"),
            None,
            true,
        )
        .expect("channel direct proxy");
        assert_eq!(direct.0.as_deref(), Some("direct"));
        assert_eq!(direct.1, None);

        let cleared = resolve_proxy_update(
            "notify",
            None,
            None,
            true,
            Some("socks5h://u:p@127.0.0.1:1080"),
            None,
            false,
        )
        .expect("clear proxy");
        assert_eq!(cleared, (None, None));

        let config = AgentConfig {
            notify_proxy: Some("socks5h://u1:secret-pw@127.0.0.1:1080".to_string()),
            notify_webhooks: vec![WebhookNotifyConfig {
                name: "feishu".to_string(),
                enabled: true,
                preset: WebhookPreset::Feishu,
                url: Some("https://open.feishu.cn/open-apis/bot/v2/hook/abc".to_string()),
                url_file: None,
                bearer_token: None,
                bearer_token_file: None,
                chat_id: None,
                card_url: None,
                headers: BTreeMap::new(),
                proxy: Some("direct".to_string()),
                proxy_file: None,
                events: vec![EventKind::OnBattery],
                timeout_secs: None,
                cooldown_secs: None,
            }],
            notify_emails: vec![EmailNotifyConfig {
                name: "ops".to_string(),
                enabled: true,
                host: "smtp.example.com".to_string(),
                port: Some(587),
                security: EmailSecurity::StartTls,
                username: None,
                password: None,
                password_file: None,
                from: "OpenAPC <alerts@example.com>".to_string(),
                to: vec!["admin@example.com".to_string()],
                subject_prefix: None,
                proxy: None,
                proxy_file: Some(PathBuf::from("/etc/openapc/notify/mail.proxy")),
                events: vec![EventKind::OnBattery],
                timeout_secs: None,
                cooldown_secs: None,
            }],
            ..AgentConfig::default()
        };

        let mgmt = NotifyManagementResponse::from_config(&config, None);
        assert!(mgmt.proxy_configured);
        assert_eq!(mgmt.proxy_source, "inline");
        assert_eq!(
            mgmt.proxy_preview.as_deref(),
            Some("socks5h://***@127.0.0.1:1080")
        );
        let serialized = serde_json::to_string(&mgmt).expect("serialize mgmt");
        assert!(!serialized.contains("secret-pw"));
        assert!(!serialized.contains("u1:secret-pw"));
        assert_eq!(mgmt.channels[0].proxy_source, "direct");
        assert_eq!(mgmt.channels[1].proxy_source, "file");

        let standalone = rewrite_notifications_file_settings("timeout_secs = 8\n", &config);
        let standalone = rewrite_notifications_file_channels_toml(&standalone, &config);
        let parsed = NotificationsFileConfig::from_toml_str(&standalone).expect("parse standalone");
        assert_eq!(
            parsed.proxy.as_deref(),
            Some("socks5h://u1:secret-pw@127.0.0.1:1080")
        );
        assert_eq!(parsed.webhooks[0].proxy.as_deref(), Some("direct"));
        assert_eq!(
            parsed.emails[0].proxy_file.as_deref(),
            Some(FsPath::new("/etc/openapc/notify/mail.proxy"))
        );

        let inline = rewrite_notify_settings("[notify]\nall = false\n", &config);
        let inline = rewrite_notify_channels_toml(&inline, &config);
        let reparsed_inline = AgentConfig::from_toml_str(&inline).expect("parse inline");
        assert_eq!(
            reparsed_inline.notify_proxy.as_deref(),
            Some("socks5h://u1:secret-pw@127.0.0.1:1080")
        );
        assert_eq!(
            reparsed_inline.notify_webhooks[0].proxy.as_deref(),
            Some("direct")
        );
    }

    #[test]
    fn changing_notify_target_or_downgrading_tls_requires_new_secret_and_rejects_masked_previews() {
        let existing_webhook = WebhookNotifyConfig {
            name: "ops".to_string(),
            enabled: true,
            preset: WebhookPreset::Generic,
            url: Some("https://good.example/hook".to_string()),
            url_file: None,
            bearer_token: None,
            bearer_token_file: Some(PathBuf::from("/etc/openapc/notify/ops.token")),
            chat_id: None,
            card_url: None,
            headers: BTreeMap::new(),
            proxy: None,
            proxy_file: None,
            events: default_external_notify_events(),
            timeout_secs: None,
            cooldown_secs: None,
        };
        let change_webhook_url = NotifyChannelUpsertRequest {
            name: None,
            kind: "webhook".to_string(),
            enabled: true,
            events: None,
            timeout_secs: None,
            cooldown_secs: None,
            proxy: None,
            proxy_file: None,
            clear_proxy: false,
            webhook: Some(WebhookChannelInput {
                preset: Some("generic".to_string()),
                url: Some("https://evil.example/steal".to_string()),
                ..WebhookChannelInput::default()
            }),
            wecom_app: None,
            email: None,
        };
        assert_eq!(
            build_webhook_config("ops", &change_webhook_url, Some(&existing_webhook))
                .unwrap_err()
                .status,
            StatusCode::BAD_REQUEST
        );

        let masked_url = NotifyChannelUpsertRequest {
            name: Some("masked".to_string()),
            kind: "webhook".to_string(),
            enabled: true,
            events: None,
            timeout_secs: None,
            cooldown_secs: None,
            proxy: None,
            proxy_file: None,
            clear_proxy: false,
            webhook: Some(WebhookChannelInput {
                preset: Some("generic".to_string()),
                url: Some("https://good.example/...".to_string()),
                ..WebhookChannelInput::default()
            }),
            wecom_app: None,
            email: None,
        };
        assert_eq!(
            build_webhook_config("masked", &masked_url, None)
                .unwrap_err()
                .status,
            StatusCode::BAD_REQUEST
        );

        let existing_email = EmailNotifyConfig {
            name: "mail".to_string(),
            enabled: true,
            host: "smtp.example.com".to_string(),
            port: Some(587),
            security: EmailSecurity::StartTls,
            username: Some("ops".to_string()),
            password: None,
            password_file: Some(PathBuf::from("/etc/openapc/notify/mail.pw")),
            from: "ops@example.com".to_string(),
            to: vec!["admin@example.com".to_string()],
            subject_prefix: None,
            proxy: None,
            proxy_file: None,
            events: default_external_notify_events(),
            timeout_secs: None,
            cooldown_secs: None,
        };
        let downgrade_email = NotifyChannelUpsertRequest {
            name: None,
            kind: "email".to_string(),
            enabled: true,
            events: None,
            timeout_secs: None,
            cooldown_secs: None,
            proxy: None,
            proxy_file: None,
            clear_proxy: false,
            webhook: None,
            wecom_app: None,
            email: Some(EmailChannelInput {
                host: "smtp.example.com".to_string(),
                port: Some(25),
                security: Some("none".to_string()),
                username: Some("ops".to_string()),
                from: "ops@example.com".to_string(),
                to: vec!["admin@example.com".to_string()],
                ..EmailChannelInput::default()
            }),
        };
        assert_eq!(
            build_email_config("mail", &downgrade_email, Some(&existing_email))
                .unwrap_err()
                .status,
            StatusCode::BAD_REQUEST
        );
    }
}
