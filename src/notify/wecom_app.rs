use std::collections::HashMap;
use std::io::Read;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use reqwest::blocking::Client;
use serde_json::{json, Map, Value};

use crate::config::{validate_http_url, WeComAppMsgType, WeComAppNotifyConfig};
use crate::{app_error, AppResult};

use super::proxy::{self, EffectiveNotifyProxy};
use super::{read_secret_file, wecom, NotificationPayload};

const MAX_WECOM_RESPONSE_BYTES: u64 = 64 * 1024;
const MAX_WECOM_TOKEN_TTL_SECS: u64 = 86_400;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct TokenCacheKey {
    api_base_url: String,
    corpid: String,
    corpsecret: String,
}

#[derive(Debug, Clone)]
struct CachedToken {
    token: String,
    expires_at: Instant,
}

static TOKEN_CACHE: OnceLock<Mutex<HashMap<TokenCacheKey, CachedToken>>> = OnceLock::new();

fn token_cache() -> &'static Mutex<HashMap<TokenCacheKey, CachedToken>> {
    TOKEN_CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

pub(super) fn send_wecom_app(
    config: &WeComAppNotifyConfig,
    payload: &NotificationPayload,
    timeout: Duration,
    proxy: &EffectiveNotifyProxy,
) -> AppResult<()> {
    let corpsecret = resolve_corpsecret(config)?;
    let api_base_url = config.effective_api_base_url().to_string();
    validate_http_url("wecom_app api_base_url", &api_base_url)?;
    let cache_key = TokenCacheKey {
        api_base_url: api_base_url.clone(),
        corpid: config.corpid.trim().to_string(),
        corpsecret: corpsecret.clone(),
    };

    let client = proxy::build_http_client(timeout, proxy, "WeCom")?;

    let body = build_app_message_body(config, payload);
    let (mut token, mut from_cache) = get_or_fetch_token(&client, &cache_key, proxy)?;

    for attempt in 0..2 {
        match post_app_message(&client, &api_base_url, &token, &body, proxy) {
            Ok(()) => return Ok(()),
            Err(SendError::TokenExpired) if from_cache && attempt == 0 => {
                invalidate_token(&cache_key);
                token = fetch_and_cache_token(&client, &cache_key, proxy)?;
                from_cache = false;
            }
            Err(SendError::TokenExpired) => {
                return Err(app_error(
                    "wecom app message/send failed: access_token invalid or expired",
                ));
            }
            Err(SendError::Other(err)) => return Err(err),
        }
    }

    unreachable!("loop always returns within 2 attempts")
}

pub(super) fn build_app_message_body(
    config: &WeComAppNotifyConfig,
    payload: &NotificationPayload,
) -> Value {
    let mut root = Map::new();

    if let Some(touser) = config.effective_touser() {
        root.insert("touser".to_string(), Value::String(touser.to_string()));
    }
    if let Some(toparty) = config
        .toparty
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        root.insert("toparty".to_string(), Value::String(toparty.to_string()));
    }
    if let Some(totag) = config
        .totag
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        root.insert("totag".to_string(), Value::String(totag.to_string()));
    }

    root.insert(
        "msgtype".to_string(),
        Value::String(config.msgtype.as_str().to_string()),
    );
    root.insert("agentid".to_string(), json!(config.agentid));

    match config.msgtype {
        WeComAppMsgType::Text => {
            root.insert(
                "text".to_string(),
                json!({
                    "content": wecom::build_text_content(payload, wecom::WECOM_TEXT_MAX_BYTES),
                }),
            );
            if config.safe {
                root.insert("safe".to_string(), json!(1));
            }
        }
        WeComAppMsgType::TextCard => {
            root.insert(
                "textcard".to_string(),
                wecom::build_textcard_value(payload, config.card_url.as_deref()),
            );
        }
        WeComAppMsgType::Markdown => {
            root.insert(
                "markdown".to_string(),
                json!({
                    "content": wecom::build_markdown_content(
                        payload,
                        wecom::WECOM_APP_MARKDOWN_MAX_BYTES,
                    ),
                }),
            );
        }
        WeComAppMsgType::News => {
            root.insert(
                "news".to_string(),
                wecom::build_news_value(payload, config.card_url.as_deref()),
            );
        }
        WeComAppMsgType::TemplateCard => {
            root.insert(
                "template_card".to_string(),
                wecom::build_template_card_value(payload, config.card_url.as_deref()),
            );
        }
    }

    if config.enable_duplicate_check {
        root.insert("enable_duplicate_check".to_string(), json!(1));
        if let Some(interval) = config.duplicate_check_interval {
            root.insert("duplicate_check_interval".to_string(), json!(interval));
        }
    }

    Value::Object(root)
}

fn resolve_corpsecret(config: &WeComAppNotifyConfig) -> AppResult<String> {
    if let Some(path) = &config.corpsecret_file {
        read_secret_file(path)
    } else if let Some(secret) = &config.corpsecret {
        let trimmed = secret.trim().to_string();
        if trimmed.is_empty() {
            Err(app_error(format!(
                "wecom_app channel {} has empty corpsecret",
                config.name
            )))
        } else {
            Ok(trimmed)
        }
    } else {
        Err(app_error(format!(
            "wecom_app channel {} has no corpsecret or corpsecret_file configured",
            config.name
        )))
    }
}

fn get_or_fetch_token(
    client: &Client,
    key: &TokenCacheKey,
    proxy: &EffectiveNotifyProxy,
) -> AppResult<(String, bool)> {
    let now = Instant::now();
    if let Ok(guard) = token_cache().lock() {
        if let Some(entry) = guard.get(key) {
            if entry.expires_at > now {
                return Ok((entry.token.clone(), true));
            }
        }
    }
    let token = fetch_and_cache_token(client, key, proxy)?;
    Ok((token, false))
}

fn invalidate_token(key: &TokenCacheKey) {
    if let Ok(mut guard) = token_cache().lock() {
        guard.remove(key);
    }
}

fn fetch_and_cache_token(
    client: &Client,
    key: &TokenCacheKey,
    proxy: &EffectiveNotifyProxy,
) -> AppResult<String> {
    let (token, expires_in) = fetch_access_token(client, key, proxy)?;
    let now = Instant::now();
    if expires_in > 1 {
        let margin = if expires_in > 240 {
            120
        } else {
            (expires_in / 4).max(1)
        };
        let ttl_secs = expires_in
            .min(MAX_WECOM_TOKEN_TTL_SECS)
            .saturating_sub(margin)
            .max(1);
        if let Some(expires_at) = now.checked_add(Duration::from_secs(ttl_secs)) {
            if let Ok(mut guard) = token_cache().lock() {
                guard.retain(|_, entry| entry.expires_at > now);
                guard.insert(
                    key.clone(),
                    CachedToken {
                        token: token.clone(),
                        expires_at,
                    },
                );
            }
        }
    }
    Ok(token)
}

fn fetch_access_token(
    client: &Client,
    key: &TokenCacheKey,
    proxy: &EffectiveNotifyProxy,
) -> AppResult<(String, u64)> {
    let url = format!("{}/cgi-bin/gettoken", key.api_base_url);
    let response = client
        .get(&url)
        .query(&[
            ("corpid", key.corpid.as_str()),
            ("corpsecret", key.corpsecret.as_str()),
        ])
        .send()
        .map_err(|err| {
            let sanitized = proxy::sanitize_proxy_error(&err.without_url().to_string(), proxy);
            app_error(format!("wecom gettoken request failed: {sanitized}"))
        })?;

    let status = response.status();
    let mut raw_body = Vec::new();
    response
        .take(MAX_WECOM_RESPONSE_BYTES)
        .read_to_end(&mut raw_body)
        .map_err(|err| app_error(format!("failed to read wecom gettoken response: {err}")))?;
    let text = String::from_utf8_lossy(&raw_body).into_owned();
    if !status.is_success() {
        let snippet = sanitize_wecom_snippet(&text, Some(key.corpsecret.as_str()), None);
        return if snippet.is_empty() {
            Err(app_error(format!(
                "wecom gettoken returned HTTP {}",
                status.as_u16()
            )))
        } else {
            Err(app_error(format!(
                "wecom gettoken returned HTTP {}: {snippet}",
                status.as_u16()
            )))
        };
    }

    let parsed: Value = serde_json::from_str(&text)
        .map_err(|err| app_error(format!("wecom gettoken returned invalid JSON: {err}")))?;
    let errcode = parsed
        .get("errcode")
        .and_then(Value::as_i64)
        .ok_or_else(|| app_error("wecom gettoken response missing integer errcode"))?;
    if errcode != 0 {
        let errmsg = parsed
            .get("errmsg")
            .and_then(Value::as_str)
            .unwrap_or("unknown error");
        return Err(app_error(format!(
            "wecom gettoken returned errcode {errcode}: {errmsg}"
        )));
    }

    let access_token = parsed
        .get("access_token")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| app_error("wecom gettoken response missing access_token"))?
        .to_string();
    let expires_in = parsed
        .get("expires_in")
        .and_then(Value::as_u64)
        .unwrap_or(7200);
    Ok((access_token, expires_in))
}

enum SendError {
    TokenExpired,
    Other(Box<dyn std::error::Error + Send + Sync>),
}

fn post_app_message(
    client: &Client,
    api_base_url: &str,
    access_token: &str,
    body: &Value,
    proxy: &EffectiveNotifyProxy,
) -> Result<(), SendError> {
    let url = format!("{api_base_url}/cgi-bin/message/send");
    let response = client
        .post(&url)
        .query(&[("access_token", access_token)])
        .json(body)
        .send()
        .map_err(|err| {
            let sanitized = proxy::sanitize_proxy_error(&err.without_url().to_string(), proxy);
            SendError::Other(app_error(format!(
                "wecom message/send request failed: {sanitized}"
            )))
        })?;

    let status = response.status();
    let mut raw_body = Vec::new();
    response
        .take(MAX_WECOM_RESPONSE_BYTES)
        .read_to_end(&mut raw_body)
        .map_err(|err| {
            SendError::Other(app_error(format!(
                "failed to read wecom message/send response: {err}"
            )))
        })?;
    let text = String::from_utf8_lossy(&raw_body).into_owned();
    if !status.is_success() {
        let snippet = sanitize_wecom_snippet(&text, None, Some(access_token));
        return if snippet.is_empty() {
            Err(SendError::Other(app_error(format!(
                "wecom message/send returned HTTP {}",
                status.as_u16()
            ))))
        } else {
            Err(SendError::Other(app_error(format!(
                "wecom message/send returned HTTP {}: {snippet}",
                status.as_u16()
            ))))
        };
    }

    let parsed: Value = serde_json::from_str(&text).map_err(|err| {
        SendError::Other(app_error(format!(
            "wecom message/send returned invalid JSON: {err}"
        )))
    })?;
    let errcode = parsed
        .get("errcode")
        .and_then(Value::as_i64)
        .ok_or_else(|| {
            SendError::Other(app_error(
                "wecom message/send response missing integer errcode",
            ))
        })?;
    if errcode == 40014 || errcode == 42001 {
        return Err(SendError::TokenExpired);
    }
    if errcode != 0 {
        let errmsg = parsed
            .get("errmsg")
            .and_then(Value::as_str)
            .unwrap_or("unknown error");
        return Err(SendError::Other(app_error(format!(
            "wecom message/send returned errcode {errcode}: {errmsg}"
        ))));
    }
    Ok(())
}

fn sanitize_wecom_snippet(
    raw: &str,
    corpsecret: Option<&str>,
    access_token: Option<&str>,
) -> String {
    let mut normalized = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    if let Some(secret) = corpsecret.filter(|value| value.len() >= 4) {
        normalized = normalized.replace(secret, "***");
    }
    if let Some(token) = access_token.filter(|value| value.len() >= 4) {
        normalized = normalized.replace(token, "***");
    }
    wecom::truncate_utf8_bytes(&normalized, 160)
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex};
    use std::thread;

    use crate::events::{Event, EventKind};
    use crate::ups::{LineState, UpsSnapshot};

    use super::*;

    fn sample_payload() -> NotificationPayload {
        let event = Event::with_timestamp(1_760_000_000, EventKind::OnBattery, "UPS is on battery");
        let snapshot = UpsSnapshot {
            line_state: LineState::OnBattery,
            battery_capacity_percent: Some(82),
            runtime_remaining_secs: Some(900),
            load_percent: Some(25),
            model: Some("Back-UPS BK650M2_CH".to_string()),
            ..UpsSnapshot::default()
        };
        NotificationPayload::from_event(&event, "nas-01", Some(&snapshot))
    }

    fn sample_app_config(msgtype: WeComAppMsgType, base_url: String) -> WeComAppNotifyConfig {
        WeComAppNotifyConfig {
            name: "wecom-app".to_string(),
            enabled: true,
            corpid: "ww-test-corp".to_string(),
            corpsecret: Some("super-secret-value".to_string()),
            corpsecret_file: None,
            agentid: 1000002,
            msgtype,
            touser: None,
            toparty: None,
            totag: None,
            safe: false,
            enable_duplicate_check: false,
            duplicate_check_interval: None,
            card_url: None,
            api_base_url: Some(base_url),
            proxy: None,
            proxy_file: None,
            events: vec![EventKind::OnBattery],
            timeout_secs: Some(5),
            cooldown_secs: Some(0),
        }
    }

    #[test]
    fn builds_payloads_for_all_wecom_app_msgtypes_and_options() {
        let payload = sample_payload();

        let mut text_cfg = sample_app_config(
            WeComAppMsgType::Text,
            "https://qyapi.weixin.qq.com".to_string(),
        );
        text_cfg.safe = true;
        text_cfg.enable_duplicate_check = true;
        text_cfg.duplicate_check_interval = Some(600);
        let text_body = build_app_message_body(&text_cfg, &payload);
        assert_eq!(text_body["touser"], "@all");
        assert_eq!(text_body["msgtype"], "text");
        assert_eq!(text_body["agentid"], 1000002);
        assert_eq!(text_body["safe"], 1);
        assert_eq!(text_body["enable_duplicate_check"], 1);
        assert_eq!(text_body["duplicate_check_interval"], 600);
        assert!(text_body["text"]["content"]
            .as_str()
            .unwrap()
            .contains("Battery: 82%"));

        let mut party_cfg = sample_app_config(
            WeComAppMsgType::TextCard,
            "https://qyapi.weixin.qq.com".to_string(),
        );
        party_cfg.toparty = Some("2|3".to_string());
        party_cfg.safe = true; // ignored for non-text msgtypes
        party_cfg.card_url = Some("https://nas.example.com/ups".to_string());
        let card_body = build_app_message_body(&party_cfg, &payload);
        assert!(card_body.get("touser").is_none());
        assert_eq!(card_body["toparty"], "2|3");
        assert!(card_body.get("safe").is_none());
        assert_eq!(card_body["msgtype"], "textcard");
        assert_eq!(card_body["textcard"]["url"], "https://nas.example.com/ups");

        let md_cfg = sample_app_config(
            WeComAppMsgType::Markdown,
            "https://qyapi.weixin.qq.com".to_string(),
        );
        let md_body = build_app_message_body(&md_cfg, &payload);
        assert_eq!(md_body["msgtype"], "markdown");
        assert!(md_body["markdown"]["content"]
            .as_str()
            .unwrap()
            .contains("<font color=\"warning\">"));

        let news_cfg = sample_app_config(
            WeComAppMsgType::News,
            "https://qyapi.weixin.qq.com".to_string(),
        );
        let news_body = build_app_message_body(&news_cfg, &payload);
        assert_eq!(news_body["msgtype"], "news");
        assert_eq!(
            news_body["news"]["articles"][0]["url"],
            wecom::DEFAULT_WECOM_CARD_URL
        );

        let tpl_cfg = sample_app_config(
            WeComAppMsgType::TemplateCard,
            "https://qyapi.weixin.qq.com".to_string(),
        );
        let tpl_body = build_app_message_body(&tpl_cfg, &payload);
        assert_eq!(tpl_body["msgtype"], "template_card");
        assert_eq!(tpl_body["template_card"]["card_type"], "text_notice");
    }

    #[test]
    fn caches_access_token_and_retries_once_on_expired_token() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock wecom api");
        let addr = listener.local_addr().expect("mock addr");
        let recorded = Arc::new(Mutex::new(Vec::<String>::new()));
        let recorded_clone = Arc::clone(&recorded);

        let handle = thread::spawn(move || {
            let mut gettoken_calls = 0usize;
            let mut send_calls = 0usize;
            for _ in 0..5 {
                let (mut stream, _) = listener.accept().expect("accept request");
                stream
                    .set_read_timeout(Some(Duration::from_secs(3)))
                    .expect("set timeout");
                let req = read_full_http_request(&mut stream);
                let first_line = req.lines().next().unwrap_or("").to_string();
                recorded_clone.lock().unwrap().push(first_line.clone());

                let body = if first_line.starts_with("GET /cgi-bin/gettoken") {
                    gettoken_calls += 1;
                    format!(
                        r#"{{"errcode":0,"errmsg":"ok","access_token":"tok-{gettoken_calls}","expires_in":7200}}"#
                    )
                } else if first_line.starts_with("POST /cgi-bin/message/send") {
                    send_calls += 1;
                    if send_calls == 2 {
                        r#"{"errcode":42001,"errmsg":"access_token expired"}"#.to_string()
                    } else {
                        assert!(req.contains("\"agentid\":1000002"));
                        r#"{"errcode":0,"errmsg":"ok","msgid":"msg-1"}"#.to_string()
                    }
                } else {
                    panic!("unexpected request: {first_line}");
                };

                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                stream.write_all(resp.as_bytes()).expect("write response");
            }
        });

        let mut cfg = sample_app_config(WeComAppMsgType::Text, format!("http://{addr}"));
        cfg.corpsecret = Some(format!("secret-cache-test-{addr}"));
        let payload = sample_payload();

        // First send: fetches tok-1 and sends message (send_calls=1)
        send_wecom_app(
            &cfg,
            &payload,
            Duration::from_secs(3),
            &EffectiveNotifyProxy::Default,
        )
        .expect("first send ok");
        // Second send: reuses cached tok-1 -> gets 42001 (send_calls=2) -> fetches tok-2 -> retries (send_calls=3)
        send_wecom_app(
            &cfg,
            &payload,
            Duration::from_secs(3),
            &EffectiveNotifyProxy::Default,
        )
        .expect("retry send ok");

        handle.join().expect("join mock wecom api");
        let calls = recorded.lock().unwrap();
        assert_eq!(calls.len(), 5);
        assert!(calls[0].starts_with("GET /cgi-bin/gettoken"));
        assert!(calls[1].starts_with("POST /cgi-bin/message/send?access_token=tok-1"));
        assert!(calls[2].starts_with("POST /cgi-bin/message/send?access_token=tok-1"));
        assert!(calls[3].starts_with("GET /cgi-bin/gettoken"));
        assert!(calls[4].starts_with("POST /cgi-bin/message/send?access_token=tok-2"));
    }

    #[test]
    fn reports_wecom_api_errors_without_leaking_secrets() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock wecom err");
        let addr = listener.local_addr().expect("mock addr");

        let handle = thread::spawn(move || {
            for idx in 0..3 {
                let (mut stream, _) = listener.accept().expect("accept request");
                stream
                    .set_read_timeout(Some(Duration::from_secs(3)))
                    .expect("set timeout");
                let req = read_full_http_request(&mut stream);
                let first_line = req.lines().next().unwrap_or("");
                let body = match idx {
                    0 => {
                        assert!(first_line.starts_with("GET /cgi-bin/gettoken"));
                        r#"{"errcode":40001,"errmsg":"invalid credential"}"#
                    }
                    1 => {
                        assert!(first_line.starts_with("GET /cgi-bin/gettoken"));
                        r#"{"errcode":0,"errmsg":"ok","access_token":"secret-access-token","expires_in":7200}"#
                    }
                    _ => {
                        assert!(first_line.starts_with("POST /cgi-bin/message/send"));
                        r#"{"errcode":60020,"errmsg":"not allow to access from your ip"}"#
                    }
                };
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                stream.write_all(resp.as_bytes()).expect("write response");
            }
        });

        let mut cfg = sample_app_config(WeComAppMsgType::Text, format!("http://{addr}"));
        cfg.corpsecret = Some(format!("super-secret-leak-check-{addr}"));
        let payload = sample_payload();

        let err1 = send_wecom_app(
            &cfg,
            &payload,
            Duration::from_secs(3),
            &EffectiveNotifyProxy::Default,
        )
        .unwrap_err();
        let msg1 = err1.to_string();
        assert!(msg1.contains("40001"));
        assert!(!msg1.contains("super-secret-leak-check"));

        let err2 = send_wecom_app(
            &cfg,
            &payload,
            Duration::from_secs(3),
            &EffectiveNotifyProxy::Default,
        )
        .unwrap_err();
        let msg2 = err2.to_string();
        assert!(msg2.contains("60020"));
        assert!(!msg2.contains("super-secret-leak-check"));
        assert!(!msg2.contains("secret-access-token"));

        handle.join().expect("join mock wecom err");
    }

    #[test]
    fn delivers_wecom_app_through_socks5_proxy() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock wecom api");
        let addr = listener.local_addr().expect("mock addr");

        let handle = thread::spawn(move || {
            for idx in 0..2 {
                let (mut stream, _) = listener.accept().expect("accept proxied wecom request");
                stream
                    .set_read_timeout(Some(Duration::from_secs(3)))
                    .expect("set timeout");
                let req = read_full_http_request(&mut stream);
                let first_line = req.lines().next().unwrap_or("");
                let body = if idx == 0 {
                    assert!(first_line.starts_with("GET /cgi-bin/gettoken"));
                    r#"{"errcode":0,"errmsg":"ok","access_token":"proxied-tok","expires_in":7200}"#
                } else {
                    assert!(first_line
                        .starts_with("POST /cgi-bin/message/send?access_token=proxied-tok"));
                    r#"{"errcode":0,"errmsg":"ok","msgid":"msg-proxy"}"#
                };
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                stream.write_all(resp.as_bytes()).expect("write response");
            }
        });

        let socks = super::proxy::test_socks5::MockSocks5Server::start(
            Some(("wecom", "wecom-pass")),
            Some(addr),
            4,
        );
        let proxy = EffectiveNotifyProxy::Socks5(
            crate::config::parse_socks5_proxy_url(
                "proxy",
                &format!("socks5h://wecom:wecom-pass@{}", socks.addr),
            )
            .expect("parse socks5 proxy"),
        );

        let mut cfg = sample_app_config(
            WeComAppMsgType::Text,
            "http://qyapi.example.test".to_string(),
        );
        cfg.corpsecret = Some(format!("proxied-secret-{}", socks.addr));
        send_wecom_app(&cfg, &sample_payload(), Duration::from_secs(4), &proxy)
            .expect("wecom app delivery via socks5 succeeds");

        let recorded = socks.connects.lock().unwrap().clone();
        assert!(!recorded.is_empty());
        assert_eq!(recorded[0].atyp, 0x03);
        assert_eq!(recorded[0].host, "qyapi.example.test");
        assert_eq!(recorded[0].port, 80);

        drop(socks);
        handle.join().expect("join mock wecom api");
    }

    fn read_full_http_request(stream: &mut std::net::TcpStream) -> String {
        let mut raw = Vec::new();
        let mut chunk = [0u8; 1024];
        let header_end = loop {
            let read = stream.read(&mut chunk).expect("read headers");
            assert!(read > 0, "unexpected EOF while reading headers");
            raw.extend_from_slice(&chunk[..read]);
            if let Some(pos) = raw.windows(4).position(|window| window == b"\r\n\r\n") {
                break pos + 4;
            }
        };
        let header_text = String::from_utf8_lossy(&raw[..header_end]);
        let content_length = header_text
            .lines()
            .find_map(|line| {
                let (name, value) = line.split_once(':')?;
                if name.eq_ignore_ascii_case("content-length") {
                    value.trim().parse::<usize>().ok()
                } else {
                    None
                }
            })
            .unwrap_or(0);
        while raw.len() < header_end + content_length {
            let read = stream.read(&mut chunk).expect("read body");
            assert!(read > 0, "unexpected EOF while reading body");
            raw.extend_from_slice(&chunk[..read]);
        }
        String::from_utf8_lossy(&raw).into_owned()
    }
}
