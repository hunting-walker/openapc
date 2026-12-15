use std::collections::{BTreeMap, HashSet};
use std::net::{IpAddr, Ipv6Addr};
use std::path::PathBuf;

use crate::events::EventKind;
use crate::{app_error, AppResult};

use super::AgentConfig;

pub const DEFAULT_NOTIFY_TIMEOUT_SECS: u64 = 8;
pub const DEFAULT_NOTIFY_COOLDOWN_SECS: u64 = 60;
pub const DEFAULT_WECOM_API_BASE_URL: &str = "https://qyapi.weixin.qq.com";
pub const DEFAULT_WECOM_TOUSER: &str = "@all";
pub const DEFAULT_SOCKS5_PORT: u16 = 1080;
pub const NOTIFY_PROXY_DIRECT: &str = "direct";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ParsedSocks5Proxy {
    pub raw_url: String,
    pub masked: String,
    pub host: String,
    pub port: u16,
    pub remote_dns: bool,
    pub auth: Option<(String, String)>,
}

pub fn is_direct_proxy(value: &str) -> bool {
    matches!(
        value.trim().to_ascii_lowercase().as_str(),
        "direct" | "none"
    )
}

pub fn normalize_channel_proxy_value(value: &str) -> String {
    if is_direct_proxy(value) {
        NOTIFY_PROXY_DIRECT.to_string()
    } else {
        value.trim().to_string()
    }
}

pub(crate) fn parse_socks5_proxy_url(field: &str, raw: &str) -> AppResult<ParsedSocks5Proxy> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(app_error(format!("{field} cannot be empty")));
    }

    let url = reqwest::Url::parse(trimmed).map_err(|_| {
        app_error(format!(
            "{field} must be a valid socks5:// or socks5h:// URL"
        ))
    })?;

    let remote_dns = match url.scheme() {
        "socks5" => false,
        "socks5h" => true,
        _ => {
            return Err(app_error(format!(
                "{field} must use socks5:// or socks5h:// scheme"
            )));
        }
    };

    let host_display = url
        .host_str()
        .filter(|host| !host.is_empty())
        .ok_or_else(|| app_error(format!("{field} must include a proxy host")))?;
    let host = host_display
        .strip_prefix('[')
        .and_then(|inner| inner.strip_suffix(']'))
        .unwrap_or(host_display)
        .to_string();
    validate_non_metadata_host(field, &host)?;

    let port = match url.port() {
        Some(0) => {
            return Err(app_error(format!(
                "{field} port must be between 1 and 65535"
            )));
        }
        Some(port) => port,
        None => DEFAULT_SOCKS5_PORT,
    };

    if (!url.path().is_empty() && url.path() != "/")
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err(app_error(format!(
            "{field} must not include a path, query, or fragment"
        )));
    }

    let auth = if !url.username().is_empty() || url.password().is_some() {
        let username = percent_decode_utf8(url.username(), field)?;
        let password = match url.password() {
            Some(password) => percent_decode_utf8(password, field)?,
            None => String::new(),
        };
        if username.len() > 255 || password.len() > 255 {
            return Err(app_error(format!(
                "{field} username and password must each be at most 255 bytes"
            )));
        }
        Some((username, password))
    } else {
        None
    };

    let mut canonical = url.clone();
    if canonical.port().is_none() {
        let _ = canonical.set_port(Some(port));
    }
    let raw_url = canonical.to_string();
    let masked = if auth.is_some() {
        format!("{}://***@{host_display}:{port}", url.scheme())
    } else {
        format!("{}://{host_display}:{port}", url.scheme())
    };

    Ok(ParsedSocks5Proxy {
        raw_url,
        masked,
        host,
        port,
        remote_dns,
        auth,
    })
}

pub fn validate_socks5_proxy_url(field: &str, raw: &str, allow_direct: bool) -> AppResult<()> {
    if is_direct_proxy(raw) {
        if allow_direct {
            return Ok(());
        }
        return Err(app_error(format!(
            "{field} cannot be \"direct\"; omit proxy to connect directly"
        )));
    }
    parse_socks5_proxy_url(field, raw).map(|_| ())
}

pub fn mask_proxy_url(raw: &str) -> String {
    if is_direct_proxy(raw) {
        return NOTIFY_PROXY_DIRECT.to_string();
    }
    parse_socks5_proxy_url("proxy", raw)
        .map(|parsed| parsed.masked)
        .unwrap_or_else(|_| "configured".to_string())
}

fn percent_decode_utf8(input: &str, field: &str) -> AppResult<String> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut idx = 0usize;
    while idx < bytes.len() {
        if bytes[idx] == b'%' {
            if idx + 2 >= bytes.len() {
                return Err(app_error(format!(
                    "{field} contains malformed percent-encoded credentials"
                )));
            }
            let hi = hex_nibble(bytes[idx + 1]).ok_or_else(|| {
                app_error(format!(
                    "{field} contains malformed percent-encoded credentials"
                ))
            })?;
            let lo = hex_nibble(bytes[idx + 2]).ok_or_else(|| {
                app_error(format!(
                    "{field} contains malformed percent-encoded credentials"
                ))
            })?;
            out.push((hi << 4) | lo);
            idx += 3;
        } else {
            out.push(bytes[idx]);
            idx += 1;
        }
    }
    String::from_utf8(out)
        .map_err(|_| app_error(format!("{field} credentials must be valid UTF-8")))
}

fn hex_nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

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
    WeComMarkdown,
    WeComMarkdownV2,
    WeComNews,
    WeComTemplateCard,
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
            "wecom" | "wecom_text" | "wechat_work" | "qywx" | "qywx_text" => Ok(Self::WeCom),
            "wecom_markdown" | "wecom_md" | "qywx_markdown" | "qywx_md" => {
                Ok(Self::WeComMarkdown)
            }
            "wecom_markdown_v2" | "wecom_md_v2" | "qywx_markdown_v2" | "qywx_md_v2" => {
                Ok(Self::WeComMarkdownV2)
            }
            "wecom_news" | "qywx_news" => Ok(Self::WeComNews),
            "wecom_template_card" | "wecom_card" | "qywx_template_card" | "qywx_card" => {
                Ok(Self::WeComTemplateCard)
            }
            "feishu" | "lark" => Ok(Self::Feishu),
            "dingtalk" | "dingding" => Ok(Self::DingTalk),
            "discord" => Ok(Self::Discord),
            "slack" => Ok(Self::Slack),
            "telegram" | "tg" => Ok(Self::Telegram),
            _ => Err(app_error(
                "expected webhook preset generic/bark/ntfy/gotify/wecom/wecom_markdown/wecom_markdown_v2/wecom_news/wecom_template_card/feishu/dingtalk/discord/slack/telegram",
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
            Self::WeComMarkdown => "wecom_markdown",
            Self::WeComMarkdownV2 => "wecom_markdown_v2",
            Self::WeComNews => "wecom_news",
            Self::WeComTemplateCard => "wecom_template_card",
            Self::Feishu => "feishu",
            Self::DingTalk => "dingtalk",
            Self::Discord => "discord",
            Self::Slack => "slack",
            Self::Telegram => "telegram",
        }
    }

    pub fn is_wecom(self) -> bool {
        matches!(
            self,
            Self::WeCom
                | Self::WeComMarkdown
                | Self::WeComMarkdownV2
                | Self::WeComNews
                | Self::WeComTemplateCard
        )
    }

    pub fn uses_card_url(self) -> bool {
        matches!(self, Self::WeComNews | Self::WeComTemplateCard)
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum WeComAppMsgType {
    #[default]
    Text,
    TextCard,
    Markdown,
    News,
    TemplateCard,
}

impl WeComAppMsgType {
    pub fn parse(value: &str) -> AppResult<Self> {
        match value.trim().to_ascii_lowercase().replace('-', "_").as_str() {
            "text" | "plain" => Ok(Self::Text),
            "textcard" | "text_card" | "card" => Ok(Self::TextCard),
            "markdown" | "md" => Ok(Self::Markdown),
            "news" | "article" => Ok(Self::News),
            "template_card" | "templatecard" => Ok(Self::TemplateCard),
            _ => Err(app_error(
                "expected wecom_app msgtype text, textcard, markdown, news, or template_card",
            )),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::TextCard => "textcard",
            Self::Markdown => "markdown",
            Self::News => "news",
            Self::TemplateCard => "template_card",
        }
    }

    pub fn uses_card_url(self) -> bool {
        matches!(self, Self::TextCard | Self::News | Self::TemplateCard)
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
    pub card_url: Option<String>,
    pub headers: BTreeMap<String, String>,
    pub proxy: Option<String>,
    pub proxy_file: Option<PathBuf>,
    pub events: Vec<EventKind>,
    pub timeout_secs: Option<u64>,
    pub cooldown_secs: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WeComAppNotifyConfig {
    pub name: String,
    pub enabled: bool,
    pub corpid: String,
    pub corpsecret: Option<String>,
    pub corpsecret_file: Option<PathBuf>,
    pub agentid: u64,
    pub msgtype: WeComAppMsgType,
    pub touser: Option<String>,
    pub toparty: Option<String>,
    pub totag: Option<String>,
    pub safe: bool,
    pub enable_duplicate_check: bool,
    pub duplicate_check_interval: Option<u64>,
    pub card_url: Option<String>,
    pub api_base_url: Option<String>,
    pub proxy: Option<String>,
    pub proxy_file: Option<PathBuf>,
    pub events: Vec<EventKind>,
    pub timeout_secs: Option<u64>,
    pub cooldown_secs: Option<u64>,
}

impl WeComAppNotifyConfig {
    pub fn effective_api_base_url(&self) -> &str {
        self.api_base_url
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(|value| value.trim_end_matches('/'))
            .unwrap_or(DEFAULT_WECOM_API_BASE_URL)
    }

    pub fn effective_touser(&self) -> Option<&str> {
        if let Some(touser) = self
            .touser
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
        {
            Some(touser)
        } else if self
            .toparty
            .as_deref()
            .map(str::trim)
            .is_some_and(|value| !value.is_empty())
            || self
                .totag
                .as_deref()
                .map(str::trim)
                .is_some_and(|value| !value.is_empty())
        {
            None
        } else {
            Some(DEFAULT_WECOM_TOUSER)
        }
    }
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
    pub proxy: Option<String>,
    pub proxy_file: Option<PathBuf>,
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
    pub proxy: Option<String>,
    pub proxy_file: Option<PathBuf>,
    pub webhooks: Vec<WebhookNotifyConfig>,
    pub wecom_apps: Vec<WeComAppNotifyConfig>,
    pub commands: Vec<CommandNotifyConfig>,
    pub emails: Vec<EmailNotifyConfig>,
}

impl Default for NotificationsFileConfig {
    fn default() -> Self {
        Self {
            hostname: None,
            timeout_secs: DEFAULT_NOTIFY_TIMEOUT_SECS,
            cooldown_secs: DEFAULT_NOTIFY_COOLDOWN_SECS,
            proxy: None,
            proxy_file: None,
            webhooks: Vec::new(),
            wecom_apps: Vec::new(),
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
            self.proxy.as_deref(),
            &self.webhooks,
            &self.wecom_apps,
            &self.commands,
            &self.emails,
        )
    }

    pub fn apply_to(&self, config: &mut AgentConfig) {
        config.notify_hostname = self.hostname.clone();
        config.notify_timeout_secs = self.timeout_secs;
        config.notify_cooldown_secs = self.cooldown_secs;
        config.notify_proxy = self.proxy.clone();
        config.notify_proxy_file = self.proxy_file.clone();
        config.notify_webhooks = self.webhooks.clone();
        config.notify_wecom_apps = self.wecom_apps.clone();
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
            "proxy" | "socks5_proxy" => {
                target.proxy = optional_non_empty_string("notifications", &key, value)?;
            }
            "proxy_file" | "socks5_proxy_file" => {
                target.proxy_file =
                    optional_non_empty_string("notifications", &key, value)?.map(PathBuf::from);
            }
            "webhooks" => {
                let items = value.as_array().ok_or_else(|| {
                    app_error("notifications.webhooks must be an array of tables")
                })?;
                target.webhooks.extend(parse_webhooks_toml(items)?);
            }
            "wecom_apps" | "wecom_app" => {
                let items = value.as_array().ok_or_else(|| {
                    app_error("notifications.wecom_apps must be an array of tables")
                })?;
                target.wecom_apps.extend(parse_wecom_apps_toml(items)?);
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
            card_url: None,
            headers: BTreeMap::new(),
            proxy: None,
            proxy_file: None,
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
                "card_url" | "detail_url" | "jump_url" => {
                    webhook.card_url = optional_non_empty_string(&context, &key, value)?
                }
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
                "proxy" | "socks5_proxy" => {
                    webhook.proxy = optional_non_empty_string(&context, &key, value)?
                        .map(|raw| normalize_channel_proxy_value(&raw));
                }
                "proxy_file" | "socks5_proxy_file" => {
                    webhook.proxy_file =
                        optional_non_empty_string(&context, &key, value)?.map(PathBuf::from)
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

pub(super) fn parse_wecom_apps_toml(items: &[toml::Value]) -> AppResult<Vec<WeComAppNotifyConfig>> {
    let mut apps = Vec::with_capacity(items.len());
    for (index, item) in items.iter().enumerate() {
        let context = format!("notify.wecom_apps[{index}]");
        let table = item
            .as_table()
            .ok_or_else(|| app_error(format!("{context} must be a table")))?;
        let mut app = WeComAppNotifyConfig {
            name: String::new(),
            enabled: true,
            corpid: String::new(),
            corpsecret: None,
            corpsecret_file: None,
            agentid: 0,
            msgtype: WeComAppMsgType::Text,
            touser: None,
            toparty: None,
            totag: None,
            safe: false,
            enable_duplicate_check: false,
            duplicate_check_interval: None,
            card_url: None,
            api_base_url: None,
            proxy: None,
            proxy_file: None,
            events: default_external_notify_events(),
            timeout_secs: None,
            cooldown_secs: None,
        };

        for (raw_key, value) in table {
            let key = raw_key.trim().to_ascii_lowercase().replace('-', "_");
            match key.as_str() {
                "name" => app.name = expect_string(&context, &key, value)?,
                "enabled" => app.enabled = expect_bool(&context, &key, value)?,
                "corpid" | "corp_id" => app.corpid = expect_string(&context, &key, value)?,
                "corpsecret" | "corp_secret" | "secret" => {
                    app.corpsecret = optional_non_empty_string(&context, &key, value)?
                }
                "corpsecret_file" | "corp_secret_file" | "secret_file" => {
                    app.corpsecret_file =
                        optional_non_empty_string(&context, &key, value)?.map(PathBuf::from)
                }
                "agentid" | "agent_id" => app.agentid = expect_u64(&context, &key, value)?,
                "msgtype" | "msg_type" | "format" => {
                    app.msgtype = WeComAppMsgType::parse(&expect_string(&context, &key, value)?)?
                }
                "touser" | "to_user" => {
                    app.touser = optional_non_empty_string(&context, &key, value)?
                }
                "toparty" | "to_party" => {
                    app.toparty = optional_non_empty_string(&context, &key, value)?
                }
                "totag" | "to_tag" => app.totag = optional_non_empty_string(&context, &key, value)?,
                "safe" => app.safe = expect_bool(&context, &key, value)?,
                "enable_duplicate_check" => {
                    app.enable_duplicate_check = expect_bool(&context, &key, value)?
                }
                "duplicate_check_interval" => {
                    app.duplicate_check_interval = Some(expect_u64(&context, &key, value)?)
                }
                "card_url" | "detail_url" | "jump_url" => {
                    app.card_url = optional_non_empty_string(&context, &key, value)?
                }
                "api_base_url" | "base_url" => {
                    app.api_base_url = optional_non_empty_string(&context, &key, value)?
                }
                "proxy" | "socks5_proxy" => {
                    app.proxy = optional_non_empty_string(&context, &key, value)?
                        .map(|raw| normalize_channel_proxy_value(&raw));
                }
                "proxy_file" | "socks5_proxy_file" => {
                    app.proxy_file =
                        optional_non_empty_string(&context, &key, value)?.map(PathBuf::from)
                }
                "events" => app.events = expect_events(&context, value)?,
                "timeout_secs" | "timeout" => {
                    app.timeout_secs = Some(expect_u64(&context, &key, value)?)
                }
                "cooldown_secs" | "cooldown" => {
                    app.cooldown_secs = Some(expect_u64(&context, &key, value)?)
                }
                _ => return Err(app_error(format!("unknown setting {context}.{raw_key}"))),
            }
        }

        apps.push(app);
    }
    Ok(apps)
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
            proxy: None,
            proxy_file: None,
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
                "proxy" | "socks5_proxy" => {
                    email.proxy = optional_non_empty_string(&context, &key, value)?
                        .map(|raw| normalize_channel_proxy_value(&raw));
                }
                "proxy_file" | "socks5_proxy_file" => {
                    email.proxy_file =
                        optional_non_empty_string(&context, &key, value)?.map(PathBuf::from)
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
        config.notify_proxy.as_deref(),
        &config.notify_webhooks,
        &config.notify_wecom_apps,
        &config.notify_commands,
        &config.notify_emails,
    )
}

fn validate_notify_fields(
    timeout_secs: u64,
    global_proxy: Option<&str>,
    webhooks: &[WebhookNotifyConfig],
    wecom_apps: &[WeComAppNotifyConfig],
    commands: &[CommandNotifyConfig],
    emails: &[EmailNotifyConfig],
) -> AppResult<()> {
    if timeout_secs == 0 {
        return Err(app_error("notify.timeout_secs must be greater than zero"));
    }
    if timeout_secs > 300 {
        return Err(app_error("notify.timeout_secs must be at most 300"));
    }
    if let Some(proxy) = global_proxy {
        validate_socks5_proxy_url("notify.proxy", proxy, false)?;
    }

    let mut seen_names = HashSet::new();

    for (index, webhook) in webhooks.iter().enumerate() {
        let context = format!("notify.webhooks[{index}]");
        validate_channel_name(&context, &webhook.name, &mut seen_names)?;
        validate_optional_timeout(&context, webhook.timeout_secs)?;
        if let Some(proxy) = &webhook.proxy {
            validate_socks5_proxy_url(&format!("{context}.proxy"), proxy, true)?;
        }
        if webhook.url.is_none() && webhook.url_file.is_none() {
            return Err(app_error(format!("{context} requires url or url_file")));
        }
        if let Some(url) = &webhook.url {
            validate_http_url(&format!("{context}.url"), url)?;
        }
        if let Some(card_url) = &webhook.card_url {
            validate_http_url(&format!("{context}.card_url"), card_url)?;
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

    for (index, app) in wecom_apps.iter().enumerate() {
        let context = format!("notify.wecom_apps[{index}]");
        validate_channel_name(&context, &app.name, &mut seen_names)?;
        validate_optional_timeout(&context, app.timeout_secs)?;
        if app.corpid.trim().is_empty() {
            return Err(app_error(format!("{context}.corpid is required")));
        }
        if app.corpsecret.is_none() && app.corpsecret_file.is_none() {
            return Err(app_error(format!(
                "{context} requires corpsecret or corpsecret_file"
            )));
        }
        if app.agentid == 0 {
            return Err(app_error(format!(
                "{context}.agentid must be greater than zero"
            )));
        }
        if let Some(interval) = app.duplicate_check_interval {
            if interval == 0 || interval > 14_400 {
                return Err(app_error(format!(
                    "{context}.duplicate_check_interval must be between 1 and 14400 seconds"
                )));
            }
        }
        if let Some(card_url) = &app.card_url {
            validate_http_url(&format!("{context}.card_url"), card_url)?;
        }
        if let Some(api_base_url) = &app.api_base_url {
            validate_http_url(&format!("{context}.api_base_url"), api_base_url)?;
        }
        if let Some(proxy) = &app.proxy {
            validate_socks5_proxy_url(&format!("{context}.proxy"), proxy, true)?;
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
        validate_non_metadata_host(&format!("{context}.host"), email.host.trim())?;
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
        if let Some(proxy) = &email.proxy {
            validate_socks5_proxy_url(&format!("{context}.proxy"), proxy, true)?;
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
    if timeout_secs.is_some_and(|value| value > 300) {
        return Err(app_error(format!(
            "{context}.timeout_secs must be at most 300"
        )));
    }
    Ok(())
}

pub(crate) fn validate_non_metadata_host(field: &str, host: &str) -> AppResult<()> {
    let bare = host
        .trim()
        .trim_end_matches('.')
        .strip_prefix('[')
        .and_then(|inner| inner.strip_suffix(']'))
        .unwrap_or_else(|| host.trim().trim_end_matches('.'));
    if bare.is_empty() {
        return Err(app_error(format!("{field} must include a valid host")));
    }

    let normalized = bare.to_ascii_lowercase();
    if matches!(
        normalized.as_str(),
        "metadata.google.internal" | "metadata.goog" | "metadata.azure.internal" | "instance-data"
    ) {
        return Err(app_error(format!(
            "{field} cannot target cloud metadata host {bare}"
        )));
    }

    if let Ok(ip) = bare.parse::<IpAddr>() {
        if is_cloud_metadata_ip(ip) {
            return Err(app_error(format!(
                "{field} cannot target cloud metadata IP {ip}"
            )));
        }
    }

    Ok(())
}

fn is_cloud_metadata_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let octets = v4.octets();
            octets == [169, 254, 169, 254]
                || octets == [169, 254, 170, 2]
                || octets == [100, 100, 100, 200]
        }
        IpAddr::V6(v6) => {
            if let Some(mapped) = v6.to_ipv4_mapped() {
                return is_cloud_metadata_ip(IpAddr::V4(mapped));
            }
            v6 == Ipv6Addr::new(0xfd00, 0x0ec2, 0, 0, 0, 0, 0, 0x0254)
        }
    }
}

pub(crate) fn validate_http_url(field: &str, url: &str) -> AppResult<()> {
    let trimmed = url.trim();
    if !trimmed.starts_with("http://") && !trimmed.starts_with("https://") {
        return Err(app_error(format!(
            "{field} must start with http:// or https://"
        )));
    }
    let parsed = reqwest::Url::parse(trimmed)
        .map_err(|err| app_error(format!("{field} is not a valid URL: {err}")))?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err(app_error(format!(
            "{field} must start with http:// or https://"
        )));
    }
    let host = parsed
        .host_str()
        .filter(|value| !value.is_empty())
        .ok_or_else(|| app_error(format!("{field} must include a valid host")))?;
    validate_non_metadata_host(field, host)?;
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
