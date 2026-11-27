#!/usr/bin/env sh
set -eu

# Build and install the active OpenAPC frontend as static files for nginx.

DEPLOY_DIR="${DEPLOY_DIR:-/var/www/openapc}"
BUILD_DIR="${BUILD_DIR:-dist}"

if [ -z "$DEPLOY_DIR" ] || [ "$DEPLOY_DIR" = "/" ] || [ "${DEPLOY_DIR#/}" = "$DEPLOY_DIR" ]; then
    echo "refusing unsafe DEPLOY_DIR: ${DEPLOY_DIR:-<empty>}" >&2
    exit 1
fi

if [ "${DEPLOY_DIR%/openapc}" = "$DEPLOY_DIR" ] && [ "${OPENAPC_ALLOW_CUSTOM_DEPLOY_DIR:-0}" != "1" ]; then
    echo "refusing to deploy outside a dedicated openapc directory: $DEPLOY_DIR" >&2
    echo "set OPENAPC_ALLOW_CUSTOM_DEPLOY_DIR=1 only after verifying the target is safe" >&2
    exit 1
fi

if ! command -v pnpm >/dev/null 2>&1; then
    echo "pnpm is required to build the frontend" >&2
    exit 1
fi

pnpm install --frozen-lockfile
pnpm run build

PARENT_DIR="$(dirname "$DEPLOY_DIR")"
BASE_NAME="$(basename "$DEPLOY_DIR")"
sudo install -d -m755 "$PARENT_DIR"

STAGE_DIR="$(sudo mktemp -d "$PARENT_DIR/.${BASE_NAME}.stage.XXXXXX")"
cleanup() {
    if [ -n "${STAGE_DIR:-}" ] && [ -e "$STAGE_DIR" ]; then
        sudo rm -rf -- "$STAGE_DIR"
    fi
}
trap cleanup EXIT INT TERM

sudo cp -R "$BUILD_DIR"/. "$STAGE_DIR"/
sudo chmod 755 "$STAGE_DIR"
sudo chown -R www-data:www-data "$STAGE_DIR" 2>/dev/null || sudo chown -R root:root "$STAGE_DIR"

if [ ! -e "$DEPLOY_DIR" ]; then
    sudo mv "$STAGE_DIR" "$DEPLOY_DIR"
    STAGE_DIR=""
elif mv --help 2>&1 | grep -q -- '--exchange'; then
    sudo mv --exchange "$STAGE_DIR" "$DEPLOY_DIR"
    sudo rm -rf -- "$STAGE_DIR"
    STAGE_DIR=""
else
    BACKUP_DIR="$(sudo mktemp -u "$PARENT_DIR/.${BASE_NAME}.old.XXXXXX")"
    sudo mv "$DEPLOY_DIR" "$BACKUP_DIR"
    if ! sudo mv "$STAGE_DIR" "$DEPLOY_DIR"; then
        sudo mv "$BACKUP_DIR" "$DEPLOY_DIR" || true
        echo "failed to swap $DEPLOY_DIR atomically; rolled back previous directory" >&2
        exit 1
    fi
    STAGE_DIR=""
    sudo rm -rf -- "$BACKUP_DIR"
fi

echo "installed OpenAPC frontend to $DEPLOY_DIR"
