# PRTW Releases

## v0.2.1 (2026-12-05)

Bug fixes for installed disks, framebuffer info, and release metadata.

### Fixed

- Installed disks now really persist: PID 1 also checks partition devices
  (`/dev/vda1`, ...), so the ext4 root partition created by
  `scripts/install-disk.sh` is mounted as `/persist`.
- `scripts/install-disk.sh` reports the original image path after detaching the
  loop device instead of printing `/dev/loopN`.
- `fbinfo` prints the framebuffer size once (`1024 x 768`) instead of repeating
  the raw `virtual_size` value.
- README and the `/etc` release files now match the implemented v0.2 features.

## v0.2.0 (2026-12-05)

Package-management upgrades, users, a disk installer, and the first
framebuffer support.

### What's included

- **Repositories:** `repo add/list/remove`, a repository index, `search`, and
  `install <name>` from a configured `file://` repository.
- **Dependencies and upgrades:** `depends=` in manifests, transitive dependency
  resolution with cycle detection, and `prtw-pkg upgrade`.
- **Signatures:** trusted keys and `<package>.sig` verification alongside the
  existing `.sha256` sidecar.
- **Processes:** `fork`/`exec`/`wait`, background commands (`cmd &`), and a
  `jobs` builtin.
- **Users and ownership:** `/etc/passwd`, `/etc/group`, and the `id`, `whoami`,
  `chmod`, and `chown` shell builtins. Processes still run as root.
- **Disk installer:** `make install-disk` writes a GRUB-bootable ext4 image or
  real disk. See v0.2.1 for the persistent-partition fix.
- **Framebuffer metadata:** the `fbinfo` builtin reports
  `/sys/class/graphics/fb0` details. Drawing and virtual terminals are not
  implemented yet.

### How to try it

```bash
git clone https://github.com/dedyksuntoro/prtw.git
cd prtw
make run
```

### v0.2 limitations

- Repositories are local paths or `file://` URLs; there is no HTTPS transport.
- Signature verification uses trusted local keys; there is no keyring or
  web-of-trust management.
- All processes run as root; setuid/setgid execution and non-root login shells
  are still planned.
- The shell has no pipes, wildcards, or full terminal job control.
- Graphics is limited to reporting framebuffer metadata.

## v0.1.1 (2026-12-05)

Package repositories, dependencies, and background processes.

### What's included

- `prtw-pkg repo add/list/remove`, repository index parsing, `search`, and
  `install <name>`.
- `depends=` manifests with transitive dependency resolution and cycle
  detection; `prtw-pkg upgrade`.
- `fork`/`exec`/`wait` with background jobs (`cmd &`) and a `jobs` builtin.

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
