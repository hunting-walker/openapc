#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

DEVICE=""
MONITOR_SECONDS=120
POLL_SECONDS=5
POWER_OFF=0
POWER_OFF_DELAY=120
NO_BUILD=0

usage() {
  cat <<'USAGE'
Usage:
  scripts/real-ups-test.sh [options]

Options:
  --device PATH             Use a specific hiddev device, e.g. /dev/usb/hiddev0.
                            If omitted, OpenAPC auto-detects the APC USB UPS.
  --monitor SECONDS         Read-only monitoring duration. Default: 120.
  --poll SECONDS            Read-only polling interval. Default: 5.
  --power-off               After read-only checks, schedule real UPS output power-off.
  --power-off-delay SECONDS Delay passed to the UPS power-off command. Default: 120.
  --no-build                Skip cargo build.
  -h, --help                Show this help.

Default mode is read-only: it does not write UPS settings, shut down the host,
or turn UPS output off.

The --power-off mode writes a PowerChute-compatible UPS shutdown command.
It can remove power from UPS-backed devices after the delay. It still does not
run host shutdown; host shutdown policy is tested separately by openapc-agent.
USAGE
}

while (($# > 0)); do
  case "$1" in
    --device)
      DEVICE="${2:-}"
      shift 2
      ;;
    --monitor)
      MONITOR_SECONDS="${2:-}"
      shift 2
      ;;
    --poll)
      POLL_SECONDS="${2:-}"
      shift 2
      ;;
    --power-off)
      POWER_OFF=1
      shift
      ;;
    --power-off-delay)
      POWER_OFF_DELAY="${2:-}"
      shift 2
      ;;
    --no-build)
      NO_BUILD=1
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

require_nonnegative_int() {
  local name="$1"
  local value="$2"
  if [[ ! "$value" =~ ^[0-9]+$ ]]; then
    echo "$name must be a non-negative integer: $value" >&2
    exit 2
  fi
}

require_nonnegative_int "--monitor" "$MONITOR_SECONDS"
require_nonnegative_int "--poll" "$POLL_SECONDS"
require_nonnegative_int "--power-off-delay" "$POWER_OFF_DELAY"

if [[ "$POLL_SECONDS" == "0" ]]; then
  echo "--poll must be greater than zero" >&2
  exit 2
fi

if [[ "$NO_BUILD" == "0" ]]; then
  cargo build --bin openapc-agent --bin openapc-upsctl
fi

AGENT=(target/debug/openapc-agent --driver usb)
UPSCTL=(target/debug/openapc-upsctl)
if [[ -n "$DEVICE" ]]; then
  AGENT+=(--usb-device "$DEVICE")
  UPSCTL+=(--device "$DEVICE")
fi

echo "== OpenAPC real UPS read-only probe =="
"${AGENT[@]}" --probe

echo
echo "== PowerChute shutdown target probe (read-only) =="
"${UPSCTL[@]}" shutdown-target

echo
echo "== Read-only monitor =="
echo "Unplug and restore AC input during this window if you want to verify transition detection."
echo "duration=${MONITOR_SECONDS}s poll=${POLL_SECONDS}s"

deadline=$((SECONDS + MONITOR_SECONDS))
while ((SECONDS < deadline)); do
  snapshot="$("${AGENT[@]}" --probe 2>&1 || true)"
  timestamp="$(date '+%Y-%m-%d %H:%M:%S')"
  driver="$(awk -F= '$1=="driver"{print $2}' <<<"$snapshot")"
  line_state="$(awk -F= '$1=="line_state"{print $2}' <<<"$snapshot")"
  capacity="$(awk -F= '$1=="battery_capacity_percent"{print $2}' <<<"$snapshot")"
  runtime="$(awk -F= '$1=="runtime_remaining_secs"{print $2}' <<<"$snapshot")"
  load="$(awk -F= '$1=="load_percent"{print $2}' <<<"$snapshot")"
  if [[ -n "$line_state" ]]; then
    printf '%s driver=%s line=%s capacity=%s runtime=%s load=%s\n' \
      "$timestamp" "${driver:-unknown}" "$line_state" "${capacity:-unknown}" \
      "${runtime:-unknown}" "${load:-unknown}"
  else
    printf '%s probe_error=%q\n' "$timestamp" "$snapshot"
  fi
  sleep "$POLL_SECONDS"
done

if [[ "$POWER_OFF" == "0" ]]; then
  echo
  echo "Read-only test complete. No UPS write, host shutdown, or UPS output-off command was issued."
  exit 0
fi

echo
echo "== REAL UPS OUTPUT POWER-OFF TEST =="
echo "This will write a UPS shutdown-after-delay command."
echo "UPS-backed devices may lose power after ${POWER_OFF_DELAY}s."
echo "The script will not run host shutdown."
echo
echo "Command:"
printf '  %q ' "${UPSCTL[@]}" --allow-power-off shutdown-after-delay "$POWER_OFF_DELAY"
echo
echo
read -r -p 'Type POWER OFF to continue: ' confirm
if [[ "$confirm" != "POWER OFF" ]]; then
  echo "cancelled"
  exit 1
fi

"${UPSCTL[@]}" --allow-power-off shutdown-after-delay "$POWER_OFF_DELAY"
echo "UPS power-off command was accepted by openapc-upsctl."
