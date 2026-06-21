# OpenAPC Deployment

These files provide a minimal manual deployment for the Rust OpenAPC agent.

## Build

```bash
cargo build --release --bin openapc-agent --bin openapc-upsctl
```

## Install

```bash
sudo install -Dm755 target/release/openapc-agent /usr/local/bin/openapc-agent
sudo install -Dm755 target/release/openapc-upsctl /usr/local/bin/openapc-upsctl
sudo install -Dm644 packaging/openapc.toml.example /etc/openapc/openapc.toml
sudo install -Dm644 README.md /usr/share/doc/openapc/README.md
sudo install -Dm644 packaging/README.md /usr/share/doc/openapc/deployment.md
sudo install -Dm644 packaging/openapc-agent.service /etc/systemd/system/openapc-agent.service
sudo systemctl daemon-reload
```

Keep `/etc/openapc/openapc.toml` in dry-run mode until probing and event
handling are verified:

```toml
[shutdown]
execute = false
```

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

On the verified Back-UPS `BK650M2_CH`, UPS output shutdown only takes effect
while the UPS is on battery. After output shutdown, AC input restore brings the
UPS output back automatically. Host auto-boot after power returns depends on
the machine firmware AC restore setting.
