# OpenAPC REST API & SSE Reference

When `[web] enabled = true`, `openapc-agent` exposes a bearer-token authenticated REST API and Server-Sent Events (SSE) stream under `/api/v1`.

## Authentication & Permissions

Every request under `/api/v1/*` requires an HTTP header:

```text
Authorization: Bearer <token>
```

Tokens are compared in constant time against keys loaded at startup from `OPENAPC_API_TOKEN_FILE` / `[web.auth]` (`default` key) and `[web.auth.keys.<name>]`. Missing or invalid tokens return `401 Unauthorized`.

### Permission Matrix

Every mutating endpoint checks **both** the authenticated key's `access` level and the global switch in `[web]`:

| Operation class | Required key `access` | Required `[web]` switch |
| --- | --- | --- |
| Read-only (`GET` endpoints & `/api/v1/stream`) | `read-only`, `write`, or `power-off` | None (`web.enabled = true`) |
| General config, notification config/test, event read/delete, PowerChute settings, self-test, calibration, energy reset | `write` or `power-off` | `allow_writes = true` |
| UPS output power-off (`POST /api/v1/ups/output-shutdowns`) | `power-off` | `allow_power_off = true` |

Mutating operations record an audit entry in the event log with the authenticated key name: `audit(key=<name>): <action>`.

### Web UI Token Storage

The Web UI stores the entered bearer token in browser `sessionStorage` by default. Enabling **Remember key on this device** stores the key and API base URL in `localStorage`; only use this option on a trusted browser profile.

### Error Envelope & Common Status Codes

Error responses return JSON:

```json
{
  "error": "descriptive error message"
}
```

| Status | Meaning |
| --- | --- |
| `401 Unauthorized` | Missing or invalid bearer token. |
| `403 Forbidden` | Key access or global `[web]` safety switch denies the operation, setting is read-only/restricted, or an HTTP request attempted to create/modify `*_file` secret paths or `command` notification channels. |
| `404 Not Found` | Unknown endpoint, unknown event/setting ID, or PowerChute USB HID route accessed when `ups.driver != "usb"`. |
| `409 Conflict` | Notification channel name already exists on `POST /api/v1/notify/channels`. |
| `502 Bad Gateway` | Hardware driver error while reading/writing the UPS device. |
| `503 Service Unavailable` | `GET /api/v1/ups/snapshot` called before the first UPS snapshot has been collected. |

---

## Endpoint Reference

### Auth & Health

| Method & Path | Access | Description |
| --- | --- | --- |
| `GET /api/v1/auth/session` | Read | Returns `{ key_name, access, can_read, can_write, can_power_off }`. |
| `GET /api/v1/health` | Read | Returns agent/UPS health (`starting`, `healthy`, `degraded`, `stale`), `driver`, `line_state`, `latest_snapshot_timestamp_secs`, `last_successful_snapshot_timestamp_secs`, `snapshot_age_secs`, `stale_after_secs` (`max(poll_interval_secs * 3, 15)`), and `device_conflicts`. |

### UPS Telemetry, History & Energy

| Method & Path | Access | Description |
| --- | --- | --- |
| `GET /api/v1/ups/snapshot` | Read | Latest UPS snapshot, `shutdown_status` (`idle`, `pending`, `started`), and `runtime_calibration_status` (`idle`, `running`, `finished`, `aborted`, `failed`). |
| `GET /api/v1/ups/history` | Read | Telemetry history points. Optional query parameter `?since_secs=<unix_secs>` returns only points strictly newer than `since_secs`. |
| `POST /api/v1/ups/energy-resets` | Write | Resets the accumulated `energy_kwh` counter to `0.0` and writes an audit event. |

### Events

| Method & Path | Access | Description |
| --- | --- | --- |
| `GET /api/v1/events` | Read | Lists up to 500 recent events. Query params: `limit` (`1..=500`, default `100`), `since_secs`, `until_secs`, `kind`, `severity`. |
| `PUT /api/v1/events/{id}` | Write | Body `{"read": true \| false}`. Updates read state and persists to `<event_log>.state.json` when `event_log` is configured. |
| `POST /api/v1/events/read` | Write | Marks all current events as read and persists read state. |
| `DELETE /api/v1/events/{id}` | Write | Deletes a single event and rewrites `event_log` when configured. |
| `DELETE /api/v1/events` | Write | Clears all events and rewrites `event_log` when configured. |

#### Event Kinds & Severities

| `kind` | `severity` | Trigger |
| --- | --- | --- |
| `online` | `success` | Utility power restored (`on_battery` or `unknown` -> `online`, or recovery from startup `degraded`). |
| `on_battery` | `warning` | UPS transitioned onto battery power. |
| `low_battery` | `error` | Battery capacity confirmed at or below `ups.low_battery_percent` (2 consecutive samples). |
| `runtime_low` | `error` | Remaining runtime confirmed at or below `ups.low_runtime_secs` (2 consecutive samples). |
| `output_load_high` | `warning` | UPS load crossed above `ups.output_load_threshold_percent`. |
| `communication_lost` | `error` | UPS polling failed or initial connection failed on daemon startup. |
| `device_conflict` | `warning` | Another Linux process (e.g. `upowerd`, `apcupsd`) holds the same UPS device open. |
| `shutdown_scheduled` | `warning` | Low thresholds confirmed; host shutdown countdown started. |
| `shutdown_started` | `error` | Shutdown deadline reached; host shutdown sequence initiated (or dry-run logged). |
| `runtime_calibration_started` | `warning` | Runtime calibration started via API. |
| `runtime_calibration_finished` | `success` | Runtime calibration completed. |
| `runtime_calibration_aborted` | `warning` | Runtime calibration aborted. |
| `runtime_calibration_failed` | `error` | Runtime calibration reported failure. |
| `info` | `neutral` | Informational lifecycle messages, recovery notices, cancellations, and `audit(key=...): ...` records. |

### Configuration

| Method & Path | Access | Description |
| --- | --- | --- |
| `GET /api/v1/config` | Read | Returns effective sanitized runtime configuration (`agent`, `history`, `ups`, `shutdown`, `notify`, `web`). Secret values are omitted; `notify.channels` shows summaries only. |
| `GET /api/v1/config/general-settings` | Read | Lists metadata and current values for the 8 live-editable general settings. |
| `GET /api/v1/config/general-settings/{name}` | Read | Reads one general setting (e.g. `ups.low_battery_percent`). |
| `PUT /api/v1/config/general-settings/{name}` | Write | Body `{"value": "..."}` (string, number, or boolean). Validates, persists atomically with `.bak` backup, reloads in memory, and records an audit event. |

### External Notifications

| Method & Path | Access | Description |
| --- | --- | --- |
| `GET /api/v1/notify/config` | Read | Returns notification defaults (including masked SOCKS5 proxy status), secret-source metadata (without exposing raw secrets), supported event names, webhook presets, WeCom app message types, email security modes, and channel details. |
| `PUT /api/v1/notify/settings` | Write | Updates `{ all, hostname, timeout_secs, cooldown_secs, proxy?, clear_proxy? }`. |
| `POST /api/v1/notify/channels` | Write | Creates a `webhook`, `wecom_app`, or `email` channel (`409` on duplicate name; supports optional `proxy` / `clear_proxy`). |
| `PUT /api/v1/notify/channels/{name}` | Write | Updates an existing `webhook`, `wecom_app`, or `email` channel (omitting `proxy` with `clear_proxy` unset preserves existing proxy config). |
| `DELETE /api/v1/notify/channels/{name}` | Write | Deletes an existing `webhook`, `wecom_app`, or `email` channel. |
| `POST /api/v1/notify/test` | Write | Body `{}` or `{"channel": "<name>"}`. Dispatches a synchronous test notification to all enabled channels or the named channel and returns per-channel delivery results. |

> **Security Guards (`403 Forbidden`)**:
> - `command` channels execute local binaries and are read-only over HTTP (`POST`/`PUT`/`DELETE` rejected).
> - Creating or modifying `url_file`, `bearer_token_file`, `corpsecret_file`, `password_file`, or `proxy_file` paths is rejected over HTTP; configure `*_file` paths directly in host TOML files. Updating non-secret fields on a channel that already uses a `*_file` path is allowed if the path is unchanged.

### PowerChute HID Settings & UPS Controls (USB `hiddev` Only)

When `ups.driver != "usb"`, these endpoints return `404 Not Found`.

| Method & Path | Access | Description |
| --- | --- | --- |
| `GET /api/v1/powerchute/settings` | Read | Lists all mapped PowerChute HID usages with availability, range/allowed values, `general_write` flag, raw value, and decoded label/unit. |
| `GET /api/v1/powerchute/settings/{name}` | Read | Reads one setting by PowerChute name or alias (e.g. `battery`, `sensitivity`, `APC_TEST_SCHEDULE`). |
| `PUT /api/v1/powerchute/settings/{name}` | Write | Body `{"value": "low"}` (accepts decoded labels, aliases, unit suffixes, or raw integers). Restricted to settings with `general_write = true` (`risk == "config"` or `APC_TEST_SCHEDULE`). |
| `GET /api/v1/ups/shutdown-target` | Read | Reads the selected PowerChute HID shutdown target path and current register value. |
| `POST /api/v1/ups/self-tests` | Write | Runs the PowerChute 2-second clear-then-write battery self-test sequence (`TEST`: write `0`, sleep 2s, write `1`). |
| `POST /api/v1/ups/runtime-calibrations` | Write | Starts a UPS runtime calibration (`TEST`: write `0`, sleep 2s, write `2`) and spawns a background status watcher. |
| `DELETE /api/v1/ups/runtime-calibrations/current` | Write | Aborts a running UPS runtime calibration (`TEST`: write `0`, then `3`). |
| `POST /api/v1/ups/output-shutdowns` | Power-Off | Body `{"seconds": 120}` (`seconds >= 0`). Schedules UPS output power-off using the PowerChute shutdown target. |

---

## Server-Sent Events (`GET /api/v1/stream`)

`GET /api/v1/stream` streams live updates using standard SSE (`text/event-stream`), sending a `"keep-alive"` comment every 20 seconds and setting `Cache-Control: no-cache` and `X-Accel-Buffering: no`.

| SSE `event:` name | JSON Payload | Trigger |
| --- | --- | --- |
| `snapshot` | `{ "health": <HealthResponse>, "snapshot": <SnapshotResponse \| null>, "history_point": <HistoryPoint \| null> }` | Agent poll cycle completes. |
| `health` | `{ "health": <HealthResponse> }` | Health status changes (including stale detection every 5s) or communication lost. |
| `config` | `{ "config": <ConfigResponse> }` | Configuration updated via API. |
| `events` | Tagged union on `"kind"`: `added` (`{kind:"added", event}`), `read_changed` (`{kind:"read_changed", id, read}`), `all_read` (`{kind:"all_read"}`), `deleted` (`{kind:"deleted", id}`), `cleared` (`{kind:"cleared"}`) | Event added, read state changed, deleted, or cleared. |
| `resync` | `{ "reason": "lagged" }` | Client lagged behind the internal broadcast buffer (capacity 64); clients should re-fetch REST state. |

> Note: When placing nginx in front of `openapc-agent`, disable proxy buffering on `/api/v1/stream` (`proxy_buffering off; proxy_cache off;`). See [packaging/nginx/openapc-frontend.conf.example](../packaging/nginx/openapc-frontend.conf.example).

---

## `curl` Examples

### Read-Only Queries

```bash
TOKEN="$(sudo cat /etc/openapc/api.token)"

curl -H "Authorization: Bearer $TOKEN" http://127.0.0.1:6547/api/v1/auth/session
curl -H "Authorization: Bearer $TOKEN" http://127.0.0.1:6547/api/v1/health
curl -H "Authorization: Bearer $TOKEN" http://127.0.0.1:6547/api/v1/ups/snapshot
curl -H "Authorization: Bearer $TOKEN" 'http://127.0.0.1:6547/api/v1/ups/history?since_secs=1760000000'
curl -H "Authorization: Bearer $TOKEN" 'http://127.0.0.1:6547/api/v1/events?limit=50&severity=error'
curl -H "Authorization: Bearer $TOKEN" http://127.0.0.1:6547/api/v1/config
curl -H "Authorization: Bearer $TOKEN" http://127.0.0.1:6547/api/v1/powerchute/settings
curl -H "Authorization: Bearer $TOKEN" http://127.0.0.1:6547/api/v1/powerchute/settings/battery
curl -H "Authorization: Bearer $TOKEN" http://127.0.0.1:6547/api/v1/ups/shutdown-target
```

### SSE Stream

```bash
curl -N -H "Authorization: Bearer $TOKEN" http://127.0.0.1:6547/api/v1/stream
```

### Write Operations (`write` or `power-off` key + `web.allow_writes = true`)

```bash
# Update general setting
curl -X PUT -H "Authorization: Bearer $TOKEN" -H 'Content-Type: application/json' \
  -d '{"value": 20}' \
  http://127.0.0.1:6547/api/v1/config/general-settings/ups.low_battery_percent

# Update PowerChute setting
curl -X PUT -H "Authorization: Bearer $TOKEN" -H 'Content-Type: application/json' \
  -d '{"value": "low"}' \
  http://127.0.0.1:6547/api/v1/powerchute/settings/sensitivity

# Event read/delete operations
EVENT_ID="..."
curl -X PUT -H "Authorization: Bearer $TOKEN" -H 'Content-Type: application/json' \
  -d '{"read": true}' \
  "http://127.0.0.1:6547/api/v1/events/$EVENT_ID"
curl -X POST -H "Authorization: Bearer $TOKEN" http://127.0.0.1:6547/api/v1/events/read
curl -X DELETE -H "Authorization: Bearer $TOKEN" "http://127.0.0.1:6547/api/v1/events/$EVENT_ID"
curl -X DELETE -H "Authorization: Bearer $TOKEN" http://127.0.0.1:6547/api/v1/events

# UPS diagnostics & test notification
curl -X POST -H "Authorization: Bearer $TOKEN" http://127.0.0.1:6547/api/v1/ups/self-tests
curl -X POST -H "Authorization: Bearer $TOKEN" http://127.0.0.1:6547/api/v1/ups/runtime-calibrations
curl -X DELETE -H "Authorization: Bearer $TOKEN" http://127.0.0.1:6547/api/v1/ups/runtime-calibrations/current
curl -X POST -H "Authorization: Bearer $TOKEN" -H 'Content-Type: application/json' \
  -d '{"channel": "bark"}' \
  http://127.0.0.1:6547/api/v1/notify/test
```

### UPS Output Power-Off (`power-off` key + `web.allow_power_off = true`)

```bash
curl -X POST -H "Authorization: Bearer $TOKEN" -H 'Content-Type: application/json' \
  -d '{"seconds": 120}' \
  http://127.0.0.1:6547/api/v1/ups/output-shutdowns
```
