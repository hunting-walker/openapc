# OpenAPC Frontend

This is the Vue 3 + TypeScript + Nuxt UI web dashboard for OpenAPC. It is built
to run completely offline with locally bundled Lucide icons (`@iconify/vue` +
`@iconify-json/lucide`) and a system sans-serif font stack—zero runtime CDN or
icon API requests are required.

## Development

```bash
pnpm install --frozen-lockfile
pnpm run dev
```

The Vite dev server proxies `/api` requests to `http://127.0.0.1:6547`.

## Quality Checks & Build

```bash
pnpm run lint --max-warnings=0
pnpm run typecheck
pnpm run test
pnpm run build
```

Production assets are written to `dist/`.

## Hosting Modes

1. **Embedded inside `openapc-agent` (recommended)**:
   Build `frontend/dist`, then compile the Rust backend with `--features embedded-ui`:

   ```bash
   cargo build --release --bins --features embedded-ui
   ```

   `scripts/build-deb.sh` enables `EMBED_UI=1` by default.

2. **External static directory (`web.static_dir`)** or **optional nginx reverse proxy**:
   Point `[web] static_dir` at a built `dist/` directory, or use `./deploy.sh`
   together with `../packaging/nginx/openapc-frontend.conf.example`.

## License

The frontend template structure originates from Nuxt UI Dashboard Templates
under the MIT License (see [`LICENSE`](LICENSE)); OpenAPC customizations are
also licensed under the MIT License.
