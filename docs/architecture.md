# OpenAPC Source Architecture

OpenAPC uses the standard Rust and frontend `src/` layouts. Large domains are
split into submodules while their original root modules remain stable public
entry points.

## Rust backend

```text
src/
├── agent.rs              Agent startup, drivers, polling, events, shutdown policy
├── agent/
│   └── state.rs          Shared state, telemetry history, energy accumulation
├── api.rs                API server, route assembly, settings and UPS controls
├── api/
│   ├── auth.rs           Bearer authentication middleware
│   ├── event_routes.rs   Event queries and mutations
│   └── health.rs         Agent and UPS health reporting
├── events.rs             Event model and persistent event history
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
│   ├── useOpenApc.ts             Dashboard aggregation and settings presentation
│   ├── useOpenApcConnection.ts   Session, API client and refresh lifecycle
│   ├── useOpenApcControls.ts     Tests, calibration, energy and power controls
│   └── useOpenApcEvents.ts       Event state, filters, statistics and mutations
├── pages/                         Route-level views
├── components/                    Reusable UI components
├── types/openapc.ts               API contracts
└── utils/openapc.ts               Pure display and normalization helpers
```

Pages consume the compatibility facade returned by `useOpenApc.ts`. Domain
composables own their state and API operations; the facade coordinates data
shared across dashboard sections.

## Next boundaries

- Move general configuration routes and UPS control routes out of `api.rs`.
- Move polling/event emission and shutdown policy out of `agent.rs`.
- Move settings metadata, filtering and writes out of `useOpenApc.ts`.
- Split `linux.rs` and `microlink.rs` only when driver work requires independent
  platform or protocol changes.
