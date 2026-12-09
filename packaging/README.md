# OpenAPC Deployment

These files provide deployment templates and service scripts for the Rust
OpenAPC agent.

OpenAPC is an independent open-source project released under the MIT License.
APC and PowerChute are trademarks of Schneider Electric SE or its affiliates.
OpenAPC is not affiliated with, endorsed by, or sponsored by Schneider
Electric. Always validate probe output and dry-run shutdown behavior before
enabling `[shutdown] execute = true` in production.

In daemon mode (`openapc-agent`), if no UPS is detected at boot, the service
still starts the REST API and Web UI in `degraded` health state and retries
hardware reconnection on each poll interval (`--probe` and `--once` still fail
fast). For security, secret file paths (`url_file`, `bearer_token_file`,
`password_file`) can only be configured directly in local host TOML files
(`/etc/openapc/notifications.toml` or `/etc/openapc/openapc.toml`) and are
rejected over the HTTP API (`403 Forbidden`).

## Build

```bash
cargo build --release --bins
```

Build a Debian package:

```bash
scripts/build-deb.sh
```

The script builds release binaries, stages a complete package tree in `/tmp`,
dynamically writes Debian control metadata and maintainer scripts, and writes
the final release artifact to `target/deb/`.

OpenAPC release packages target Linux `amd64`, `arm64`, and `armhf`. To
cross-compile a `.deb` package from an `x86_64` Debian/Ubuntu host:

```bash
sudo apt install gcc-aarch64-linux-gnu libc6-dev-arm64-cross   # or gcc-arm-linux-gnueabihf libc6-dev-armhf-cross for armhf
rustup target add aarch64-unknown-linux-gnu
TARGET=aarch64-unknown-linux-gnu scripts/build-deb.sh
# or for 32-bit ARM (armhf):
# rustup target add armv7-unknown-linux-gnueabihf
# TARGET=armv7-unknown-linux-gnueabihf scripts/build-deb.sh
```

## Install

```bash
sudo packaging/install.sh
```

The installer places binaries under `/usr/local/bin`, installs the systemd unit
under `/etc/systemd/system`, creates `/etc/openapc/openapc.toml` and
`/etc/openapc/notifications.toml` (mode `0600`) if missing, and generates
`/etc/openapc/api.token` if missing. It also creates `/etc/openapc/keys` for
named key files and `/var/log/openapc` for the default persistent event and
telemetry logs.
Existing config and token files are preserved.
The fully annotated configuration references are installed as
`/usr/local/share/doc/openapc/openapc.toml.example` and
`/usr/local/share/doc/openapc/notifications.toml.example`, so existing configs
can be compared with new options after an upgrade.

The local REST API is enabled in the packaged example config on PowerChute's
familiar local port:

```toml
[web]
enabled = true
bind = "127.0.0.1:6547"
allow_writes = false
allow_power_off = false
```

If APC PowerChute is still installed and running, stop it or change this port
before enabling the OpenAPC API service. Keep `allow_writes` and
`allow_power_off` disabled until you intentionally need API write operations.
These values are global safety switches. Named keys under
`[web.auth.keys.<name>]` can further restrict clients to `read-only`, `write`,
or `power-off` access; both the key and global switch must permit an operation.

Keep `/etc/openapc/openapc.toml` in dry-run mode until probing and event
handling are verified:

```toml
[shutdown]
execute = false
```

The packaged config writes agent events to `/var/log/openapc/events.log` and
dashboard telemetry history to `/var/log/openapc/history.jsonl`; the REST API
restores both after an agent restart. Dashboard telemetry retention defaults to
24 hours and can be changed with `[history] retention_hours`.

Probe the detected USB UPS:

```bash
sudo /usr/local/bin/openapc-agent --config /etc/openapc/openapc.toml --probe
```

Run one polling iteration without installing the service:

```bash
sudo /usr/local/bin/openapc-agent --config /etc/openapc/openapc.toml --once
```

Enable the service:

```bash
sudo systemctl enable --now openapc-agent
```

View logs:

```bash
journalctl -u openapc-agent -f
```

### Shared UPS Device Warning (`upowerd` / Desktop Suspend)

On Linux systems, `openapc-agent` and `--probe` check `/proc` to detect if another process (such as `upowerd`, `apcupsd`, or a duplicate `openapc-agent`) has the same UPS device open. When a conflict is found, OpenAPC emits a `device_conflict` warning event, exposes `device_conflicts` on `/api/v1/health`, shows a dashboard warning banner, and prints a `warning=` line in `--probe` output.

On Ubuntu Desktop, `upowerd` often claims USB HID UPS devices by default and can treat them as a system battery, causing GNOME/GDM to trigger automatic suspend on battery idle or leaving UPower's HID status stale. If you see a `upowerd` conflict on a headless or always-on host, mask systemd sleep targets (`sudo systemctl mask sleep.target suspend.target hibernate.target hybrid-sleep.target`) or exclude the UPS from UPower via a udev override rule.

## Built-in Frontend & Optional nginx Proxy

The dashboard in `frontend/` can now be served directly by `openapc-agent` on
`http://127.0.0.1:6547`, so nginx is no longer required for local use.

- **Single-binary embedded UI (default for `scripts/build-deb.sh`)**:
  `scripts/build-deb.sh` builds `frontend/dist` and compiles `openapc-agent`
  with `--features embedded-ui`. Installing the `.deb` and enabling
  `openapc-agent.service` serves both the dashboard and `/api/v1/*` directly.
  Set `EMBED_UI=0` when calling `scripts/build-deb.sh` if you want an API-only
  package without building the frontend.
- **External static directory override**:
  Set `[web] static_dir = "/path/to/frontend/dist"` (or pass
  `--web-static-dir PATH`) to serve static files from disk instead of the
  embedded bundle. Keep the directory outside `/home` so it stays compatible
  with `ProtectHome=true` in the systemd unit.
- **Optional reverse proxy (nginx / Docker `cloudflared`)**:
  If you want nginx in front of `openapc-agent` (for example, IP allowlisting
  or bridging to a Docker `cloudflared` container), install the simplified
  reverse-proxy example:

```bash
sudo install -Dm644 packaging/nginx/openapc-frontend.conf.example \
  /etc/nginx/sites-available/openapc
sudo ln -sf /etc/nginx/sites-available/openapc /etc/nginx/sites-enabled/openapc
sudo nginx -t
sudo systemctl reload nginx
```

For cloudflared running in Docker bridge mode, keep the agent bound to
`127.0.0.1:6547`. The nginx example listens on port `8080` without binding to a
specific Docker bridge IP, because nginx may start before Docker creates that
bridge during boot. Set the Cloudflare Tunnel origin service to the host gateway
address on that port, for example:

```text
http://host.docker.internal:8080
```

If `host.docker.internal` is not configured in the cloudflared container, use
the gateway address for its Docker network:

```bash
docker inspect cloudflared --format '{{range $name, $net := .NetworkSettings.Networks}}{{println $name $net.Gateway}}{{end}}'
```

## REST API Bearer Token

The installer creates a random bearer token for the local REST API:

```text
/etc/openapc/api.token
```

The file is created with mode `0600`. Do not pass this token in URLs or shell
command arguments; use an `Authorization: Bearer ...` header for API clients.
The systemd unit uses `LoadCredential=openapc-api-token:/etc/openapc/api.token`
and sets `OPENAPC_API_TOKEN_FILE` to the per-service credential path, so the
agent can read the token without directly opening the original secret file.
The token is exposed as the backward-compatible `default` key. Additional
named keys may reference separate root-readable token files from
`[web.auth.keys.<name>]`; restart the agent after changing key files.
New installs set the default key to `read-only`. Existing configs without
`[web.auth] access` retain the previous behavior derived from global switches.

Example read-only API calls:

```bash
TOKEN="$(sudo cat /etc/openapc/api.token)"
curl -H "Authorization: Bearer $TOKEN" http://127.0.0.1:6547/api/v1/health
curl -H "Authorization: Bearer $TOKEN" http://127.0.0.1:6547/api/v1/events
curl -H "Authorization: Bearer $TOKEN" http://127.0.0.1:6547/api/v1/ups/snapshot
curl -H "Authorization: Bearer $TOKEN" http://127.0.0.1:6547/api/v1/ups/history
curl -H "Authorization: Bearer $TOKEN" http://127.0.0.1:6547/api/v1/powerchute/settings
```

Event read/delete operations are also exposed over the API:

```bash
EVENT_ID="..."
curl -X PUT -H "Authorization: Bearer $TOKEN" -H 'Content-Type: application/json' \
  -d '{"read":true}' \
  "http://127.0.0.1:6547/api/v1/events/$EVENT_ID"
curl -X POST -H "Authorization: Bearer $TOKEN" http://127.0.0.1:6547/api/v1/events/read
curl -X DELETE -H "Authorization: Bearer $TOKEN" "http://127.0.0.1:6547/api/v1/events/$EVENT_ID"
curl -X DELETE -H "Authorization: Bearer $TOKEN" http://127.0.0.1:6547/api/v1/events
```

`openapc-upsctl events [PATH]` reads the configured event log or a supplied log
path without opening the UPS device.

## Uninstall

```bash
sudo packaging/uninstall.sh
```

By default, uninstall keeps `/etc/openapc` so local config and token material are
not lost. To remove them too:

```bash
sudo packaging/uninstall.sh --purge
```

## Debian Package

After `scripts/build-deb.sh`, install the generated package for your architecture
(`amd64`, `arm64`, or `armhf`) with:

```bash
sudo apt install ./target/deb/openapc_0.1.0_<arch>.deb
```

The `.deb` installs binaries to `/usr/bin`, the config file to
`/etc/openapc/openapc.toml`, and the unit file to
`/usr/lib/systemd/system/openapc-agent.service`. It does not auto-enable or
auto-start a stopped service. If `openapc-agent.service` is already running
during an upgrade, `postinst` restarts it so the new binary and restored
telemetry history logic take effect. The package marks
`/etc/openapc/openapc.toml` as a conffile, and `postinst` creates
`/etc/openapc/api.token` with mode `0600` if it does not already exist.
The latest annotated reference is always available at
`/usr/share/doc/openapc/openapc.toml.example`, even when dpkg preserves a
locally modified conffile.

## Enabling Real Shutdown

Real host shutdown is disabled by default. To allow OpenAPC to shut down the
host when the UPS is on battery and crosses the configured thresholds:

```toml
[shutdown]
execute = true
```

UPS output shutdown is a second opt-in switch:

```toml
[ups]
turn_off_on_shutdown = true
turn_off_delay_secs = 120
```

The agent first queues host shutdown for `shutdown.grace_secs` in the future,
then sends the UPS output shutdown request, then asks the host to shut down now.
`turn_off_delay_secs` is the UPS-side delay before output turns off, so set it
longer than `shutdown.grace_secs` and long enough for the host to halt cleanly.

On the verified Back-UPS `BK650M2_CH`, UPS output shutdown only takes effect
while the UPS is on battery. After output shutdown, AC input restore brings the
UPS output back automatically. Host auto-boot after power returns depends on
the machine firmware AC restore setting.
