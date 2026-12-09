# OpenAPC

OpenAPC is a Rust replacement effort for APC PowerChute Serial Shutdown agent
workflows. The current focus is local UPS monitoring and shutdown control
without Java.

## Notice

OpenAPC is an independent open-source project released under the MIT License
(see [`LICENSE`](LICENSE)). APC and PowerChute are trademarks of Schneider
Electric SE or its affiliates. OpenAPC is not affiliated with, endorsed by, or
sponsored by Schneider Electric.

Host shutdown and UPS output power-off affect running machines and attached
loads. Always verify UPS detection with `--probe` and test your configuration
with `[shutdown] execute = false` before enabling automated shutdowns.

## Current Status

Implemented and verified:

- Serial MicroLink probing at 9600/57600 baud.
- Serial UPSLink / Smart-UPS fallback at 2400 baud.
- USB APC standard HID UPS support through `hiddev`.
- USB auto-detection and daemon auto-reconnect (starts REST API / Web UI in
  `degraded` mode and keeps retrying when the UPS is temporarily disconnected;
  `--probe` and `--once` still fail fast).
- Safe probe mode that reads one snapshot and exits.
- Host shutdown scheduling, dry-run by default.
- Optional UPS output power-off scheduling for standard HID APC UPS devices.
- PowerChute-compatible HID shutdown target selection.
- Local bearer-token REST API and SSE stream (`/api/v1/stream`) for live
  snapshots, events, config, PowerChute settings, guarded UPS commands, and
  audit logs.
- Webhook, SMTP email, and timeout-enforced command notifications stored with
  `0600` TOML persistence (with `*_file` secret paths locked to local TOML on
  the host).
- Offline-capable Vue 3 Web UI bundled into the binary via `embedded-ui`.

Verified hardware:

- `051d:0002` APC Back-UPS `BK650M2_CH`
- Device path: `/dev/usb/hiddev0`
- Model: `Back-UPS BK650M2_CH`
- On-battery detection works.
- Power restored detection works.
- UPS output shutdown works while the UPS is on battery.
- After UPS output shutdown, AC restore brings the UPS output back automatically.

## Build

```bash
cargo build --bins
```

Release build for deployment:

```bash
cargo build --release --bins
```

The backend and frontend source layout is documented in
[`docs/architecture.md`](docs/architecture.md).

Run tests:

```bash
cargo test
```

## Safe Probe

USB auto-detection:

```bash
sudo ./target/debug/openapc-agent --driver usb --probe
```

Fixed device:

```bash
sudo ./target/debug/openapc-agent --driver usb --usb-device /dev/usb/hiddev0 --probe
```

Example output:

```text
driver=hiddev-usb
line_state=online
battery_capacity_percent=99
runtime_remaining_secs=1313
load_percent=18
model=Back-UPS BK650M2_CH
serial=8B2637C58194
raw_status=hiddev ac_present=1 discharging=0
```

`--probe` is read-only. It does not start the event loop, shut down the host,
or write UPS settings. If another process (such as Ubuntu Desktop's `upowerd` or
`apcupsd`) also holds the UPS device open, `--probe` prints a `warning=` line
and `openapc-agent` emits a `device_conflict` warning event plus a dashboard
banner; see [packaging/README.md](packaging/README.md) for desktop `upowerd`
mitigation notes.

## Shutdown Safety

Host shutdown is dry-run by default.

The agent only executes a real OS shutdown when one of these is set:

```bash
--execute-shutdown
```

or:

```toml
[shutdown]
execute = true
```

UPS output power-off is also opt-in. It is only attempted when both are true:

```toml
[shutdown]
execute = true

[ups]
turn_off_on_shutdown = true
```

If `execute = false`, UPS output power-off is skipped even when
`turn_off_on_shutdown = true`.

## Example Config

The complete annotated reference, including driver-specific and optional
settings, is [packaging/openapc.toml.example](packaging/openapc.toml.example).
Packaged installations also place it under the OpenAPC documentation directory.

```toml
[ups]
driver = "usb"
# Optional. If omitted, the agent auto-detects the APC USB UPS.
# usb_hiddev = "/dev/usb/hiddev0"

low_runtime_secs = 300
low_battery_percent = 15
# OpenAPC records an output-load event when the current UPS load exceeds this
# threshold. This does not control shutdown or UPS output power.
output_load_threshold_percent = 100

# Optional: after host shutdown is queued, request UPS output shutdown after
# this delay. Set this longer than shutdown.grace_secs and long enough for
# the host to halt cleanly.
turn_off_on_shutdown = false
turn_off_delay_secs = 120

[shutdown]
# Default is false. Keep this off while testing.
execute = false
delay_secs = 60
# Host shutdown is first queued this far into the future, then OpenAPC requests
# UPS delayed output shutdown, then OpenAPC asks the host to shut down now.
grace_secs = 10

[agent]
poll_interval_secs = 5

[events]
# Persistent event log. The web API restores recent events from this file on
# startup.
event_log = "/var/log/openapc/events.log"

[history]
# Persistent telemetry history used by dashboard charts.
log_file = "/var/log/openapc/history.jsonl"
# Retain dashboard telemetry history for this many hours.
retention_hours = 24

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

Run with a config file:

```bash
sudo ./target/debug/openapc-agent --config openapc.toml
```

## REST API

The agent can expose a local bearer-token protected REST API. The packaged
config enables it on `127.0.0.1:6547` and reads the token from
`/etc/openapc/api.token` or the systemd credential path in
`OPENAPC_API_TOKEN_FILE`.

The legacy token remains available as the `default` key. Additional keys can
have independent access levels:

```toml
[web]
allow_writes = true
allow_power_off = true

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

`read-only` permits GET requests, `write` also permits configuration and event
mutations, and `power-off` additionally permits UPS output shutdown. The
`allow_writes` and `allow_power_off` values remain global safety switches: both
the key access and the corresponding global switch must allow an operation.
Token files are loaded when the API starts and must contain one non-empty
bearer token each. Duplicate tokens are rejected.
The legacy `[web.auth] token_file` can also set `access`. When omitted, its
access is derived from the global switches to preserve existing deployments;
set it explicitly before enabling named write keys.

The dashboard stores a key in session storage by default. Selecting
`Remember key on this device` stores the key and API base in local storage;
only use that option on a trusted browser profile.

Read-only endpoints:

```bash
TOKEN="$(sudo cat /etc/openapc/api.token)"
curl -H "Authorization: Bearer $TOKEN" http://127.0.0.1:6547/api/v1/auth/session
curl -H "Authorization: Bearer $TOKEN" http://127.0.0.1:6547/api/v1/health
curl -H "Authorization: Bearer $TOKEN" http://127.0.0.1:6547/api/v1/events
curl -H "Authorization: Bearer $TOKEN" 'http://127.0.0.1:6547/api/v1/events?since_secs=1760000000&severity=error'
curl -H "Authorization: Bearer $TOKEN" http://127.0.0.1:6547/api/v1/ups/snapshot
curl -H "Authorization: Bearer $TOKEN" http://127.0.0.1:6547/api/v1/ups/history
curl -H "Authorization: Bearer $TOKEN" http://127.0.0.1:6547/api/v1/config
curl -H "Authorization: Bearer $TOKEN" http://127.0.0.1:6547/api/v1/powerchute/settings
curl -H "Authorization: Bearer $TOKEN" http://127.0.0.1:6547/api/v1/powerchute/settings/battery
curl -H "Authorization: Bearer $TOKEN" http://127.0.0.1:6547/api/v1/ups/shutdown-target
```

Event state endpoints update the web notification/event views. Event deletion
also rewrites the configured event log when `[events] event_log` is set. These
operations require a `write` or `power-off` key and `[web] allow_writes = true`.
Read state is persisted beside
the event log in an `events.log.state.json` sidecar file:

```bash
EVENT_ID="..."
curl -X PUT -H "Authorization: Bearer $TOKEN" -H 'Content-Type: application/json' \
  -d '{"read":true}' \
  "http://127.0.0.1:6547/api/v1/events/$EVENT_ID"

curl -X POST -H "Authorization: Bearer $TOKEN" \
  http://127.0.0.1:6547/api/v1/events/read

curl -X DELETE -H "Authorization: Bearer $TOKEN" \
  "http://127.0.0.1:6547/api/v1/events/$EVENT_ID"

curl -X DELETE -H "Authorization: Bearer $TOKEN" \
  http://127.0.0.1:6547/api/v1/events
```

Write endpoints require a `write` or `power-off` key and
`[web] allow_writes = true`:

```bash
curl -X PUT -H "Authorization: Bearer $TOKEN" -H 'Content-Type: application/json' \
  -d '{"value":"low"}' \
  http://127.0.0.1:6547/api/v1/powerchute/settings/sensitivity

curl -X POST -H "Authorization: Bearer $TOKEN" \
  http://127.0.0.1:6547/api/v1/ups/self-tests

curl -X POST -H "Authorization: Bearer $TOKEN" \
  http://127.0.0.1:6547/api/v1/ups/runtime-calibrations

curl -X DELETE -H "Authorization: Bearer $TOKEN" \
  http://127.0.0.1:6547/api/v1/ups/runtime-calibrations/current

curl -X POST -H "Authorization: Bearer $TOKEN" -H 'Content-Type: application/json' \
  -d '{"channel":"bark"}' \
  http://127.0.0.1:6547/api/v1/notify/test
```

## External Notifications

Beyond local event logs and optional `wall` broadcasts, `openapc-agent` can
deliver power and shutdown alerts asynchronously through three channel types.
In the packaged setup, `openapc.toml` references a dedicated mode `0600` file
via `[notify] config_file = "/etc/openapc/notifications.toml"` (see
[packaging/notifications.toml.example](packaging/notifications.toml.example)
for full examples), keeping webhook URLs and SMTP credentials out of
`openapc.toml` while remaining backward-compatible with inline `[[notify.*]]`
tables:

- **Webhooks (`[[webhooks]]`)**: supports `generic` (structured JSON),
  `feishu`, `bark`, `ntfy`, `gotify`, `wecom` (`text`, compatible with WeCom
  and WeChat plugin), `wecom_markdown`, `wecom_markdown_v2`, `wecom_news`,
  `wecom_template_card`, `dingtalk`, `discord`, `slack`, and `telegram` presets,
  plus optional `url_file` / `bearer_token_file` secret loading and `card_url`.
- **WeCom Application Messages (`[[wecom_apps]]`)**: sends messages via the
  official WeCom `gettoken` + `message/send` APIs with cached `access_token`
  reuse and automatic refresh, supporting `text`, `textcard`, `markdown`,
  `news`, and `template_card` formats, `touser` / `toparty` / `totag`
  targeting, `safe` / duplicate check options, `corpsecret_file`, and custom
  `api_base_url` proxies.
- **Command / script hooks (`[[commands]]`)**: runs external scripts with
  enforced timeout and `OPENAPC_*` event/snapshot environment variables
  (read-only in the Web UI for security).
- **SMTP email (`[[emails]]`)**: supports `starttls`, `tls` (SMTPS),
  and plain local relays, with inline `password` or `password_file` loading.

External delivery runs on a dedicated non-blocking background worker with
per-channel cooldowns so unreachable networks during a power outage never delay
polling or host shutdown. Initial startup `online` samples are suppressed while
recoveries from `on_battery` or `communication_lost` notify normally. Webhook, WeCom App, and SMTP channels can be managed live from
**Settings → Notifications** in the Web UI (persisted atomically with mode
`0600`) or tested via `POST /api/v1/notify/test`.

`/api/v1/health` reports `starting`, `healthy`, `degraded`, or `stale`. It also
includes the current line state, snapshot age, and the last successful UPS
sample timestamp so service availability can be distinguished from UPS
communication health.

UPS output shutdown requires a `power-off` key and is separately disabled
unless `[web] allow_power_off = true`:

```bash
curl -X POST -H "Authorization: Bearer $TOKEN" -H 'Content-Type: application/json' \
  -d '{"seconds":120}' \
  http://127.0.0.1:6547/api/v1/ups/output-shutdowns
```

## UPS Control Tool

List HID usages and PowerChute names:

```bash
sudo ./target/debug/openapc-upsctl list
```

List known PowerChute HID settings and whether this UPS exposes them. Known
values are decoded into labels or units where PowerChute semantics are mapped:

```bash
sudo ./target/debug/openapc-upsctl settings
```

Show the same PowerChute HID map with OpenAPC coverage metadata:

```bash
sudo ./target/debug/openapc-upsctl coverage
```

Read the persistent event log without opening the UPS device:

```bash
./target/debug/openapc-upsctl events
./target/debug/openapc-upsctl events /var/log/openapc/events.log
```

For each mapped PowerChute HID point, this reports the target path, domain,
access type, risk level, OpenAPC command coverage, value kind, unit, known enum
values, and whether the connected UPS exposes it. This is the current low-level
source of truth for future web settings and monitoring pages.

Read a named setting:

```bash
sudo ./target/debug/openapc-upsctl read-setting battery
sudo ./target/debug/openapc-upsctl read-setting test-schedule
sudo ./target/debug/openapc-upsctl read-setting low-transfer
sudo ./target/debug/openapc-upsctl read-setting sensitivity
```

Write a named setting:

```bash
sudo ./target/debug/openapc-upsctl --allow-write write-setting sensitivity low
sudo ./target/debug/openapc-upsctl --allow-write write-setting test-schedule biweekly
sudo ./target/debug/openapc-upsctl --allow-write write-setting alarm enabled
```

Named writes accept decoded labels for mapped values and still accept raw
integers when needed. They are limited to entries marked as `read-write` or
`command` in the PowerChute capability model; raw `write TARGET VALUE` remains
available for low-level experiments. Always read the current value and confirm
the setting is available before writing. `settings` and `coverage` print
decoded labels for mapped values such as `APC_TRANSFER_SENSITIVITY`
(`0:high,1:medium,2:low`), `APC_TEST_SCHEDULE`
(`1:never,2:on-startup,4:every-7-days-since-last-test,8:every-14-days-since-last-test,16:startup-plus-7-days,32:startup-plus-14-days`, plus aliases `off`, `disabled`, `at-startup`, `weekly`, and `biweekly`), and
`AUDIBLE_ALARM_CONTROL` (`1:disabled,2:enabled`).

PowerChute-compatible battery self-test control is mapped to HID
`0x84:0x12:0x84:0x58`. Read the raw status:

```bash
sudo ./target/debug/openapc-upsctl test-status
```

Start a battery self-test:

```bash
sudo ./target/debug/openapc-upsctl --allow-write self-test
```

This follows PowerChute's USB sequence: write `0` to clear the test field, wait
two seconds, then write `1` to start the battery self-test. It does not request
host shutdown or UPS output shutdown.

Start or abort a runtime calibration:

```bash
sudo ./target/debug/openapc-upsctl --allow-write runtime-calibration
sudo ./target/debug/openapc-upsctl --allow-write abort-runtime-calibration
```

Runtime calibration uses the same PowerChute TEST HID point. It clears the field
with `0`, then writes `2` to start calibration or `3` to abort it. This can drain
the UPS battery during calibration, so it is protected by `--allow-write`.

Read the PowerChute shutdown target:

```bash
sudo ./target/debug/openapc-upsctl shutdown-target
```

For the verified Back-UPS, this selects:

```text
target=0x84:0x24:0x84:0x57
```

Schedule UPS output shutdown after 10 seconds:

```bash
sudo ./target/debug/openapc-upsctl --allow-power-off shutdown-after-delay 10
```

Important: on the verified Back-UPS, this command only takes effect while the
UPS is already on battery. While AC input is online it can be accepted by HID
but not shut the UPS output off.

## Power Restore Behavior

For the verified `Back-UPS BK650M2_CH`:

1. AC input is removed.
2. UPS enters `on_battery`.
3. OpenAPC sends `shutdown-after-delay`.
4. UPS output turns off.
5. AC input is restored.
6. UPS output starts again automatically.

Computer auto-boot after UPS output returns is not controlled by OpenAPC. That
depends on the host firmware setting, usually named `AC Restore`, `Restore on
AC Power Loss`, or similar.

## Serial Notes

MicroLink serial is auto-probed at the Java-compatible baud candidates.
UPSLink / Smart-UPS serial is available at 2400 baud.

Example:

```bash
sudo ./target/debug/openapc-agent --driver serial --serial-port /dev/ttyUSB0 --probe
```

Force UPSLink:

```bash
sudo ./target/debug/openapc-agent --driver serial --serial-port /dev/ttyUSB0 --serial-baud 2400 --probe
```

## Deployment

Packaging examples are provided under `packaging/`:

- `openapc.toml.example`: conservative default config with dry-run shutdown.
- `notifications.toml.example`: annotated mode `0600` external notification config reference.
- `openapc-agent.service`: systemd service using `/etc/openapc/openapc.toml`.
- `install.sh`: installs release binaries, config, systemd unit, docs, and a
  local bearer token file.
- `uninstall.sh`: removes installed files, keeping `/etc/openapc` unless
  `--purge` is passed.
- `README.md`: install and enable steps. The local REST API defaults to
  PowerChute's familiar `127.0.0.1:6547` and uses systemd `LoadCredential` for
  the bearer token.

Build a local release artifact `.deb` (supports native builds as well as Linux
`amd64`, `arm64`, and `armhf` cross-builds via `TARGET=...`):

```bash
scripts/build-deb.sh
# TARGET=aarch64-unknown-linux-gnu scripts/build-deb.sh
# TARGET=armv7-unknown-linux-gnueabihf scripts/build-deb.sh
```

## Next Work

- Expand real hardware verification across more APC models.

## Web UI

The Vue 3 dashboard lives in `frontend/` and can be served directly by
`openapc-agent` without nginx.

Development build and run:

```bash
cd frontend
pnpm install --frozen-lockfile
pnpm run dev
```

Production build:

```bash
cd frontend
pnpm install --frozen-lockfile
pnpm run build
```

Built-in hosting modes in `openapc-agent`:

1. **Single-binary embedded UI (recommended for deployment)**:
   Build `frontend/dist` first, then build Rust with `--features embedded-ui`:

   ```bash
   cargo build --release --bins --features embedded-ui
   ```

   `scripts/build-deb.sh` enables `EMBED_UI=1` by default, so installing the
   `.deb` serves both the dashboard and `/api/v1/*` directly at
   `http://127.0.0.1:6547` without nginx. Pass `EMBED_UI=0` to build an
   API-only `.deb` without Node/pnpm.

2. **External static directory (`web.static_dir` / `--web-static-dir`)**:
   Point `openapc-agent` at any built frontend directory containing
   `index.html`:

   ```toml
   [web]
   enabled = true
   bind = "127.0.0.1:6547"
   static_dir = "/usr/share/openapc/frontend"
   ```

   When `static_dir` is set, it takes precedence over the embedded UI.

3. **Optional reverse proxy (nginx / Cloudflare Tunnel)**:
   nginx is no longer required for local hosting. If you still place nginx in
   front of `openapc-agent` (for example, TLS termination, IP allowlisting, or
   bridging to Docker `cloudflared`), use the simplified reverse-proxy example:

   ```bash
   sudo install -Dm644 packaging/nginx/openapc-frontend.conf.example \
     /etc/nginx/sites-available/openapc
   sudo ln -sf /etc/nginx/sites-available/openapc /etc/nginx/sites-enabled/openapc
   sudo nginx -t
   sudo systemctl reload nginx
   ```

   When `cloudflared` runs in Docker bridge mode, keep `openapc-agent` bound to
   `127.0.0.1:6547`, point the Cloudflare Tunnel origin at nginx on the host
   gateway, and avoid binding nginx to a specific Docker bridge IP. The bridge
   may not exist yet when nginx starts during boot.
