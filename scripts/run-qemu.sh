#!/usr/bin/env bash
# Boot PRTW in QEMU. The console is on stdio; exit with the `poweroff` command.
set -euo pipefail
cd "$(dirname "$0")/.."

KERNEL="${PRTW_KERNEL:-kernel/vmlinuz}"
INITRD="${PRTW_INITRD:-build/prtw-initramfs.cpio.gz}"
MEMORY="${PRTW_MEMORY:-256M}"
DISK="${PRTW_DISK:-disk/prtw-data.img}"
NIC="${PRTW_NIC:-user,model=virtio-net-pci}"

if [[ ! -s "$KERNEL" ]]; then
  echo "kernel not found: $KERNEL (run: make kernel)" >&2
  exit 1
fi
if [[ ! -s "$INITRD" ]]; then
  echo "initramfs not found: $INITRD (run: make build)" >&2
  exit 1
fi

ARGS=(
  -m "$MEMORY"
  -kernel "$KERNEL"
  -initrd "$INITRD"
  -append "console=ttyS0 rdinit=/init panic=0 loglevel=4"
  -serial stdio
  -display none
  -monitor none
)

if [[ "${PRTW_NET:-1}" == "1" ]]; then
  ARGS+=(-nic "$NIC")
  echo "network: $NIC" >&2
else
  ARGS+=(-nic none)
fi

if [[ "${PRTW_NO_DISK:-0}" != "1" && -n "$DISK" && -s "$DISK" ]]; then
  ARGS+=(-drive "file=$DISK,if=virtio,format=raw,cache=writeback")
  echo "data disk: $DISK" >&2
fi

if [[ -w /dev/kvm ]]; then
  ARGS+=(-enable-kvm -cpu host)
fi

echo "booting PRTW: kernel=$KERNEL mem=$MEMORY" >&2
exec qemu-system-x86_64 "${ARGS[@]}"
