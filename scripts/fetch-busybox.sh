#!/usr/bin/env bash
# Fetch static BusyBox (optional). Its applets are installed into /bin at boot,
# giving PRTW tools such as vi, sed, grep, wget, and sh.
set -euo pipefail
cd "$(dirname "$0")/.."

DEST="build/busybox"
BRANCH="${PRTW_ALPINE_BRANCH:-v3.22}"
VERSION="${PRTW_BUSYBOX_VERSION:-1.37.0-r21}"
URL="https://dl-cdn.alpinelinux.org/alpine/${BRANCH}/main/x86_64/busybox-static-${VERSION}.apk"

mkdir -p build

if [[ -x "$DEST" ]]; then
  echo "busybox already present: $DEST ($(du -h "$DEST" | cut -f1))"
  exit 0
fi

TMPDIR="$(mktemp -d)"
trap 'rm -rf "$TMPDIR"' EXIT

echo "downloading static busybox: $URL"
curl -fL --retry 3 --connect-timeout 15 -o "$TMPDIR/busybox.apk" "$URL"

# Alpine packages are tar.gz archives; extract the single file we need.
tar -xzf "$TMPDIR/busybox.apk" -C "$TMPDIR" bin/busybox.static 2>/dev/null ||
  tar -xzf "$TMPDIR/busybox.apk" -C "$TMPDIR"

install -m 0755 "$TMPDIR/bin/busybox.static" "$DEST"
echo "busybox ready: $DEST ($(du -h "$DEST" | cut -f1))"
