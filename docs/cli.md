# OpenAPC CLI & Hardware Tools Reference

OpenAPC builds five binaries (all supporting `-h`/`--help` and `-V`/`--version`):

| Binary | Role | Platform |
| --- | --- | --- |
| `openapc` | Lists available OpenAPC CLI tools and versions | All |
| `openapc-agent` | Monitoring daemon, shutdown policy evaluator, REST/SSE/Web UI server, and `--probe` tool | Linux (mock mode cross-platform) |
| `openapc-upsctl` | Low-level USB HID (`hiddev`) inspection, PowerChute setting, diagnostic, and power-off utility | Linux |
| `openapc-notify` | Local terminal notification helper (`wall` / `write`) | Unix |
| `openapc-shutdown` | Host shutdown command formatter and dry-run/execute helper | Unix |

---

## `openapc-agent`

```text
openapc-agent [--config PATH] [--driver mock|serial|usb] [--serial-port PATH]
              [--serial-baud N] [--usb-device PATH] [--usb-report-id N]
              [--usb-report-size N] [--mock-state PATH] [--web-static-dir PATH]
              [--probe] [--once] [--poll-seconds N] [--shutdown-delay N]
              [--execute-shutdown] [-h|--help] [-V|--version]
```

### Modes of Operation

- **Safe read-only probe (`--probe`)**: Connects to the UPS, prints one snapshot (`key=value` lines) plus a `warning=` line if another process holds the device open, and exits immediately. Does not start the event loop, write UPS settings, or schedule shutdown. Fails fast if no UPS is reachable.
- **Single iteration (`--once`)**: Runs one polling iteration with normal event/policy evaluation and exits. Fails fast if no UPS is reachable.
- **Daemon mode (default)**:
  - Loads persistent event history, read state, and telemetry history.
  - If no UPS is connected at startup, starts the REST API / Web UI in `degraded` health state and retries hardware connection on every poll interval (`ReconnectableUpsDriver`).
  - Handles `SIGINT` / `SIGTERM` cleanly, flushing telemetry history and draining the Axum HTTP server.

### USB & Serial Probe Examples

Auto-detect USB UPS:

```bash
sudo openapc-agent --driver usb --probe
```

Fixed USB device (`hiddev` for standard HID, `hidraw` for MicroLink):

```bash
sudo openapc-agent --driver usb --usb-device /dev/usb/hiddev0 --probe
```

Example `--probe` output:

```text
driver=hiddev-usb
line_state=online
battery_capacity_percent=99
runtime_remaining_secs=1313
load_percent=18
model=Back-UPS BK650M2_CH
serial=8B2637C58194
raw_status=hiddev ac_present=1 discharging=0
```

Serial MicroLink auto-probe (9600 / 57600 baud, falling back to UPSLink at 2400 baud):

```bash
sudo openapc-agent --driver serial --serial-port /dev/ttyUSB0 --probe
```

Force serial UPSLink / Smart-UPS at 2400 baud:

```bash
sudo openapc-agent --driver serial --serial-port /dev/ttyUSB0 --serial-baud 2400 --probe
```

Run with an explicit config file:

```bash
sudo openapc-agent --config /etc/openapc/openapc.toml
```

---

## `openapc-upsctl`

Low-level Linux USB HID (`hiddev`) utility. By default it auto-detects the first APC `/dev/usb/hiddev*` device; pass `--device /dev/usb/hiddevN` (or `--hiddev ...`) to target a specific node.

```text
openapc-upsctl [--device /dev/usb/hiddevN] <command>
```

### Commands

| Command | Safety gate | Description |
| --- | --- | --- |
| `list` | Read-only | Lists all HID usages exposed by the UPS (path, usage code, PowerChute name, report type/ID, min/max, current value). |
| `settings` | Read-only | Lists all mapped PowerChute HID settings and decoded values/units. |
| `coverage` (alias `capabilities`) | Read-only | Prints domain, access, risk, OpenAPC command coverage, value kind, unit, range, allowed values, and current value for every mapped PowerChute point. |
| `events [PATH]` | Offline (no USB) | Reads `PATH`, `[events] event_log` from `/etc/openapc/openapc.toml` or `/usr/local/etc/openapc/openapc.toml`, or `/var/log/openapc/events.log` without opening the UPS device. |
| `read TARGET` | Read-only | Reads a raw HID usage code (e.g. `0x00840057`) or 4-part PowerChute HID path (e.g. `0x84:0x1c:0x84:0x57`). |
| `read-setting NAME` (alias `get`) | Read-only | Reads a mapped PowerChute setting by canonical name or alias. |
| `write TARGET VALUE` | `--allow-write` | Writes a raw integer `VALUE` to `TARGET` for low-level experimentation. |
| `write-setting NAME VALUE` (alias `set`) | `--allow-write` | Writes a mapped `read-write` or `command` setting. Accepts decoded enum labels, unit suffixes, or raw integers. |
| `test-status` | Read-only | Reads `TEST` (`0x84:0x12:0x84:0x58`) and prints decoded test/calibration status. |
| `self-test` | `--allow-write` | Follows PowerChute's USB sequence: writes `0` to `TEST`, waits 2 seconds, writes `1` to start a battery self-test. |
| `runtime-calibration` | `--allow-write` | Clears `TEST` (`0`), waits 2 seconds, writes `2` to start runtime calibration (drains battery during calibration). |
| `abort-runtime-calibration` | `--allow-write` | Writes `0` then `3` to `TEST` to abort runtime calibration. |
| `shutdown-target` | Read-only | Selects and reads the PowerChute-compatible HID shutdown target on the connected UPS (e.g. `0x84:0x24:0x84:0x57` on verified Back-UPS). |
| `shutdown-after-delay SECONDS` | `--allow-power-off` | Requests UPS output power-off after `SECONDS`. |

### Setting Aliases & Decoded Values

Common `read-setting` / `write-setting` aliases:

- `battery`, `capacity`, `battery-capacity-percent` -> `BATTERY_CAPACITY`
- `runtime` -> `RUNTIME_REMAINING`
- `load` -> `PERCENT_LOAD`
- `alarm`, `audible-alarm`, `beep` -> `AUDIBLE_ALARM_CONTROL` (`1:disabled`, `2:enabled`)
- `sensitivity`, `transfer-sensitivity` -> `APC_TRANSFER_SENSITIVITY` (`0:high`, `1:medium`, `2:low`)
- `low-transfer`, `low-transfer-voltage` -> `INPUT_LOW_VOLTAGE_XFER`
- `high-transfer`, `high-transfer-voltage` -> `INPUT_HI_VOLTAGE_XFER`
- `self-test`, `battery-test` -> `TEST`
- `test-schedule`, `battery-test-schedule` -> `APC_TEST_SCHEDULE` (`1:never`, `2:on-startup`, `4:every-7-days-since-last-test`, `8:every-14-days-since-last-test`, `16:startup-plus-7-days`, `32:startup-plus-14-days`; aliases: `off`, `disabled`, `at-startup`, `weekly`, `7d`, `every7days`, `biweekly`, `14d`, `every14days`)

### Examples

```bash
sudo openapc-upsctl list
sudo openapc-upsctl settings
sudo openapc-upsctl coverage

openapc-upsctl events
openapc-upsctl events /var/log/openapc/events.log

sudo openapc-upsctl read-setting battery
sudo openapc-upsctl read-setting sensitivity
sudo openapc-upsctl --allow-write write-setting sensitivity low
sudo openapc-upsctl --allow-write write-setting test-schedule biweekly
sudo openapc-upsctl --allow-write write-setting alarm enabled

sudo openapc-upsctl test-status
sudo openapc-upsctl --allow-write self-test
sudo openapc-upsctl shutdown-target
sudo openapc-upsctl --allow-power-off shutdown-after-delay 10
```

> **Back-UPS `shutdown-after-delay` & Power Restore Behavior**:
> On the verified `Back-UPS BK650M2_CH`, `shutdown-after-delay` only turns UPS output off while the UPS is already `on_battery` (while `online`, the HID write may be accepted without cutting output). After output turns off while on battery, restoring AC input brings UPS output back automatically. Automatic host power-on after AC returns depends on your motherboard firmware setting (`AC Restore` / `Restore on AC Power Loss`).

---

## `openapc-notify` & `openapc-shutdown`

### `openapc-notify`

```text
openapc-notify [--title TEXT] [--all | --user USER] MESSAGE...
```

Sends local terminal messages via `wall` (`--all`, or default when no `--user` is passed) or `write USER`.

### `openapc-shutdown`

```text
openapc-shutdown [SECONDS] [--delay N] [--grace N] [--message TEXT] [--reboot] [--execute]
```

Formats and optionally runs the host shutdown sequence (`delay` default `60`, `grace` default `10`). Without `--execute`, it prints `dry-run: <command>` without halting or rebooting the host.

---

## Hardware Verification Scripts

Two helper scripts live under `scripts/` for testing against real USB HID UPS hardware:

- **`scripts/real-ups-test.sh`**: Read-only by default. Probes the UPS and `shutdown-target`, then polls snapshots for `--monitor SECONDS` (default `120`) so you can unplug/restore AC and watch transition detection. Passing `--power-off` interactively prompts for `POWER OFF` confirmation before calling `openapc-upsctl --allow-power-off shutdown-after-delay`.
- **`scripts/ups-restart-test.sh`**: Destructive test requiring `--execute` and interactive `RESTART TEST` confirmation. Waits for `line_state=on_battery`, sends `shutdown-after-delay`, monitors USB/probe drop, then monitors return to `online` after AC is restored. **Only run this when the host is powered separately from the UPS under test.**
