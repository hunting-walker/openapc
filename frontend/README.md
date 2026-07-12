# OpenAPC Frontend

This is the OpenAPC web dashboard.

## Development

```bash
pnpm install --frozen-lockfile
pnpm run dev
```

The Vite dev server proxies `/api` requests to `http://127.0.0.1:6547`.

## Build

```bash
pnpm run build
```

Run frontend tests and type checking:

```bash
pnpm run test
pnpm run typecheck
```

The production output is written to `dist/`.

## nginx Deployment

The recommended production setup is:

- `openapc-agent` installed from the deb package and bound to
  `127.0.0.1:6547`.
- Host nginx serves `frontend/dist` from `/var/www/openapc`.
- Host nginx proxies `/api/` to `http://127.0.0.1:6547`.
- Docker bridge `cloudflared` points its tunnel origin to nginx.

Install the static files:

```bash
./deploy.sh
```

Use the nginx example at:

```text
../packaging/nginx/openapc-frontend.conf.example
```

If `cloudflared` runs in Docker bridge mode, point the Cloudflare Tunnel origin
service at the host gateway on nginx's port, for example
`http://host.docker.internal:8080` or the Docker network gateway address. The
nginx example listens on a stable port instead of a specific Docker bridge IP so
boot order does not break nginx startup.
