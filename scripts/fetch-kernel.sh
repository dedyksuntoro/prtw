#!/usr/bin/env bash
# Download the Linux kernel used by PRTW. This is an ordinary Linux kernel, not
# a custom one: PRTW only provides the userspace.
#
# The kernel and its modules come from the same Alpine package so their
# versions always match. The package is cached under kernel/downloads/.
set -euo pipefail
cd "$(dirname "$0")/.."

DEST="${PRTW_KERNEL:-kernel/vmlinuz}"
BRANCH="${PRTW_ALPINE_BRANCH:-v3.22}"
FLAVOR="${PRTW_KERNEL_FLAVOR:-lts}"
ARCH="${PRTW_ARCH:-x86_64}"
REPO="${PRTW_ALPINE_REPO:-main}"
CACHE="${PRTW_DOWNLOAD_CACHE:-kernel/downloads}"
META="kernel/kernel-package"
BASE_URL="https://dl-cdn.alpinelinux.org/alpine/${BRANCH}/${REPO}/${ARCH}"

mkdir -p "$(dirname "$DEST")" "$CACHE"

kernel_version() {
  file -b "$1" | sed -n 's/.*version \([^ ]*\).*/\1/p'
}

# A kernel fetched by an older PRTW has no metadata. Keep it only when it is
# clearly a custom kernel; otherwise remove it so the package-managed kernel
# and its matching modules can be installed.
if [[ -s "$DEST" && ! -s "$META" ]]; then
  echo "kernel already present without package metadata: $DEST"
  echo "keeping it; remove it and rerun to fetch the Alpine package kernel" >&2
  exit 0
fi

if [[ -s "$DEST" && -s "$META" ]]; then
  RECORDED="$(sed -n 's/^kver=//p' "$META")"
  ACTUAL="$(kernel_version "$DEST")"
  if [[ -n "$RECORDED" && "$RECORDED" == "$ACTUAL" ]]; then
    echo "kernel already present: $DEST ($(du -h "$DEST" | cut -f1), $ACTUAL)"
    exit 0
  fi
  echo "kernel version changed: ${ACTUAL:-unknown} -> ${RECORDED:-unknown}"
fi

PKG="linux-${FLAVOR}"
INDEX="$CACHE/APKINDEX-${BRANCH}-${REPO}-${ARCH}.tar.gz"
INDEX_URL="${BASE_URL}/APKINDEX.tar.gz"

echo "downloading package index: $INDEX_URL"
curl -fL --retry 3 --connect-timeout 15 -o "$INDEX.part" "$INDEX_URL"
mv "$INDEX.part" "$INDEX"

VERSION="$(
  tar -xzf "$INDEX" -O APKINDEX 2>/dev/null |
    awk -v pkg="$PKG" '
      $0 == "P:" pkg { found = 1; next }
      found && /^V:/ && version == "" { version = $0; sub(/^V:/, "", version) }
      END { print version }
    '
)"
if [[ -z "$VERSION" ]]; then
  echo "could not find package $PKG in $INDEX_URL" >&2
  exit 1
fi

APK="$CACHE/${PKG}-${VERSION}.apk"
APK_URL="${BASE_URL}/${PKG}-${VERSION}.apk"
if [[ ! -s "$APK" ]]; then
  echo "downloading kernel package: $APK_URL"
  curl -fL --retry 3 --connect-timeout 15 -o "$APK.part" "$APK_URL"
  mv "$APK.part" "$APK"
fi

TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT
tar -xzf "$APK" -C "$TMP" "boot/vmlinuz-${FLAVOR}" 2>/dev/null

SOURCE="$TMP/boot/vmlinuz-${FLAVOR}"
if [[ ! -s "$SOURCE" ]]; then
  echo "package $APK does not contain boot/vmlinuz-${FLAVOR}" >&2
  exit 1
fi
install -m 0644 "$SOURCE" "$DEST"

KVER="$(kernel_version "$DEST")"
if [[ -z "$KVER" ]]; then
  echo "could not read the kernel version from $DEST" >&2
  exit 1
fi

cat > "$META" <<EOF
flavor=$FLAVOR
package=$PKG
version=$VERSION
kver=$KVER
apk=$APK
url=$APK_URL
EOF

echo "kernel ready: $DEST ($(du -h "$DEST" | cut -f1), $KVER)"
