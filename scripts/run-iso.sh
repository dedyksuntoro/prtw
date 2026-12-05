#!/usr/bin/env bash
# Boot the PRTW ISO in QEMU (tests the GRUB path, not direct -kernel boot).
set -euo pipefail
cd "$(dirname "$0")/.."

ISO="${PRTW_ISO:-build/prtw.iso}"
MEMORY="${PRTW_MEMORY:-256M}"
DISK="${PRTW_DISK:-disk/prtw-data.img}"
NIC="${PRTW_NIC:-user,model=virtio-net-pci}"

if [[ ! -s "$ISO" ]]; then
  echo "ISO not found: $ISO (run: make iso)" >&2
  exit 1
fi

ARGS=(
  -m "$MEMORY"
  -cdrom "$ISO"
  # Always boot from the CD; otherwise SeaBIOS may try the data disk first.
  -boot d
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

echo "booting ISO: $ISO mem=$MEMORY" >&2
exec qemu-system-x86_64 "${ARGS[@]}"
