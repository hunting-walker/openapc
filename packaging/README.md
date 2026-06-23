# OpenAPC Deployment

These files provide a minimal deployment for the Rust OpenAPC agent.

## Build

```bash
cargo build --release --bins
```

Build a Debian package:

```bash
scripts/build-deb.sh
```

The script builds release binaries, stages a complete package tree in `/tmp`,
dynamically writes Debian control metadata and maintainer scripts, and writes
the final release artifact to `target/deb/`.

## Install

```bash
sudo packaging/install.sh
```

The installer places binaries under `/usr/local/bin`, installs the systemd unit
under `/etc/systemd/system`, creates `/etc/openapc/openapc.toml` if missing, and
generates `/etc/openapc/api.token` if missing. It also creates
`/var/log/openapc` for the default persistent event log. Existing config and
token files are preserved.

The local REST API is enabled in the packaged example config on PowerChute's
familiar local port:

```toml
[web]
enabled = true
bind = "127.0.0.1:6547"
allow_writes = false
allow_power_off = false
```

If APC PowerChute is still installed and running, stop it or change this port
before enabling the OpenAPC API service. Keep `allow_writes` and
`allow_power_off` disabled until you intentionally need API write operations.

Keep `/etc/openapc/openapc.toml` in dry-run mode until probing and event
handling are verified:

```toml
[shutdown]
execute = false
```

The packaged config writes agent events to `/var/log/openapc/events.log`; the
REST API restores recent events from that file after an agent restart.

Probe the detected USB UPS:

```bash
sudo /usr/local/bin/openapc-agent --config /etc/openapc/openapc.toml --probe
```

Run one polling iteration without installing the service:

```bash
sudo /usr/local/bin/openapc-agent --config /etc/openapc/openapc.toml --once
```

Enable the service:

```bash
sudo systemctl enable --now openapc-agent
```

View logs:

```bash
journalctl -u openapc-agent -f
```

## REST API Bearer Token

The installer creates a random bearer token for the local REST API:

```text
/etc/openapc/api.token
```

The file is created with mode `0600`. Do not pass this token in URLs or shell
command arguments; use an `Authorization: Bearer ...` header for API clients.
The systemd unit uses `LoadCredential=openapc-api-token:/etc/openapc/api.token`
and sets `OPENAPC_API_TOKEN_FILE` to the per-service credential path, so the
agent can read the token without directly opening the original secret file.

Example read-only API calls:

```bash
TOKEN="$(sudo cat /etc/openapc/api.token)"
curl -H "Authorization: Bearer $TOKEN" http://127.0.0.1:6547/api/v1/health
curl -H "Authorization: Bearer $TOKEN" http://127.0.0.1:6547/api/v1/events
curl -H "Authorization: Bearer $TOKEN" http://127.0.0.1:6547/api/v1/ups/snapshot
curl -H "Authorization: Bearer $TOKEN" http://127.0.0.1:6547/api/v1/ups/history
curl -H "Authorization: Bearer $TOKEN" http://127.0.0.1:6547/api/v1/powerchute/settings
```

Event read/delete operations are also exposed over the API:

```bash
EVENT_ID="..."
curl -X PUT -H "Authorization: Bearer $TOKEN" -H 'Content-Type: application/json' \
  -d '{"read":true}' \
  "http://127.0.0.1:6547/api/v1/events/$EVENT_ID"
curl -X POST -H "Authorization: Bearer $TOKEN" http://127.0.0.1:6547/api/v1/events/read
curl -X DELETE -H "Authorization: Bearer $TOKEN" "http://127.0.0.1:6547/api/v1/events/$EVENT_ID"
curl -X DELETE -H "Authorization: Bearer $TOKEN" http://127.0.0.1:6547/api/v1/events
```

`openapc-upsctl events [PATH]` reads the configured event log or a supplied log
path without opening the UPS device.

Known issue: read/unread state is process-local and resets after agent restart.
Deleted events are persisted by rewriting the configured event log.

## Uninstall

```bash
sudo packaging/uninstall.sh
```

By default, uninstall keeps `/etc/openapc` so local config and token material are
not lost. To remove them too:

```bash
sudo packaging/uninstall.sh --purge
```

## Debian Package

After `scripts/build-deb.sh`, install the generated package with:

```bash
sudo apt install ./target/deb/openapc_0.1.0_amd64.deb
```

The `.deb` installs binaries to `/usr/bin`, the config file to
`/etc/openapc/openapc.toml`, and the unit file to
`/usr/lib/systemd/system/openapc-agent.service`. It does not auto-enable or
auto-start the service. The package marks `/etc/openapc/openapc.toml` as a
conffile, and `postinst` creates `/etc/openapc/api.token` with mode `0600` if it
does not already exist.

## Enabling Real Shutdown

Real host shutdown is disabled by default. To allow OpenAPC to shut down the
host when the UPS is on battery and crosses the configured thresholds:

```toml
[shutdown]
execute = true
```

UPS output shutdown is a second opt-in switch:

```toml
[ups]
turn_off_on_shutdown = true
turn_off_delay_secs = 120
```

The agent first queues host shutdown for `shutdown.grace_secs` in the future,
then sends the UPS output shutdown request, then asks the host to shut down now.
`turn_off_delay_secs` is the UPS-side delay before output turns off, so set it
longer than `shutdown.grace_secs` and long enough for the host to halt cleanly.

On the verified Back-UPS `BK650M2_CH`, UPS output shutdown only takes effect
while the UPS is on battery. After output shutdown, AC input restore brings the
UPS output back automatically. Host auto-boot after power returns depends on
the machine firmware AC restore setting.
