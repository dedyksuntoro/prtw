#!/usr/bin/env bash
# Create the PRTW data disk image. Its contents survive reboots.
#
# PID 1 mounts this disk and exposes /etc, /home, /root, /var/log, /usr/local,
# and the package database from it. The default filesystem is ext4 because
# installed programs need Unix permission bits. FAT32 is still supported for
# older images (and can be selected with PRTW_DISK_FS=vfat).
set -euo pipefail
cd "$(dirname "$0")/.."

DISK="${PRTW_DISK:-disk/prtw-data.img}"
SIZE="${PRTW_DISK_SIZE:-64M}"
FS="${PRTW_DISK_FS:-ext4}"

mkdir -p "$(dirname "$DISK")"

if [[ -s "$DISK" && "${PRTW_RESET_DISK:-0}" != "1" ]]; then
  echo "data disk already present: $DISK ($(du -h --apparent-size "$DISK" | cut -f1))"
  exit 0
fi

rm -f "$DISK"
truncate -s "$SIZE" "$DISK"

case "$FS" in
  ext4)
    if ! command -v mkfs.ext4 >/dev/null 2>&1; then
      echo "mkfs.ext4 is required (Arch: e2fsprogs; Debian: e2fsprogs)" >&2
      exit 1
    fi
    mkfs.ext4 -q -F -L PRTW "$DISK"
    ;;
  vfat)
    if ! command -v mkfs.vfat >/dev/null 2>&1; then
      echo "mkfs.vfat is required (Arch: dosfstools; Debian: dosfstools)" >&2
      exit 1
    fi
    mkfs.vfat -F 32 -n PRTW "$DISK" >/dev/null
    ;;
  *)
    echo "unsupported data disk filesystem: $FS (use ext4 or vfat)" >&2
    exit 1
    ;;
esac

echo "data disk ready: $DISK ($SIZE, $FS)"
