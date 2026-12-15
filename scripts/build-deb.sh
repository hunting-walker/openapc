#!/usr/bin/env sh
set -eu
umask 022

PACKAGE="${PACKAGE:-openapc}"
VERSION="${VERSION:-$(sed -n 's/^version = "\([^"]*\)".*/\1/p' Cargo.toml | head -n 1 | tr -d '\r')}"
TARGET="${TARGET:-}"
HOST_ARCH="$(dpkg --print-architecture 2>/dev/null || true)"
if [ -n "$TARGET" ]; then
    if [ -z "${ARCH:-}" ]; then
        case "$TARGET" in
            x86_64-unknown-linux-gnu) ARCH="amd64" ;;
            aarch64-unknown-linux-gnu) ARCH="arm64" ;;
            armv7-unknown-linux-gnueabihf) ARCH="armhf" ;;
            *)
                echo "unknown TARGET $TARGET; set ARCH explicitly (for example amd64, arm64, armhf)" >&2
                exit 1
                ;;
        esac
    fi
    BUILD_DIR="${BUILD_DIR:-target/$TARGET/release}"
else
    ARCH="${ARCH:-${HOST_ARCH:-$(dpkg --print-architecture)}}"
    BUILD_DIR="${BUILD_DIR:-target/release}"
fi
OUT_DIR="${OUT_DIR:-target/deb}"
BUILD_RELEASE="${BUILD_RELEASE:-1}"
EMBED_UI="${EMBED_UI:-1}"
BUILD_FRONTEND="${BUILD_FRONTEND:-1}"
STRIP_BINARIES="${STRIP_BINARIES:-1}"
DEPENDS="${DEPENDS:-libc6 (>= 2.34), libgcc-s1 (>= 4.2), init-system-helpers (>= 1.54)}"
MAINTAINER="${MAINTAINER:-OpenAPC Maintainers <openapc@example.invalid>}"

CROSS_PREFIX="${CROSS_PREFIX:-}"
REQUIRED_LINKER=""
INSTALL_HINT=""
if [ -n "$TARGET" ] && [ -n "$HOST_ARCH" ] && [ "$ARCH" != "$HOST_ARCH" ]; then
    case "$TARGET" in
        aarch64-unknown-linux-gnu)
            CROSS_PREFIX="${CROSS_PREFIX:-aarch64-linux-gnu-}"
            REQUIRED_LINKER="${CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER:-${CROSS_PREFIX}gcc}"
            INSTALL_HINT="gcc-aarch64-linux-gnu libc6-dev-arm64-cross"
            export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER="$REQUIRED_LINKER"
            export CC_aarch64_unknown_linux_gnu="${CC_aarch64_unknown_linux_gnu:-${CROSS_PREFIX}gcc}"
            export AR_aarch64_unknown_linux_gnu="${AR_aarch64_unknown_linux_gnu:-${CROSS_PREFIX}ar}"
            ;;
        armv7-unknown-linux-gnueabihf)
            CROSS_PREFIX="${CROSS_PREFIX:-arm-linux-gnueabihf-}"
            REQUIRED_LINKER="${CARGO_TARGET_ARMV7_UNKNOWN_LINUX_GNUEABIHF_LINKER:-${CROSS_PREFIX}gcc}"
            INSTALL_HINT="gcc-arm-linux-gnueabihf libc6-dev-armhf-cross"
            export CARGO_TARGET_ARMV7_UNKNOWN_LINUX_GNUEABIHF_LINKER="$REQUIRED_LINKER"
            export CC_armv7_unknown_linux_gnueabihf="${CC_armv7_unknown_linux_gnueabihf:-${CROSS_PREFIX}gcc}"
            export AR_armv7_unknown_linux_gnueabihf="${AR_armv7_unknown_linux_gnueabihf:-${CROSS_PREFIX}ar}"
            ;;
        x86_64-unknown-linux-gnu)
            CROSS_PREFIX="${CROSS_PREFIX:-x86_64-linux-gnu-}"
            REQUIRED_LINKER="${CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER:-${CROSS_PREFIX}gcc}"
            INSTALL_HINT="gcc-x86-64-linux-gnu libc6-dev-amd64-cross"
            export CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER="$REQUIRED_LINKER"
            export CC_x86_64_unknown_linux_gnu="${CC_x86_64_unknown_linux_gnu:-${CROSS_PREFIX}gcc}"
            export AR_x86_64_unknown_linux_gnu="${AR_x86_64_unknown_linux_gnu:-${CROSS_PREFIX}ar}"
            ;;
    esac
fi

if [ -n "${SOURCE_DATE_EPOCH:-}" ]; then
    CHANGELOG_DATE="$(date -u -d "@$SOURCE_DATE_EPOCH" -R)"
else
    CHANGELOG_DATE="$(date -u -R)"
fi

if [ -z "$VERSION" ]; then
    echo "could not read package version from Cargo.toml" >&2
    exit 1
fi

if [ "$EMBED_UI" = "1" ] && [ "$BUILD_FRONTEND" = "1" ]; then
    if ! command -v pnpm >/dev/null 2>&1; then
        echo "pnpm is required to build the embedded frontend (or set EMBED_UI=0 for an API-only deb)" >&2
        exit 1
    fi
    (
        cd frontend
        pnpm install --frozen-lockfile
        pnpm run build
    )
fi

if [ "$BUILD_RELEASE" = "1" ]; then
    if [ -n "$REQUIRED_LINKER" ] && ! command -v "$REQUIRED_LINKER" >/dev/null 2>&1; then
        echo "missing cross linker $REQUIRED_LINKER for TARGET=$TARGET; install $INSTALL_HINT (or set CARGO_TARGET_*_LINKER)" >&2
        exit 1
    fi
    if [ -n "$TARGET" ]; then
        if [ "$EMBED_UI" = "1" ]; then
            cargo build --release --locked --bins --target "$TARGET" --features embedded-ui
        else
            cargo build --release --locked --bins --target "$TARGET"
        fi
    elif [ "$EMBED_UI" = "1" ]; then
        cargo build --release --locked --bins --features embedded-ui
    else
        cargo build --release --locked --bins
    fi
fi

for binary in openapc openapc-agent openapc-notify openapc-shutdown openapc-upsctl; do
    if [ ! -x "$BUILD_DIR/$binary" ]; then
        echo "missing $BUILD_DIR/$binary; run cargo build --release --bins first" >&2
        exit 1
    fi
done

mkdir -p "$OUT_DIR"
OUT_DIR="$(cd "$OUT_DIR" && pwd)"

WORK_DIR="$(mktemp -d "${TMPDIR:-/tmp}/openapc-deb.XXXXXX")"
trap 'rm -rf "$WORK_DIR"' EXIT INT TERM

PKG_ROOT="$WORK_DIR/${PACKAGE}_${VERSION}_${ARCH}"
CONTROL_DIR="$PKG_ROOT/DEBIAN"
install -d -m755 "$CONTROL_DIR"

install -Dm755 "$BUILD_DIR/openapc" "$PKG_ROOT/usr/bin/openapc"
install -Dm755 "$BUILD_DIR/openapc-agent" "$PKG_ROOT/usr/bin/openapc-agent"
install -Dm755 "$BUILD_DIR/openapc-notify" "$PKG_ROOT/usr/bin/openapc-notify"
install -Dm755 "$BUILD_DIR/openapc-shutdown" "$PKG_ROOT/usr/bin/openapc-shutdown"
install -Dm755 "$BUILD_DIR/openapc-upsctl" "$PKG_ROOT/usr/bin/openapc-upsctl"

if [ "$STRIP_BINARIES" = "1" ]; then
    STRIP_TOOL="${STRIP:-}"
    if [ -z "$STRIP_TOOL" ]; then
        if [ -n "$CROSS_PREFIX" ]; then
            if command -v "${CROSS_PREFIX}strip" >/dev/null 2>&1; then
                STRIP_TOOL="${CROSS_PREFIX}strip"
            elif command -v llvm-strip >/dev/null 2>&1; then
                STRIP_TOOL="llvm-strip"
            fi
        elif command -v strip >/dev/null 2>&1; then
            STRIP_TOOL="strip"
        fi
    fi
    if [ -n "$STRIP_TOOL" ] && command -v "$STRIP_TOOL" >/dev/null 2>&1; then
        for binary in "$PKG_ROOT"/usr/bin/openapc*; do
            "$STRIP_TOOL" --strip-unneeded "$binary" 2>/dev/null || true
        done
    fi
fi

install -Dm644 packaging/openapc.toml.example "$PKG_ROOT/etc/openapc/openapc.toml"
install -Dm644 README.md "$PKG_ROOT/usr/share/doc/openapc/README.md"
install -Dm644 packaging/README.md "$PKG_ROOT/usr/share/doc/openapc/deployment.md"
install -Dm644 packaging/openapc.toml.example "$PKG_ROOT/usr/share/doc/openapc/openapc.toml.example"
install -Dm644 packaging/notifications.toml.example "$PKG_ROOT/usr/share/doc/openapc/notifications.toml.example"
install -d -m755 "$PKG_ROOT/var/log/openapc"

cat >"$PKG_ROOT/usr/share/doc/openapc/copyright" <<'EOF'
Format: https://www.debian.org/doc/packaging-manuals/copyright-format/1.0/
Upstream-Name: openapc

Files: *
Copyright: 2026 OpenAPC Contributors
License: MIT

Files: frontend/*
Copyright: 2025 Nuxt UI Templates
           2026 OpenAPC Contributors
License: MIT
Comment: The web dashboard is derived from the Nuxt UI dashboard template.

License: MIT
 Permission is hereby granted, free of charge, to any person obtaining a copy
 of this software and associated documentation files (the "Software"), to deal
 in the Software without restriction, including without limitation the rights
 to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
 copies of the Software, and to permit persons to whom the Software is
 furnished to do so, subject to the following conditions:
 .
 The above copyright notice and this permission notice shall be included in all
 copies or substantial portions of the Software.
 .
 THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
 IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
 FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
 AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
 LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
 OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
 SOFTWARE.
EOF

cat >"$WORK_DIR/changelog" <<EOF
openapc ($VERSION) unstable; urgency=medium

  * Release artifact package.

 -- $MAINTAINER  $CHANGELOG_DATE
EOF
gzip -9n <"$WORK_DIR/changelog" >"$PKG_ROOT/usr/share/doc/openapc/changelog.gz"

MAN_DIR="$PKG_ROOT/usr/share/man/man1"
install -d -m755 "$MAN_DIR"

cat >"$WORK_DIR/openapc.1" <<EOF
.TH OPENAPC 1 "December 2026" "OpenAPC $VERSION" "OpenAPC User Commands"
.SH NAME
openapc \- list OpenAPC Rust command line tools
.SH SYNOPSIS
.B openapc
.SH DESCRIPTION
.B openapc
prints the installed OpenAPC command line tools.
.PP
OpenAPC is a Rust replacement effort for APC PowerChute Serial Shutdown
workflows. The package includes a monitoring agent, a UPS control utility, a
notification helper, and a shutdown helper.
.SH SEE ALSO
.BR openapc-agent (1),
.BR openapc-upsctl (1),
.BR openapc-notify (1),
.BR openapc-shutdown (1)
EOF
gzip -9n <"$WORK_DIR/openapc.1" >"$MAN_DIR/openapc.1.gz"

cat >"$WORK_DIR/openapc-agent.1" <<EOF
.TH OPENAPC-AGENT 1 "December 2026" "OpenAPC $VERSION" "OpenAPC User Commands"
.SH NAME
openapc-agent \- monitor an APC UPS and schedule local shutdown
.SH SYNOPSIS
.B openapc-agent
[\fB--config\fR \fIPATH\fR]
[\fB--driver\fR \fImock|serial|usb\fR]
[\fB--serial-port\fR \fIPATH\fR]
[\fB--serial-baud\fR \fIN\fR]
[\fB--usb-device\fR \fIPATH\fR]
[\fB--mock-state\fR \fIPATH\fR]
[\fB--web-static-dir\fR \fIPATH\fR]
[\fB--probe\fR]
[\fB--once\fR]
[\fB--poll-seconds\fR \fIN\fR]
[\fB--shutdown-delay\fR \fIN\fR]
[\fB--execute-shutdown\fR]
.SH DESCRIPTION
.B openapc-agent
polls a configured APC UPS through USB HID or serial protocols, checks for
shared UPS device conflicts via /proc, and applies the local shutdown policy
from its TOML configuration. In daemon mode, if no UPS is connected at startup,
it starts the REST API and Web UI in \fBdegraded\fR health state and retries
reconnection on each poll interval.
.PP
\fB--probe\fR reads one UPS snapshot and exits. It does not start the event loop
or write UPS settings. \fB--once\fR runs one polling iteration with normal policy
evaluation.
.SH SAFETY
Host shutdown is dry-run by default. Real shutdown requires
\fB--execute-shutdown\fR or \fBshutdown.execute = true\fR in the configuration.
UPS output power-off is a separate opt-in setting and is only attempted when
real host shutdown is enabled.
.SH FILES
.TP
.I /etc/openapc/openapc.toml
Default agent configuration.
.TP
.I /etc/openapc/notifications.toml
External notification defaults and channels (mode 0600).
.TP
.I /etc/openapc/api.token
Bearer token file for the local REST API. The systemd unit loads it via systemd
credentials.
.TP
.I /var/log/openapc/events.log
Persistent agent event log used to restore recent REST API event history.
.TP
.I /var/log/openapc/history.jsonl
Persistent dashboard telemetry history restored on startup.
.SH SEE ALSO
.BR openapc-upsctl (1),
.BR openapc-shutdown (1)
EOF
gzip -9n <"$WORK_DIR/openapc-agent.1" >"$MAN_DIR/openapc-agent.1.gz"

cat >"$WORK_DIR/openapc-upsctl.1" <<EOF
.TH OPENAPC-UPSCTL 1 "December 2026" "OpenAPC $VERSION" "OpenAPC User Commands"
.SH NAME
openapc-upsctl \- inspect and control APC USB HID UPS devices
.SH SYNOPSIS
.B openapc-upsctl
[\fB--device\fR \fI/dev/usb/hiddevN\fR]
\fIcommand\fR
.SH DESCRIPTION
.B openapc-upsctl
is the low-level USB HID utility for APC UPS devices. It can list HID usages,
show the mapped PowerChute setting coverage, read named settings, and write
explicitly allowed settings.
.SH COMMANDS
.TP
.B list
List HID usages exposed by the UPS.
.TP
.B settings
List known PowerChute HID settings and decoded values.
.TP
.B coverage
Show OpenAPC coverage metadata for mapped PowerChute HID points.
.TP
.B events [PATH]
Read the configured event log or supplied log path without opening the UPS device.
.TP
.B read TARGET
Read a raw HID target.
.TP
.B read-setting NAME
Read a mapped PowerChute setting by name or alias.
.TP
.B --allow-write write TARGET VALUE
Write a raw HID target.
.TP
.B --allow-write write-setting NAME VALUE
Write a mapped read-write or command setting.
.TP
.B test-status
Read battery self-test status.
.TP
.B --allow-write self-test
Start a battery self-test.
.TP
.B --allow-write runtime-calibration
Start runtime calibration.
.TP
.B --allow-write abort-runtime-calibration
Abort runtime calibration.
.TP
.B shutdown-target
Read the PowerChute shutdown target.
.TP
.B --allow-power-off shutdown-after-delay SECONDS
Schedule UPS output shutdown. On the verified Back-UPS model this only takes
effect while the UPS is on battery.
.SH SAFETY
Writes require \fB--allow-write\fR. UPS output shutdown requires
\fB--allow-power-off\fR. Runtime calibration can drain the UPS battery.
.SH SEE ALSO
.BR openapc-agent (1)
EOF
gzip -9n <"$WORK_DIR/openapc-upsctl.1" >"$MAN_DIR/openapc-upsctl.1.gz"

cat >"$WORK_DIR/openapc-notify.1" <<EOF
.TH OPENAPC-NOTIFY 1 "December 2026" "OpenAPC $VERSION" "OpenAPC User Commands"
.SH NAME
openapc-notify \- send local UPS notification messages
.SH SYNOPSIS
.B openapc-notify
[\fB--title\fR \fITEXT\fR]
[\fB--all\fR | \fB--user\fR \fIUSER\fR]
\fIMESSAGE...\fR
.SH DESCRIPTION
.B openapc-notify
sends local notification messages for OpenAPC shutdown workflows.
.SH SEE ALSO
.BR openapc-agent (1)
EOF
gzip -9n <"$WORK_DIR/openapc-notify.1" >"$MAN_DIR/openapc-notify.1.gz"

cat >"$WORK_DIR/openapc-shutdown.1" <<EOF
.TH OPENAPC-SHUTDOWN 1 "December 2026" "OpenAPC $VERSION" "OpenAPC User Commands"
.SH NAME
openapc-shutdown \- schedule or dry-run a local system shutdown
.SH SYNOPSIS
.B openapc-shutdown
[\fISECONDS\fR]
[\fB--delay\fR \fIN\fR]
[\fB--grace\fR \fIN\fR]
[\fB--message\fR \fITEXT\fR]
[\fB--reboot\fR]
[\fB--execute\fR]
.SH DESCRIPTION
.B openapc-shutdown
formats the local shutdown command used by OpenAPC. Without \fB--execute\fR it
prints the command instead of running it.
.SH SAFETY
Use \fB--execute\fR only when intentionally testing or running real host
shutdown. The OpenAPC agent keeps shutdown dry-run by default.
.SH SEE ALSO
.BR openapc-agent (1)
EOF
gzip -9n <"$WORK_DIR/openapc-shutdown.1" >"$MAN_DIR/openapc-shutdown.1.gz"

install -d -m755 "$PKG_ROOT/usr/lib/systemd/system"
cat >"$PKG_ROOT/usr/lib/systemd/system/openapc-agent.service" <<'EOF'
[Unit]
Description=OpenAPC UPS shutdown agent
Documentation=file:/usr/share/doc/openapc/README.md
After=network-online.target
Wants=network-online.target

[Service]
Type=simple
ExecStart=/usr/bin/openapc-agent --config /etc/openapc/openapc.toml
Restart=on-failure
RestartSec=5s
LoadCredential=openapc-api-token:/etc/openapc/api.token
Environment=OPENAPC_API_TOKEN_FILE=%d/openapc-api-token
NoNewPrivileges=true
ProtectHome=true
ProtectSystem=full
ReadWritePaths=/etc/openapc /var/log/openapc

[Install]
WantedBy=multi-user.target
EOF

INSTALLED_SIZE="$(du -sk "$PKG_ROOT" | awk '{print $1}')"
cat >"$CONTROL_DIR/control" <<EOF
Package: $PACKAGE
Version: $VERSION
Architecture: $ARCH
Maintainer: $MAINTAINER
Installed-Size: $INSTALLED_SIZE
Depends: $DEPENDS
Section: admin
Priority: optional
Description: Rust APC UPS shutdown and control tools
 OpenAPC is a Rust replacement effort for APC PowerChute Serial Shutdown.
 It provides a UPS monitoring agent, low-level UPS control utility, and
 deployment files for local systemd operation.
EOF

cat >"$CONTROL_DIR/conffiles" <<'EOF'
/etc/openapc/openapc.toml
EOF

cat >"$CONTROL_DIR/postinst" <<'EOF'
#!/bin/sh
set -e

case "$1" in
    configure)
        install -d -m 0755 /etc/openapc
        install -d -m 0700 /etc/openapc/keys
        install -d -m 0755 /var/log/openapc
        if [ ! -f /etc/openapc/api.token ]; then
            umask 077
            if command -v openssl >/dev/null 2>&1; then
                openssl rand -base64 48 >/etc/openapc/api.token
            else
                dd if=/dev/urandom bs=48 count=1 2>/dev/null | base64 >/etc/openapc/api.token
            fi
        fi
        chown root:root /etc/openapc/api.token
        chmod 0600 /etc/openapc/api.token
        if [ ! -f /etc/openapc/notifications.toml ]; then
            install -m 0600 -o root -g root \
                /usr/share/doc/openapc/notifications.toml.example \
                /etc/openapc/notifications.toml
        else
            chown root:root /etc/openapc/notifications.toml
            chmod 0600 /etc/openapc/notifications.toml
        fi
        if command -v systemctl >/dev/null 2>&1; then
            systemctl daemon-reload >/dev/null 2>&1 || true
        fi
        if command -v deb-systemd-invoke >/dev/null 2>&1; then
            deb-systemd-invoke try-restart openapc-agent.service >/dev/null || true
        elif command -v systemctl >/dev/null 2>&1; then
            systemctl try-restart openapc-agent.service >/dev/null 2>&1 || true
        fi
        ;;
esac

exit 0
EOF

cat >"$CONTROL_DIR/prerm" <<'EOF'
#!/bin/sh
set -e

case "$1" in
    remove)
        if command -v deb-systemd-invoke >/dev/null 2>&1; then
            deb-systemd-invoke stop openapc-agent.service >/dev/null || true
        fi
        ;;
esac

exit 0
EOF

cat >"$CONTROL_DIR/postrm" <<'EOF'
#!/bin/sh
set -e

case "$1" in
    purge)
        if command -v deb-systemd-helper >/dev/null 2>&1; then
            deb-systemd-helper purge openapc-agent.service >/dev/null || true
        fi
        rm -f /etc/openapc/api.token /etc/openapc/notifications.toml
        rm -f /etc/openapc/*.bak
        rm -rf /etc/openapc/keys
        rm -f /var/log/openapc/*
        rmdir --ignore-fail-on-non-empty /etc/openapc 2>/dev/null || true
        rmdir --ignore-fail-on-non-empty /var/log/openapc 2>/dev/null || true
        ;;
esac

if command -v systemctl >/dev/null 2>&1; then
    systemctl daemon-reload >/dev/null 2>&1 || true
fi

exit 0
EOF

chmod 0755 "$CONTROL_DIR/postinst" "$CONTROL_DIR/prerm" "$CONTROL_DIR/postrm"

DEB_PATH="$OUT_DIR/${PACKAGE}_${VERSION}_${ARCH}.deb"
rm -f "$DEB_PATH" \
    "$OUT_DIR/${PACKAGE}_${VERSION}_${ARCH}.buildinfo" \
    "$OUT_DIR/${PACKAGE}_${VERSION}_${ARCH}.changes"
dpkg-deb --root-owner-group --build "$PKG_ROOT" "$DEB_PATH"

echo "Wrote $DEB_PATH"
