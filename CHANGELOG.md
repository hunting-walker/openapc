# Changelog

All notable changes to OpenAPC are documented in this file.

## [0.1.0] - 2026-12-13

Initial v0.1.0 release of OpenAPC (MIT License).

### Added
- **UPS Drivers, Auto-Reconnect & Device Conflict Detection**:
  - Linux USB standard HID (`hiddev` / PowerChute), USB MicroLink (`hidraw`), and serial MicroLink (`9600`/`57600` baud) + serial UPSLink (`Smart-UPS`, `2400` baud) support.
  - Long-running daemon startup tolerates missing or disconnected UPS hardware by entering `degraded` health state with background auto-reconnect (`--probe` and `--once` remain fail-fast).
  - Linux `/proc` open-FD scanning (`src/linux.rs` / `src/ups.rs`) to detect shared UPS device conflicts (such as `upowerd` or `apcupsd`), surfaced via `device_conflict` warning events, `device_conflicts` in `GET /api/v1/health`, `--probe` `warning=` output, and a Web UI dashboard banner.
  - Fatal error propagation for mandatory UPSLink `Q` status probes so communication loss is reported accurately.
- **Shutdown Orchestration & Energy Accounting**:
  - 2-sample confirmed low-battery / low-runtime shutdown policy with dry-run default (`[shutdown] execute = false`), online recovery cancellation/reset (`Started -> Idle`), scheduled-deadline execution across communication loss, and optional PowerChute-compatible UPS output power-off (`[ups] turn_off_on_shutdown = true`).
  - Monotonic `Instant`-based energy integration bounded across large sample gaps and explicit telemetry history flush on shutdown.
- **CLI & Daemon Lifecycle**:
  - Five CLI binaries (`openapc`, `openapc-agent`, `openapc-upsctl`, `openapc-notify`, `openapc-shutdown`) with `-h`/`--help` and `-V`/`--version` support across all five tools and cross-platform `--help`/`--version` support in `openapc-upsctl`.
  - Unix `SIGINT`/`SIGTERM` graceful shutdown handling with interruptible polling intervals and clean Axum server drainage.
- **REST API, SSE & Security**:
  - Scoped bearer tokens (`read-only`, `write`, `power-off`), multi-address `web.bind` listeners, SSE `/api/v1/stream` live updates, incremental history (`?since_secs=...`), and PowerChute settings API (`APC_TEST_SCHEDULE` write support, 100V/120V/230V transfer-voltage fallback ranges, non-USB `404` responses).
  - Serialized UPS HID access via `hardware_lock` and `tokio::task::spawn_blocking`.
  - Audit event logging (`audit(key=...): ...`) for general config writes, notification management, PowerChute writes, energy resets, tests, calibrations, and output shutdowns.
  - Atomic file persistence (`src/persistence.rs`) with `.bak` backups and inline-comment-safe TOML/INI writers, mode `0600` `notifications.toml` separation, and HTTP `403 Forbidden` rejection for creating or modifying server secret file paths (`url_file`, `bearer_token_file`, `corpsecret_file`, `password_file`) and `[[commands]]` hooks over the API.
- **Notifications**:
  - Local `wall` broadcasts plus asynchronous external worker across four channel types:
    - Webhooks (`[[webhooks]]`, 14 presets: `generic`, `feishu`, `bark`, `ntfy`, `gotify`, `wecom`, `wecom_markdown`, `wecom_markdown_v2`, `wecom_news`, `wecom_template_card`, `dingtalk`, `discord`, `slack`, `telegram`, plus `card_url` and WeCom `errcode` checking).
    - WeCom self-built applications (`[[wecom_apps]]` using `cgi-bin/gettoken` cached `access_token` with automatic refresh and `cgi-bin/message/send`, supporting `text`, `textcard`, `markdown`, `news`, `template_card`, `corpsecret_file`, recipient targeting, and custom `api_base_url`).
    - SMTP/STARTTLS/SMTPS email alerts (`[[emails]]`).
    - Timeout-enforced command hooks (`[[commands]]` with `OPENAPC_*` environment variables, concurrent `stderr` draining, and Unix process-group cleanup).
- **Offline Web UI, Multi-Arch Packaging & Documentation**:
  - Vue 3 + TypeScript + Nuxt UI + Unovis console with locally bundled Lucide icons (`virtual:openapc-icons`), system font stack, vendor chunk splitting, pre-compressed `.gz` embedding via `build.rs`, `Accept-Encoding` / `ETag` / `304 Not Modified` / `flate2` serving in `src/api/ui.rs`, deduplicated `/controls` vs `/settings/controls` (`UPS tuning`), and clean draft baseline tracking.
  - Multi-architecture Linux packaging and CI/Release workflows for `amd64`, `arm64`, and `armhf` (`scripts/build-deb.sh` with DEP-5 copyright, section 1 manpages, and reproducible timestamps; release `.deb` and `.tar.gz` archives with `SHA256SUMS`; pinned `pnpm` `11.6.0`), systemd `LoadCredential` service unit, and `install.sh` / `uninstall.sh`.
  - Modular documentation (`README.md`, `README.zh-CN.md`, `docs/configuration.md`, `docs/api.md`, `docs/notifications.md`, `docs/cli.md`, `docs/architecture.md`, `packaging/README.md`, and `frontend/README.md`).
