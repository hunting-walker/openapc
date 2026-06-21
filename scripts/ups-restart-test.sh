#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

DEVICE=""
SHUTDOWN_DELAY=10
POLL_SECONDS=2
WAIT_OFF_SECONDS=90
WAIT_RETURN_SECONDS=240
NO_BUILD=0
EXECUTE=0
USE_SUDO=1

usage() {
  cat <<'USAGE'
Usage:
  scripts/ups-restart-test.sh --execute [options]

Options:
  --device PATH              Use a specific hiddev device, e.g. /dev/usb/hiddev0.
                             If omitted, OpenAPC auto-detects the APC USB UPS.
  --shutdown-delay SECONDS   UPS output-off delay to send while on battery. Default: 10.
  --poll SECONDS             Poll interval. Default: 2.
  --wait-off SECONDS         Max wait for USB/probe loss after command. Default: 90.
  --wait-return SECONDS      Max wait for UPS USB/probe return after AC restore. Default: 240.
  --no-build                 Skip cargo build.
  --no-sudo                  Do not prefix UPS commands with sudo.
  --execute                  Required. Sends a real UPS output power-off command.
  -h, --help                 Show this help.

This test is destructive to UPS output. It does not shut down the host, but
UPS-backed devices may lose power. Use only when the host is powered separately.
USAGE
}

while (($# > 0)); do
  case "$1" in
    --device)
      DEVICE="${2:-}"
      shift 2
      ;;
    --shutdown-delay)
      SHUTDOWN_DELAY="${2:-}"
      shift 2
      ;;
    --poll)
      POLL_SECONDS="${2:-}"
      shift 2
      ;;
    --wait-off)
      WAIT_OFF_SECONDS="${2:-}"
      shift 2
      ;;
    --wait-return)
      WAIT_RETURN_SECONDS="${2:-}"
      shift 2
      ;;
    --no-build)
      NO_BUILD=1
      shift
      ;;
    --no-sudo)
      USE_SUDO=0
      shift
      ;;
    --execute)
      EXECUTE=1
      shift
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    *)
      echo "unknown argument: $1" >&2
      usage >&2
      exit 2
      ;;
  esac
done

require_uint() {
  local name="$1"
  local value="$2"
  if [[ ! "$value" =~ ^[0-9]+$ ]]; then
    echo "$name must be a non-negative integer: $value" >&2
    exit 2
  fi
}

require_uint "--shutdown-delay" "$SHUTDOWN_DELAY"
require_uint "--poll" "$POLL_SECONDS"
require_uint "--wait-off" "$WAIT_OFF_SECONDS"
require_uint "--wait-return" "$WAIT_RETURN_SECONDS"

if [[ "$POLL_SECONDS" == "0" ]]; then
  echo "--poll must be greater than zero" >&2
  exit 2
fi

if [[ "$EXECUTE" != "1" ]]; then
  usage >&2
  echo >&2
  echo "Refusing to run without --execute." >&2
  exit 2
fi

if [[ "$NO_BUILD" == "0" ]]; then
  cargo build --bin openapc-agent --bin openapc-upsctl
fi

SUDO=()
if [[ "$USE_SUDO" == "1" && "$(id -u)" != "0" ]]; then
  SUDO=(sudo)
fi

AGENT=("${SUDO[@]}" target/debug/openapc-agent --driver usb)
UPSCTL=("${SUDO[@]}" target/debug/openapc-upsctl)
if [[ -n "$DEVICE" ]]; then
  AGENT+=(--usb-device "$DEVICE")
  UPSCTL+=(--device "$DEVICE")
fi

probe() {
  "${AGENT[@]}" --probe
}

line_state() {
  awk -F= '$1=="line_state"{print $2}' <<<"$1"
}

timestamp() {
  date '+%Y-%m-%d %H:%M:%S'
}

print_probe_line() {
  local snapshot="$1"
  local state capacity runtime load
  state="$(awk -F= '$1=="line_state"{print $2}' <<<"$snapshot")"
  capacity="$(awk -F= '$1=="battery_capacity_percent"{print $2}' <<<"$snapshot")"
  runtime="$(awk -F= '$1=="runtime_remaining_secs"{print $2}' <<<"$snapshot")"
  load="$(awk -F= '$1=="load_percent"{print $2}' <<<"$snapshot")"
  printf '%s line=%s capacity=%s runtime=%s load=%s\n' \
    "$(timestamp)" "${state:-unknown}" "${capacity:-unknown}" \
    "${runtime:-unknown}" "${load:-unknown}"
}

try_read_target() {
  local target="$1"
  if output="$("${UPSCTL[@]}" read "$target" 2>&1)"; then
    printf '  %-23s %s\n' "$target" "$output"
  else
    printf '  %-23s unavailable (%s)\n' "$target" "$output"
  fi
}

echo "== Initial probe =="
snapshot="$(probe)"
echo "$snapshot"

echo
echo "== PowerChute shutdown target =="
"${UPSCTL[@]}" shutdown-target

echo
echo "== Startup/restart related paths (read-only) =="
try_read_target "0x84:0x1c:0x84:0x56"
try_read_target "0x84:0x1c:0xff86:0x7e"
try_read_target "0x84:0x1c:0x84:0x55"
try_read_target "0x84:0x12:0xff86:0x19"

echo
echo "This test must be run while the UPS is on battery."
echo "Unplug AC input to the UPS now, then wait for line_state=on_battery."

while true; do
  snapshot="$(probe 2>&1 || true)"
  if [[ "$(line_state "$snapshot")" == "on_battery" ]]; then
    print_probe_line "$snapshot"
    break
  fi
  print_probe_line "$snapshot"
  sleep "$POLL_SECONDS"
done

echo
echo "Ready to send real UPS shutdown-after-delay=${SHUTDOWN_DELAY}s."
echo "After the UPS output turns off, restore AC input and watch whether USB/probe returns."
echo
read -r -p 'Type RESTART TEST to continue: ' confirm
if [[ "$confirm" != "RESTART TEST" ]]; then
  echo "cancelled"
  exit 1
fi

"${UPSCTL[@]}" --allow-power-off shutdown-after-delay "$SHUTDOWN_DELAY"

echo
echo "== Waiting for UPS output/USB to drop =="
off_deadline=$((SECONDS + WAIT_OFF_SECONDS))
went_off=0
while ((SECONDS < off_deadline)); do
  if snapshot="$(probe 2>&1)"; then
    print_probe_line "$snapshot"
  else
    printf '%s probe_lost=%q\n' "$(timestamp)" "$snapshot"
    went_off=1
    break
  fi
  sleep "$POLL_SECONDS"
done

if [[ "$went_off" != "1" ]]; then
  echo "UPS USB/probe did not drop within ${WAIT_OFF_SECONDS}s."
  echo "The UPS output may not have turned off, or USB remained powered."
fi

echo
read -r -p 'Restore AC input to the UPS now, then press Enter to monitor return. ' _

echo
echo "== Waiting for UPS/probe return =="
return_deadline=$((SECONDS + WAIT_RETURN_SECONDS))
while ((SECONDS < return_deadline)); do
  if snapshot="$(probe 2>&1)"; then
    print_probe_line "$snapshot"
    if [[ "$(line_state "$snapshot")" == "online" ]]; then
      echo "RESULT: UPS returned online after AC restore."
      exit 0
    fi
  else
    printf '%s probe_unavailable=%q\n' "$(timestamp)" "$snapshot"
  fi
  sleep "$POLL_SECONDS"
done

echo "RESULT: UPS did not return online within ${WAIT_RETURN_SECONDS}s."
exit 1
