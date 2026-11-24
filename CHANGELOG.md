# Changelog

All notable changes to OpenAPC are documented in this file.

## [0.1.0] - 2026-11-24

Initial v0.1.0 release of OpenAPC (MIT License).

### Added
- **UPS Drivers & Auto-Reconnect**:
  - Linux USB standard HID (`hiddev` / PowerChute) and USB/serial MicroLink + serial UPSLink (`Smart-UPS`) support.
  - Long-running daemon startup now tolerates missing/disconnected UPS hardware by entering `degraded` health state with background auto-reconnect (`--probe` and `--once` remain fail-fast).
  - Fatal error propagation for mandatory UPSLink `Q` status probes so communication loss is reported accurately.
- **Shutdown Orchestration & Energy Accounting**:
  - Confirmed low-battery / low-runtime shutdown policy with dry-run default (`[shutdown] execute = false`), online recovery reset (`Started -> Idle`), and scheduled-deadline execution across communication loss.
  - Monotonic `Instant`-based energy integration bounded across large sample gaps and explicit history flush on shutdown.
- **CLI & Daemon Lifecycle**:
  - Added `-V` / `--version` across all five binaries (`openapc`, `openapc-agent`, `openapc-upsctl`, `openapc-notify`, `openapc-shutdown`) and cross-platform `--help`/`--version` support in `openapc-upsctl`.
  - Unix `SIGINT`/`SIGTERM` graceful shutdown handling with interruptible polling intervals and clean Axum server drainage.
- **REST API, SSE & Security**:
  - Scoped bearer tokens (`read-only`, `write`, `power-off`), SSE `/api/v1/stream` updates, PowerChute settings API (`APC_TEST_SCHEDULE` write support, 100V/120V/230V transfer-voltage fallback ranges, non-USB `404` responses).
  - Serialized UPS HID access via `hardware_lock` and `tokio::task::spawn_blocking`.
  - Audit event logging for general config writes, notification management, PowerChute writes, energy resets, tests, calibrations, and output shutdowns.
  - Inline-comment-safe TOML writers and API rejection (`403 Forbidden`) of creating/modifying server secret file paths (`url_file`, `bearer_token_file`, `password_file`) over HTTP.
- **Notifications**:
  - Webhook presets (Feishu, Bark, ntfy, Gotify, WeCom, DingTalk, Discord, Slack, Telegram, Generic JSON), SMTP/STARTTLS/SMTPS email alerts, and timeout-enforced command hooks with concurrent stderr draining and Unix process-group cleanup.
- **Offline Web UI & Packaging**:
  - Vue 3 + TypeScript + Nuxt UI console with locally bundled Lucide icons, system font stack, deduplicated `/controls` vs `/settings/controls` (`UPS tuning`), and clean draft baseline tracking.
  - Debian `.deb` builder (`scripts/build-deb.sh` with multi-stanza DEP-5 copyright and reproducible timestamps), systemd service unit, `install.sh` / `uninstall.sh`, and GitHub Actions CI/Release workflows.
