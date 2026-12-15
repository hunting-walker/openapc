#!/usr/bin/env sh
set -eu

# Build and install the active OpenAPC frontend as static files for nginx.

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
cd "$SCRIPT_DIR"

RAW_DEPLOY_DIR="${DEPLOY_DIR:-/var/www/openapc}"
BUILD_DIR="${BUILD_DIR:-dist}"

case "$RAW_DEPLOY_DIR" in
    /*) ;;
    *)
        echo "refusing non-absolute DEPLOY_DIR: ${RAW_DEPLOY_DIR:-<empty>}" >&2
        exit 1
        ;;
esac

if command -v realpath >/dev/null 2>&1; then
    DEPLOY_DIR="$(realpath -m -- "$RAW_DEPLOY_DIR")"
else
    case "$RAW_DEPLOY_DIR" in
        *..*|*" "*)
            echo "refusing unsafe DEPLOY_DIR: $RAW_DEPLOY_DIR" >&2
            exit 1
            ;;
    esac
    DEPLOY_DIR="${RAW_DEPLOY_DIR%/}"
    [ -n "$DEPLOY_DIR" ] || DEPLOY_DIR="/"
fi

case "$DEPLOY_DIR" in
    /|/bin|/boot|/dev|/etc|/home|/lib|/lib64|/opt|/proc|/root|/run|/sbin|/srv|/sys|/tmp|/usr|/usr/local|/var|/var/www)
        echo "refusing protected system directory DEPLOY_DIR: $DEPLOY_DIR" >&2
        exit 1
        ;;
esac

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

if [ ! -f "$BUILD_DIR/index.html" ]; then
    echo "built frontend directory $BUILD_DIR is missing index.html" >&2
    exit 1
fi

PARENT_DIR="$(dirname -- "$DEPLOY_DIR")"
BASE_NAME="$(basename -- "$DEPLOY_DIR")"
sudo install -d -m755 -- "$PARENT_DIR"

STAGE_DIR="$(sudo mktemp -d -- "$PARENT_DIR/.${BASE_NAME}.stage.XXXXXX")"
BACKUP_PARENT=""
BACKUP_DIR=""
cleanup() {
    if [ -n "${BACKUP_DIR:-}" ] && [ -e "$BACKUP_DIR" ] && [ ! -e "$DEPLOY_DIR" ]; then
        sudo mv -T -- "$BACKUP_DIR" "$DEPLOY_DIR" || true
    fi
    if [ -n "${BACKUP_PARENT:-}" ] && [ -d "$BACKUP_PARENT" ]; then
        sudo rm -rf -- "$BACKUP_PARENT" || true
    fi
    if [ -n "${STAGE_DIR:-}" ] && [ -e "$STAGE_DIR" ]; then
        sudo rm -rf -- "$STAGE_DIR" || true
    fi
}
trap cleanup EXIT INT TERM

sudo cp -R -- "$BUILD_DIR"/. "$STAGE_DIR"/
sudo chmod -R a+rX,go-w -- "$STAGE_DIR"
sudo chmod 755 -- "$STAGE_DIR"
sudo chown -R -- www-data:www-data "$STAGE_DIR" 2>/dev/null || sudo chown -R -- root:root "$STAGE_DIR"

swap_with_backup() {
    BACKUP_PARENT="$(sudo mktemp -d -- "$PARENT_DIR/.${BASE_NAME}.old.XXXXXX")"
    BACKUP_DIR="$BACKUP_PARENT/$BASE_NAME"
    sudo mv -T -- "$DEPLOY_DIR" "$BACKUP_DIR"
    if ! sudo mv -T -- "$STAGE_DIR" "$DEPLOY_DIR"; then
        sudo mv -T -- "$BACKUP_DIR" "$DEPLOY_DIR" || true
        echo "failed to swap $DEPLOY_DIR atomically; rolled back previous directory" >&2
        exit 1
    fi
    STAGE_DIR=""
    sudo rm -rf -- "$BACKUP_PARENT"
    BACKUP_DIR=""
    BACKUP_PARENT=""
}

if [ ! -e "$DEPLOY_DIR" ]; then
    sudo mv -T -- "$STAGE_DIR" "$DEPLOY_DIR"
    STAGE_DIR=""
elif mv --help 2>&1 | grep -q -- '--exchange'; then
    if sudo mv --exchange -- "$STAGE_DIR" "$DEPLOY_DIR" 2>/dev/null; then
        sudo rm -rf -- "$STAGE_DIR"
        STAGE_DIR=""
    else
        swap_with_backup
    fi
else
    swap_with_backup
fi

echo "installed OpenAPC frontend to $DEPLOY_DIR"
