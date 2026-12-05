# PRTW — Linux kernel + Rust userspace
#
# Main targets:
#   make build      build the Rust userspace and initramfs
#   make run        boot PRTW in QEMU (serial console, with data disk)
#   make disk       create the persistent data disk image (ext4)
#   make reset-disk delete the data disk and create a fresh one
#   make iso        build a bootable ISO via GRUB
#   make run-iso    boot the built ISO in QEMU
#   make busybox    download static BusyBox (optional extra tools)
#   make kernel     download the Linux kernel
#   make install-disk install PRTW onto a target disk/image (needs root)
#   make clean      remove build output (keeps the data disk)
#   make distclean  remove build output and the kernel

SHELL := /bin/bash

KERNEL    ?= kernel/vmlinuz
INITRD    := build/prtw-initramfs.cpio.gz
ISO       := build/prtw.iso
MEMORY    ?= 256M
DISK      ?= disk/prtw-data.img
DISK_SIZE ?= 64M

.PHONY: all help check build run iso run-iso install-disk kernel busybox disk reset-disk clean distclean

all: build

help:
	@echo "PRTW — Linux kernel + Rust userspace"
	@echo
	@echo "  make check      format, clippy, tests, shell syntax"
	@echo "  make build      build initramfs"
	@echo "  make run        boot in QEMU (with data disk + network)"
	@echo "  make disk       create the persistent data disk image"
	@echo "  make reset-disk delete the data disk and create a fresh one"
	@echo "  make iso        build a bootable ISO"
	@echo "  make run-iso    boot the ISO in QEMU"
	@echo "  make install-disk install PRTW onto a target disk/image (needs root)"
	@echo "  make busybox    download static BusyBox (optional)"
	@echo "  make kernel     download the Linux kernel"
	@echo "  make clean      remove build output (keeps the data disk)"
	@echo "  make distclean  remove build output and the kernel"
	@echo
	@echo "  PRTW_NO_DISK=1  boot without the data disk"
	@echo "  PRTW_NET=0      boot without a network card"
	@echo "  PRTW_DISK_FS=vfat  create a FAT32 data disk instead of ext4"

kernel: $(KERNEL)

$(KERNEL):
	scripts/fetch-kernel.sh

busybox: build/busybox

build/busybox:
	scripts/fetch-busybox.sh

check:
	cargo fmt --check
	cargo clippy --release -- -D warnings
	cargo test --release
	bash -n scripts/*.sh

build: kernel
	scripts/build.sh

disk: $(DISK)

$(DISK):
	PRTW_DISK="$(DISK)" PRTW_DISK_SIZE="$(DISK_SIZE)" scripts/mkdisk.sh

reset-disk:
	rm -f "$(DISK)"
	PRTW_RESET_DISK=1 PRTW_DISK="$(DISK)" PRTW_DISK_SIZE="$(DISK_SIZE)" scripts/mkdisk.sh

run: build disk
	PRTW_KERNEL="$(KERNEL)" PRTW_MEMORY="$(MEMORY)" PRTW_DISK="$(DISK)" scripts/run-qemu.sh

iso: build
	PRTW_KERNEL="$(KERNEL)" scripts/mkiso.sh

run-iso: iso disk
	PRTW_MEMORY="$(MEMORY)" PRTW_DISK="$(DISK)" scripts/run-iso.sh

install-disk: build
	sudo scripts/install-disk.sh "${INSTALL_DISK:-prtw.img}"

clean:
	cargo clean
	rm -rf build

distclean: clean
	rm -rf kernel
