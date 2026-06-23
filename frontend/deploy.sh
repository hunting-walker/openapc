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

sudo install -d -m755 "$DEPLOY_DIR"
sudo find "$DEPLOY_DIR" -mindepth 1 -maxdepth 1 -exec rm -rf -- {} +
sudo cp -R "$BUILD_DIR"/. "$DEPLOY_DIR"/
sudo chown -R www-data:www-data "$DEPLOY_DIR" 2>/dev/null || sudo chown -R root:root "$DEPLOY_DIR"

echo "installed OpenAPC frontend to $DEPLOY_DIR"
