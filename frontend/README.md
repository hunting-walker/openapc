# OpenAPC Frontend

Vue 3 + TypeScript + Nuxt UI + Unovis dashboard for OpenAPC.

## Key Characteristics

- **Fully offline capable**: `vite.config.ts` includes the `openapcOfflineIcons()` plugin, which extracts only the Lucide icons used in `src/` (plus `@nuxt/ui` default icons) from `@iconify-json/lucide` into `virtual:openapc-icons`, while `src/main.ts` disables the remote Iconify API and CSS uses a system sans-serif font stack. Zero runtime CDN or icon API requests occur.
- **Pre-compressed bundling**: Vite builds split vendor chunks (`vue`, `nuxt-ui`, `unovis`) and emit `.gz` asset sidecars for embedding into `openapc-agent` or static serving.
- **Live sync**: Consumes `/api/v1/stream` (SSE) for snapshot, event, config, and health updates, uses incremental history fetches (`?since_secs=...`), and falls back to polling if SSE disconnects.
- **Routes**:
  - `/` — Dashboard (live telemetry cards, Unovis chart, device conflict banner, shutdown/calibration status)
  - `/events` — Event log viewer, filtering, read/unread state, and deletion
  - `/controls` — UPS diagnostics (self-test, runtime calibration, energy counter reset, and guarded output power-off)
  - `/settings` — General agent/threshold settings
  - `/settings/notifications` — Live management and test delivery for Webhook, WeCom App, and SMTP channels (`command` hooks shown read-only)
  - `/settings/controls` — PowerChute USB HID tuning (`sensitivity`, `alarm`, transfer voltages, test schedule)
  - `/settings/browser` — API base URL, session/local key storage, and theme preferences

---

## Prerequisites

- Node.js 24
- `pnpm` `11.6.0` (declared in `package.json`)

## Development

```bash
pnpm install --frozen-lockfile
pnpm run dev
```

The Vite dev server binds `127.0.0.1` and proxies `/api` requests to `http://127.0.0.1:6547`.

## Quality Checks & Build

```bash
pnpm run lint --max-warnings=0
pnpm run typecheck
pnpm run test
pnpm run build
```

Production assets (including `.gz` sidecars) are written to `dist/`. Verify that no external font CDN references remain in `dist/`:

```bash
! grep -rn "fonts.bunny.net" dist
```

---

## Hosting Modes

1. **Embedded inside `openapc-agent` (recommended)**:
   Build `frontend/dist`, then compile the Rust backend with `--features embedded-ui` (set `OPENAPC_FRONTEND_DIST` if `dist/` lives in a custom path):

   ```bash
   cargo build --release --bins --features embedded-ui
   ```

   `scripts/build-deb.sh` enables `EMBED_UI=1` by default.

2. **External static directory (`[web] static_dir`)**:
   Point `openapc-agent` at any built `dist/` directory containing `index.html`:

   ```toml
   [web]
   enabled = true
   bind = "127.0.0.1:6547"
   static_dir = "/var/www/openapc"
   ```

   `deploy.sh` builds `dist/` and performs an atomic directory swap into `DEPLOY_DIR` (default `/var/www/openapc`, using `mv --exchange` or rollback backup) to avoid brief downtime during updates. For optional nginx reverse-proxy configuration, see [../packaging/nginx/openapc-frontend.conf.example](../packaging/nginx/openapc-frontend.conf.example).

---

## License

The frontend template structure originates from Nuxt UI Dashboard Templates under the MIT License (see [`LICENSE`](LICENSE)); OpenAPC customizations are also licensed under the MIT License.
