# OpenAPC Source Architecture

OpenAPC uses standard Rust and Vue 3 `src/` layouts. Large domains are split
into submodules while their root modules remain stable entry points.

## Rust backend

```text
build.rs                  Optional compile-time asset table generator for `embedded-ui`
src/
├── bin/
│   ├── openapc-agent.rs  Daemon/event-loop CLI wrapper
│   ├── openapc-notify.rs Local terminal wall notification helper
│   ├── openapc-shutdown.rs Host shutdown formatting/delay helper
│   └── openapc-upsctl.rs Low-level Linux USB HID inspection & control utility
├── agent.rs              Agent startup, ReconnectableUpsDriver, signal flags, public facade
├── agent/
│   ├── runtime.rs        Interruptible polling loop, threshold events, comm-loss shutdown
│   ├── shutdown_policy.rs Low-threshold confirmation and shutdown state machine
│   └── state.rs          SharedAgentState (hardware_lock, stop watch, monotonic energy, history)
├── api.rs                API server, Axum graceful shutdown, blocking HID offload & router
├── api/
│   ├── auth.rs           Bearer authentication and key scope checks
│   ├── config_routes.rs  Configuration reads, validation and atomic inline-comment-safe writes
│   ├── event_routes.rs   Event queries, read-state updates and deletions
│   ├── health.rs         Agent and UPS health reporting (starting/healthy/degraded/stale)
│   ├── notify_routes.rs  External notification CRUD, defaults, test endpoint & *_file guard
│   ├── stream_routes.rs  Server-Sent Events (SSE) live snapshot/event/config streaming
│   ├── ui.rs             Built-in static directory and embedded SPA frontend hosting
│   └── ups_routes.rs     UPS telemetry, tests, runtime calibration, energy reset & shutdown
├── config.rs             Agent configuration loader, validation and public re-exports
├── config/
│   └── notify.rs         Webhook, command hook and SMTP notification configuration
├── events.rs             Event model, rotation and persistent event/read-state history
├── notify.rs             Local broadcasts and async external notification dispatcher
├── notify/
│   ├── command.rs        Timeout-enforced command hook (concurrent stderr drain, process group kill)
│   ├── email.rs          SMTP/STARTTLS/SMTPS email delivery
│   └── webhook.rs        HTTP webhook delivery and platform presets
├── persistence.rs        Atomic file replacement shared across config/history persistence
├── powerchute.rs         PowerChute USB HID capability map, fallbacks and value codecs
├── microlink.rs          MicroLink protocol implementation
├── upslink.rs            UPSLink protocol implementation
└── linux.rs              Linux USB (`hiddev`/`hidraw`) and serial platform integration
```

## Frontend

```text
frontend/src/
├── vite-env.d.ts         Vite/Nuxt UI & `virtual:openapc-icons` TypeScript declarations
├── main.ts               Registers locally bundled Lucide icon collection & disables remote Iconify API
├── composables/
│   ├── useOpenApc.ts             Dashboard aggregation and compatibility facade
│   ├── useOpenApcConnection.ts   Session, SSE/polling sync and API client lifecycle
│   ├── useOpenApcControls.ts     Tests, calibration, energy reset and output shutdown controls
│   ├── useOpenApcEvents.ts       Event state, filters, statistics and mutations
│   ├── useOpenApcNotifications.ts External notification defaults, channels and test delivery
│   └── useOpenApcSettings.ts     Settings metadata, baseline-preserving drafts and writes
├── pages/                         Route views (Dashboard, Events, Controls, Settings)
├── components/                    Reusable UI and chart components
├── types/openapc.ts               API contracts
└── utils/openapc.ts               Pure display and normalization helpers
```

`vite.config.ts` includes the `openapcOfflineIcons()` plugin, which extracts the
used Lucide icons and `@nuxt/ui` default UI icons from `@iconify-json/lucide`
at build time so no runtime requests to external CDNs or icon APIs occur.
