# PRTW

[![CI](https://github.com/dedyksuntoro/prtw/actions/workflows/ci.yml/badge.svg)](https://github.com/dedyksuntoro/prtw/actions/workflows/ci.yml)

**PRTW** is a minimal operating system that **uses the Linux kernel** and runs a
**Rust-based userspace**. The project and the OS share one name: `prtw` /
**PRTW**.

Every OS-facing interface — boot messages, shell, help, and error messages — is
in English. This documentation is in English as well.

This is not a new kernel and not a full distribution. It is a userspace layer
that boots directly from an initramfs:

```
Firmware / QEMU / GRUB
        |
        v
  Linux kernel (bzImage)        <- provided, not written from scratch
        |
        v
  /init  = prtw-init (Rust)     <- PID 1
        |
        +-- mount /proc, /sys, /dev, /tmp, /run
        +-- load virtio-blk, virtio-net, vfat, and ext4 modules
        +-- mount the ext4 data disk -> /persist
        +-- bind /persist/{etc,home,root,var/log,usr/local,var/lib/prtw-pkg}
        +-- set the hostname
        +-- configure IPv4 on eth0 (static/DHCP + /etc/prtw/network)
        +-- prtw-sh (built-in shell)
        +-- execute other binaries in PATH (e.g. BusyBox, prtw-pkg)
```

Because it uses the Linux kernel, PRTW does **not** need to implement drivers,
a scheduler, or memory management. The focus is the system experience: init,
userspace, shell, bootable images, and distribution. The initramfs remains an
immutable system image; user data and installed packages live on a separate
ext4 disk, so changes under `/etc`, `/home`, `/root`, `/var/log`, and
`/usr/local` survive reboots.

## Project layout

```
prtw/
├── Cargo.toml              # prtw crate, prtw-init + prtw-pkg binaries
├── .cargo/config.toml      # static linking (no dynamic loader)
├── .github/workflows/ci.yml # format, clippy, tests, initramfs build
├── Makefile
├── LICENSE                 # MIT
├── CONTRIBUTING.md
├── src/
│   ├── main.rs             # PID 1: boot, mounts, banner, hand-off to shell
│   ├── sys.rs              # raw Linux syscalls (mount, ioctl, socket, ...)
│   ├── net.rs              # IPv4 via ioctl, DHCP client, /proc/net/route parser
│   ├── shell.rs            # prtw-sh + built-in commands
│   ├── util.rs             # date/size formatting, tokenizer, /proc parser
│   ├── pkg/                # prtw-pkg: manifest, tar, SHA-256, install/remove
│   └── bin/prtw-pkg.rs     # prtw-pkg command-line interface
├── packages/               # package sources (the demo `hello` package)
├── rootfs/                 # filesystem skeleton (etc, motd, passwd, network, ...)
├── scripts/
│   ├── fetch-kernel.sh     # download the Linux kernel (Alpine LTS package)
│   ├── fetch-modules.sh    # fetch virtio, vfat, and ext4 modules from that package
│   ├── fetch-busybox.sh    # download a static BusyBox (optional)
│   ├── build.sh            # compile + assemble the cpio.gz initramfs
│   ├── mkdisk.sh           # create the ext4 data disk image
│   ├── run-qemu.sh         # boot via -kernel + data disk + NIC
│   ├── mkiso.sh            # create the GRUB ISO
│   └── run-iso.sh          # boot the ISO in QEMU
├── kernel/                 # downloaded kernel + modules (not committed)
├── disk/                   # persistent data disk image (not committed)
└── build/                  # initramfs, staging rootfs, ISO (not committed)
```

## Requirements

On Arch Linux:

```bash
sudo pacman -S rust qemu-full cpio gzip curl e2fsprogs kmod file grub xorriso mtools
```

What is used:

- Stable Rust (only `std`, no external crates)
- QEMU (`qemu-system-x86_64`) + KVM when available
- `cpio`, `gzip`, `curl`, `file`
- `mkfs.ext4` (the `e2fsprogs` package) for the data disk; `dosfstools` is only
  needed when creating a FAT32 disk on purpose
- `modprobe` (the `kmod` package) to resolve module dependencies; a fallback
  module list is used when it is unavailable
- `grub-mkrescue` + `xorriso` + `mtools` only for the ISO target

## Build and boot

Clone the repository (or enter an existing checkout), then run:

```bash
git clone https://github.com/dedyksuntoro/prtw.git
cd prtw
make run
```

The sequence:

1. `scripts/fetch-kernel.sh` downloads the Alpine LTS Linux kernel to
   `kernel/vmlinuz` (once).
2. `scripts/fetch-modules.sh` extracts `virtio_blk`, `virtio_net`, `virtio_pci`,
   `vfat`, `ext4`, `jbd2`, and their dependencies from the matching Alpine
   kernel package into `kernel/modules/` (once per kernel version).
3. `cargo build --release` produces static `prtw-init` and `prtw-pkg` binaries.
4. `scripts/build.sh` assembles `build/prtw-initramfs.cpio.gz`, adds `prtw-pkg`,
   and packs the demo `hello` package.
5. `scripts/mkdisk.sh` creates `disk/prtw-data.img` (ext4, 64 MiB) if it does
   not exist yet.
6. QEMU starts the kernel with `rdinit=/init`, a virtio disk, and a
   `virtio-net-pci` NIC using user-mode networking.

The console is the terminal (serial). Leave with:

```text
poweroff
```

### Install to disk

PRTW can be installed onto a real disk or a raw image file with a GRUB
bootloader and an ext4 root partition:

```bash
make build                    # build kernel, modules, and initramfs
sudo make install-disk        # install to prtw.img (default)
sudo make install-disk INSTALL_DISK=/dev/sdX  # install to a real disk
```

The installed disk boots directly in QEMU:

```bash
qemu-system-x86_64 -drive file=prtw.img,if=virtio,format=raw -serial stdio
```

The installer puts the kernel and initramfs on the single ext4 partition and
uses that same partition as the persistent data disk (see
[Persistent storage](#persistent-storage)). Installed packages and changes in
`/etc`, `/home`, `/root`, `/var/log`, and `/usr/local` survive reboots.

`make install-disk` needs root because it creates a partition table,
formats ext4, and installs GRUB. UEFI GRUB is installed when the host
toolchain supports it; otherwise only the BIOS target is written.

Other targets:

```bash
make build       # build the initramfs only
make disk        # create the data disk image if missing
make reset-disk  # delete the data disk and create a fresh one
make run         # boot in QEMU with the data disk + networking
make busybox     # add a static BusyBox (vi, grep, sed, sh, ...)
make iso         # create build/prtw.iso
make run-iso     # boot the ISO in QEMU (still uses the data disk)
make clean       # remove target/ and build/ (keeps disk/)
make distclean   # also remove kernel/
```

The data disk intentionally lives in `disk/`, outside `build/`, so `make clean`
does not erase user data. Its size can be changed when creating it:

```bash
make reset-disk DISK_SIZE=256M
make reset-disk DISK=disk/test.img
```

`make busybox` is optional. When BusyBox is included, `prtw-init` runs
`busybox --install -s /bin` at boot so its applets are available. Built-in
`prtw-sh` commands still win for the same name; use an explicit path (e.g.
`/bin/ls`) when you want the BusyBox version.

## Development checks

Run the same checks as CI before opening a pull request:

```bash
make check
```

That runs `cargo fmt --check`, Clippy with warnings denied, the unit tests, and
a syntax check of every shell script. CI also builds the initramfs; the kernel
and its modules are downloaded on the first build (about 140 MB) and cached
locally under `kernel/`.

Contributions should keep OS-facing text in English and avoid external crates;
see [CONTRIBUTING.md](CONTRIBUTING.md).

## Persistent storage

At boot, `prtw-init` loads the storage modules from the initramfs, looks for
`/dev/vda` (then `vdb`, `sda`, `sdb`, ...), and mounts it at `/persist`. The
default filesystem is **ext4**, which preserves Unix permissions so programs
installed under `/usr/local/bin` can be executed. These directories are then
bound into place:

| In the system | On the disk |
|---|---|
| `/etc` | `/persist/etc` |
| `/home` | `/persist/home` |
| `/root` | `/persist/root` |
| `/var/log` | `/persist/var/log` |
| `/usr/local` | `/persist/usr/local` |
| `/var/lib/prtw-pkg` | `/persist/var/lib/prtw-pkg` |

The first time a fresh disk is used, the initramfs `/etc` contents are copied
as defaults; files already on the disk are never overwritten. The package
database (`/var/lib/prtw-pkg`) and install prefix (`/usr/local`) are created
automatically. Everything else (`/tmp`, `/run`, the rest of the filesystem)
stays temporary because it lives in RAM.

A dedicated data disk uses the whole device (`/dev/vda`). On a disk installed
with `make install-disk`, the whole device has a partition table, so PID 1
falls back to the first partition (`/dev/vda1`) and uses the installed ext4
root partition as `/persist`. The installed system therefore keeps the same
persistence guarantees without a second disk.

```text
persist                  # show data disk and bind mount status
sync                     # force a flush to disk
echo hello > /home/test  # stored on the disk
poweroff                 # reboot, then check again: /home/test is still there
```

FAT32 images from older PRTW versions still boot: PID 1 tries ext4 first, then
falls back to `vfat`/`msdos`. A warning is printed because FAT32 has no Unix
permission bits, so installed programs are not executable from that disk. To
create a FAT32 disk intentionally:

```bash
make reset-disk PRTW_DISK_FS=vfat
```

Without a disk (or when the disk cannot be mounted), PRTW still boots and runs
in temporary mode. `prtw-pkg` then warns that installed files will disappear on
reboot. To test that mode:

```bash
PRTW_NO_DISK=1 make run
```

## Networking

`make run` and `make run-iso` attach a `virtio-net-pci` NIC with QEMU user-mode
networking. `prtw-init` loads the `virtio_net` module, waits for `eth0`, and
configures IPv4 with `ioctl(2)` — no `ip` or `ifconfig` required. The DHCP
client is written in Rust. The static defaults match QEMU:

| Value | Default |
|---|---|
| Interface | `eth0` |
| Address | `10.0.2.15/24` |
| Gateway | `10.0.2.2` |
| DNS | `10.0.2.3` |

Configuration is stored in `/etc/prtw/network` (persisted on the data disk).
Because `/etc` is bound to the disk, configuration changes survive reboots.
For a real network, edit that file or use the `net` command:

```text
net                                              # interface, route, and DNS status
net set eth0 192.168.1.50/24 192.168.1.1 1.1.1.1 # address, gateway, DNS
net dhcp eth0                                    # request a DHCP lease
net dns 1.1.1.1 8.8.8.8                          # change DNS only
net up eth0
net down eth0
net reload                                       # re-apply /etc/prtw/network
```

A static `/etc/prtw/network` looks like this:

```text
interface=eth0
address=10.0.2.15
netmask=255.255.255.0
gateway=10.0.2.2
dns=10.0.2.3
```

To use DHCP on every boot, write `dhcp=1` into the file; `net dhcp eth0` does
that for you. The DHCP client is built into Rust and needs no BusyBox: it sends
`DHCPDISCOVER`, receives `DHCPOFFER`, sends `DHCPREQUEST`, and uses `DHCPACK`.
Return to static configuration with `net set ...`.

Quick tests inside PRTW (BusyBox must be installed):

```text
ping -c 1 10.0.2.2
nslookup example.com
wget -O /tmp/index.html http://example.com
```

Disable the NIC entirely with:

```bash
PRTW_NET=0 make run
```

Data disk filesystems:

- **ext4** (default) preserves Unix permissions and ownership, supports large
  files, and lets installed programs run directly from `/usr/local/bin`.
- **FAT32** (`PRTW_DISK_FS=vfat`) is kept for older images. It has no real POSIX
  permissions, uses case-insensitive names, and limits files to 4 GiB. All files
  are owned by `root` via `uid=0,gid=0`, and executables cannot be marked
  executable, so `prtw-pkg` installs are not runnable from that disk.

## prtw-sh commands

| Command | Description |
|---|---|
| `help`, `?` | list commands |
| `echo <text>` | print text |
| `pwd`, `cd [dir]` | working directory (`~` = `/root`) |
| `ls [-l] [-a] [path]` | list files in color |
| `cat <file>` | print file contents |
| `touch <file>` | create empty files |
| `mkdir [-p] <dir>` | create directories |
| `rm [-r] <path>` | remove files/directories |
| `cp <source> <dest>` | copy a file |
| `mv <source> <dest>` | move a file |
| `id`, `whoami` | current user and group |
| `chmod <mode> <file>` | change file mode bits |
| `chown <uid[:gid]> <file>` | change file owner |
| `uname [-a]` | kernel identity from the `uname(2)` syscall |
| `hostname` | host name |
| `date` | UTC time |
| `free` | memory from `/proc/meminfo` |
| `ps` | processes from `/proc` |
| `mount` | mounts from `/proc/mounts` |
| `persist` | persistent data disk status |
| `net [status]` | interface, gateway, and DNS status |
| `net set <if> <ip[/n]> [gw] [dns...]` | configure and save static IPv4 |
| `net dhcp <if>` | request a DHCP lease and save DHCP mode |
| `net up\|down <if>` | enable/disable an interface |
| `net dns [server...]` | show or change DNS |
| `net reload` | re-apply `/etc/prtw/network` |
| `sync` | flush data to disk |
| `uptime` | system uptime |
| `prtwfetch` | system summary |
| `fbinfo` | framebuffer metadata (if a framebuffer is present) |
| `sleep <seconds>` | wait |
| `cmd &` | run a command in the background |
| `jobs` | list background jobs |
| `clear` | clear the screen |
| `poweroff`, `halt`, `reboot` | `reboot(2)` syscall |
| `exit` | leave; PID 1 powers the system off |

Other commands are looked up in `PATH` and executed. This is the path used for
additional static binaries, including BusyBox.

Simple redirection is supported:

```text
echo hello > /tmp/notes.txt     # overwrite a file
echo again >> /tmp/notes.txt    # append to a file
cat < /tmp/notes.txt            # stdin from a file (for external programs)
```

Appending `&` to a command runs it in the background; `jobs` lists the
background jobs and finished jobs are reported before the next prompt. Pipes
(`|`), wildcards, and full terminal job control (`fg`, `bg`, `Ctrl-Z`) are not
implemented. Use the BusyBox shell (`sh`) when you need them.

## Quick customization

- **Host name**: edit `rootfs/etc/hostname`.
- **Motd**: edit `rootfs/etc/motd`.
- **OS identity**: edit `rootfs/etc/os-release` and `rootfs/etc/prtw-release`.
- **Default network**: edit `rootfs/etc/prtw/network`, or use `net set ...` on
  a running system (saved to `/etc/prtw/network`).
- **QEMU NIC**: the default is `user,model=virtio-net-pci`. `PRTW_NIC=...` can
  be changed as long as the matching NIC module is bundled; disable it with
  `PRTW_NET=0`.
- **QEMU memory**: `make run MEMORY=512M`.
- **Data disk size**: `make reset-disk DISK_SIZE=256M`.
- **Data disk location**: `make run DISK=/path/data.img` (create it first with
  `make reset-disk DISK=/path/data.img`).
- **No disk**: `PRTW_NO_DISK=1 make run`.
- **Another kernel**: put a bzImage at `kernel/vmlinuz`, then `make build`.
  To boot a kernel from another path: `make run KERNEL=/path/vmlinuz`.
- **Alpine branch**: `make distclean && PRTW_ALPINE_BRANCH=v3.22 make build`.
- **Rootfs contents**: add files under `rootfs/`; `scripts/build.sh` copies the
  whole tree into the image.

To add a built-in command, add an arm to `dispatch()` in `src/shell.rs` and
implement the function. To add a kernel call, add a syscall wrapper in
`src/sys.rs`.

## ISO and real hardware

```bash
make iso
make run-iso
```

`build/prtw.iso` can be written to a USB drive (for example with `dd`) and
booted on an x86_64 machine. The ISO uses GRUB with serial + VGA output and
always boots from CD-ROM. For persistent data when booting the ISO, QEMU also
gets the same virtio disk (`make run-iso`). The `virtio-blk`, `virtio-net`,
`vfat`, and `ext4` modules are already in the initramfs; for real hardware with SATA/NVMe
or a physical NIC, add the matching modules (`ahci`, `sd_mod`, `nvme`,
`e1000`, `e1000e`, `r8169`) to the initramfs.

## Package manager

`prtw-pkg` is a small Rust tool written from scratch (no external crates). It
installs packages below `/usr/local` on the persistent ext4 disk and records
every installed file with its SHA-256 in `/var/lib/prtw-pkg/installed`. The
initramfs itself stays immutable; installed programs survive reboots.

```text
prtw-pkg install /usr/share/prtw-pkg/hello-1.0.0.prtwpkg
prtw-pkg list
prtw-pkg files hello
hello
prtw-pkg remove hello
```

The demo `hello` program is a small shell script, so it needs BusyBox's
`/bin/sh` (`make busybox`). The package manager itself has no BusyBox
dependency; any static binary in a package runs directly.

### Package format (v0)

A `.prtwpkg` file is a plain USTAR archive containing:

```text
manifest
files/<path>
```

`manifest` is line-oriented text:

```text
format=prtw-pkg-1
name=hello
version=1.0.0
description=Example package for prtw-pkg
depends=busybox
file 0755 <sha256> bin/hello
file 0644 <sha256> share/doc/hello/README
```

Multiple `depends=` lines are allowed, one per dependency. When a package is
installed from a repository, `prtw-pkg` reads its manifest, resolves every
dependency transitively from the configured repositories, and installs them in
dependency order. Dependency cycles are detected and rejected.

`prtw-pkg pack` generates the `file` lines and the SHA-256 for every payload
file, so a source package only needs `name`, `version`, and `description`:

```text
packages/hello/
├── manifest        # name=, version=, description=
└── files/
    ├── bin/hello
    └── share/doc/hello/README
```

```bash
prtw-pkg pack packages/hello -o hello-1.0.0.prtwpkg
prtw-pkg info hello-1.0.0.prtwpkg
prtw-pkg verify hello-1.0.0.prtwpkg
```

Packing also writes `hello-1.0.0.prtwpkg.sha256`; when that sidecar file is
present next to an archive, `install` and `verify` check it before reading the
manifest. All payload hashes are verified before any file is written.

### Commands

| Command | Description |
|---|---|
| `prtw-pkg install <pkg>` | verify and install below `/usr/local` |
| `prtw-pkg upgrade <name>` | upgrade to the newest available version |
| `prtw-pkg remove <name>` | remove recorded files; keep modified ones |
| `prtw-pkg list` | list installed packages |
| `prtw-pkg files <name>` | list the files of an installed package |
| `prtw-pkg info <pkg>` | show a package manifest |
| `prtw-pkg verify <pkg>` | verify the archive and payload checksums |
| `prtw-pkg pack <dir> [-o <pkg>]` | create an archive from a source directory |
| `prtw-pkg search <query>` | search configured repositories |
| `prtw-pkg repo add <name> <url>` | add or replace a repository |
| `prtw-pkg repo list` | list configured repositories |
| `prtw-pkg repo remove <name>` | remove a repository |

`--root DIR` changes the install prefix and `--db DIR` changes the database
location (useful for tests). Defaults are `/usr/local` and
`/var/lib/prtw-pkg`.

## Demo: bundled hello package

The initramfs ships `hello-1.0.0.prtwpkg` at `/usr/share/prtw-pkg/`. With a
fresh ext4 data disk, the full flow inside PRTW looks like this:

```text
[  OK  ] mount /persist (/dev/vda, ext4)
[  OK  ] bind /usr/local -> /persist/usr/local
[  OK  ] bind /var/lib/prtw-pkg -> /persist/var/lib/prtw-pkg
no packages installed
prtw-pkg install /usr/share/prtw-pkg/hello-1.0.0.prtwpkg
installed hello 1.0.0 (2 files) into /usr/local
prtw-pkg list
NAME                     VERSION          FILES
hello                    1.0.0            2
hello
Hello from PRTW!
prtw-pkg remove hello
removed hello (2 files removed, 0 kept)
prtw-pkg list
no packages installed
[    5.772550] reboot: Power down
```

Build with `make busybox` so BusyBox's `/bin/sh` is available (the `hello`
payload is a shell script), then boot with `make run` or `make run-iso` and type
the commands above at the `prtw` prompt. Because `/usr/local` is bind-mounted
from the persistent ext4 disk, an installed `hello` survives a reboot.

### v0 limitations

- No remote repository over HTTPS yet; packages are local files (or `file://`
  URLs). Repository index and dependency resolution are supported.
- No signature verification yet.
- Reinstalling an installed name is refused; run `remove` or `upgrade` first.
- If a package file was changed after installation, `remove` keeps it and
  prints a warning instead of deleting local modifications.
- The archive is not compressed and is read into memory, which is fine for small
  packages but not for a full distribution.

## Technical notes

- **This is Linux, not a kernel from scratch.** PRTW uses the Linux syscall ABI.
  If the goal is an OS completely independent of Linux, this project is not the
  right path — that is the `no_std` + bootloader route (Redox/Theseus-style).
- **Static init.** `.cargo/config.toml` uses `+crt-static`, so the image needs
  no `ld-linux` or `libc.so`. As a consequence, glibc features that depend on
  dynamic NSS/DNS are unavailable (and not needed here).
- **PID 1 must not exit.** `prtw-init` always ends with `reboot(POWER_OFF)`; if
  the syscall fails, it stays alive so the kernel does not panic.
- **No systemd.** Init, shell, and pseudo-filesystem mounting are all handled
  by `prtw-init`; this is intentional so the boot flow is easy to read and
  study.
- **Modules, not a custom kernel.** The Alpine LTS kernel ships `virtio-blk`,
  `virtio-net`, `vfat`, and `ext4` as modules. `prtw-init` loads them with the
  `init_module` syscall (not `finit_module`, which returns `EFAULT` on this
  kernel), then waits for the block device to appear in devtmpfs and for `eth0`
  to appear in `/sys/class/net`.
- **Packages without crates.** `prtw-pkg` implements USTAR reading/writing and
  SHA-256 itself. Only `std` is used; `std::process` is limited to exit codes
  and unique temporary names. Installation and removal are ordinary filesystem
  calls, so the tool builds as a static binary and runs in the initramfs.
- **Networking without libc.** IPv4 addresses, netmasks, interface flags, and
  the default route are set through `ioctl(2)` (`SIOCSIFADDR`, `SIOCSIFNETMASK`,
  `SIOCSIFFLAGS`, `SIOCADDRT`) on a datagram socket. DHCP uses UDP broadcast to
  ports 67/68 with `SO_BINDTODEVICE`. There is no dependency on `iproute2`,
  `ifconfig`, or `udhcpc`; DNS is written to `/etc/resolv.conf`. The ioctl
  numbers and `ifreq`/`rtentry` layouts follow the Linux x86_64 UAPI.
- **Reproducible.** There are no crates.io dependencies; the build only needs
  `std`.
- **Users and file ownership.** `/etc/passwd` and `/etc/group` define users and
  groups (root plus an example `user` with UID/GID 1000). The shell provides
  `id`, `whoami`, `chmod`, and `chown` builtins. All processes currently run as
  root (UID 0) and `id`/`whoami` report that; ownership metadata can be set, but
  true setuid/setgid execution and non-root login shells are still planned.
- **Graphics (framebuffer).** The shell provides an `fbinfo` builtin that
  reports kernel framebuffer metadata from `/sys/class/graphics/fb0` (if a
  framebuffer driver is loaded). Drawing to the framebuffer, virtual terminals,
  and a graphical shell are still planned.

## Roadmap

1. **Done** — Rust init, shell, pseudo-fs, initramfs, ISO.
2. **Done** — persistent storage via virtio-blk; `/etc`, `/home`, `/root`, and
   `/var/log` survive reboots (FAT32 first, ext4 now the default).
3. **Done** — static IPv4 networking via virtio-net: ioctl configuration,
   default route, DNS, `net` command, and ping/DNS/HTTP tests.
4. **Done** — built-in Rust DHCP client (DISCOVER/OFFER/REQUEST/ACK) persisted
   as a boot mode.
5. **Done** — ext4 data disk with `/usr/local` as the writable install prefix.
6. **Done** — `prtw-pkg` v0: manifests, per-file SHA-256, pack/install/remove/
   list, and an installed-files database.
7. **Done** — repository index and install-by-name, dependency resolution,
   upgrades, signature verification, then `fork`/`exec`/`wait` with background
   jobs, file ownership, and the `id`/`whoami`/`chmod`/`chown` builtins.
8. **In progress** — framebuffer metadata via `fbinfo`; drawing, virtual
   terminals, and then a minimal Wayland compositor are next.
9. **In progress** — disk installer done; service management and images for
   real hardware remain.

## License

MIT. Use it, change it, and share it.
