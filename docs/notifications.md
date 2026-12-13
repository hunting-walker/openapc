# OpenAPC Notification Channels

OpenAPC supports local terminal broadcasts and asynchronous external delivery across four channel types: **Webhooks**, **WeCom Self-Built Applications**, **SMTP Email**, and **Command / Script Hooks**.

## Architecture & Delivery Behavior

- **Local broadcasts (`[notify] all = true`)**: Calls system `wall` for logged-in terminal sessions. Controlled in `openapc.toml` (not `notifications.toml`).
- **Asynchronous external worker**: External notifications run on a dedicated background worker thread (bounded queue capacity `64`) so slow or unreachable networks during a power outage never block UPS polling or host shutdown.
- **Per-(channel, event) cooldown**: Prevents duplicate alert floods. `shutdown_started` always bypasses cooldown (`cooldown_secs = 0` disables cooldown globally or per channel).
- **Startup noise suppression**: Initial startup `online` samples are suppressed, while recoveries from `on_battery` or `communication_lost` notify normally.

---

## File Layout & Security Model

In the packaged setup, `openapc.toml` delegates external notifications to a separate mode `0600` file:

```toml
[notify]
all = false
config_file = "/etc/openapc/notifications.toml"
```

- Changes made in the Web UI (**Settings → Notifications**) or via `/api/v1/notify/*` are persisted atomically to `notifications.toml` with mode `0600` and take effect immediately without restarting `openapc-agent`.
- If `config_file` is omitted, inline `[[notify.*]]` tables in `openapc.toml` remain supported for backward compatibility (but cannot be mixed with `config_file`).
- For security, `url_file`, `bearer_token_file`, `corpsecret_file`, `password_file`, `proxy_file`, and `[[commands]]` hooks can only be created or modified directly in local host TOML files (rejected with `403 Forbidden` over HTTP).

---

## Global Defaults & Subscribable Events

Top-level keys in `notifications.toml`:

```toml
# Optional hostname override (defaults to system hostname)
# hostname = "nas-01"

# Default delivery timeout in seconds (must be > 0 when channels exist)
timeout_secs = 8

# Default per-(channel, event) cooldown in seconds (0 disables)
cooldown_secs = 60

# Optional default SOCKS5 proxy for external network channels
# proxy = "socks5h://127.0.0.1:1080"
# proxy_file = "/etc/openapc/notify/socks5.proxy"
```

### SOCKS5 Proxy Support

External network channels (`[[webhooks]]`, `[[wecom_apps]]`, and `[[emails]]`) support routing through a SOCKS5 proxy. Local `[[commands]]` hooks run directly on the host without proxy injection.

- **Schemes**:
  - `socks5://[user:pass@]host[:port]` — resolves target hostnames locally, then tunnels through SOCKS5.
  - `socks5h://[user:pass@]host[:port]` — sends target hostnames to the SOCKS5 proxy for remote DNS resolution.
  - Default port is `1080` when omitted. Optional RFC 1929 `user:pass` authentication is supported (each up to 255 bytes; percent-encoded characters in URLs are decoded).
- **Precedence & Direct Bypass**:
  - Per-channel `proxy_file` > per-channel `proxy` > global `proxy_file` > global `proxy`.
  - Any `[[webhooks]]`, `[[wecom_apps]]`, or `[[emails]]` channel can set `proxy = "direct"` (or `"none"`) to bypass the global default proxy (and system proxy env vars for HTTP channels). `"direct"` is not valid for the global `proxy` setting.
- **SMTP TLS via SOCKS5**: `[[emails]]` tunnels TCP through SOCKS5 while continuing to verify TLS/STARTTLS certificates against the configured SMTP `host`.
- **Credential Privacy**: Raw proxy URLs and passwords are never returned by `/api/v1/config` or `/api/v1/notify/config` (only masked previews such as `socks5h://***@host:1080` or `"direct"` are exposed), and `proxy_file` paths are locked to host TOML files (`403 Forbidden` over HTTP).

When `events` is omitted on a channel, it subscribes to the **8 default events**:

```toml
events = [
  "online",
  "on_battery",
  "low_battery",
  "runtime_low",
  "output_load_high",
  "communication_lost",
  "shutdown_scheduled",
  "shutdown_started",
]
```

All 14 subscribable `EventKind` names:
`online`, `on_battery`, `low_battery`, `runtime_low`, `output_load_high`, `communication_lost`, `device_conflict`, `shutdown_scheduled`, `shutdown_started`, `runtime_calibration_started`, `runtime_calibration_finished`, `runtime_calibration_aborted`, `runtime_calibration_failed`, `info`.

---

## 1. Webhooks (`[[webhooks]]`)

### Supported Presets

| Preset | Wire format / target | Extra options |
| --- | --- | --- |
| `generic` (default) | Structured JSON payload (schema below) | `bearer_token`, `headers` |
| `bark` | Bark JSON (`title`, `body`, `group = "OpenAPC"`) | `bearer_token`, `headers` |
| `ntfy` | Plain text body with `Title`, `Priority`, `Tags` headers | `bearer_token`, `headers` |
| `gotify` | Gotify JSON (`title`, `message`, `priority`) | `bearer_token`, `headers` |
| `feishu` | Feishu / Lark bot `msg_type = "text"` JSON | `headers` |
| `dingtalk` | DingTalk bot `msgtype = "text"` JSON | `headers` |
| `discord` | Discord webhook `content` markdown block | `headers` |
| `slack` | Slack webhook `text` markdown block | `headers` |
| `telegram` | Telegram Bot API `sendMessage` JSON | `chat_id` (required unless embedded in URL) |
| `wecom` | WeCom group bot `msgtype = "text"` (compatible with WeCom and WeChat plugin) | Checks WeCom `errcode` in JSON response |
| `wecom_markdown` | WeCom group bot `msgtype = "markdown"` | Checks WeCom `errcode` |
| `wecom_markdown_v2` | WeCom group bot `msgtype = "markdown_v2"` | Checks WeCom `errcode` |
| `wecom_news` | WeCom group bot `msgtype = "news"` (compatible with WeChat plugin) | Optional `card_url` |
| `wecom_template_card` | WeCom group bot `msgtype = "template_card"` | Optional `card_url` |

### Example TOML

```toml
[[webhooks]]
name = "feishu"
enabled = true
preset = "feishu"
url = "https://open.feishu.cn/open-apis/bot/v2/hook/your-secret-token"
# url_file = "/etc/openapc/notify/feishu.url"
# bearer_token = "optional-token"
# bearer_token_file = "/etc/openapc/notify/webhook.token"
# chat_id = "123456789"       # required for preset = "telegram" unless in URL
# card_url = "https://ups.example.com"  # optional link for wecom_news / wecom_template_card
# headers = { X-OpenAPC-Env = "prod" }
# events = ["online", "on_battery", "low_battery", "shutdown_started"]
# timeout_secs = 8
# cooldown_secs = 60
```

### `generic` JSON Payload Schema

```json
{
  "service": "openapc",
  "hostname": "nas-01",
  "event": "on_battery",
  "severity": "warning",
  "title": "[OpenAPC] nas-01: On Battery",
  "message": "UPS switched to battery power",
  "summary": "...",
  "timestamp_secs": 1760000000,
  "ups": {
    "line_state": "on_battery",
    "model": "Back-UPS BK650M2_CH",
    "serial": "8B2637C58194",
    "battery_capacity_percent": 99,
    "battery_voltage_volts": 13.7,
    "runtime_remaining_secs": 1313,
    "load_percent": 18
  }
}
```

(`ups` is `null` if no UPS snapshot is available, such as on initial communication failure.)

---

## 2. WeCom Self-Built Applications (`[[wecom_apps]]`)

Sends alerts through the official WeCom `cgi-bin/gettoken` and `cgi-bin/message/send` APIs, caching `access_token` in memory and automatically refreshing on token expiration.

### Options

- `corpid`: Enterprise CorpID (required).
- `corpsecret` or `corpsecret_file`: Application secret (one is required).
- `agentid`: Numeric application `agentid` (required, `>= 1`).
- `msgtype`: `"text"` (default, WeChat plugin compatible), `"textcard"` (WeChat plugin compatible), `"markdown"`, `"news"` (WeChat plugin compatible), or `"template_card"`.
- `touser`, `toparty`, `totag`: Target recipients. If all three are omitted, `touser` defaults to `"@all"`.
- `safe`: Boolean (`true` sets `safe = 1` on `msgtype = "text"`).
- `enable_duplicate_check`, `duplicate_check_interval` (`1..=14400` seconds).
- `card_url`: Optional jump URL used by `textcard`, `news`, and `template_card`.
- `api_base_url`: Defaults to `"https://qyapi.weixin.qq.com"`. Override to route through a reverse proxy with a trusted egress IP.

```toml
[[wecom_apps]]
name = "wecom-ops"
enabled = true
corpid = "ww1234567890abcdef"
# corpsecret = "your-app-secret"
corpsecret_file = "/etc/openapc/notify/wecom.secret"
agentid = 1000002
msgtype = "textcard"
touser = "@all"
card_url = "https://ups.example.com"
# api_base_url = "https://qyapi.weixin.qq.com"
```

---

## 3. SMTP Email (`[[emails]]`)

Supports `starttls` (default port `587`), `tls` (SMTPS, default port `465`), and `none` (plain SMTP, default port `25` for trusted local relays). Uses `rustls` TLS.

```toml
[[emails]]
name = "ops-mail"
enabled = true
host = "smtp.example.com"
port = 587
security = "starttls"
username = "alerts@example.com"
# password = "app-specific-password"
password_file = "/etc/openapc/notify/smtp.pass"
from = "OpenAPC <alerts@example.com>"
to = ["admin@example.com"]
# subject_prefix = "[OpenAPC]"
```

---

## 4. Command / Script Hooks (`[[commands]]`)

Executes local scripts/programs (analogous to PowerChute command files) in their own Unix process group. If execution exceeds `timeout_secs`, OpenAPC terminates the process group (`SIGKILL`) and drains `stderr` concurrently (capped at 512 bytes for error diagnostics).

- **Read-only in Web UI**: Must be edited directly in `notifications.toml` (or `openapc.toml`).
- **Systemd `ProtectHome=true`**: Place hook scripts outside `/home` (e.g. `/usr/local/bin/`) when running under the packaged `openapc-agent.service`.

```toml
[[commands]]
name = "custom-hook"
enabled = true
program = "/usr/local/bin/openapc-hook.sh"
args = ["--notify"]
events = ["on_battery", "online", "low_battery", "shutdown_started"]
timeout_secs = 10
cooldown_secs = 60
```

### Environment Variables Passed to Hooks

| Variable | Description | Availability |
| --- | --- | --- |
| `OPENAPC_EVENT_KIND` | Event kind (or `"test"` for test notifications) | Always |
| `OPENAPC_EVENT_SEVERITY` | `"success"`, `"warning"`, `"error"`, or `"neutral"` | Always |
| `OPENAPC_EVENT_TITLE` | Formatted alert title (`[OpenAPC] <host>: <label>`) | Always |
| `OPENAPC_EVENT_MESSAGE` | Event message string | Always |
| `OPENAPC_EVENT_SUMMARY` | Multi-line human-readable summary | Always |
| `OPENAPC_EVENT_TIMESTAMP_SECS` | Unix epoch seconds | Always |
| `OPENAPC_HOSTNAME` | Effective notification hostname | Always |
| `OPENAPC_UPS_LINE_STATE` | `"online"`, `"on_battery"`, or `"unknown"` | When snapshot present |
| `OPENAPC_UPS_MODEL` | UPS model string | When snapshot has `model` |
| `OPENAPC_UPS_SERIAL` | UPS serial string | When snapshot has `serial` |
| `OPENAPC_UPS_BATTERY_PERCENT` | Battery capacity (`0..=100`) | When snapshot has capacity |
| `OPENAPC_UPS_BATTERY_VOLTAGE` | Battery voltage formatted with 2 decimals | When snapshot has voltage |
| `OPENAPC_UPS_RUNTIME_SECS` | Estimated remaining runtime in seconds | When snapshot has runtime |
| `OPENAPC_UPS_LOAD_PERCENT` | Output load percentage | When snapshot has load |

---

## Testing Notifications

Test all enabled channels or a single named channel via the Web UI (**Settings → Notifications → Test**) or the REST API:

```bash
TOKEN="$(sudo cat /etc/openapc/api.token)"
curl -X POST -H "Authorization: Bearer $TOKEN" -H 'Content-Type: application/json' \
  -d '{"channel":"feishu"}' \
  http://127.0.0.1:6547/api/v1/notify/test
```

See [packaging/notifications.toml.example](../packaging/notifications.toml.example) for the complete annotated template.
