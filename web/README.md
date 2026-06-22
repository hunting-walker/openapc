# OpenAPC Web UI

Modern web dashboard for OpenAPC UPS monitoring and control.

## Features

- Real-time UPS telemetry monitoring
- PowerChute-compatible settings management
- UPS control operations (self-test, calibration, output shutdown)
- Bearer token authentication
- Auto-refresh with configurable intervals
- Responsive design

## Development

Install dependencies:

```bash
npm install
```

Start development server:

```bash
npm run dev
```

The dev server will proxy API requests to `http://127.0.0.1:6547`.

## Build

Build for production:

```bash
npm run build
```

Preview production build:

```bash
npm run preview
```

Type checking:

```bash
npm run typecheck
```

## API Configuration

The web UI connects to the OpenAPC REST API. Configure the API base URL and bearer token on the login screen.

Default API endpoint: `http://127.0.0.1:6547`

The bearer token is stored in `sessionStorage` and must be obtained from the server's token file (typically `/etc/openapc/api.token`).

## Architecture

- **Framework**: Vue 3 (Composition API)
- **UI Library**: Nuxt UI (Tailwind CSS 4)
- **Build Tool**: Vite 7
- **Type Safety**: TypeScript 6

## Views

### Dashboard

- Live UPS status and telemetry
- Metric cards (line state, battery, runtime, load)
- Protection policy overview
- PowerChute capability summary
- Quick actions

### Settings

- Semantic PowerChute settings browser
- Secondary Settings tabs for General, Controls, and Browser
- Domain navigation for power control, diagnostics, input, output, battery, state, alarm, identity, and other groups
- Template-style setting sections for transfer policy, tests, alarms, runtime, and shutdown timing
- Search, status filtering, and sortable browser list
- Direct inline setting editor with enum option picker where metadata is available (requires `allow_writes`)

### Controls

- Battery self-test
- Runtime calibration
- UPS output shutdown (requires `allow_power_off`)

## API Integration

The UI consumes the OpenAPC REST API v1:

- `GET /api/v1/health` - Service health
- `GET /api/v1/events` - Recent agent events; supports `limit`, `since_secs`, `until_secs`, `kind`, and `severity`
- `GET /api/v1/ups/snapshot` - Current UPS telemetry
- `GET /api/v1/ups/history` - Recent UPS telemetry history
- `GET /api/v1/config` - Agent configuration
- `GET /api/v1/powerchute/settings` - PowerChute settings list
- `GET /api/v1/powerchute/settings/:name` - Individual setting
- `PUT /api/v1/powerchute/settings/:name` - Write setting
- `GET /api/v1/ups/shutdown-target` - Shutdown target HID point
- `POST /api/v1/ups/self-tests` - Start self-test
- `POST /api/v1/ups/runtime-calibrations` - Start calibration
- `DELETE /api/v1/ups/runtime-calibrations/current` - Abort calibration
- `POST /api/v1/ups/output-shutdowns` - Schedule output shutdown

All endpoints require `Authorization: Bearer <token>`.

Write endpoints require `allow_writes = true` in the agent config.

Output shutdown requires `allow_power_off = true`.

## Deployment

The build output (`dist/`) is a static SPA that can be served by any web server.

Example with Caddy:

```
example.com {
    root * /var/www/openapc
    file_server

    reverse_proxy /api/* localhost:6547
}
```

Example with nginx:

```nginx
server {
    listen 80;
    server_name example.com;
    root /var/www/openapc;
    index index.html;

    location / {
        try_files $uri $uri/ /index.html;
    }

    location /api/ {
        proxy_pass http://127.0.0.1:6547;
        proxy_http_version 1.1;
        proxy_set_header Host $host;
        proxy_set_header X-Real-IP $remote_addr;
    }
}
```

## License

Same as OpenAPC (see root LICENSE file).
