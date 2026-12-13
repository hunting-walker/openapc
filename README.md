English | [简体中文](README.zh-CN.md)

# OpenAPC

OpenAPC is a Rust replacement effort for APC PowerChute Serial Shutdown agent workflows on Linux, providing local UPS monitoring, host shutdown orchestration, notifications, and an offline Web UI without Java.

## Notice

OpenAPC is an independent open-source project released under the MIT License (see [`LICENSE`](LICENSE)). APC and PowerChute are trademarks of Schneider Electric SE or its affiliates. OpenAPC is not affiliated with, endorsed by, or sponsored by Schneider Electric.

Host shutdown and UPS output power-off affect running machines and attached loads. Always verify UPS detection with `--probe` and validate your configuration in dry-run mode (`[shutdown] execute = false`, the default) before enabling automated shutdowns.

---

## Capabilities & Hardware Status

### Implemented & Verified

- **UPS Protocols & Transports**:
  - Linux USB standard HID (`hiddev`, PowerChute-compatible usages) and USB MicroLink (`hidraw`).
  - Serial MicroLink auto-probing (`9600` / `57600` baud) with UPSLink / Smart-UPS fallback (`2400` baud).
  - Auto-detection on USB and daemon auto-reconnect (starts the REST API / Web UI in `degraded` health state and retries each poll interval; `--probe` and `--once` fail fast).
  - Linux `/proc` shared UPS device conflict detection (`upowerd`, `apcupsd`, duplicate agents) surfaced via `--probe`, `device_conflict` events, `/api/v1/health`, and a dashboard warning banner.
- **Shutdown Safety & Control**:
  - Dry-run host shutdown by default (`[shutdown] execute = false`).
  - 2-sample low-battery / low-runtime confirmation policy with online cancellation, deadline execution across communication loss, and optional PowerChute-compatible UPS output power-off (`[ups] turn_off_on_shutdown = true`).
  - `openapc-upsctl` CLI for inspecting HID usages, reading/writing PowerChute settings, running self-tests, runtime calibration, and delayed output power-off.
- **API, Notifications & Offline Web UI**:
  - Local bearer-token REST API and SSE live stream (`/api/v1/stream`) with scoped keys (`read-only`, `write`, `power-off`), global `[web]` safety switches, and audit logging.
  - Local `wall` broadcasts plus asynchronous external notifications: Webhooks (14 presets including Feishu, Bark, ntfy, Gotify, WeCom variants, DingTalk, Discord, Slack, Telegram, Generic JSON), WeCom self-built applications (`[[wecom_apps]]`), SMTP email (`starttls`/`tls`/`none`), and timeout-enforced command hooks stored with mode `0600` persistence (`*_file` secret paths locked to host TOML).
  - Offline Vue 3 + TypeScript + Nuxt UI dashboard embedded into `openapc-agent` (`--features embedded-ui`) with pre-compressed gzip serving, or hostable via `[web] static_dir` / nginx.
  - Multi-architecture Linux release artifacts (`amd64`, `arm64`, `armhf`) as `.deb` packages and `.tar.gz` archives.

### Verified Hardware

- **Device**: `051d:0002` APC Back-UPS `BK650M2_CH` (`/dev/usb/hiddev0`)
- **Verified behavior**:
  - On-battery and AC power-restored transition detection.
  - UPS output shutdown (`shutdown-after-delay`) while on battery.
  - Automatic UPS output return when AC input is restored after output shutdown (host auto-boot depends on BIOS/UEFI `AC Restore` firmware settings).

---

## Quick Start

### 1. Install on Linux (Debian / Ubuntu `.deb`)

Download the `.deb` for `amd64`, `arm64`, or `armhf` from GitHub Releases (or build locally with `scripts/build-deb.sh`) and install:

```bash
sudo apt install ./openapc_0.1.0_amd64.deb
```

Alternatively, build from source and install with `packaging/install.sh` (see [packaging/README.md](packaging/README.md) for cross-compilation and source install details):

```bash
cd frontend && pnpm install --frozen-lockfile && pnpm run build && cd ..
cargo build --release --bins --features embedded-ui
sudo packaging/install.sh
```

### 2. Run a Safe Read-Only Probe

`--probe` reads one UPS snapshot and exits without starting the event loop, writing UPS settings, or scheduling shutdown:

```bash
sudo openapc-agent --driver usb --probe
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

If another process (such as `upowerd` on Ubuntu Desktop) holds the UPS device open, `--probe` prints a `warning=` line. See [packaging/README.md](packaging/README.md#shared-ups-device-conflicts-upowerd--desktop-suspend) for mitigation options.

### 3. Enable the Service & Open the Web UI

```bash
sudo systemctl enable --now openapc-agent
journalctl -u openapc-agent -f
```

With the default packaged configuration ([packaging/openapc.toml.example](packaging/openapc.toml.example)), `openapc-agent` serves both the Web UI and `/api/v1/*` at `http://127.0.0.1:6547` using the bearer token generated at `/etc/openapc/api.token`:

```bash
sudo cat /etc/openapc/api.token
```

---

## Shutdown Safety

Host shutdown is **dry-run by default**. Real OS shutdown requires explicit opt-in via `--execute-shutdown` or `/etc/openapc/openapc.toml`:

```toml
[shutdown]
execute = true
```

UPS output power-off during automatic shutdown is a second opt-in switch and is skipped unless `[shutdown] execute = true` as well:

```toml
[ups]
turn_off_on_shutdown = true
turn_off_delay_secs = 120
```

Keep `ups.turn_off_delay_secs` longer than `shutdown.grace_secs` and long enough for the host to halt cleanly. See [docs/configuration.md](docs/configuration.md) for the full shutdown policy state machine.

---

## Documentation

| Document | Contents |
| --- | --- |
| [docs/configuration.md](docs/configuration.md) | Complete `openapc.toml` / INI reference, shutdown state machine, auth scopes, and live-editable vs restart-required settings |
| [docs/api.md](docs/api.md) | Bearer REST API endpoints, permission matrix, SSE `/api/v1/stream` events, `EventKind` reference, and `curl` examples |
| [docs/notifications.md](docs/notifications.md) | `notifications.toml` setup for Webhooks (14 presets), WeCom self-built apps, SMTP email, and command hooks (`OPENAPC_*` env vars) |
| [docs/cli.md](docs/cli.md) | `openapc`, `openapc-agent`, `openapc-upsctl`, `openapc-notify`, `openapc-shutdown`, and hardware test scripts |
| [docs/architecture.md](docs/architecture.md) | Data-flow diagram, Rust/Vue module layout, locking, atomic persistence, and pre-compressed UI pipeline |
| [packaging/README.md](packaging/README.md) | `.deb` / cross-arch builds, `install.sh` / `uninstall.sh`, systemd `LoadCredential`, `upowerd` handling, and optional nginx proxy |
| [frontend/README.md](frontend/README.md) | Vue 3 dashboard development, offline icon bundling, checks, and static/embedded hosting |
| [docs/powerchute-eventactionscfg.md](docs/powerchute-eventactionscfg.md) | Captured web UI reference of Windows PowerChute 1.3 event actions |
| [CHANGELOG.md](CHANGELOG.md) | Release changelog |
| [TODO.md](TODO.md) | Project roadmap and verification baseline (Chinese) |

---

## Development & Verification

Rust workspace checks:

```bash
cargo fmt --all -- --check
cargo clippy --all-targets --all-features -- -D warnings
cargo test --all-targets --all-features
```

Frontend checks (from `frontend/`):

```bash
pnpm install --frozen-lockfile
pnpm run lint --max-warnings=0
pnpm run typecheck
pnpm run test
pnpm run build
```

Release `.deb` packaging (supports `amd64`, `arm64`, `armhf` via `TARGET=...`):

```bash
scripts/build-deb.sh
# TARGET=aarch64-unknown-linux-gnu scripts/build-deb.sh
# TARGET=armv7-unknown-linux-gnueabihf scripts/build-deb.sh
```
