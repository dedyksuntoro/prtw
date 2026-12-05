#!/usr/bin/env bash
# Create a bootable ISO (BIOS + UEFI) containing the PRTW kernel and initramfs.
set -euo pipefail
cd "$(dirname "$0")/.."

KERNEL="${PRTW_KERNEL:-kernel/vmlinuz}"
INITRD="build/prtw-initramfs.cpio.gz"
ISO="build/prtw.iso"
STAGE="build/iso"

if ! command -v grub-mkrescue >/dev/null 2>&1; then
  echo "grub-mkrescue is required (Arch: pacman -S grub; Debian: grub-pc-bin grub-common)" >&2
  exit 1
fi
if [[ ! -s "$KERNEL" || ! -s "$INITRD" ]]; then
  echo "kernel/initramfs not ready; run: make build" >&2
  exit 1
fi

rm -rf "$STAGE"
mkdir -p "$STAGE/boot/grub"
cp "$KERNEL" "$STAGE/boot/vmlinuz"
cp "$INITRD" "$STAGE/boot/initrd.gz"

cat > "$STAGE/boot/grub/grub.cfg" <<'EOF'
serial --unit=0 --speed=115200
terminal_input serial console
terminal_output serial console

set default=0
set timeout=3

menuentry "PRTW 0.1 (Linux kernel + Rust userspace)" {
    linux /boot/vmlinuz console=tty0 console=ttyS0 rdinit=/init panic=0 loglevel=4
    initrd /boot/initrd.gz
}
EOF

grub-mkrescue -o "$ISO" "$STAGE" >/dev/null
echo "ISO ready: $ISO ($(du -h "$ISO" | cut -f1))"
