# PRTW Releases

## v0.1.0 (2026-12-05)

First working release of PRTW: a minimal Linux-based OS with a Rust userspace,
booted from an initramfs, with persistent ext4 storage and a from-scratch
package manager.

### What's included

- **Linux kernel 6.12.120-0-lts** (Alpine LTS package, not a from-scratch
  kernel) with `virtio-blk`, `virtio-net`, `vfat`, and `ext4` modules bundled
  in the initramfs.
- **Rust userspace:** static PID 1 (`prtw-init`), built-in shell (`prtw-sh`),
  static IPv4 networking with a DHCP client, and optional BusyBox applets.
- **Persistent ext4 data disk:** `/etc`, `/home`, `/root`, `/var/log`,
  `/usr/local`, and `/var/lib/prtw-pkg` bind-mounted from the disk; FAT32
  fallback for older images.
- **`prtw-pkg` v0:** plain USTAR packages (`manifest` + `files/`) with per-file
  SHA-256, optional `<package>.sha256` sidecar, installed-files database, and
  commands `pack`, `install`, `remove`, `list`, `files`, `info`, `verify`.
- **Bundled demo:** `hello-1.0.0.prtwpkg` at `/usr/share/prtw-pkg/`.
- **Build & boot:** `make run` (direct kernel + initramfs) and `make run-iso`
  (GRUB ISO) in QEMU with KVM.
- **CI:** GitHub Actions workflow running `make check` and `make build`.

### How to try it

```bash
git clone https://github.com/dedyksuntoro/prtw.git
cd prtw
make run
```

Inside PRTW, with a fresh ext4 data disk:

```text
prtw-pkg install /usr/share/prtw-pkg/hello-1.0.0.prtwpkg
hello
prtw-pkg remove hello
```

### v0 limitations

- No remote repository, dependency resolution, upgrades, or signatures yet.
- Reinstalling an installed name is refused; run `remove` first.
- Modified package files are kept (not deleted) on removal.

### Assets

The initramfs artifact (`build/prtw-initramfs.cpio.gz`) is produced by CI on
every push to `main` and can be downloaded from the Actions page.
