use std::collections::{BTreeMap, HashSet};
use std::path::PathBuf;

use crate::events::EventKind;
use crate::{app_error, AppResult};

use super::AgentConfig;

pub const DEFAULT_NOTIFY_TIMEOUT_SECS: u64 = 8;
pub const DEFAULT_NOTIFY_COOLDOWN_SECS: u64 = 60;

pub fn default_external_notify_events() -> Vec<EventKind> {
    vec![
        EventKind::Online,
        EventKind::OnBattery,
        EventKind::LowBattery,
        EventKind::RuntimeLow,
        EventKind::OutputLoadHigh,
        EventKind::CommunicationLost,
        EventKind::ShutdownScheduled,
        EventKind::ShutdownStarted,
    ]
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum WebhookPreset {
    #[default]
    Generic,
    Bark,
    Ntfy,
    Gotify,
    WeCom,
    Feishu,
    DingTalk,
    Discord,
    Slack,
    Telegram,
}

impl WebhookPreset {
    pub fn parse(value: &str) -> AppResult<Self> {
        match value.trim().to_ascii_lowercase().replace('-', "_").as_str() {
            "generic" | "json" | "default" => Ok(Self::Generic),
            "bark" => Ok(Self::Bark),
            "ntfy" => Ok(Self::Ntfy),
            "gotify" => Ok(Self::Gotify),
            "wecom" | "wechat_work" | "qywx" => Ok(Self::WeCom),
            "feishu" | "lark" => Ok(Self::Feishu),
            "dingtalk" | "dingding" => Ok(Self::DingTalk),
            "discord" => Ok(Self::Discord),
            "slack" => Ok(Self::Slack),
            "telegram" | "tg" => Ok(Self::Telegram),
            _ => Err(app_error(
                "expected webhook preset generic/bark/ntfy/gotify/wecom/feishu/dingtalk/discord/slack/telegram",
            )),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Generic => "generic",
            Self::Bark => "bark",
            Self::Ntfy => "ntfy",
            Self::Gotify => "gotify",
            Self::WeCom => "wecom",
            Self::Feishu => "feishu",
            Self::DingTalk => "dingtalk",
            Self::Discord => "discord",
            Self::Slack => "slack",
            Self::Telegram => "telegram",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum EmailSecurity {
    #[default]
    StartTls,
    Tls,
    None,
}

impl EmailSecurity {
    pub fn parse(value: &str) -> AppResult<Self> {
        match value.trim().to_ascii_lowercase().replace('-', "_").as_str() {
            "starttls" | "start_tls" => Ok(Self::StartTls),
            "tls" | "smtps" | "ssl" => Ok(Self::Tls),
            "none" | "plain" | "insecure" => Ok(Self::None),
            _ => Err(app_error("expected email security starttls, tls, or none")),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::StartTls => "starttls",
            Self::Tls => "tls",
            Self::None => "none",
        }
    }

    pub fn default_port(self) -> u16 {
        match self {
            Self::StartTls => 587,
            Self::Tls => 465,
            Self::None => 25,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WebhookNotifyConfig {
    pub name: String,
    pub enabled: bool,
    pub preset: WebhookPreset,
    pub url: Option<String>,
    pub url_file: Option<PathBuf>,
    pub bearer_token: Option<String>,
    pub bearer_token_file: Option<PathBuf>,
    pub chat_id: Option<String>,
    pub headers: BTreeMap<String, String>,
    pub events: Vec<EventKind>,
    pub timeout_secs: Option<u64>,
    pub cooldown_secs: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandNotifyConfig {
    pub name: String,
    pub enabled: bool,
    pub program: String,
    pub args: Vec<String>,
    pub events: Vec<EventKind>,
    pub timeout_secs: Option<u64>,
    pub cooldown_secs: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EmailNotifyConfig {
    pub name: String,
    pub enabled: bool,
    pub host: String,
    pub port: Option<u16>,
    pub security: EmailSecurity,
    pub username: Option<String>,
    pub password: Option<String>,
    pub password_file: Option<PathBuf>,
    pub from: String,
    pub to: Vec<String>,
    pub subject_prefix: Option<String>,
    pub events: Vec<EventKind>,
    pub timeout_secs: Option<u64>,
    pub cooldown_secs: Option<u64>,
}

impl EmailNotifyConfig {
    pub fn effective_port(&self) -> u16 {
        self.port.unwrap_or_else(|| self.security.default_port())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotificationsFileConfig {
    pub hostname: Option<String>,
    pub timeout_secs: u64,
    pub cooldown_secs: u64,
    pub webhooks: Vec<WebhookNotifyConfig>,
    pub commands: Vec<CommandNotifyConfig>,
    pub emails: Vec<EmailNotifyConfig>,
}

impl Default for NotificationsFileConfig {
    fn default() -> Self {
        Self {
            hostname: None,
            timeout_secs: DEFAULT_NOTIFY_TIMEOUT_SECS,
            cooldown_secs: DEFAULT_NOTIFY_COOLDOWN_SECS,
            webhooks: Vec::new(),
            commands: Vec::new(),
            emails: Vec::new(),
        }
    }
}

impl NotificationsFileConfig {
    pub fn from_toml_str(contents: &str) -> AppResult<Self> {
        let value = contents
            .parse::<toml::Value>()
            .map_err(|err| app_error(format!("invalid notification TOML config: {err}")))?;
        let table = value
            .as_table()
            .ok_or_else(|| app_error("notification config root must be a TOML table"))?;
        let mut parsed = Self::default();
        apply_notifications_table(&mut parsed, table, true)?;
        parsed.validate()?;
        Ok(parsed)
    }

    pub fn validate(&self) -> AppResult<()> {
        validate_notify_fields(
            self.timeout_secs,
            &self.webhooks,
            &self.commands,
            &self.emails,
        )
    }

    pub fn apply_to(&self, config: &mut AgentConfig) {
        config.notify_hostname = self.hostname.clone();
        config.notify_timeout_secs = self.timeout_secs;
        config.notify_cooldown_secs = self.cooldown_secs;
        config.notify_webhooks = self.webhooks.clone();
        config.notify_commands = self.commands.clone();
        config.notify_emails = self.emails.clone();
    }
}

fn apply_notifications_table(
    target: &mut NotificationsFileConfig,
    table: &toml::map::Map<String, toml::Value>,
    allow_notify_section: bool,
) -> AppResult<()> {
    for (raw_key, value) in table {
        let key = raw_key.trim().to_ascii_lowercase().replace('-', "_");
        match key.as_str() {
            "hostname" => {
                target.hostname = optional_non_empty_string("notifications", &key, value)?;
            }
            "timeout_secs" | "timeout" => {
                target.timeout_secs = expect_u64("notifications", &key, value)?;
            }
            "cooldown_secs" | "cooldown" => {
                target.cooldown_secs = expect_u64("notifications", &key, value)?;
            }
            "webhooks" => {
                let items = value.as_array().ok_or_else(|| {
                    app_error("notifications.webhooks must be an array of tables")
                })?;
                target.webhooks.extend(parse_webhooks_toml(items)?);
            }
            "commands" => {
                let items = value.as_array().ok_or_else(|| {
                    app_error("notifications.commands must be an array of tables")
                })?;
                target.commands.extend(parse_commands_toml(items)?);
            }
            "emails" => {
                let items = value
                    .as_array()
                    .ok_or_else(|| app_error("notifications.emails must be an array of tables"))?;
                target.emails.extend(parse_emails_toml(items)?);
            }
            "notify" if allow_notify_section => {
                let nested = value
                    .as_table()
                    .ok_or_else(|| app_error("notifications.notify must be a table"))?;
                apply_notifications_table(target, nested, false)?;
            }
            "all" => {
                return Err(app_error(
                    "notify.all controls local wall broadcasts and belongs in openapc.toml, not notifications.toml",
                ));
            }
            "config_file" | "file" => {
                return Err(app_error(
                    "notify.config_file belongs in openapc.toml, not notifications.toml",
                ));
            }
            _ => {
                return Err(app_error(format!(
                    "unknown notification config key: {raw_key}"
                )));
            }
        }
    }
    Ok(())
}

pub(super) fn parse_webhooks_toml(items: &[toml::Value]) -> AppResult<Vec<WebhookNotifyConfig>> {
    let mut webhooks = Vec::with_capacity(items.len());
    for (index, item) in items.iter().enumerate() {
        let context = format!("notify.webhooks[{index}]");
        let table = item
            .as_table()
            .ok_or_else(|| app_error(format!("{context} must be a table")))?;
        let mut webhook = WebhookNotifyConfig {
            name: String::new(),
            enabled: true,
            preset: WebhookPreset::Generic,
            url: None,
            url_file: None,
            bearer_token: None,
            bearer_token_file: None,
            chat_id: None,
            headers: BTreeMap::new(),
            events: default_external_notify_events(),
            timeout_secs: None,
            cooldown_secs: None,
        };

        for (raw_key, value) in table {
            let key = raw_key.trim().to_ascii_lowercase().replace('-', "_");
            match key.as_str() {
                "name" => webhook.name = expect_string(&context, &key, value)?,
                "enabled" => webhook.enabled = expect_bool(&context, &key, value)?,
                "preset" | "format" => {
                    webhook.preset = WebhookPreset::parse(&expect_string(&context, &key, value)?)?
                }
                "url" => webhook.url = optional_non_empty_string(&context, &key, value)?,
                "url_file" => {
                    webhook.url_file =
                        optional_non_empty_string(&context, &key, value)?.map(PathBuf::from)
                }
                "bearer_token" | "token" => {
                    webhook.bearer_token = optional_non_empty_string(&context, &key, value)?
                }
                "bearer_token_file" | "token_file" => {
                    webhook.bearer_token_file =
                        optional_non_empty_string(&context, &key, value)?.map(PathBuf::from)
                }
                "chat_id" => webhook.chat_id = optional_non_empty_string(&context, &key, value)?,
                "headers" => {
                    let headers_table = value
                        .as_table()
                        .ok_or_else(|| app_error(format!("{context}.headers must be a table")))?;
                    for (header_name, header_value) in headers_table {
                        let header_str = expect_string(
                            &format!("{context}.headers"),
                            header_name,
                            header_value,
                        )?;
                        webhook.headers.insert(header_name.clone(), header_str);
                    }
                }
                "events" => webhook.events = expect_events(&context, value)?,
                "timeout_secs" | "timeout" => {
                    webhook.timeout_secs = Some(expect_u64(&context, &key, value)?)
                }
                "cooldown_secs" | "cooldown" => {
                    webhook.cooldown_secs = Some(expect_u64(&context, &key, value)?)
                }
                _ => return Err(app_error(format!("unknown setting {context}.{raw_key}"))),
            }
        }

        webhooks.push(webhook);
    }
    Ok(webhooks)
}

pub(super) fn parse_commands_toml(items: &[toml::Value]) -> AppResult<Vec<CommandNotifyConfig>> {
    let mut commands = Vec::with_capacity(items.len());
    for (index, item) in items.iter().enumerate() {
        let context = format!("notify.commands[{index}]");
        let table = item
            .as_table()
            .ok_or_else(|| app_error(format!("{context} must be a table")))?;
        let mut command = CommandNotifyConfig {
            name: String::new(),
            enabled: true,
            program: String::new(),
            args: Vec::new(),
            events: default_external_notify_events(),
            timeout_secs: None,
            cooldown_secs: None,
        };

        for (raw_key, value) in table {
            let key = raw_key.trim().to_ascii_lowercase().replace('-', "_");
            match key.as_str() {
                "name" => command.name = expect_string(&context, &key, value)?,
                "enabled" => command.enabled = expect_bool(&context, &key, value)?,
                "program" | "command" | "path" => {
                    command.program = expect_string(&context, &key, value)?
                }
                "args" => command.args = expect_string_array(&context, &key, value)?,
                "events" => command.events = expect_events(&context, value)?,
                "timeout_secs" | "timeout" => {
                    command.timeout_secs = Some(expect_u64(&context, &key, value)?)
                }
                "cooldown_secs" | "cooldown" => {
                    command.cooldown_secs = Some(expect_u64(&context, &key, value)?)
                }
                _ => return Err(app_error(format!("unknown setting {context}.{raw_key}"))),
            }
        }

        commands.push(command);
    }
    Ok(commands)
}

pub(super) fn parse_emails_toml(items: &[toml::Value]) -> AppResult<Vec<EmailNotifyConfig>> {
    let mut emails = Vec::with_capacity(items.len());
    for (index, item) in items.iter().enumerate() {
        let context = format!("notify.emails[{index}]");
        let table = item
            .as_table()
            .ok_or_else(|| app_error(format!("{context} must be a table")))?;
        let mut email = EmailNotifyConfig {
            name: String::new(),
            enabled: true,
            host: String::new(),
            port: None,
            security: EmailSecurity::StartTls,
            username: None,
            password: None,
            password_file: None,
            from: String::new(),
            to: Vec::new(),
            subject_prefix: None,
            events: default_external_notify_events(),
            timeout_secs: None,
            cooldown_secs: None,
        };

        for (raw_key, value) in table {
            let key = raw_key.trim().to_ascii_lowercase().replace('-', "_");
            match key.as_str() {
                "name" => email.name = expect_string(&context, &key, value)?,
                "enabled" => email.enabled = expect_bool(&context, &key, value)?,
                "host" | "smtp_host" | "server" => {
                    email.host = expect_string(&context, &key, value)?
                }
                "port" | "smtp_port" => {
                    let parsed = expect_u64(&context, &key, value)?;
                    let port = u16::try_from(parsed).map_err(|_| {
                        app_error(format!("{context}.{key} must be between 1 and 65535"))
                    })?;
                    email.port = Some(port);
                }
                "security" | "tls" => {
                    email.security = EmailSecurity::parse(&expect_string(&context, &key, value)?)?
                }
                "username" | "user" => {
                    email.username = optional_non_empty_string(&context, &key, value)?
                }
                "password" => email.password = optional_non_empty_string(&context, &key, value)?,
                "password_file" => {
                    email.password_file =
                        optional_non_empty_string(&context, &key, value)?.map(PathBuf::from)
                }
                "from" => email.from = expect_string(&context, &key, value)?,
                "to" | "recipients" => {
                    email.to = match value {
                        toml::Value::String(single) => vec![single.trim().to_string()],
                        toml::Value::Array(_) => expect_string_array(&context, &key, value)?,
                        _ => {
                            return Err(app_error(format!(
                                "{context}.{key} must be a string or array of strings"
                            )))
                        }
                    };
                }
                "subject_prefix" => {
                    email.subject_prefix = optional_non_empty_string(&context, &key, value)?
                }
                "events" => email.events = expect_events(&context, value)?,
                "timeout_secs" | "timeout" => {
                    email.timeout_secs = Some(expect_u64(&context, &key, value)?)
                }
                "cooldown_secs" | "cooldown" => {
                    email.cooldown_secs = Some(expect_u64(&context, &key, value)?)
                }
                _ => return Err(app_error(format!("unknown setting {context}.{raw_key}"))),
            }
        }

        emails.push(email);
    }
    Ok(emails)
}

pub(super) fn validate_notify_config(config: &AgentConfig) -> AppResult<()> {
    validate_notify_fields(
        config.notify_timeout_secs,
        &config.notify_webhooks,
        &config.notify_commands,
        &config.notify_emails,
    )
}

fn validate_notify_fields(
    timeout_secs: u64,
    webhooks: &[WebhookNotifyConfig],
    commands: &[CommandNotifyConfig],
    emails: &[EmailNotifyConfig],
) -> AppResult<()> {
    if timeout_secs == 0 {
        return Err(app_error("notify.timeout_secs must be greater than zero"));
    }

    let mut seen_names = HashSet::new();

    for (index, webhook) in webhooks.iter().enumerate() {
        let context = format!("notify.webhooks[{index}]");
        validate_channel_name(&context, &webhook.name, &mut seen_names)?;
        validate_optional_timeout(&context, webhook.timeout_secs)?;
        if webhook.url.is_none() && webhook.url_file.is_none() {
            return Err(app_error(format!("{context} requires url or url_file")));
        }
        if let Some(url) = &webhook.url {
            if !url.starts_with("http://") && !url.starts_with("https://") {
                return Err(app_error(format!(
                    "{context}.url must start with http:// or https://"
                )));
            }
        }
        if webhook.preset == WebhookPreset::Telegram && webhook.chat_id.is_none() {
            let has_query_chat_id = webhook
                .url
                .as_deref()
                .map(|url| url.contains("chat_id="))
                .unwrap_or(false);
            if !has_query_chat_id {
                return Err(app_error(format!(
                    "{context}.chat_id is required for telegram preset"
                )));
            }
        }
    }

    for (index, command) in commands.iter().enumerate() {
        let context = format!("notify.commands[{index}]");
        validate_channel_name(&context, &command.name, &mut seen_names)?;
        validate_optional_timeout(&context, command.timeout_secs)?;
        if command.program.trim().is_empty() {
            return Err(app_error(format!("{context}.program is required")));
        }
    }

    for (index, email) in emails.iter().enumerate() {
        let context = format!("notify.emails[{index}]");
        validate_channel_name(&context, &email.name, &mut seen_names)?;
        validate_optional_timeout(&context, email.timeout_secs)?;
        if email.host.trim().is_empty() {
            return Err(app_error(format!("{context}.host is required")));
        }
        if email.port == Some(0) {
            return Err(app_error(format!(
                "{context}.port must be between 1 and 65535"
            )));
        }
        if email.from.trim().is_empty() {
            return Err(app_error(format!("{context}.from is required")));
        }
        if email.to.is_empty() || email.to.iter().any(|recipient| recipient.trim().is_empty()) {
            return Err(app_error(format!(
                "{context}.to must contain at least one non-empty email address"
            )));
        }
        if (email.password.is_some() || email.password_file.is_some()) && email.username.is_none() {
            return Err(app_error(format!(
                "{context}.username is required when password or password_file is set"
            )));
        }
    }

    Ok(())
}

fn validate_channel_name(
    context: &str,
    name: &str,
    seen_names: &mut HashSet<String>,
) -> AppResult<()> {
    let trimmed = name.trim();
    if trimmed.is_empty()
        || !trimmed
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '_')
    {
        return Err(app_error(format!(
            "{context}.name {name:?} must be non-empty and contain only letters, numbers, '-' or '_'"
        )));
    }
    if !seen_names.insert(trimmed.to_string()) {
        return Err(app_error(format!(
            "duplicate notification channel name: {trimmed}"
        )));
    }
    Ok(())
}

fn validate_optional_timeout(context: &str, timeout_secs: Option<u64>) -> AppResult<()> {
    if timeout_secs == Some(0) {
        return Err(app_error(format!(
            "{context}.timeout_secs must be greater than zero"
        )));
    }
    Ok(())
}

fn expect_string(context: &str, key: &str, value: &toml::Value) -> AppResult<String> {
    value
        .as_str()
        .map(|text| text.trim().to_string())
        .ok_or_else(|| app_error(format!("{context}.{key} must be a string")))
}

fn optional_non_empty_string(
    context: &str,
    key: &str,
    value: &toml::Value,
) -> AppResult<Option<String>> {
    let text = expect_string(context, key, value)?;
    if text.is_empty() {
        Ok(None)
    } else {
        Ok(Some(text))
    }
}

fn expect_bool(context: &str, key: &str, value: &toml::Value) -> AppResult<bool> {
    value
        .as_bool()
        .ok_or_else(|| app_error(format!("{context}.{key} must be a boolean")))
}

fn expect_u64(context: &str, key: &str, value: &toml::Value) -> AppResult<u64> {
    let number = value
        .as_integer()
        .ok_or_else(|| app_error(format!("{context}.{key} must be a non-negative integer")))?;
    u64::try_from(number)
        .map_err(|_| app_error(format!("{context}.{key} must be a non-negative integer")))
}

fn expect_string_array(context: &str, key: &str, value: &toml::Value) -> AppResult<Vec<String>> {
    let array = value
        .as_array()
        .ok_or_else(|| app_error(format!("{context}.{key} must be an array of strings")))?;
    let mut output = Vec::with_capacity(array.len());
    for item in array {
        let text = item
            .as_str()
            .ok_or_else(|| app_error(format!("{context}.{key} entries must be strings")))?;
        output.push(text.to_string());
    }
    Ok(output)
}

fn expect_events(context: &str, value: &toml::Value) -> AppResult<Vec<EventKind>> {
    let names = expect_string_array(context, "events", value)?;
    let mut events = Vec::with_capacity(names.len());
    for name in names {
        let normalized = name.trim().to_ascii_lowercase().replace('-', "_");
        let parsed = EventKind::parse(&normalized).ok_or_else(|| {
            app_error(format!(
                "{context}.events contains unknown event kind {name:?}"
            ))
        })?;
        if !events.contains(&parsed) {
            events.push(parsed);
        }
    }
    Ok(events)
}
