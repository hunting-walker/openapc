use serde_json::{json, Value};

use crate::{app_error, AppResult};

use super::NotificationPayload;

pub(super) const DEFAULT_WECOM_CARD_URL: &str = "https://github.com/hunting-walker/openapc";
pub(super) const WECOM_TEXT_MAX_BYTES: usize = 2048;
pub(super) const WECOM_APP_MARKDOWN_MAX_BYTES: usize = 2048;
pub(super) const WECOM_WEBHOOK_MARKDOWN_MAX_BYTES: usize = 4096;

pub(super) fn effective_card_url(card_url: Option<&str>) -> &str {
    card_url
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or(DEFAULT_WECOM_CARD_URL)
}

pub(super) fn truncate_utf8_bytes(text: &str, max_bytes: usize) -> String {
    if text.len() <= max_bytes {
        return text.to_string();
    }
    if max_bytes == 0 {
        return String::new();
    }
    if max_bytes <= 3 {
        let end = text
            .char_indices()
            .map(|(idx, ch)| idx + ch.len_utf8())
            .take_while(|&end| end <= max_bytes)
            .last()
            .unwrap_or(0);
        return text[..end].to_string();
    }
    let limit = max_bytes - 3;
    let end = text
        .char_indices()
        .map(|(idx, ch)| idx + ch.len_utf8())
        .take_while(|&end| end <= limit)
        .last()
        .unwrap_or(0);
    format!("{}...", &text[..end])
}

pub(super) fn truncate_chars(text: &str, max_chars: usize) -> String {
    if max_chars == 0 {
        return String::new();
    }
    let count = text.chars().count();
    if count <= max_chars {
        return text.to_string();
    }
    if max_chars <= 3 {
        return text.chars().take(max_chars).collect();
    }
    let prefix: String = text.chars().take(max_chars - 3).collect();
    format!("{prefix}...")
}

pub(super) fn escape_html(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            '\'' => escaped.push_str("&#39;"),
            _ => escaped.push(ch),
        }
    }
    escaped
}

pub(super) fn escape_markdown_table_cell(text: &str) -> String {
    text.replace('|', "\\|").replace(['\r', '\n'], " ")
}

pub(super) fn build_text_content(payload: &NotificationPayload, max_bytes: usize) -> String {
    let full = format!("{}\n\n{}", payload.title, payload.summary());
    truncate_utf8_bytes(&full, max_bytes)
}

pub(super) fn build_markdown_content(payload: &NotificationPayload, max_bytes: usize) -> String {
    let severity_color = match payload.severity {
        "error" | "warning" => "warning",
        "success" => "info",
        _ => "comment",
    };
    let mut lines = vec![
        format!("### {}", payload.title),
        format!(
            "<font color=\"{severity_color}\">{}</font>",
            payload.message
        ),
        format!("> Host: `{}`", payload.hostname),
        format!("> Event: `{}` ({})", payload.event_kind, payload.severity),
    ];
    if let Some(snapshot) = &payload.snapshot {
        if let Some(model) = &snapshot.model {
            lines.push(format!("> UPS: {model}"));
        }
        lines.push(format!("> Line State: `{}`", snapshot.line_state));
        if let Some(capacity) = snapshot.battery_capacity_percent {
            lines.push(format!("> Battery: {capacity}%"));
        }
        if let Some(runtime) = snapshot.runtime_remaining_secs {
            let minutes = runtime / 60;
            let seconds = runtime % 60;
            lines.push(format!("> Runtime: {runtime}s ({minutes}m {seconds}s)"));
        }
        if let Some(load) = snapshot.load_percent {
            lines.push(format!("> Load: {load}%"));
        }
        if let Some(voltage) = snapshot.battery_voltage_volts {
            lines.push(format!("> Battery Voltage: {voltage:.2}V"));
        }
    }
    truncate_utf8_bytes(&lines.join("\n"), max_bytes)
}

pub(super) fn build_markdown_v2_content(payload: &NotificationPayload, max_bytes: usize) -> String {
    let mut lines = vec![
        format!("### {}", payload.title),
        String::new(),
        payload.message.clone(),
        String::new(),
        "| Field | Value |".to_string(),
        "| :--- | :--- |".to_string(),
        format!(
            "| Host | {} |",
            escape_markdown_table_cell(&payload.hostname)
        ),
        format!(
            "| Event | {} ({}) |",
            escape_markdown_table_cell(&payload.event_kind),
            payload.severity
        ),
    ];
    if let Some(snapshot) = &payload.snapshot {
        if let Some(model) = &snapshot.model {
            lines.push(format!("| UPS | {} |", escape_markdown_table_cell(model)));
        }
        lines.push(format!("| Line State | {} |", snapshot.line_state));
        if let Some(capacity) = snapshot.battery_capacity_percent {
            lines.push(format!("| Battery | {capacity}% |"));
        }
        if let Some(runtime) = snapshot.runtime_remaining_secs {
            let minutes = runtime / 60;
            let seconds = runtime % 60;
            lines.push(format!("| Runtime | {runtime}s ({minutes}m {seconds}s) |"));
        }
        if let Some(load) = snapshot.load_percent {
            lines.push(format!("| Load | {load}% |"));
        }
        if let Some(voltage) = snapshot.battery_voltage_volts {
            lines.push(format!("| Battery Voltage | {voltage:.2}V |"));
        }
    }
    truncate_utf8_bytes(&lines.join("\n"), max_bytes)
}

pub(super) fn build_news_value(payload: &NotificationPayload, card_url: Option<&str>) -> Value {
    json!({
        "articles": [
            {
                "title": truncate_utf8_bytes(&payload.title, 128),
                "description": truncate_utf8_bytes(&payload.summary(), 512),
                "url": effective_card_url(card_url),
            }
        ]
    })
}

pub(super) fn build_textcard_value(payload: &NotificationPayload, card_url: Option<&str>) -> Value {
    const MAX_DESC_BYTES: usize = 512;
    let msg_class = match payload.severity {
        "error" | "warning" => "highlight",
        _ => "normal",
    };

    let mut segments = Vec::new();
    let mut used_bytes = 0usize;

    let meta_text = format!(
        "Host: {} · {} ({})",
        payload.hostname, payload.event_kind, payload.severity
    );
    let meta_div = format_html_div("gray", &meta_text, MAX_DESC_BYTES);
    used_bytes += meta_div.len();
    segments.push(meta_div);

    let msg_budget = MAX_DESC_BYTES.saturating_sub(used_bytes);
    if msg_budget > 0 {
        let msg_div = format_html_div(msg_class, &payload.message, msg_budget);
        if !msg_div.is_empty() {
            used_bytes += msg_div.len();
            segments.push(msg_div);
        }
    }

    if let Some(snapshot) = &payload.snapshot {
        let mut metrics = vec![format!("State: {}", snapshot.line_state)];
        if let Some(capacity) = snapshot.battery_capacity_percent {
            metrics.push(format!("Bat: {capacity}%"));
        }
        if let Some(runtime) = snapshot.runtime_remaining_secs {
            let minutes = runtime / 60;
            let seconds = runtime % 60;
            metrics.push(format!("Run: {minutes}m{seconds}s"));
        }
        if let Some(load) = snapshot.load_percent {
            metrics.push(format!("Load: {load}%"));
        }
        if let Some(model) = &snapshot.model {
            metrics.push(format!("UPS: {model}"));
        }
        let remaining = MAX_DESC_BYTES.saturating_sub(used_bytes);
        if remaining > 0 {
            let metrics_div = format_html_div("normal", &metrics.join(" · "), remaining);
            if !metrics_div.is_empty() {
                segments.push(metrics_div);
            }
        }
    }

    json!({
        "title": truncate_utf8_bytes(&payload.title, 128),
        "description": segments.concat(),
        "url": effective_card_url(card_url),
    })
}

fn format_html_div(class_name: &str, raw_text: &str, max_bytes: usize) -> String {
    let prefix = format!("<div class=\"{class_name}\">");
    let suffix = "</div>";
    let overhead = prefix.len() + suffix.len();
    if max_bytes <= overhead {
        return String::new();
    }
    let content_budget = max_bytes - overhead;
    let escaped = escape_html(raw_text);
    let fitted = if escaped.len() <= content_budget {
        escaped
    } else {
        // Fit raw text first, then escape and ensure escaped output fits content_budget.
        let mut candidate_bytes = content_budget;
        loop {
            let truncated = truncate_utf8_bytes(raw_text, candidate_bytes);
            let escaped_candidate = escape_html(&truncated);
            if escaped_candidate.len() <= content_budget {
                break escaped_candidate;
            }
            if candidate_bytes == 0 {
                break String::new();
            }
            candidate_bytes = candidate_bytes.saturating_sub(4);
        }
    };
    format!("{prefix}{fitted}{suffix}")
}

pub(super) fn build_template_card_value(
    payload: &NotificationPayload,
    card_url: Option<&str>,
) -> Value {
    let desc_color = match payload.severity {
        "error" | "warning" => 2,
        "success" => 3,
        _ => 0,
    };

    let mut card = json!({
        "card_type": "text_notice",
        "source": {
            "desc": "OpenAPC",
            "desc_color": desc_color,
        },
        "main_title": {
            "title": truncate_chars(&payload.short_title, 26),
            "desc": truncate_chars(&payload.message, 30),
        },
        "card_action": {
            "type": 1,
            "url": effective_card_url(card_url),
        }
    });

    if let Some(snapshot) = &payload.snapshot {
        let emphasis = if let Some(capacity) = snapshot.battery_capacity_percent {
            Some((format!("{capacity}%"), "Battery"))
        } else {
            Some((
                truncate_chars(&snapshot.line_state.to_string(), 10),
                "Line State",
            ))
        };
        if let Some((title, desc)) = emphasis {
            card["emphasis_content"] = json!({
                "title": truncate_chars(&title, 10),
                "desc": desc,
            });
        }
    }

    let mut list = vec![
        horizontal_item("Host", &payload.hostname),
        horizontal_item(
            "Event",
            &format!("{} ({})", payload.event_kind, payload.severity),
        ),
    ];
    if let Some(snapshot) = &payload.snapshot {
        if let Some(model) = &snapshot.model {
            list.push(horizontal_item("UPS", model));
        }
        list.push(horizontal_item("State", &snapshot.line_state.to_string()));
        if let Some(runtime) = snapshot.runtime_remaining_secs {
            let minutes = runtime / 60;
            let seconds = runtime % 60;
            list.push(horizontal_item("Time", &format!("{minutes}m {seconds}s")));
        }
        if let Some(load) = snapshot.load_percent {
            list.push(horizontal_item("Load", &format!("{load}%")));
        }
    }
    list.truncate(6);
    card["horizontal_content_list"] = Value::Array(list);
    card
}

fn horizontal_item(keyname: &str, value: &str) -> Value {
    json!({
        "keyname": truncate_chars(keyname, 5),
        "value": truncate_chars(value, 26),
    })
}

pub(super) fn check_wecom_api_error(body: &str, context: &str) -> AppResult<()> {
    let trimmed = body.trim();
    if trimmed.is_empty() {
        return Err(app_error(format!(
            "{context} returned an empty response body"
        )));
    }
    let parsed = serde_json::from_str::<Value>(trimmed)
        .map_err(|err| app_error(format!("{context} returned invalid JSON: {err}")))?;
    let errcode = parsed
        .get("errcode")
        .and_then(Value::as_i64)
        .ok_or_else(|| app_error(format!("{context} response missing integer errcode")))?;
    if errcode == 0 {
        return Ok(());
    }
    let errmsg = parsed
        .get("errmsg")
        .and_then(Value::as_str)
        .unwrap_or("unknown error");
    Err(app_error(format!(
        "{context} returned errcode {errcode}: {errmsg}"
    )))
}

#[cfg(test)]
mod tests {
    use crate::events::{Event, EventKind};
    use crate::ups::{LineState, UpsSnapshot};

    use super::*;

    fn sample_payload() -> NotificationPayload {
        let event = Event::with_timestamp(
            1_760_000_000,
            EventKind::OnBattery,
            "UPS switched to battery <critical> & \"alert\"",
        );
        let snapshot = UpsSnapshot {
            line_state: LineState::OnBattery,
            battery_capacity_percent: Some(82),
            runtime_remaining_secs: Some(900),
            load_percent: Some(25),
            battery_voltage_volts: Some(13.4),
            model: Some("Back-UPS|BK650M2".to_string()),
            ..UpsSnapshot::default()
        };
        NotificationPayload::from_event(&event, "nas-01", Some(&snapshot))
    }

    #[test]
    fn truncates_utf8_on_char_boundaries() {
        let text = "中文告警信息测试";
        let truncated = truncate_utf8_bytes(text, 10);
        assert!(truncated.len() <= 10);
        assert!(truncated.ends_with("..."));
        assert!(std::str::from_utf8(truncated.as_bytes()).is_ok());
    }

    #[test]
    fn builds_valid_markdown_v2_without_font_tags_and_escapes_table() {
        let payload = sample_payload();
        let md_v2 = build_markdown_v2_content(&payload, WECOM_WEBHOOK_MARKDOWN_MAX_BYTES);
        assert!(!md_v2.contains("<font"));
        assert!(md_v2.contains("| Field | Value |"));
        assert!(md_v2.contains("Back-UPS\\|BK650M2"));
    }

    #[test]
    fn builds_well_formed_textcard_within_byte_limit() {
        let mut payload = sample_payload();
        payload.message = "电力异常告警：".repeat(60);
        let card = build_textcard_value(&payload, Some("https://nas.example.com/ups"));
        let desc = card["description"].as_str().expect("textcard description");
        assert!(desc.len() <= 512);
        assert_eq!(
            desc.matches("<div ").count(),
            desc.matches("</div>").count()
        );
        assert_eq!(card["url"].as_str(), Some("https://nas.example.com/ups"));
    }

    #[test]
    fn escapes_html_in_textcard() {
        let payload = sample_payload();
        let card = build_textcard_value(&payload, None);
        let desc = card["description"].as_str().expect("textcard description");
        assert!(desc.contains("&lt;critical&gt; &amp; &quot;alert&quot;"));
        assert_eq!(card["url"].as_str(), Some(DEFAULT_WECOM_CARD_URL));
    }

    #[test]
    fn builds_template_card_respecting_field_limits() {
        let payload = sample_payload();
        let card = build_template_card_value(&payload, None);
        assert_eq!(card["card_type"], "text_notice");
        assert_eq!(card["card_action"]["type"], 1);
        assert_eq!(card["card_action"]["url"], DEFAULT_WECOM_CARD_URL);
        assert!(
            card["main_title"]["title"]
                .as_str()
                .unwrap()
                .chars()
                .count()
                <= 26
        );
        assert!(card["main_title"]["desc"].as_str().unwrap().chars().count() <= 30);
        let items = card["horizontal_content_list"]
            .as_array()
            .expect("horizontal list");
        assert!(items.len() <= 6);
        for item in items {
            assert!(item["keyname"].as_str().unwrap().chars().count() <= 5);
            assert!(item["value"].as_str().unwrap().chars().count() <= 26);
        }
    }

    #[test]
    fn detects_wecom_api_errors() {
        check_wecom_api_error(r#"{"errcode":0,"errmsg":"ok"}"#, "wecom webhook")
            .expect("errcode 0 succeeds");
        let err = check_wecom_api_error(
            r#"{"errcode":93000,"errmsg":"invalid webhook url"}"#,
            "wecom webhook",
        )
        .unwrap_err();
        assert!(err.to_string().contains("93000"));
        assert!(err.to_string().contains("invalid webhook url"));
        assert!(check_wecom_api_error("", "wecom webhook").is_err());
        assert!(check_wecom_api_error("<html>502</html>", "wecom webhook").is_err());
        assert!(check_wecom_api_error(r#"{"errmsg":"no code"}"#, "wecom webhook").is_err());
    }
}
