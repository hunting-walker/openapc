# OpenAPC Source Architecture

OpenAPC uses the standard Rust and frontend `src/` layouts. Large domains are
split into submodules while their original root modules remain stable public
entry points.

## Rust backend

```text
build.rs                  Optional compile-time asset table generator for `embedded-ui`
src/
├── agent.rs              Agent startup, driver selection and public facade
├── agent/
│   ├── runtime.rs        Polling loop, threshold events and notifications
│   ├── shutdown_policy.rs Low-threshold confirmation and shutdown state machine
│   └── state.rs          Shared state, telemetry history, energy accumulation
├── api.rs                API server, route assembly and PowerChute settings adapter
├── api/
│   ├── auth.rs           Bearer authentication middleware
│   ├── config_routes.rs  Configuration reads, validation and atomic writes
│   ├── event_routes.rs   Event queries and mutations
│   ├── health.rs         Agent and UPS health reporting
│   ├── notify_routes.rs  External notification test delivery endpoint
│   ├── ui.rs             Built-in static directory and embedded SPA frontend hosting
│   └── ups_routes.rs     UPS telemetry, tests, calibration and power controls
├── config.rs             Agent configuration loader, validation and public re-exports
├── config/
│   └── notify.rs         Webhook, command hook and SMTP notification configuration
├── events.rs             Event model and persistent event history
├── notify.rs             Local broadcasts and async external notification dispatcher
├── notify/
│   ├── command.rs        Timeout-enforced external script/command notification hook
│   ├── email.rs          SMTP/STARTTLS/SMTPS email delivery
│   └── webhook.rs        HTTP webhook delivery and platform presets
├── persistence.rs        Atomic file replacement shared by persistence code
├── microlink.rs          MicroLink protocol implementation
├── upslink.rs            UPSLink protocol implementation
└── linux.rs              Linux USB, HID and serial platform integration
```

`agent.rs` and `api.rs` re-export or assemble their submodules, so callers keep
using `crate::agent` and `crate::api`. Future splits should preserve those entry
points and move one responsibility at a time.

## Frontend

```text
frontend/src/
├── composables/
│   ├── useOpenApc.ts             Dashboard aggregation and compatibility facade
│   ├── useOpenApcConnection.ts   Session, API client and refresh lifecycle
│   ├── useOpenApcControls.ts     Tests, calibration, energy and power controls
│   ├── useOpenApcEvents.ts       Event state, filters, statistics and mutations
│   ├── useOpenApcNotifications.ts External notification defaults, channels and test delivery
│   └── useOpenApcSettings.ts     Settings metadata, filters, drafts and writes
├── pages/                         Route-level views
├── components/                    Reusable UI components
├── types/openapc.ts               API contracts
└── utils/openapc.ts               Pure display and normalization helpers
```

Pages consume the compatibility facade returned by `useOpenApc.ts`. Domain
composables own their state and API operations; the facade coordinates data
shared across dashboard sections.

## Scope boundary

The current split follows runtime responsibilities rather than a target file
size. Keep `linux.rs` and `microlink.rs` intact until driver work identifies an
independent platform or protocol boundary. Tests may remain in the facade files
when that keeps behavior comparisons close to the public entry points.
