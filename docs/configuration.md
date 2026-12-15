# OpenAPC Configuration Reference

`openapc-agent` reads configuration from TOML (recommended) or legacy INI files.

## Configuration Discovery Order

1. Explicit `--config PATH` passed on the command line
2. `/etc/openapc/openapc.toml`
3. `/usr/local/etc/openapc/openapc.toml`
4. Built-in defaults (`AgentConfig::default()`) if no file is found

Command-line flags passed to `openapc-agent` override values loaded from the configuration file. See [CLI Reference](cli.md) for all flags.

- Files ending in `.toml` are parsed as TOML.
- Any other extension falls back to the legacy INI parser (`[section]` + `key=value`).
- Annotated reference templates are maintained at [packaging/openapc.toml.example](../packaging/openapc.toml.example) and [packaging/notifications.toml.example](../packaging/notifications.toml.example) (installed to `/usr/share/doc/openapc/` by the `.deb` package or `/usr/local/share/doc/openapc/` by `packaging/install.sh`).

---

## Complete Section Reference

### `[ups]`

| Key | Default | Valid values / range | Notes |
| --- | --- | --- | --- |
| `driver` | `"mock"` (in code) / `"usb"` (packaged template) | `"usb"`, `"serial"`, `"mock"` | Driver selection (`hidraw`/`microlink_usb` map to `"usb"`; `microlink_serial` maps to `"serial"`). |
| `usb_device` | Auto-detect | Path such as `"/dev/usb/hiddev0"` or `"/dev/hidraw0"` | A `hiddev` path uses standard USB HID / PowerChute; a `hidraw` path uses USB MicroLink. When omitted, OpenAPC probes the first APC `hiddev` device and falls back to the first APC `hidraw` MicroLink device. |
| `usb_report_id` | `0` | `0..=255` | MicroLink USB `hidraw` report ID. Leave at default unless your device requires a custom report layout. |
| `usb_report_size` | `64` | Integer >= 1 | MicroLink USB `hidraw` report buffer size in bytes. |
| `serial_port` | None | Path such as `"/dev/ttyUSB0"` | Required when `driver = "serial"`. |
| `serial_baud` | Auto-probe | e.g. `9600`, `57600`, `2400` | When omitted, OpenAPC probes MicroLink at `9600` and `57600` baud, then falls back to UPSLink at `2400` baud. Setting `2400` selects UPSLink directly. |
| `mock_state_file` | None | File path | Optional for `driver = "mock"`. Reads `key=value` snapshot fields (`line_state`, `battery_capacity_percent`, `runtime_remaining_secs`, `load_percent`, etc.). Uses a built-in `online` snapshot when omitted. |
| `low_runtime_secs` | `300` | `0..=86400` (seconds) | Remaining runtime threshold while `on_battery`. Live-editable via Web UI/API. |
| `low_battery_percent` | `15` | `0..=100` (%) | Battery capacity threshold while `on_battery`. Live-editable via Web UI/API. |
| `output_load_threshold_percent` | `100` | `20..=100` (%) | Event-only threshold. Records an `output_load_high` event when current UPS load exceeds this value; does not trigger shutdown. Live-editable via Web UI/API. |
| `turn_off_on_shutdown` | `false` | `true` / `false` | Opt-in UPS output power-off during automatic host shutdown. Only attempted when `shutdown.execute = true` as well. |
| `turn_off_delay_secs` | `120` | Non-negative integer (seconds) | Delay sent to the UPS before it cuts output power. When both `shutdown.execute` and `ups.turn_off_on_shutdown` are `true`, must be strictly greater than `shutdown.grace_secs.div_ceil(60).max(1) * 60`. |

### `[shutdown]`

| Key | Default | Valid values / range | Notes |
| --- | --- | --- | --- |
| `execute` | `false` | `true` / `false` | Safety switch. `false` runs in dry-run mode (logs planned commands without shutting down the host or powering off the UPS). |
| `delay_secs` | `60` | `0..=86400` (seconds) | Delay after low thresholds are confirmed before starting the host shutdown sequence. Live-editable via Web UI/API. |
| `grace_secs` | `10` | `0..=86400` (seconds) | Additional grace interval added to the countdown and used when queuing `/sbin/shutdown -h +N` before requesting UPS output power-off and immediate shutdown. Live-editable via Web UI/API. |

#### Shutdown Policy State Machine

The shutdown policy in `src/agent/shutdown_policy.rs` operates conservatively to avoid false triggers from transient sensor glitches:

1. **Confirmation**: While `line_state == "on_battery"` (and not an online self-test/calibration where `ac_present=1`), OpenAPC requires **2 consecutive low samples** (`battery_capacity_percent <= low_battery_percent` or `runtime_remaining_secs <= low_runtime_secs`) before entering `Pending` (`shutdown_scheduled` event). A missing (`None`) sample before confirmation resets the counter; once confirmed, hysteresis (`+3%` battery / `+30s` runtime) prevents chatter around the boundary.
2. **Pending Countdown**: Total countdown is `delay_secs + grace_secs` (tracked monotonically via `Instant`).
   - Cancelling `Pending` due to AC return requires **2 consecutive `online` samples**; a single `online` glitch does not abort a pending shutdown.
   - At the deadline, OpenAPC re-checks whether thresholds are still below their hysteresis recovery levels; if they recovered, the pending shutdown is cancelled (`Idle`).
   - If UPS communication is lost (`Err` or `line_state == "unknown"`) while `Pending` and the deadline expires, OpenAPC proceeds to execute the scheduled shutdown and retries every 5 seconds on failure.
3. **Execution (`Started`)**: When the deadline is reached and thresholds are still low (and no online calibration/self-test is active):
   - Emits `shutdown_started` (which bypasses external notification cooldowns and flushes up to 3s when `shutdown.execute = true`).
   - If `shutdown.execute = true`:
     - Queues host shutdown (`/sbin/shutdown -h +<ceil(grace_secs / 60).max(1)>`).
     - If `ups.turn_off_on_shutdown = true`, requests delayed UPS output shutdown (`ups.turn_off_delay_secs`).
     - Executes immediate host shutdown.
   - If `shutdown.execute = false`, logs a dry-run planned command instead.
4. **Online Recovery**: If input power returns `online` while in `Started` (for example in dry-run mode or when the host remained up), OpenAPC attempts `/sbin/shutdown -c` (when `shutdown.execute = true`) and resets the state to `Idle`.

### `[agent]`

| Key | Default | Valid values / range | Notes |
| --- | --- | --- | --- |
| `poll_interval_secs` | `5` | `1..=3600` (seconds) | UPS telemetry polling interval. Live-editable via Web UI/API. |

### `[events]`

| Key | Default | Valid values / range | Notes |
| --- | --- | --- | --- |
| `event_log` | `None` (in code) / `"/var/log/openapc/events.log"` (packaged) | File path | Persistent event log. On startup, OpenAPC loads up to the trailing 1 MiB (capped at 500 events in memory) and restores read/unread state from a `<event_log>.state.json` sidecar file. |

### `[history]`

| Key | Default | Valid values / range | Notes |
| --- | --- | --- | --- |
| `log_file` | `None` (in code) / `"/var/log/openapc/history.jsonl"` (packaged) | File path | Persistent dashboard telemetry history (`battery_capacity_percent`, `runtime_remaining_secs`, `load_percent`, `line_state`). If omitted while `[events] event_log` is set, defaults to `history.jsonl` in the same directory as `event_log`. |
| `retention_hours` | `24` | Integer >= 1 (hours) | Retention window for in-memory and on-disk telemetry history. Live-editable via Web UI/API. |

Energy consumption (`energy_kwh`) is integrated in memory using monotonic `Instant` deltas (bounded to 300 seconds across sample gaps) and can be reset via `POST /api/v1/ups/energy-resets`.

### `[notify]`

| Key | Default | Valid values / range | Notes |
| --- | --- | --- | --- |
| `all` | `false` | `true` / `false` | Sends local terminal broadcasts via `wall` when power events occur. Live-editable via Web UI/API. |
| `config_file` | `None` (in code) / `"/etc/openapc/notifications.toml"` (packaged) | File path | Dedicated mode `0600` file for external notification defaults and channels. Relative paths resolve relative to `openapc.toml`. |

> **Important**: `[notify] config_file` cannot be combined with inline external notification keys (`hostname`, `timeout_secs`, `cooldown_secs`, `proxy`, `proxy_file`) or inline `[[notify.webhooks]]` / `[[notify.wecom_apps]]` / `[[notify.commands]]` / `[[notify.emails]]` tables in `openapc.toml`. Keep external notification config in `notifications.toml` when `config_file` is set.

See [Notification Channels](notifications.md) for the complete `notifications.toml` schema.

### `[web]`

| Key | Default | Valid values / range | Notes |
| --- | --- | --- | --- |
| `enabled` | `false` (in code) / `true` (packaged) | `true` / `false` | Enables the Axum REST API, SSE stream, and Web UI server. |
| `bind` | `"127.0.0.1:6547"` | Single `IP:port` string or TOML array of `IP:port` strings | Supports binding multiple addresses, e.g. `bind = ["127.0.0.1:6547", "10.0.0.3:6547"]`. Keep loopback-only unless protected by a trusted network or reverse proxy. |
| `static_dir` | `None` | Directory path | Serves a built frontend directory containing `index.html`. When set, takes precedence over the compile-time `embedded-ui` bundle. |
| `allow_writes` | `false` | `true` / `false` | Global safety cap for config writes, notification management, event mutations, self-tests, calibration, and energy reset. |
| `allow_power_off` | `false` | `true` / `false` | Separate global safety cap for `POST /api/v1/ups/output-shutdowns`. Independent of `shutdown.execute`. |

### `[web.auth]` and `[web.auth.keys.<name>]`

| Key | Default | Valid values / range | Notes |
| --- | --- | --- | --- |
| `mode` | `"bearer"` | `"bearer"` | Only bearer token authentication is supported. |
| `token_file` | `None` (packaged `/etc/openapc/api.token`) | File path | Token file for the legacy `"default"` key. When `OPENAPC_API_TOKEN_FILE` is set in the environment (as done by systemd `LoadCredential`), it takes precedence over `web.auth.token_file`. |
| `access` | Derived if omitted on legacy key; `"read-only"` on named keys | `"read-only"`, `"write"`, `"power-off"` | Hierarchical access level. If omitted on the legacy `[web.auth]` key, access is derived from `allow_writes` / `allow_power_off` for backward compatibility; set it explicitly before enabling named write keys. |

Additional named keys can be defined under `[web.auth.keys.<name>]`:

```toml
[web]
enabled = true
bind = "127.0.0.1:6547"
allow_writes = true
allow_power_off = true

[web.auth]
mode = "bearer"
token_file = "/etc/openapc/api.token"
access = "read-only"

[web.auth.keys.viewer]
token_file = "/etc/openapc/keys/viewer.token"
access = "read-only"

[web.auth.keys.operator]
token_file = "/etc/openapc/keys/operator.token"
access = "write"

[web.auth.keys.admin]
token_file = "/etc/openapc/keys/admin.token"
access = "power-off"
```

Authentication rules:
- Key names may contain only ASCII letters, digits, `-`, and `_`.
- Each token file must contain a single non-empty bearer token (surrounding whitespace is trimmed on load).
- Duplicate tokens across keys are rejected at startup.
- **Double-gate enforcement**: both the authenticated key's `access` level and the corresponding global switch (`web.allow_writes` or `web.allow_power_off`) must allow an operation.
- Changes to token files or `[web.auth*]` require restarting `openapc-agent`.

---

## Live-Editable vs Restart-Required Settings

### Live-Editable (Web UI / REST API)

The following settings can be modified at runtime via `PUT /api/v1/config/general-settings/{name}` (and **Settings → General** in the Web UI), provided `web.allow_writes = true` and a `write` or `power-off` key is used:

- `agent.poll_interval_secs`
- `history.retention_hours`
- `ups.low_runtime_secs`
- `ups.low_battery_percent`
- `ups.output_load_threshold_percent`
- `shutdown.delay_secs`
- `shutdown.grace_secs`
- `notify.all`

Runtime changes take effect immediately in memory and are persisted atomically to the active config file (preserving inline comments and saving a `<config>.bak` backup).

External notification defaults and `webhook` / `wecom_app` / `email` channels can also be updated live via `/api/v1/notify/*` (and **Settings → Notifications**), persisted atomically with mode `0600` to `notifications.toml` (when `notify.config_file` is set).

### Restart-Required (Manual File Edits Only)

Changes to the following settings must be edited directly on the host and applied by restarting `openapc-agent`:

- `[ups]` driver, device paths, USB report layout, serial baud rate, `turn_off_on_shutdown`, `turn_off_delay_secs`
- `[shutdown] execute`
- `[events] event_log`, `[history] log_file`
- `[notify] config_file` and `[[commands]]` hook definitions
- `[web]` enablement, `bind`, `static_dir`, `allow_writes`, `allow_power_off`, and `[web.auth*]` keys
- Secret file paths (`url_file`, `bearer_token_file`, `corpsecret_file`, `password_file`, `proxy_file`) — creating or changing these paths is explicitly blocked (`403 Forbidden`) over HTTP.

---

## Minimal Packaged Example

See [packaging/openapc.toml.example](../packaging/openapc.toml.example) for the full annotated configuration shipped with packages:

```toml
[ups]
driver = "usb"
low_runtime_secs = 300
low_battery_percent = 15
output_load_threshold_percent = 100
turn_off_on_shutdown = false
turn_off_delay_secs = 120

[shutdown]
execute = false
delay_secs = 60
grace_secs = 10

[agent]
poll_interval_secs = 5

[events]
event_log = "/var/log/openapc/events.log"

[history]
log_file = "/var/log/openapc/history.jsonl"
retention_hours = 24

[notify]
all = false
config_file = "/etc/openapc/notifications.toml"

[web]
enabled = true
bind = "127.0.0.1:6547"
allow_writes = false
allow_power_off = false

[web.auth]
mode = "bearer"
token_file = "/etc/openapc/api.token"
access = "read-only"
```
