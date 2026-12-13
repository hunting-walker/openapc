# OpenAPC Deployment

These files provide deployment templates, systemd service units, and install/uninstall scripts for OpenAPC on Linux.

OpenAPC is an independent open-source project released under the MIT License (see [`../LICENSE`](../LICENSE)). APC and PowerChute are trademarks of Schneider Electric SE or its affiliates. OpenAPC is not affiliated with, endorsed by, or sponsored by Schneider Electric. Always validate `--probe` output and dry-run shutdown behavior before enabling `[shutdown] execute = true` in production.

---

## Installation Options

### 1. Prebuilt GitHub Release Packages (`.deb` / `.tar.gz`)

Release artifacts target Linux `amd64`, `arm64`, and `armhf` and include `SHA256SUMS`:

```bash
sha256sum -c SHA256SUMS --ignore-missing
sudo apt install ./openapc_0.1.0_amd64.deb
```

The `.deb` package installs:
- Binaries (`openapc`, `openapc-agent`, `openapc-upsctl`, `openapc-notify`, `openapc-shutdown`) to `/usr/bin`
- Manpages (`section 1`) to `/usr/share/man/man1/`
- Configuration conffile to `/etc/openapc/openapc.toml`
- Annotated reference templates to `/usr/share/doc/openapc/openapc.toml.example` and `/usr/share/doc/openapc/notifications.toml.example`
- Systemd unit to `/usr/lib/systemd/system/openapc-agent.service`
- Log directory `/var/log/openapc`

`postinst` creates `/etc/openapc/api.token` and `/etc/openapc/notifications.toml` with mode `0600` if missing, and restarts `openapc-agent.service` only if it is already running (new installs stay stopped until you probe and enable the unit).

### 2. Build a `.deb` Package Locally

`scripts/build-deb.sh` compiles the frontend (unless `BUILD_FRONTEND=0` or `EMBED_UI=0`), builds `--locked --release` Rust binaries with `--features embedded-ui` by default, and writes the `.deb` to `target/deb/`:

```bash
scripts/build-deb.sh
```

Useful build flags:
- `EMBED_UI=0`: build an API-only `.deb` without Node.js / `pnpm`.
- `BUILD_FRONTEND=0`: reuse an existing `frontend/dist` directory.

Cross-compile from an `x86_64` Debian/Ubuntu host:

```bash
# arm64
sudo apt install gcc-aarch64-linux-gnu libc6-dev-arm64-cross
rustup target add aarch64-unknown-linux-gnu
TARGET=aarch64-unknown-linux-gnu scripts/build-deb.sh

# armhf (32-bit ARM)
sudo apt install gcc-arm-linux-gnueabihf libc6-dev-armhf-cross
rustup target add armv7-unknown-linux-gnueabihf
TARGET=armv7-unknown-linux-gnueabihf scripts/build-deb.sh
```

### 3. Install Directly from Source (`install.sh`)

```bash
cd frontend && pnpm install --frozen-lockfile && pnpm run build && cd ..
cargo build --release --bins --features embedded-ui
sudo packaging/install.sh
```

`install.sh` places binaries under `/usr/local/bin`, installs `/etc/systemd/system/openapc-agent.service`, creates `/etc/openapc/openapc.toml`, `/etc/openapc/notifications.toml` (`0600`), `/etc/openapc/api.token` (`0600`), `/etc/openapc/keys` (`0700`), and `/var/log/openapc`, and copies reference templates to `/usr/local/share/doc/openapc/`. Existing config and token files are preserved.

---

## Initial Probe & Service Activation

Before enabling the daemon, confirm UPS detection with read-only `--probe` (and optionally one dry-run policy pass with `--once`):

```bash
# Packaged .deb path (/usr/bin) or source install path (/usr/local/bin)
sudo openapc-agent --config /etc/openapc/openapc.toml --probe
sudo openapc-agent --config /etc/openapc/openapc.toml --once
```

If no UPS is detected when `openapc-agent` starts as a daemon, it still launches the REST API and Web UI in `degraded` health state and retries reconnection on every poll interval (`--probe` and `--once` fail fast).

Enable and monitor the service:

```bash
sudo systemctl enable --now openapc-agent
journalctl -u openapc-agent -f
```

> If APC PowerChute is still running on port `6547`, stop it or change `[web] bind` in `/etc/openapc/openapc.toml` before starting `openapc-agent`.

---

## Shared UPS Device Conflicts (`upowerd` / Desktop Suspend)

On Linux, `openapc-agent` and `--probe` scan `/proc` to check whether another process (`upowerd`, `apcupsd`, or a duplicate agent) holds the same UPS device open. When a conflict exists:

- `--probe` prints a `warning=` line.
- `openapc-agent` logs a `device_conflict` warning event, populates `device_conflicts` on `/api/v1/health`, and displays a banner in the Web UI.

On Ubuntu Desktop, `upowerd` often claims USB HID UPS devices by default and treats them as a system battery, which can cause GNOME/GDM to trigger automatic suspend on battery idle or leave HID reports stale. On headless or always-on hosts with this conflict, either exclude the UPS from UPower via a udev rule or mask systemd sleep targets:

```bash
sudo systemctl mask sleep.target suspend.target hibernate.target hybrid-sleep.target
```

---

## Credentials, Permissions & Security Boundaries

- **API Bearer Token**: `/etc/openapc/api.token` is created with mode `0600`. `openapc-agent.service` loads it via `LoadCredential=openapc-api-token:/etc/openapc/api.token` and sets `OPENAPC_API_TOKEN_FILE=%d/openapc-api-token` alongside systemd hardening (`NoNewPrivileges=true`, `ProtectHome=true`, `ProtectSystem=full`, `ReadWritePaths=/etc/openapc /var/log/openapc`).
- **Global Safety Switches & Scoped Keys**: Keep `[web] allow_writes = false` and `allow_power_off = false` until mutations are intentionally needed. Additional client keys can be configured under `[web.auth.keys.<name>]` pointing to root-readable token files under `/etc/openapc/keys/` with `access = "read-only"`, `"write"`, or `"power-off"`. Both the key scope and global `[web]` switch must permit an action. Restart `openapc-agent` after modifying key files.
- **Notification Secrets (`0600`)**: External channels are stored in `/etc/openapc/notifications.toml` (`0600`). Secret file paths (`url_file`, `bearer_token_file`, `corpsecret_file`, `password_file`) and `[[commands]]` hooks can only be created or edited directly in host TOML files and are rejected (`403 Forbidden`) over HTTP.
- **Persistent State**: The packaged config logs events to `/var/log/openapc/events.log` (with `<event_log>.state.json` for read status) and dashboard telemetry to `/var/log/openapc/history.jsonl` (default `retention_hours = 24`).

Smoke-check the local API:

```bash
TOKEN="$(sudo cat /etc/openapc/api.token)"
curl -H "Authorization: Bearer $TOKEN" http://127.0.0.1:6547/api/v1/health
curl -H "Authorization: Bearer $TOKEN" http://127.0.0.1:6547/api/v1/ups/snapshot
```

See [../docs/api.md](../docs/api.md) and [../docs/configuration.md](../docs/configuration.md) for the complete API and configuration references.

---

## Web UI Hosting & Optional Reverse Proxy

When built with `--features embedded-ui` (the default for `scripts/build-deb.sh`), `openapc-agent` serves both the Web UI and `/api/v1/*` directly on `http://127.0.0.1:6547`, so nginx is not required for local use.

- **External static directory**: Set `[web] static_dir = "/path/to/frontend/dist"` (or `--web-static-dir PATH`) to override the embedded UI. Keep the directory outside `/home` to remain compatible with `ProtectHome=true` in `openapc-agent.service`.
- **Optional nginx reverse proxy (TLS / IP allowlist / Docker `cloudflared`)**: Install [nginx/openapc-frontend.conf.example](nginx/openapc-frontend.conf.example), which configures `proxy_buffering off` for `/api/v1/stream`:

```bash
sudo install -Dm644 packaging/nginx/openapc-frontend.conf.example \
  /etc/nginx/sites-available/openapc
sudo ln -sf /etc/nginx/sites-available/openapc /etc/nginx/sites-enabled/openapc
sudo nginx -t
sudo systemctl reload nginx
```

When `cloudflared` runs in Docker bridge mode, keep `openapc-agent` bound to `127.0.0.1:6547` and point the tunnel origin at the host gateway on port `8080` (e.g. `http://host.docker.internal:8080`, or inspect the Docker network gateway with `docker inspect cloudflared --format '{{range $name, $net := .NetworkSettings.Networks}}{{println $name $net.Gateway}}{{end}}'`). The example nginx config avoids binding to a specific Docker bridge IP because nginx may start before Docker creates the bridge at boot.

---

## Enabling Real Shutdown

Host shutdown is dry-run by default. To enable real shutdown in `/etc/openapc/openapc.toml`:

```toml
[shutdown]
execute = true

[ups]
turn_off_on_shutdown = true   # optional second opt-in switch
turn_off_delay_secs = 120     # must exceed shutdown.grace_secs and OS halt time
```

See [../docs/configuration.md](../docs/configuration.md#shutdown-policy-state-machine) for full details and Back-UPS AC-restore behavior.

---

## Uninstalling

Source installation (`install.sh`):

```bash
sudo packaging/uninstall.sh          # keeps /etc/openapc and /var/log/openapc
sudo packaging/uninstall.sh --purge  # removes configs, tokens, keys, and logs
```

Debian package:

```bash
sudo apt remove openapc   # keeps /etc/openapc/openapc.toml
sudo apt purge openapc    # removes configs, tokens, keys, and logs
```
