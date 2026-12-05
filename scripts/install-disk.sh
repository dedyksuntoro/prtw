#!/usr/bin/env bash
# Install PRTW onto a target disk (block device or image file) with a GRUB
# bootloader and an ext4 root partition.
#
# Usage:
#   sudo scripts/install-disk.sh /dev/sdX   # install to a real disk
#   sudo scripts/install-disk.sh prtw.img    # install to a raw image file
#
# The script:
#   1. Creates a single ext4 partition on the target
#   2. Installs GRUB (BIOS + UEFI) to the target
#   3. Copies the kernel and initramfs onto the partition
#   4. Generates a grub.cfg that boots PRTW
#
# Requires: grub-install, grub-mkrescue, sfdisk, mkfs.ext4, losetup, mount.
set -euo pipefail

cd "$(dirname "$0")/.."

KERNEL="${PRTW_KERNEL:-kernel/vmlinuz}"
INITRD="${PRTW_INITRD:-build/prtw-initramfs.cpio.gz}"
TARGET="${1:-}"
ORIGINAL_TARGET="$TARGET"

if [[ -z "$TARGET" ]]; then
  echo "Usage: $0 <target-disk-or-image>" >&2
  exit 1
fi

if [[ $EUID -ne 0 ]]; then
  echo "This script needs root (for mount/loop device handling)." >&2
  exit 1
fi

for cmd in grub-install grub-mkrescue sfdisk mkfs.ext4 losetup mount umount; do
  if ! command -v "$cmd" >/dev/null 2>&1; then
    echo "$cmd is required but not found" >&2
    exit 1
  fi
done

if [[ ! -s "$KERNEL" || ! -s "$INITRD" ]]; then
  echo "kernel/initramfs not ready; run: make build" >&2
  exit 1
fi

# If the target is a regular file, attach it as a loop device so GRUB can
# install to it and the partition table is visible.
LOOP_DEV=""
if [[ -f "$TARGET" && ! -b "$TARGET" ]]; then
  echo "Attaching image $TARGET to a loop device..."
  LOOP_DEV=$(losetup -f --show "$TARGET")
  TARGET="$LOOP_DEV"
  trap 'losetup -d "$LOOP_DEV" 2>/dev/null || true' EXIT
fi

DISK="$TARGET"

echo "Installing PRTW to $DISK ..."

# Partition table: one primary ext4 partition taking the whole disk.
sfdisk "$DISK" <<'EOF'
label: dos
type=83, bootable
EOF

PART="${DISK}1"
# For loop devices, sfdisk may create /dev/loop0p1.
if [[ ! -b "$PART" && -b "${DISK}p1" ]]; then
  PART="${DISK}p1"
fi

# Wait for the partition device to appear.
for i in $(seq 1 10); do
  if [[ -b "$PART" ]]; then break; fi
  sleep 0.5
done

if [[ ! -b "$PART" ]]; then
  echo "Partition device $PART not found" >&2
  exit 1
fi

echo "Formatting $PART as ext4..."
mkfs.ext4 -L PRTW -q "$PART"

MOUNT_DIR=$(mktemp -d)
trap 'umount "$MOUNT_DIR" 2>/dev/null || true; losetup -d "$LOOP_DEV" 2>/dev/null || true; rmdir "$MOUNT_DIR" 2>/dev/null || true' EXIT

mount "$PART" "$MOUNT_DIR"

# Copy kernel and initramfs.
mkdir -p "$MOUNT_DIR/boot"
cp "$KERNEL" "$MOUNT_DIR/boot/vmlinuz"
cp "$INITRD" "$MOUNT_DIR/boot/initrd.gz"

# Generate grub.cfg.
mkdir -p "$MOUNT_DIR/boot/grub"
cat > "$MOUNT_DIR/boot/grub/grub.cfg" <<EOF
serial --unit=0 --speed=115200
terminal_input serial console
terminal_output serial console

set default=0
set timeout=3

menuentry "PRTW (installed)" {
    linux /boot/vmlinuz console=tty0 console=ttyS0 rdinit=/init panic=0 loglevel=4
    initrd /boot/initrd.gz
}
EOF

# Install GRUB for BIOS.
echo "Installing GRUB (BIOS)..."
grub-install --target=i386-pc --boot-directory="$MOUNT_DIR/boot" "$DISK" 2>&1 | tail -2

# Install GRUB for UEFI (if the firmware/tools support it).
if command -v grub-install >/dev/null 2>&1; then
  echo "Installing GRUB (UEFI)..."
  grub-install --target=x86_64-efi --boot-directory="$MOUNT_DIR/boot" \
    --efi-directory="$MOUNT_DIR/boot/efi" --removable "$DISK" 2>&1 | tail -2 || \
    echo "UEFI GRUB install skipped (not supported on this host)"
fi

sync
umount "$MOUNT_DIR"
rmdir "$MOUNT_DIR"

if [[ -n "$LOOP_DEV" ]]; then
  losetup -d "$LOOP_DEV" 2>/dev/null || true
  LOOP_DEV=""
fi

echo "Install complete. Boot from $ORIGINAL_TARGET with QEMU:"
echo "  qemu-system-x86_64 -drive file=$ORIGINAL_TARGET,if=virtio,format=raw -serial stdio"
