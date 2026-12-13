# OpenAPC Source Architecture

OpenAPC uses standard Rust and Vue 3 `src/` layouts. Large domains are split into focused submodules while root modules serve as stable facades.

## High-Level Data Flow

```text
                   ┌──────────────────────────────────────────┐
                   │     UPS Hardware / Mock State File       │
                   │  USB hiddev | USB hidraw | Serial | Mock │
                   └─────────────────────┬────────────────────┘
                                         │ (hardware_lock + ReconnectableUpsDriver)
                                         ▼
┌───────────────────┐       ┌─────────────────────────┐       ┌──────────────────────────┐
│  Config & Secrets │──────▶│      openapc-agent      │──────▶│   Persistence & Logs     │
│  openapc.toml     │       │  - Polling loop         │       │  - events.log + .state   │
│  notifications.toml│      │  - Shutdown policy      │       │  - history.jsonl         │
│  api.token / keys │       │  - /proc conflict scan  │       │  - atomic_write + .bak   │
└───────────────────┘       └────────────┬────────────┘       └──────────────────────────┘
                                         │
                             SharedAgentState (RwLock + watch + broadcast)
                                 ┌───────┴────────────────┐
                                 ▼                        ▼
                   ┌──────────────────────────┐  ┌────────────────────────────────┐
                   │   Axum HTTP / SSE / UI   │  │ NotificationDispatcher Worker  │
                   │  - Bearer auth & scopes  │  │  - Bounded queue + cooldowns   │
                   │  - /api/v1/* REST & SSE  │  │  - Webhooks / WeCom App / SMTP │
                   │  - Embedded / dir UI     │  │  - Command hooks (timeout/kill)│
                   └──────────────────────────┘  └────────────────────────────────┘
```

---

## Rust Backend

```text
build.rs                      Optional compile-time gzip asset table generator for `embedded-ui`
src/
├── lib.rs                    Library crate root and shared error type (`AppError` / `AppResult`)
├── main.rs                   `openapc` umbrella CLI listing installed OpenAPC tools
├── bin/
│   ├── openapc-agent.rs      Daemon/event-loop CLI wrapper
│   ├── openapc-notify.rs     Local terminal `wall`/`write` notification helper
│   ├── openapc-shutdown.rs   Host shutdown command formatting and delay helper
│   └── openapc-upsctl.rs     Low-level Linux USB HID inspection, setting, and control utility
├── agent.rs                  Agent startup, CLI options, `ReconnectableUpsDriver`, signal flags
├── agent/
│   ├── runtime.rs            Interruptible polling loop, threshold events, comm-loss shutdown
│   ├── shutdown_policy.rs    2-sample low-threshold confirmation and shutdown state machine
│   └── state.rs              `SharedAgentState` (`hardware_lock`, stop watch, energy, history)
├── api.rs                    Axum server bootstrap, graceful shutdown, blocking HID offload, router
├── api/
│   ├── auth.rs               Constant-time bearer auth, key loading, and scope checks
│   ├── config_routes.rs      Configuration reads, validation, and comment-safe atomic writes
│   ├── event_routes.rs       Event queries, read-state updates, and deletions
│   ├── health.rs             Health classification (`starting`/`healthy`/`degraded`/`stale`) & conflicts
│   ├── notify_routes.rs      Notification CRUD, defaults, test endpoint, and `*_file` / `command` guards
│   ├── stream_routes.rs      Server-Sent Events (`/api/v1/stream`) snapshot/event/config/health push
│   ├── ui.rs                 Directory & embedded SPA serving (`Accept-Encoding`, `ETag`, `304`)
│   └── ups_routes.rs         UPS telemetry, history, calibration watcher, tests, energy reset, shutdown
├── config.rs                 TOML/INI loader, validation, and public re-exports
├── config/
│   └── notify.rs             `notifications.toml` schema, channel presets, and validation
├── events.rs                 Event model, compaction/rotation, and `.state.json` read-state tracking
├── notify.rs                 Local `wall`/`write` broadcasts and async `NotificationDispatcher`
├── notify/
│   ├── command.rs            Timeout-enforced command hooks (concurrent stderr drain, PGID kill)
│   ├── email.rs              SMTP / STARTTLS / SMTPS delivery via `lettre` (`rustls`)
│   ├── proxy.rs              SOCKS5 (`socks5://` / `socks5h://`) client builder, TCP dialer & SMTP bridge
│   ├── webhook.rs            HTTP webhook delivery and non-WeCom platform presets
│   ├── wecom.rs              Shared WeCom payload builders and API response validation
│   └── wecom_app.rs          WeCom self-built app `gettoken` cache + `message/send` client
├── persistence.rs            Shared atomic file replacement (temp file, `sync_all`, rename)
├── powerchute.rs             PowerChute USB HID capability map, fallbacks, and value codecs
├── ups.rs                    `UpsDriver` trait, `UpsSnapshot`, `MockUpsDriver`, conflict detection
├── microlink.rs              APC MicroLink protocol implementation
├── upslink.rs                APC UPSLink (`Smart-UPS`) protocol implementation
└── linux.rs                  Linux USB (`hiddev`/`hidraw`), serial I/O, and `/proc` FD conflict scan
```

---

## Frontend

```text
frontend/
├── vite.config.ts            Vite config, chunk splitting, gzip pre-compression, `openapcOfflineIcons()`
└── src/
    ├── vite-env.d.ts         Vite/Nuxt UI & `virtual:openapc-icons` TypeScript declarations
    ├── main.ts               Registers locally bundled Lucide icons & disables remote Iconify API
    ├── api.ts                Typed fetch client and SSE `/api/v1/stream` consumer
    ├── layouts/default.vue   Auth screen, sidebar navigation, search palette, and notifications trigger
    ├── composables/
    │   ├── useAppTheme.ts             Theme and appearance preferences
    │   ├── useDashboard.ts            Dashboard slideover/navigation state
    │   ├── useOpenApc.ts              Dashboard aggregation and compatibility facade
    │   ├── useOpenApcConnection.ts    Session, SSE/polling sync, and API client lifecycle
    │   ├── useOpenApcControls.ts      Tests, calibration, energy reset, and output shutdown actions
    │   ├── useOpenApcEvents.ts        Event state, filters, statistics, and mutations
    │   ├── useOpenApcNotifications.ts External notification defaults, channels, and test delivery
    │   └── useOpenApcSettings.ts      Settings metadata, baseline-preserving drafts, and writes
    ├── pages/                         Route views (`/`, `/events`, `/controls`, `/settings/*`)
    ├── components/                    Reusable UI and Unovis chart components
    ├── types/openapc.ts               API contracts
    └── utils/
        ├── chart.ts                   Telemetry chart formatting and axis helpers
        ├── index.ts                   General UI helpers
        └── openapc.ts                 Pure display and normalization helpers
```

---

## Key Runtime Invariants

### Hardware Serialization & Conflict Detection

- **Single hardware lock**: Both the polling loop (`src/agent/runtime.rs`) and on-demand PowerChute/diagnostic API handlers (`src/api.rs`, `src/api/ups_routes.rs`) acquire `SharedAgentState::hardware_lock`. Blocking `hiddev` ioctls run on `tokio::task::spawn_blocking` so async HTTP and SSE tasks never stall.
- **Shared device conflict detection**: `src/linux.rs` scans `/proc/<pid>/fd` symlinks to detect other processes (such as `upowerd`, `apcupsd`, or duplicate agents) holding the active UPS device open (ignoring the current PID and `openapc-upsctl`). Conflicts surface as `device_conflict` events, `device_conflicts` in `/api/v1/health`, `--probe` warnings, and a dashboard banner.

### Persistence & Config Safety

- **Atomic file writes (`src/persistence.rs`)**: Config, event logs, read-state sidecars, and telemetry history write to a temporary file in the same directory, flush + `sync_all`, preserve permissions, and atomically rename into place.
- **Inline-comment-safe TOML/INI edits**: `src/api/config_routes.rs` and `src/api/notify_routes.rs` validate re-parsed TOML/INI content and keep a `.bak` backup before replacing `openapc.toml` or `notifications.toml`. `notifications.toml` is always maintained at mode `0600`.
- **Bounded logs**: `EventHistory` caps in-memory retention at 500 events, reads at most the trailing 1 MiB of `events.log` on startup, compacts periodically, and cleans up `<event_log>.state.json` on delete/clear. `history.jsonl` retains points within `history.retention_hours` (capped at 100,000 points).

### Offline & Pre-Compressed Web UI Serving

1. **Build time (`frontend/vite.config.ts`)**: `openapcOfflineIcons()` scans `frontend/src/` and bundles only the used Lucide icons plus `@nuxt/ui` default icons into `virtual:openapc-icons`, while `main.ts` disables the remote Iconify API. Vite also emits `.gz` sidecars alongside built assets.
2. **Compile time (`build.rs`)**: When `--features embedded-ui` is enabled, `build.rs` walks `frontend/dist` (or `OPENAPC_FRONTEND_DIST`), prefers smaller `.gz` sidecars, computes deterministic FNV-1a hashes, and embeds `EMBEDDED_UI_ASSETS`.
3. **Runtime (`src/api/ui.rs`)**:
   - External `[web] static_dir` takes precedence over embedded assets and supports both `.br` and `.gz` pre-compressed sidecars.
   - Embedded mode serves pre-compressed `.gz` bytes directly when the client sends `Accept-Encoding: gzip`, or decompresses via `flate2` for clients without gzip support.
   - Responses emit `ETag`, `304 Not Modified`, `Vary: Accept-Encoding`, `X-Content-Type-Options: nosniff`, immutable cache headers for hashed assets, `no-cache` for `index.html`, and SPA route fallback for non-asset paths.
