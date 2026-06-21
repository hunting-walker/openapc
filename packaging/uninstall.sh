#!/usr/bin/env sh
set -eu

PREFIX="${PREFIX:-/usr/local}"
SYSCONFDIR="${SYSCONFDIR:-/etc}"
SYSTEMD_DIR="${SYSTEMD_DIR:-/etc/systemd/system}"
PURGE_CONFIG=false

if [ "${1:-}" = "--purge" ]; then
    PURGE_CONFIG=true
fi

BINDIR="$PREFIX/bin"
DOCDIR="$PREFIX/share/doc/openapc"
CONFIG_DIR="$SYSCONFDIR/openapc"
SERVICE_FILE="$SYSTEMD_DIR/openapc-agent.service"

if [ "$(id -u)" -ne 0 ]; then
    echo "uninstall.sh must be run as root" >&2
    exit 1
fi

if command -v systemctl >/dev/null 2>&1; then
    systemctl disable --now openapc-agent 2>/dev/null || true
fi

rm -f "$SERVICE_FILE"
rm -f "$BINDIR/openapc-agent"
rm -f "$BINDIR/openapc-upsctl"
rm -f "$BINDIR/openapc-notify"
rm -f "$BINDIR/openapc-shutdown"
rm -rf "$DOCDIR"

if [ "$PURGE_CONFIG" = true ]; then
    rm -rf "$CONFIG_DIR"
    echo "removed $CONFIG_DIR"
else
    echo "kept $CONFIG_DIR; pass --purge to remove config and token"
fi

if command -v systemctl >/dev/null 2>&1; then
    systemctl daemon-reload
fi

echo "uninstalled OpenAPC"
