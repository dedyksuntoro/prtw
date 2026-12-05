#!/usr/bin/env bash
# Build the PRTW userspace and pack it into an initramfs cpio.gz.
set -euo pipefail
cd "$(dirname "$0")/.."

if [[ ! -s kernel/vmlinuz ]]; then
  scripts/fetch-kernel.sh
fi

if ! scripts/fetch-modules.sh; then
  echo "  ! kernel modules unavailable; storage and network may be disabled" >&2
fi

echo "building prtw-init (release, static)..."
cargo build --release

ROOT="build/rootfs"
rm -rf "$ROOT"
mkdir -p "$ROOT"/{bin,sbin,etc,proc,sys,dev/pts,tmp,run,root,home,var/log,usr/bin,usr/sbin,lib/modules/prtw,mnt,persist}
mkdir -p "$ROOT"/usr/local/{bin,sbin,lib,share,include,src}
mkdir -p "$ROOT"/var/lib/prtw-pkg/installed "$ROOT"/usr/share/prtw-pkg
cp -a rootfs/. "$ROOT"/
install -m 0755 target/release/prtw-init "$ROOT/init"
install -m 0755 target/release/prtw-pkg "$ROOT/usr/bin/prtw-pkg"

# Ship one small package so install/remove can be tested without network access.
if [[ -d packages/hello ]]; then
  if target/release/prtw-pkg pack packages/hello \
    -o "$ROOT/usr/share/prtw-pkg/hello-1.0.0.prtwpkg" >/dev/null; then
    echo "  + demo package: hello-1.0.0.prtwpkg"
  fi
fi

if [[ -x build/busybox ]]; then
  install -m 0755 build/busybox "$ROOT/bin/busybox"
  echo "  + static busybox included"
fi

if [[ -s kernel/modules/modules.list ]]; then
  cp kernel/modules/*.ko "$ROOT/lib/modules/prtw/"
  cp kernel/modules/modules.list "$ROOT/lib/modules/prtw/modules.list"
  echo "  + kernel modules: $(wc -l < kernel/modules/modules.list)"
fi

mkdir -p build
(
  cd "$ROOT"
  find . -print0 | cpio --null -o -H newc --owner=0:0 2>/dev/null | gzip -9
) > build/prtw-initramfs.cpio.gz

SIZE="$(du -h build/prtw-initramfs.cpio.gz | cut -f1)"
echo "initramfs ready: build/prtw-initramfs.cpio.gz ($SIZE)"
