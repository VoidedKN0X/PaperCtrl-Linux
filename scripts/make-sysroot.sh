#!/bin/sh
# Build an Alpine aarch64 sysroot (the phone's libraries and headers) for
# cross-compiling PaperCtrl for Linux phones. No root, no qemu, no device:
# downloads apk-tools-static and the Alpine keys, then installs signed
# packages into a plain folder. Shared with the other Ctrl ports.
#   scripts/make-sysroot.sh [dir]   # default ~/.cache/chatctrl-linux/sysroot-aarch64
#   EXTRA_PKGS="poppler-dev" scripts/make-sysroot.sh   # add packages only
set -eu
SYSROOT="${1:-$HOME/.cache/chatctrl-linux/sysroot-aarch64}"
MIRROR="${MIRROR:-https://dl-cdn.alpinelinux.org/alpine/edge}"
if [ -n "${EXTRA_PKGS:-}" ] && [ -d "$SYSROOT/usr/include/gtk-4.0" ]; then
    PKGS="$EXTRA_PKGS"
else
    PKGS="musl-dev gcc linux-headers gtk4.0-dev libadwaita-dev gstreamer-dev gst-plugins-base-dev poppler-dev ${EXTRA_PKGS:-}"
fi
work=$(mktemp -d); trap 'rm -rf "$work"' EXIT
fetch_pkg() {
    file=$(curl -fsSL "$MIRROR/$1/x86_64/" | grep -o "href=\"$2-[0-9][^\"]*\.apk\"" | head -n1 | cut -d'"' -f2)
    [ -n "$file" ] || { echo "cannot find $2" >&2; exit 1; }
    curl -fsSL -o "$work/$file" "$MIRROR/$1/x86_64/$file"; echo "$work/$file"
}
tar -xzf "$(fetch_pkg main apk-tools-static)" -C "$work" sbin/apk.static 2>/dev/null
tar -xzf "$(fetch_pkg main alpine-keys)" -C "$work" usr/share/apk/keys 2>/dev/null
mkdir -p "$SYSROOT"
[ -d "$SYSROOT/lib/apk/db" ] || INIT=--initdb
"$work/sbin/apk.static" --arch aarch64 --root "$SYSROOT" ${INIT:-} --no-scripts --no-cache \
    --usermode --keys-dir "$work/usr/share/apk/keys/aarch64" \
    -X "$MIRROR/main" -X "$MIRROR/community" add $PKGS
echo "sysroot ready: $SYSROOT"
