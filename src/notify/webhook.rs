use std::io::Read;
use std::time::Duration;

use reqwest::header::{HeaderMap, HeaderName, HeaderValue, AUTHORIZATION, CONTENT_TYPE};
use serde_json::{json, Value};

use crate::config::{validate_http_url, WebhookNotifyConfig, WebhookPreset};
use crate::{app_error, AppResult};

use super::proxy::{self, EffectiveNotifyProxy};
use super::{read_secret_file, wecom, NotificationPayload};

const MAX_HTTP_RESPONSE_BYTES: u64 = 64 * 1024;

pub(super) fn send_webhook(
    config: &WebhookNotifyConfig,
    payload: &NotificationPayload,
    timeout: Duration,
    proxy: &EffectiveNotifyProxy,
) -> AppResult<()> {
    let url = resolve_webhook_url(config)?;
    let bearer_token = resolve_bearer_token(config)?;
    let client = proxy::build_http_client(timeout, proxy, "webhook")?;

    let mut headers = HeaderMap::new();
    for (name, value) in &config.headers {
        let header_name = HeaderName::from_bytes(name.as_bytes()).map_err(|err| {
            app_error(format!(
                "invalid webhook header name {name:?} on channel {}: {err}",
                config.name
            ))
        })?;
        let mut header_value = HeaderValue::from_str(value).map_err(|err| {
            app_error(format!(
                "invalid webhook header value for {name:?} on channel {}: {err}",
                config.name
            ))
        })?;
        header_value.set_sensitive(true);
        headers.insert(header_name, header_value);
    }
    if let Some(token) = &bearer_token {
        let mut auth_value = HeaderValue::from_str(&format!("Bearer {token}"))
            .map_err(|err| app_error(format!("invalid webhook bearer token header: {err}")))?;
        auth_value.set_sensitive(true);
        headers.insert(AUTHORIZATION, auth_value);
    }

    let request = match build_webhook_body(config, payload) {
        WebhookBody::Json(body) => client.post(&url).headers(headers).json(&body),
        WebhookBody::PlainText {
            body,
            extra_headers,
        } => {
            for (name, value) in extra_headers {
                if let (Ok(header_name), Ok(header_value)) = (
                    HeaderName::from_bytes(name.as_bytes()),
                    HeaderValue::from_str(&value),
                ) {
                    headers.entry(header_name).or_insert(header_value);
                }
            }
            headers
                .entry(CONTENT_TYPE)
                .or_insert(HeaderValue::from_static("text/plain; charset=utf-8"));
            client.post(&url).headers(headers).body(body)
        }
    };

    let response = request.send().map_err(|err| {
        let sanitized = proxy::sanitize_proxy_error(&err.without_url().to_string(), proxy);
        app_error(format!("webhook request failed: {sanitized}"))
    })?;

    let status = response.status();
    let mut raw_body = Vec::new();
    response
        .take(MAX_HTTP_RESPONSE_BYTES)
        .read_to_end(&mut raw_body)
        .map_err(|err| app_error(format!("failed to read webhook response body: {err}")))?;
    let text = String::from_utf8_lossy(&raw_body).into_owned();
    if status.is_success() {
        if config.preset.is_wecom() {
            wecom::check_wecom_api_error(&text, "wecom webhook")?;
        }
        Ok(())
    } else {
        let mut snippet = summarize_body(&text);
        if let Some(token) = bearer_token.as_deref().filter(|t| t.len() >= 4) {
            snippet = snippet.replace(token, "***");
        }
        if snippet.is_empty() {
            Err(app_error(format!(
                "webhook returned HTTP {}",
                status.as_u16()
            )))
        } else {
            Err(app_error(format!(
                "webhook returned HTTP {}: {snippet}",
                status.as_u16()
            )))
        }
    }
}

enum WebhookBody {
    Json(Value),
    PlainText {
        body: String,
        extra_headers: Vec<(&'static str, String)>,
    },
}

fn build_webhook_body(config: &WebhookNotifyConfig, payload: &NotificationPayload) -> WebhookBody {
    let summary = payload.summary();
    match config.preset {
        WebhookPreset::Generic => WebhookBody::Json(build_generic_payload(payload, &summary)),
        WebhookPreset::Bark => WebhookBody::Json(json!({
            "title": payload.title,
            "body": summary,
            "group": "OpenAPC",
        })),
        WebhookPreset::Ntfy => {
            let priority = match payload.severity {
                "error" => "urgent",
                "warning" => "high",
                _ => "default",
            };
            let tags = match payload.severity {
                "error" => "rotating_light,zap",
                "warning" => "warning,zap",
                "success" => "white_check_mark,zap",
                _ => "bell",
            };
            WebhookBody::PlainText {
                body: summary,
                extra_headers: vec![
                    ("Title", payload.title.clone()),
                    ("Priority", priority.to_string()),
                    ("Tags", tags.to_string()),
                ],
            }
        }
        WebhookPreset::Gotify => {
            let priority = match payload.severity {
                "error" => 8,
                "warning" => 5,
                _ => 2,
            };
            WebhookBody::Json(json!({
                "title": payload.title,
                "message": summary,
                "priority": priority,
            }))
        }
        WebhookPreset::WeCom => WebhookBody::Json(json!({
            "msgtype": "text",
            "text": {
                "content": wecom::build_text_content(payload, wecom::WECOM_TEXT_MAX_BYTES),
            }
        })),
        WebhookPreset::WeComMarkdown => WebhookBody::Json(json!({
            "msgtype": "markdown",
            "markdown": {
                "content": wecom::build_markdown_content(
                    payload,
                    wecom::WECOM_WEBHOOK_MARKDOWN_MAX_BYTES,
                ),
            }
        })),
        WebhookPreset::WeComMarkdownV2 => WebhookBody::Json(json!({
            "msgtype": "markdown_v2",
            "markdown_v2": {
                "content": wecom::build_markdown_v2_content(
                    payload,
                    wecom::WECOM_WEBHOOK_MARKDOWN_MAX_BYTES,
                ),
            }
        })),
        WebhookPreset::WeComNews => WebhookBody::Json(json!({
            "msgtype": "news",
            "news": wecom::build_news_value(payload, config.card_url.as_deref()),
        })),
        WebhookPreset::WeComTemplateCard => WebhookBody::Json(json!({
            "msgtype": "template_card",
            "template_card": wecom::build_template_card_value(payload, config.card_url.as_deref()),
        })),
        WebhookPreset::Feishu => WebhookBody::Json(json!({
            "msg_type": "text",
            "content": {
                "text": format!("{}\n\n{}", payload.title, summary),
            }
        })),
        WebhookPreset::DingTalk => WebhookBody::Json(json!({
            "msgtype": "text",
            "text": {
                "content": format!("{}\n\n{}", payload.title, summary),
            }
        })),
        WebhookPreset::Discord => WebhookBody::Json(json!({
            "content": format!("**{}**\n```text\n{}\n```", payload.title, summary),
        })),
        WebhookPreset::Slack => WebhookBody::Json(json!({
            "text": format!("*{}*\n```{}```", payload.title, summary),
        })),
        WebhookPreset::Telegram => {
            let text = format!("{}\n\n{}", payload.title, summary);
            match &config.chat_id {
                Some(chat_id) => WebhookBody::Json(json!({
                    "chat_id": chat_id,
                    "text": text,
                })),
                None => WebhookBody::Json(json!({ "text": text })),
            }
        }
    }
}

fn build_generic_payload(payload: &NotificationPayload, summary: &str) -> Value {
    let ups = payload.snapshot.as_ref().map(|snapshot| {
        json!({
            "line_state": snapshot.line_state.to_string(),
            "model": snapshot.model,
            "serial": snapshot.serial,
            "battery_capacity_percent": snapshot.battery_capacity_percent,
            "battery_voltage_volts": snapshot.battery_voltage_volts,
            "runtime_remaining_secs": snapshot.runtime_remaining_secs,
            "load_percent": snapshot.load_percent,
        })
    });
    json!({
        "service": "openapc",
        "hostname": payload.hostname,
        "event": payload.event_kind,
        "severity": payload.severity,
        "title": payload.title,
        "message": payload.message,
        "summary": summary,
        "timestamp_secs": payload.timestamp_secs,
        "ups": ups,
    })
}

fn resolve_webhook_url(config: &WebhookNotifyConfig) -> AppResult<String> {
    let url = if let Some(path) = &config.url_file {
        read_secret_file(path)?
    } else if let Some(url) = &config.url {
        url.trim().to_string()
    } else {
        return Err(app_error(format!(
            "webhook channel {} has no url or url_file configured",
            config.name
        )));
    };
    validate_http_url(&format!("webhook channel {} URL", config.name), &url)?;
    Ok(url)
}

fn resolve_bearer_token(config: &WebhookNotifyConfig) -> AppResult<Option<String>> {
    if let Some(path) = &config.bearer_token_file {
        Ok(Some(read_secret_file(path)?))
    } else {
        Ok(config.bearer_token.clone())
    }
}

fn summarize_body(text: &str) -> String {
    let normalized = text.split_whitespace().collect::<Vec<_>>().join(" ");
    wecom::truncate_utf8_bytes(&normalized, 160)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::mpsc;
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

    fn sample_config(preset: WebhookPreset, url: String) -> WebhookNotifyConfig {
        WebhookNotifyConfig {
            name: "test".to_string(),
            enabled: true,
            preset,
            url: Some(url),
            url_file: None,
            bearer_token: Some("secret-token".to_string()),
            bearer_token_file: None,
            chat_id: Some("12345".to_string()),
            card_url: None,
            headers: BTreeMap::new(),
            proxy: None,
            proxy_file: None,
            events: vec![EventKind::OnBattery],
            timeout_secs: Some(5),
            cooldown_secs: Some(0),
        }
    }

    #[test]
    fn builds_expected_payloads_for_presets() {
        let payload = sample_payload();
        for preset in [
            WebhookPreset::Generic,
            WebhookPreset::Bark,
            WebhookPreset::Gotify,
            WebhookPreset::WeCom,
            WebhookPreset::WeComMarkdown,
            WebhookPreset::WeComMarkdownV2,
            WebhookPreset::WeComNews,
            WebhookPreset::WeComTemplateCard,
            WebhookPreset::Feishu,
            WebhookPreset::DingTalk,
            WebhookPreset::Discord,
            WebhookPreset::Slack,
            WebhookPreset::Telegram,
        ] {
            let cfg = sample_config(preset, "http://127.0.0.1/hook".to_string());
            match build_webhook_body(&cfg, &payload) {
                WebhookBody::Json(value) => {
                    let rendered = value.to_string();
                    assert!(
                        rendered.contains("nas-01"),
                        "preset {preset:?} missing host"
                    );
                }
                WebhookBody::PlainText { .. } => panic!("expected JSON for {preset:?}"),
            }
        }

        let ntfy_cfg = sample_config(WebhookPreset::Ntfy, "http://127.0.0.1/topic".to_string());
        match build_webhook_body(&ntfy_cfg, &payload) {
            WebhookBody::PlainText {
                body,
                extra_headers,
            } => {
                assert!(body.contains("82%"));
                assert!(extra_headers
                    .iter()
                    .any(|(k, v)| *k == "Priority" && v == "high"));
            }
            WebhookBody::Json(_) => panic!("expected plain text for ntfy"),
        }
    }

    #[test]
    fn delivers_webhook_over_http_with_bearer_header_and_handles_http_errors() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock webhook server");
        let addr = listener.local_addr().expect("mock webhook addr");
        let (tx, rx) = mpsc::channel();

        let handle = thread::spawn(move || {
            for response_status in ["200 OK", "500 Internal Server Error"] {
                let (mut stream, _) = listener.accept().expect("accept webhook request");
                stream
                    .set_read_timeout(Some(Duration::from_secs(3)))
                    .expect("set read timeout");
                let req = read_full_http_request(&mut stream);
                tx.send(req).expect("send captured request");
                let resp = format!(
                    "HTTP/1.1 {response_status}\r\nContent-Length: 4\r\nConnection: close\r\n\r\nbody"
                );
                stream.write_all(resp.as_bytes()).expect("write response");
            }
        });

        let cfg = sample_config(WebhookPreset::Generic, format!("http://{addr}/notify"));
        let payload = sample_payload();
        send_webhook(
            &cfg,
            &payload,
            Duration::from_secs(3),
            &EffectiveNotifyProxy::Default,
        )
        .expect("first webhook succeeds");
        let captured = rx.recv().expect("captured request");
        assert!(captured
            .to_ascii_lowercase()
            .contains("authorization: bearer secret-token"));
        assert!(captured.contains("\"event\":\"on_battery\""));
        assert!(captured.contains("\"battery_capacity_percent\":82"));

        let err = send_webhook(
            &cfg,
            &payload,
            Duration::from_secs(3),
            &EffectiveNotifyProxy::Default,
        )
        .expect_err("second webhook should fail with 500");
        assert!(err.to_string().contains("500"));
        let _ = rx.recv();
        handle.join().expect("join mock webhook server");
    }

    #[test]
    fn builds_expected_wecom_preset_payloads() {
        let payload = sample_payload();

        let text_cfg = sample_config(WebhookPreset::WeCom, "http://127.0.0.1/hook".to_string());
        let WebhookBody::Json(text_val) = build_webhook_body(&text_cfg, &payload) else {
            panic!("expected json");
        };
        assert_eq!(text_val["msgtype"], "text");
        assert!(text_val["text"]["content"]
            .as_str()
            .unwrap()
            .contains("Battery: 82%"));

        let md_cfg = sample_config(
            WebhookPreset::WeComMarkdown,
            "http://127.0.0.1/hook".to_string(),
        );
        let WebhookBody::Json(md_val) = build_webhook_body(&md_cfg, &payload) else {
            panic!("expected json");
        };
        assert_eq!(md_val["msgtype"], "markdown");
        assert!(md_val["markdown"]["content"]
            .as_str()
            .unwrap()
            .contains("<font color=\"warning\">"));

        let md2_cfg = sample_config(
            WebhookPreset::WeComMarkdownV2,
            "http://127.0.0.1/hook".to_string(),
        );
        let WebhookBody::Json(md2_val) = build_webhook_body(&md2_cfg, &payload) else {
            panic!("expected json");
        };
        assert_eq!(md2_val["msgtype"], "markdown_v2");
        let md2_content = md2_val["markdown_v2"]["content"].as_str().unwrap();
        assert!(!md2_content.contains("<font"));
        assert!(md2_content.contains("| Field | Value |"));

        let mut news_cfg = sample_config(
            WebhookPreset::WeComNews,
            "http://127.0.0.1/hook".to_string(),
        );
        news_cfg.card_url = Some("https://nas.example.com/ups".to_string());
        let WebhookBody::Json(news_val) = build_webhook_body(&news_cfg, &payload) else {
            panic!("expected json");
        };
        assert_eq!(news_val["msgtype"], "news");
        assert_eq!(
            news_val["news"]["articles"][0]["url"],
            "https://nas.example.com/ups"
        );

        let mut card_cfg = sample_config(
            WebhookPreset::WeComTemplateCard,
            "http://127.0.0.1/hook".to_string(),
        );
        card_cfg.card_url = Some("https://nas.example.com/ups".to_string());
        let WebhookBody::Json(card_val) = build_webhook_body(&card_cfg, &payload) else {
            panic!("expected json");
        };
        assert_eq!(card_val["msgtype"], "template_card");
        assert_eq!(card_val["template_card"]["card_type"], "text_notice");
        assert_eq!(
            card_val["template_card"]["card_action"]["url"],
            "https://nas.example.com/ups"
        );
    }

    #[test]
    fn rejects_wecom_webhook_http_200_nonzero_errcode() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock wecom server");
        let addr = listener.local_addr().expect("mock wecom addr");

        let handle = thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept request");
            stream
                .set_read_timeout(Some(Duration::from_secs(3)))
                .expect("set read timeout");
            let _ = read_full_http_request(&mut stream);
            let body = r#"{"errcode":93000,"errmsg":"invalid webhook url"}"#;
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            stream.write_all(resp.as_bytes()).expect("write response");
        });

        let cfg = sample_config(WebhookPreset::WeCom, format!("http://{addr}/webhook/send"));
        let err = send_webhook(
            &cfg,
            &sample_payload(),
            Duration::from_secs(3),
            &EffectiveNotifyProxy::Default,
        )
        .expect_err("nonzero errcode must fail");
        assert!(err.to_string().contains("93000"));
        handle.join().expect("join mock wecom server");
    }

    #[test]
    fn delivers_webhook_through_socks5_proxy_and_masks_auth_errors() {
        let http_listener = TcpListener::bind("127.0.0.1:0").expect("bind mock webhook");
        let http_addr = http_listener.local_addr().expect("mock webhook addr");
        let (tx, rx) = mpsc::channel();

        let http_handle = thread::spawn(move || {
            let (mut stream, _) = http_listener.accept().expect("accept webhook via socks5");
            stream
                .set_read_timeout(Some(Duration::from_secs(3)))
                .expect("set read timeout");
            let req = read_full_http_request(&mut stream);
            tx.send(req).expect("send captured request");
            let resp = "HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok";
            stream.write_all(resp.as_bytes()).expect("write response");
        });

        let socks = super::proxy::test_socks5::MockSocks5Server::start(
            Some(("hookuser", "hook-secret-pw")),
            Some(http_addr),
            2,
        );

        let cfg = sample_config(
            WebhookPreset::Generic,
            "http://hook.example.test/notify".to_string(),
        );
        let good_proxy = EffectiveNotifyProxy::Socks5(
            crate::config::parse_socks5_proxy_url(
                "proxy",
                &format!("socks5h://hookuser:hook-secret-pw@{}", socks.addr),
            )
            .expect("parse good proxy"),
        );
        send_webhook(&cfg, &sample_payload(), Duration::from_secs(4), &good_proxy)
            .expect("webhook delivery via socks5 succeeds");
        let captured = rx.recv().expect("captured proxied webhook request");
        assert!(captured.contains("\"event\":\"on_battery\""));

        let bad_proxy = EffectiveNotifyProxy::Socks5(
            crate::config::parse_socks5_proxy_url(
                "proxy",
                &format!("socks5h://hookuser:wrong-secret-pw@{}", socks.addr),
            )
            .expect("parse bad proxy"),
        );
        let err = send_webhook(&cfg, &sample_payload(), Duration::from_secs(4), &bad_proxy)
            .expect_err("bad socks5 auth must fail");
        assert!(!err.to_string().contains("wrong-secret-pw"));

        let recorded = socks.connects.lock().unwrap().clone();
        assert_eq!(recorded.len(), 1);
        assert_eq!(recorded[0].atyp, 0x03);
        assert_eq!(recorded[0].host, "hook.example.test");
        assert_eq!(recorded[0].port, 80);

        socks.join();
        http_handle.join().expect("join mock webhook");
    }

    fn read_full_http_request(stream: &mut std::net::TcpStream) -> String {
        let mut raw = Vec::new();
        let mut chunk = [0u8; 1024];
        let header_end = loop {
            let read = stream.read(&mut chunk).expect("read webhook headers");
            assert!(read > 0, "unexpected EOF while reading webhook headers");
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
            let read = stream.read(&mut chunk).expect("read webhook body");
            assert!(read > 0, "unexpected EOF while reading webhook body");
            raw.extend_from_slice(&chunk[..read]);
        }
        String::from_utf8_lossy(&raw).into_owned()
    }
}
