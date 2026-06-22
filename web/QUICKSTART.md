# OpenAPC Web UI Quick Start

## Prerequisites

- Node.js 20.19+ (or 22.12+) and npm
- OpenAPC agent running with REST API enabled
- Bearer token from the agent

## 1. Install Dependencies

```bash
cd web
npm install
```

## 2. Get Your Bearer Token

The packaged installer generates the bearer token. If running from source, create the file configured by `[web.auth] token_file` before starting the agent.

Default location: `/etc/openapc/api.token`

```bash
sudo cat /etc/openapc/api.token
```

Copy this token - you'll need it to authenticate.

## 3. Start the Agent

Make sure the OpenAPC agent is running with the REST API enabled:

```bash
sudo openapc-agent --config /etc/openapc/openapc.toml
```

Or use the systemd service:

```bash
sudo systemctl start openapc-agent
```

Verify the API is accessible:

```bash
TOKEN="$(sudo cat /etc/openapc/api.token)"
curl -H "Authorization: Bearer $TOKEN" http://127.0.0.1:6547/api/v1/health
```

## 4. Start the Web UI

Development mode with hot reload:

```bash
npm run dev
```

Open http://127.0.0.1:5173 in your browser.

## 5. Connect

On the login screen:

1. **API base**: Leave empty to use the same origin, or enter `http://127.0.0.1:6547` if running the dev server
2. **Bearer token**: Paste the token from step 2
3. Click **Connect**

## 6. Explore

### Dashboard

- View real-time UPS status and telemetry
- Monitor battery level, runtime, and load
- Check protection policy and thresholds
- Browse PowerChute capability summary
- Run quick actions (self-test, calibration)

### Settings

- Browse all PowerChute HID settings
- Filter by availability, writability, or domain
- Read current values
- Write settings (requires `allow_writes = true` in agent config)

### Controls

- Start battery self-test
- Run runtime calibration
- Schedule UPS output shutdown (requires `allow_power_off = true`)

## Common Issues

### "401 Unauthorized"

- Check that the bearer token is correct
- Verify the agent is running and the API is enabled
- Check that the token file exists and is readable

### "Connection refused" or "Network error"

- Verify the agent is running: `systemctl status openapc-agent`
- Check the bind address in config: default is `127.0.0.1:6547`
- If using the dev server, make sure the proxy is configured in `vite.config.ts`

### "No snapshot" / "No data"

- Wait a few seconds for the agent to poll the UPS
- Check agent logs: `journalctl -u openapc-agent -f`
- Verify the UPS is connected and detected by the agent

### Write operations disabled

Settings writes and UPS commands are disabled by default. Enable them in the agent config:

```toml
[web]
allow_writes = true      # Enable setting writes and test commands
allow_power_off = true   # Enable UPS output shutdown (dangerous)
```

Restart the agent after changing the config.

## Production Deployment

Build for production:

```bash
npm run build
```

Deploy with the included script:

```bash
./deploy.sh
```

The script deploys to `/var/www/openapc` by default. For a custom target, set `DEPLOY_DIR` to a dedicated directory; set `OPENAPC_ALLOW_CUSTOM_DEPLOY_DIR=1` only after verifying it is safe to clear.

Or manually copy `dist/` to your web server root and configure a reverse proxy for `/api/*` to the agent.

See `README.md` for nginx and Caddy examples.
