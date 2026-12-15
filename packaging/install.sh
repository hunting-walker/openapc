#!/usr/bin/env sh
set -eu

PREFIX="${PREFIX:-/usr/local}"
SYSCONFDIR="${SYSCONFDIR:-/etc}"
SYSTEMD_DIR="${SYSTEMD_DIR:-/etc/systemd/system}"
BUILD_DIR="${BUILD_DIR:-target/release}"

BINDIR="$PREFIX/bin"
DOCDIR="$PREFIX/share/doc/openapc"
CONFIG_DIR="$SYSCONFDIR/openapc"
CONFIG_FILE="$CONFIG_DIR/openapc.toml"
NOTIFY_CONFIG_FILE="$CONFIG_DIR/notifications.toml"
TOKEN_FILE="$CONFIG_DIR/api.token"
SERVICE_FILE="$SYSTEMD_DIR/openapc-agent.service"
LOG_DIR="${LOG_DIR:-/var/log/openapc}"

if [ "$(id -u)" -ne 0 ]; then
    echo "install.sh must be run as root" >&2
    exit 1
fi

install_binary() {
    name="$1"
    source="$BUILD_DIR/$name"
    if [ ! -x "$source" ]; then
        echo "missing $source; run cargo build --release --bins first" >&2
        exit 1
    fi
    install -Dm755 "$source" "$BINDIR/$name"
}

generate_token() {
    umask 077
    if command -v openssl >/dev/null 2>&1; then
        openssl rand -base64 48 >"$TOKEN_FILE"
    else
        dd if=/dev/urandom bs=48 count=1 2>/dev/null | base64 >"$TOKEN_FILE"
    fi
    chmod 600 "$TOKEN_FILE"
}

install_binary openapc-agent
install_binary openapc-upsctl

for optional in openapc openapc-notify openapc-shutdown; do
    if [ -x "$BUILD_DIR/$optional" ]; then
        install_binary "$optional"
    fi
done

install -d -m755 "$CONFIG_DIR"
install -d -m700 "$CONFIG_DIR/keys"
install -d -m755 "$LOG_DIR"

if [ ! -f "$CONFIG_FILE" ]; then
    install -m644 packaging/openapc.toml.example "$CONFIG_FILE"
    echo "installed default config: $CONFIG_FILE"
else
    echo "kept existing config: $CONFIG_FILE"
fi

if [ ! -f "$NOTIFY_CONFIG_FILE" ]; then
    install -m600 packaging/notifications.toml.example "$NOTIFY_CONFIG_FILE"
    echo "installed default notification config: $NOTIFY_CONFIG_FILE"
else
    chmod 600 "$NOTIFY_CONFIG_FILE"
    echo "kept existing notification config: $NOTIFY_CONFIG_FILE"
fi

if [ ! -f "$TOKEN_FILE" ]; then
    generate_token
    echo "generated bearer token: $TOKEN_FILE"
else
    chmod 600 "$TOKEN_FILE"
    echo "kept existing bearer token: $TOKEN_FILE"
fi

install -Dm644 README.md "$DOCDIR/README.md"
install -Dm644 packaging/README.md "$DOCDIR/deployment.md"
install -Dm644 packaging/openapc.toml.example "$DOCDIR/openapc.toml.example"
install -Dm644 packaging/notifications.toml.example "$DOCDIR/notifications.toml.example"

install -d -m755 "$(dirname "$SERVICE_FILE")"
cat >"$SERVICE_FILE" <<EOF
[Unit]
Description=OpenAPC UPS shutdown agent
Documentation=file:$DOCDIR/README.md
After=network-online.target
Wants=network-online.target

[Service]
Type=simple
ExecStart=$BINDIR/openapc-agent --config $CONFIG_FILE
Restart=on-failure
RestartSec=5s
LoadCredential=openapc-api-token:$TOKEN_FILE
Environment=OPENAPC_API_TOKEN_FILE=%d/openapc-api-token
NoNewPrivileges=true
ProtectHome=true
ProtectSystem=full
ReadWritePaths=$CONFIG_DIR $LOG_DIR

[Install]
WantedBy=multi-user.target
EOF
chmod 644 "$SERVICE_FILE"

if command -v systemctl >/dev/null 2>&1; then
    systemctl daemon-reload
    systemctl try-restart openapc-agent.service >/dev/null 2>&1 || true
fi

echo "installed OpenAPC binaries under $BINDIR"
echo "probe before enabling: $BINDIR/openapc-agent --config $CONFIG_FILE --probe"
echo "enable service: systemctl enable --now openapc-agent"
