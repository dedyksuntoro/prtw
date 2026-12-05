#!/usr/bin/env bash
# Prepare the kernel modules needed for storage and networking.
#
# The kernel and its modules come from the same Alpine package, so their
# versions always match. scripts/fetch-kernel.sh records the package path in
# kernel/kernel-package; this script extracts the modules from it. For a custom
# kernel without that metadata, the Alpine netboot initramfs is used instead.
set -euo pipefail
cd "$(dirname "$0")/.."

KERNEL="${PRTW_KERNEL:-kernel/vmlinuz}"
DEST="${PRTW_MODULES:-kernel/modules}"
BRANCH="${PRTW_ALPINE_BRANCH:-v3.22}"
FLAVOR="${PRTW_KERNEL_FLAVOR:-lts}"
ARCH="${PRTW_ARCH:-x86_64}"
REPO="${PRTW_ALPINE_REPO:-main}"
META="kernel/kernel-package"

if [[ ! -s "$KERNEL" ]]; then
  echo "kernel not found: $KERNEL (run: make kernel)" >&2
  exit 1
fi

# Read the kernel version from the bzImage header, e.g. "6.12.120-0-lts".
KVER="$(file -b "$KERNEL" | sed -n 's/.*version \([^ ]*\).*/\1/p')"
if [[ -z "$KVER" ]]; then
  echo "could not read the kernel version from $KERNEL" >&2
  exit 1
fi

# Bump this when the requested module set changes, so existing caches refresh.
SET_VERSION="modules-v3"
STAMP_CONTENT="$KVER $SET_VERSION"
STAMP="$DEST/version"
if [[ -s "$STAMP" && "$(cat "$STAMP")" == "$STAMP_CONTENT" && -s "$DEST/modules.list" ]]; then
  echo "kernel modules already present: $DEST ($KVER)"
  exit 0
fi

TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT

MODROOT=""
COMPRESSED=0

if [[ -s "$META" ]]; then
  RECORDED_KVER="$(sed -n 's/^kver=//p' "$META")"
  APK="$(sed -n 's/^apk=//p' "$META")"
  APK_URL="$(sed -n 's/^url=//p' "$META")"

  if [[ -n "$RECORDED_KVER" && "$RECORDED_KVER" != "$KVER" ]]; then
    echo "kernel package metadata says $RECORDED_KVER, but $KERNEL is $KVER" >&2
    echo "remove $KERNEL and $DEST, then run make build" >&2
    exit 1
  fi

  if [[ ! -s "$APK" ]]; then
    echo "downloading kernel package: $APK_URL"
    mkdir -p "$(dirname "$APK")"
    if ! curl -fL --retry 3 --connect-timeout 15 -o "$APK.part" "$APK_URL"; then
      echo "FAILED to download $APK_URL" >&2
      exit 1
    fi
    mv "$APK.part" "$APK"
  fi

  mkdir -p "$TMP/root"
  if ! tar -xzf "$APK" -C "$TMP/root" "lib/modules/$KVER" 2>/dev/null; then
    echo "FAILED to extract modules for $KVER from $APK" >&2
    exit 1
  fi
  MODROOT="$TMP/root/lib/modules/$KVER"
  COMPRESSED=1
else
  URL="https://dl-cdn.alpinelinux.org/alpine/${BRANCH}/releases/${ARCH}/netboot/initramfs-${FLAVOR}"
  echo "downloading kernel modules: $URL"
  if ! curl -fL --retry 3 --connect-timeout 15 -o "$TMP/initramfs.gz" "$URL"; then
    echo "FAILED to download $URL" >&2
    exit 1
  fi

  mkdir -p "$TMP/root"
  if ! (cd "$TMP/root" && gzip -dc "$TMP/initramfs.gz" | cpio -idm --quiet 2>/dev/null); then
    echo "FAILED to extract the Alpine initramfs" >&2
    exit 1
  fi
  MODROOT="$TMP/root/lib/modules/$KVER"
fi

if [[ ! -d "$MODROOT" ]]; then
  echo "modules for kernel $KVER are not available" >&2
  echo "available versions: $(ls "$TMP/root/lib/modules" 2>/dev/null | tr '\n' ' ')" >&2
  exit 1
fi

SUFFIX=".ko"
if [[ "$COMPRESSED" == 1 ]]; then
  SUFFIX=".ko.gz"
fi

# Load order matters: the PCI transport and virtio core first, then the block,
# network, and filesystem drivers. modprobe --show-depends gives that order.
resolve() {
  if command -v modprobe >/dev/null 2>&1; then
    modprobe -d "$TMP/root" -S "$KVER" --show-depends "$1" 2>/dev/null \
      | sed -n "s#^insmod $MODROOT/##p" \
      | sed 's/[[:space:]]*$//'
  fi
}

MODULES=""
if command -v modprobe >/dev/null 2>&1; then
  MODULES="$(
    {
      resolve virtio_pci
      resolve virtio_net
      resolve virtio_blk
      resolve vfat
      resolve ext4
      printf '%s\n' \
        "kernel/fs/nls/nls_utf8${SUFFIX}" \
        "kernel/fs/nls/nls_cp437${SUFFIX}" \
        "kernel/fs/nls/nls_iso8859-1${SUFFIX}"
    } | awk 'NF && !seen[$0]++'
  )"
fi

# Fallback when kmod is not available on the build machine.
if [[ -z "$MODULES" ]]; then
  MODULES="$(printf '%s\n' \
    "kernel/drivers/virtio/virtio_ring${SUFFIX}" \
    "kernel/drivers/virtio/virtio${SUFFIX}" \
    "kernel/drivers/virtio/virtio_pci_modern_dev${SUFFIX}" \
    "kernel/drivers/virtio/virtio_pci_legacy_dev${SUFFIX}" \
    "kernel/drivers/virtio/virtio_pci${SUFFIX}" \
    "kernel/net/core/failover${SUFFIX}" \
    "kernel/drivers/net/net_failover${SUFFIX}" \
    "kernel/drivers/net/virtio_net${SUFFIX}" \
    "kernel/drivers/block/virtio_blk${SUFFIX}" \
    "kernel/fs/fat/fat${SUFFIX}" \
    "kernel/fs/fat/vfat${SUFFIX}" \
    "kernel/fs/nls/nls_utf8${SUFFIX}" \
    "kernel/fs/nls/nls_cp437${SUFFIX}" \
    "kernel/fs/nls/nls_iso8859-1${SUFFIX}" \
    "kernel/fs/jbd2/jbd2${SUFFIX}" \
    "kernel/fs/mbcache${SUFFIX}" \
    "kernel/lib/crc16${SUFFIX}" \
    "kernel/arch/x86/crypto/crc32c-intel${SUFFIX}" \
    "kernel/crypto/crc32c_generic${SUFFIX}" \
    "kernel/fs/ext4/ext4${SUFFIX}")"
fi

rm -rf "$DEST"
mkdir -p "$DEST"
: > "$DEST/modules.list"

count=0
while IFS= read -r module; do
  [[ -n "$module" ]] || continue
  source="$MODROOT/$module"
  [[ -f "$source" ]] || continue
  base="$(basename "$module" .gz)"
  if [[ "$module" == *.gz ]]; then
    gzip -dc "$source" > "$DEST/$base"
  else
    cp "$source" "$DEST/$base"
  fi
  chmod 0644 "$DEST/$base"
  echo "$base" >> "$DEST/modules.list"
  count=$((count + 1))
done <<< "$MODULES"

if [[ "$count" -eq 0 ]]; then
  rm -rf "$DEST"
  echo "no kernel modules could be extracted" >&2
  exit 1
fi

if [[ "$COMPRESSED" == 1 ]] && ! grep -qx 'ext4.ko' "$DEST/modules.list"; then
  rm -rf "$DEST"
  echo "the kernel package does not provide the ext4 module" >&2
  exit 1
fi

echo "$STAMP_CONTENT" > "$STAMP"
echo "kernel modules ready: $DEST ($count modules, kernel $KVER)"
