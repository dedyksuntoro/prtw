//! PRTW — a minimal Linux-based operating system whose userspace is Rust.
//!
//! PID 1 is `prtw-init`. It mounts the pseudo filesystems, prints the boot
//! banner and starts the built-in shell. There is deliberately no systemd and
//! no dynamic loader in the default image: the Linux kernel boots, then Rust
//! takes over userspace.

mod net;
mod shell;
mod sys;
mod util;

use std::env;
use std::fs;
use std::io::{self, Write};
use std::path::Path;

pub const OS_NAME: &str = "PRTW";
pub const OS_VERSION: &str = env!("CARGO_PKG_VERSION");

const RESET: &str = "\x1b[0m";
const GREEN: &str = "\x1b[1;32m";
const YELLOW: &str = "\x1b[1;33m";
const RED: &str = "\x1b[1;31m";
const CYAN: &str = "\x1b[1;36m";

fn main() {
    std::panic::set_hook(Box::new(|info| {
        let _ = writeln!(io::stderr(), "\n{RED}PRTW: fatal error{RESET}: {info}");
        let _ = io::stdout().flush();
        let _ = sys::reboot(sys::POWER_OFF);
        loop {
            std::thread::sleep(std::time::Duration::from_secs(3_600));
        }
    }));

    set_environment();
    boot();

    shell::run();

    println!("\n{OS_NAME}: shell exited, powering off...");
    let _ = io::stdout().flush();
    if let Err(error) = sys::reboot(sys::POWER_OFF) {
        eprintln!("{RED}PRTW: failed to power off{RESET}: {error}");
        loop {
            std::thread::sleep(std::time::Duration::from_secs(3_600));
        }
    }
}

fn set_environment() {
    // PID 1 is the root of the environment for everything it spawns.
    env::set_var("HOME", "/root");
    env::set_var("USER", "root");
    env::set_var("LOGNAME", "root");
    env::set_var("SHELL", "/bin/sh");
    env::set_var(
        "PATH",
        "/usr/local/bin:/usr/local/sbin:/bin:/sbin:/usr/bin:/usr/sbin",
    );
    env::set_var("TERM", "linux");
}

fn boot() {
    let _ = sys::set_process_name("prtw-init");
    banner();
    mount_pseudo_filesystems();
    mount_persistent_storage();
    configure_hostname();
    install_busybox();
    configure_network();
    motd();
}

fn banner() {
    println!();
    println!("{CYAN}  ____  ____  _____ __        __{RESET}");
    println!("{CYAN} |  _ \\|  _ \\|_   _|\\ \\      / /{RESET}");
    println!("{CYAN} | |_) | |_) | | |   \\ \\ /\\ / / {RESET}");
    println!("{CYAN} |  __/|  _ <  | |    \\ V  V /  {RESET}");
    println!("{CYAN} |_|   |_| \\_\\ |_|     \\_/\\_/   {RESET}");
    println!();
    println!("  {OS_NAME} {OS_VERSION} — Linux kernel + Rust userspace");
    println!();
}

fn mount_pseudo_filesystems() {
    for dir in [
        "/proc",
        "/sys",
        "/dev",
        "/dev/pts",
        "/tmp",
        "/run",
        "/root",
        "/home",
        "/etc",
        "/bin",
        "/usr/bin",
        "/usr/local",
        "/usr/local/bin",
        "/usr/local/sbin",
        "/var/lib",
        "/var/lib/prtw-pkg",
        "/var/log",
        "/persist",
        "/mnt",
    ] {
        let _ = fs::create_dir_all(dir);
    }

    let mounts: &[(&str, &str, &str, usize, Option<&str>)] = &[
        (
            "proc",
            "/proc",
            "proc",
            sys::MS_NOSUID | sys::MS_NODEV | sys::MS_NOEXEC,
            None,
        ),
        (
            "sysfs",
            "/sys",
            "sysfs",
            sys::MS_NOSUID | sys::MS_NODEV | sys::MS_NOEXEC,
            None,
        ),
        (
            "devtmpfs",
            "/dev",
            "devtmpfs",
            sys::MS_NOSUID,
            Some("mode=0755"),
        ),
        (
            "devpts",
            "/dev/pts",
            "devpts",
            sys::MS_NOSUID | sys::MS_NOEXEC,
            Some("mode=0620,ptmxmode=0666"),
        ),
        (
            "tmpfs",
            "/tmp",
            "tmpfs",
            sys::MS_NOSUID | sys::MS_NODEV,
            Some("mode=1777"),
        ),
        (
            "tmpfs",
            "/run",
            "tmpfs",
            sys::MS_NOSUID | sys::MS_NODEV,
            Some("mode=0755"),
        ),
    ];

    for &(source, target, fstype, flags, data) in mounts {
        // Create the mountpoint right before mounting: /dev/pts must be created
        // *after* devtmpfs has been mounted over /dev.
        let _ = fs::create_dir_all(target);

        match sys::mount(source, target, fstype, flags, data) {
            Ok(()) => ok_line(&format!("mount {target} ({fstype})")),
            Err(error) if error.raw_os_error() == Some(16) => {
                warn_line(&format!("mount {target}: already mounted"))
            }
            Err(error) => fail_line(&format!("mount {target}: {error}")),
        }
    }
}

/// Load the kernel modules bundled in the initramfs. Alpine's kernel ships
/// virtio, virtio-net and vfat as modules, so PID 1 loads them before looking
/// for the data disk or the network interface.
fn load_kernel_modules() {
    let manifest = Path::new("/lib/modules/prtw/modules.list");
    if !manifest.exists() {
        return;
    }
    let Ok(text) = fs::read_to_string(manifest) else {
        return;
    };

    let mut loaded = 0usize;
    let mut failed = 0usize;
    for line in text.lines() {
        let name = line.trim();
        if name.is_empty() || name.starts_with('#') {
            continue;
        }
        let path = format!("/lib/modules/prtw/{name}");
        match fs::read(&path) {
            Ok(image) => match sys::init_module(&image, None) {
                Ok(()) => loaded += 1,
                // EEXIST: already loaded or built into the kernel.
                Err(error) if error.raw_os_error() == Some(17) => {}
                Err(error) => {
                    failed += 1;
                    warn_line(&format!("module {name}: {error}"));
                }
            },
            Err(error) => {
                failed += 1;
                warn_line(&format!("module {name}: {error}"));
            }
        }
    }

    if loaded > 0 {
        ok_line(&format!("kernel modules loaded ({loaded})"));
    }
    if failed > 0 {
        warn_line(&format!("{failed} kernel modules failed to load"));
    }
}

/// Whole disks are preferred over partitions so a dedicated data disk created
/// by `make disk` (`/dev/vda`, for example) wins over a partition. The
/// partition entries let `scripts/install-disk.sh` reuse its single ext4 root
/// partition (`/dev/vda1`) as the persistent data disk.
const DATA_DEVICES: [&str; 12] = [
    "/dev/vda",
    "/dev/vdb",
    "/dev/sda",
    "/dev/sdb",
    "/dev/hda",
    "/dev/hdb",
    "/dev/vda1",
    "/dev/vdb1",
    "/dev/sda1",
    "/dev/sdb1",
    "/dev/hda1",
    "/dev/hdb1",
];

/// Mount the data disk and expose its directories as the writable parts of
/// the system. The initramfs stays the immutable system image; /etc, /home,
/// /root, /var/log, /usr/local, and the package database come from the disk
/// through bind mounts.
fn mount_persistent_storage() {
    let _ = fs::create_dir_all("/persist");
    load_kernel_modules();

    let vfat_options = "rw,uid=0,gid=0,dmask=0022,fmask=0133,iocharset=utf8";
    let filesystems: [(&str, Option<&str>); 3] = [
        ("ext4", None),
        ("vfat", Some(vfat_options)),
        ("msdos", Some(vfat_options)),
    ];

    let mut mounted: Option<(&str, &str)> = None;
    let mut last_error: Option<String> = None;
    let mut saw_device = false;

    // Wait for the device (or, on installed disks, its partition) to appear in
    // devtmpfs. A whole disk with a partition table fails to mount, so every
    // candidate is tried before waiting and starting over.
    for _ in 0..50 {
        for device in DATA_DEVICES {
            if !Path::new(device).exists() {
                continue;
            }
            saw_device = true;
            for &(fstype, options) in &filesystems {
                match sys::mount(
                    device,
                    "/persist",
                    fstype,
                    sys::MS_NOSUID | sys::MS_NODEV,
                    options,
                ) {
                    Ok(()) => {
                        mounted = Some((device, fstype));
                        break;
                    }
                    Err(error) => {
                        last_error = Some(format!("{device} as {fstype}: {error}"));
                    }
                }
            }
            if mounted.is_some() {
                break;
            }
        }
        if mounted.is_some() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }

    let Some((device, fstype)) = mounted else {
        if saw_device {
            fail_line(&format!(
                "mount /persist: {}",
                last_error.unwrap_or_else(|| "failed".to_string())
            ));
        } else {
            warn_line("data disk not found; running in temporary mode");
        }
        return;
    };
    ok_line(&format!("mount /persist ({device}, {fstype})"));
    if fstype != "ext4" {
        warn_line("data disk is not ext4; installed programs may not be executable");
    }

    if let Err(error) = prepare_data_dirs() {
        fail_line(&format!("preparing data disk: {error}"));
        return;
    }

    const BINDS: [(&str, &str); 6] = [
        ("/persist/etc", "/etc"),
        ("/persist/home", "/home"),
        ("/persist/root", "/root"),
        ("/persist/var/log", "/var/log"),
        ("/persist/usr/local", "/usr/local"),
        ("/persist/var/lib/prtw-pkg", "/var/lib/prtw-pkg"),
    ];

    for (source, target) in BINDS {
        let _ = fs::create_dir_all(target);
        match sys::mount(source, target, "", sys::MS_BIND, None) {
            Ok(()) => ok_line(&format!("bind {target} -> {source}")),
            Err(error) => fail_line(&format!("bind {target}: {error}")),
        }
    }
}

fn prepare_data_dirs() -> io::Result<()> {
    for dir in [
        "/persist/etc",
        "/persist/home",
        "/persist/root",
        "/persist/var/log",
        "/persist/usr/local",
        "/persist/usr/local/bin",
        "/persist/usr/local/sbin",
        "/persist/usr/local/lib",
        "/persist/usr/local/share",
        "/persist/usr/local/include",
        "/persist/usr/local/src",
        "/persist/var/lib/prtw-pkg",
        "/persist/var/lib/prtw-pkg/installed",
    ] {
        fs::create_dir_all(dir)?;
    }

    // Seed defaults only when missing. User edits on the disk always win.
    util::copy_tree_missing(Path::new("/etc"), Path::new("/persist/etc"))?;

    let readme = Path::new("/persist/README.txt");
    if !readme.exists() {
        fs::write(
            readme,
            "PRTW data disk\n\
             ==============\n\
             The following directories live on this disk:\n\n\
             \x20 /etc             -> /persist/etc\n\
             \x20 /home            -> /persist/home\n\
             \x20 /root            -> /persist/root\n\
             \x20 /var/log         -> /persist/var/log\n\
             \x20 /usr/local       -> /persist/usr/local\n\
             \x20 /var/lib/prtw-pkg -> /persist/var/lib/prtw-pkg\n\n\
             Changes in those directories survive a reboot.\n\
             Delete the disk image (make reset-disk) to start over.\n",
        )?;
    }

    Ok(())
}

fn configure_network() {
    let config = net::Config::load();
    if !net::wait_for_interface(&config.interface, std::time::Duration::from_secs(5)) {
        warn_line(&format!("network interface {} not found", config.interface));
        return;
    }

    match config.apply() {
        Ok(()) => ok_line(&format!("network {}", config.summary())),
        Err(error) => warn_line(&format!("network {}: {error}", config.interface)),
    }
}

fn configure_hostname() {
    let hostname = fs::read_to_string("/etc/hostname")
        .map(|text| text.trim().to_string())
        .ok()
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "prtw".to_string());

    match sys::sethostname(&hostname) {
        Ok(()) => ok_line(&format!("hostname {hostname}")),
        Err(error) => warn_line(&format!("hostname: {error}")),
    }
}

fn install_busybox() {
    let busybox = Path::new("/bin/busybox");
    if !busybox.exists() {
        return;
    }
    match std::process::Command::new(busybox)
        .args(["--install", "-s", "/bin"])
        .status()
    {
        Ok(status) if status.success() => ok_line("busybox applets installed in /bin"),
        Ok(_) => warn_line("busybox --install failed"),
        Err(error) => warn_line(&format!("busybox: {error}")),
    }
}

fn motd() {
    if let Ok(text) = fs::read_to_string("/etc/motd") {
        print!("{text}");
        if !text.ends_with('\n') {
            println!();
        }
    }
    println!("Type 'help' for a list of commands.\n");
}

fn ok_line(message: &str) {
    println!("[{GREEN}  OK  {RESET}] {message}");
}

fn warn_line(message: &str) {
    println!("[{YELLOW} WARN {RESET}] {message}");
}

fn fail_line(message: &str) {
    println!("[{RED} FAIL {RESET}] {message}");
}
