//! `prtw-sh`: the built-in shell of PRTW.
//!
//! It is intentionally small. A handful of commands are implemented in Rust;
//! anything else is looked up in `PATH` and executed, which is how the optional
//! BusyBox applets (or any other static binary placed in the initramfs) work.

use crate::net;
use crate::sys;
use crate::util;
use crate::{CYAN, OS_NAME, OS_VERSION, RESET};
use std::env;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::os::unix::io::AsRawFd;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// `WNOHANG` for `wait4`: poll without blocking.
const WNOHANG: i32 = 1;

/// A background job started with `&`.
struct Job {
    pid: i32,
    command: String,
}

/// Background jobs started by the shell. PRTW is single-threaded, so a plain
/// mutex is enough to share the table between the prompt loop and job reaping.
static JOBS: Mutex<Vec<Job>> = Mutex::new(Vec::new());

/// Reap any background jobs that have finished, printing a short notice.
fn reap_background_jobs() {
    let mut jobs = JOBS.lock().unwrap();
    let mut index = 0;
    while index < jobs.len() {
        let reaped = match sys::wait4(jobs[index].pid, WNOHANG) {
            Ok((pid, _)) if pid > 0 => pid,
            Ok((0, _)) => {
                index += 1;
                continue;
            }
            Ok(_) => {
                index += 1;
                continue;
            }
            Err(_) => {
                // ECHILD or similar: already gone.
                jobs.remove(index);
                continue;
            }
        };
        let command = jobs.remove(index).command;
        println!("[{reaped}] Done {command}");
    }
}

pub fn run() {
    println!();
    loop {
        reap_background_jobs();
        print!("{}", prompt());
        let _ = io::stdout().flush();

        let mut line = String::new();
        match io::stdin().read_line(&mut line) {
            Ok(0) => {
                println!();
                break;
            }
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => {
                eprintln!("prtw: input error: {error}");
                break;
            }
        }

        let argv = util::tokenize(&line);
        if argv.is_empty() {
            continue;
        }
        if matches!(argv[0].as_str(), "exit" | "logout") {
            println!("logout");
            break;
        }

        if let Err(error) = execute_line(&argv) {
            eprintln!("prtw: {}: {error}", argv[0]);
        }
    }
}

/// Handle `<`, `>` and `>>`, then run the command. The previous file
/// descriptors are restored by `SavedFd` even when the command fails.
fn execute_line(argv: &[String]) -> io::Result<()> {
    let redirect = parse_redirects(argv)?;

    let _stdin_guard = match &redirect.stdin {
        Some(path) => {
            let file = File::open(path)?;
            let saved = sys::dup(0)?;
            sys::dup2(file.as_raw_fd(), 0)?;
            Some(SavedFd { target: 0, saved })
        }
        None => None,
    };

    let _stdout_guard = match &redirect.stdout {
        Some((path, append)) => {
            let mut options = OpenOptions::new();
            options.write(true).create(true);
            if *append {
                options.append(true);
            } else {
                options.truncate(true);
            }
            let file = options.open(path)?;
            let _ = io::stdout().flush();
            let saved = sys::dup(1)?;
            sys::dup2(file.as_raw_fd(), 1)?;
            Some(SavedFd { target: 1, saved })
        }
        None => None,
    };

    let result = match dispatch(&redirect.argv) {
        Some(result) => result,
        None => exec_external(&redirect.argv),
    };
    let _ = io::stdout().flush();
    result
}

struct SavedFd {
    target: i32,
    saved: i32,
}

impl Drop for SavedFd {
    fn drop(&mut self) {
        let _ = sys::dup2(self.saved, self.target);
        let _ = sys::close(self.saved);
    }
}

struct Redirect {
    argv: Vec<String>,
    stdin: Option<String>,
    stdout: Option<(String, bool)>,
}

fn parse_redirects(argv: &[String]) -> io::Result<Redirect> {
    let mut cleaned = Vec::new();
    let mut stdin = None;
    let mut stdout = None;
    let mut index = 0;

    while index < argv.len() {
        let token = argv[index].as_str();
        match token {
            "<" | ">" | ">>" => {
                let target = argv.get(index + 1).ok_or_else(|| {
                    io::Error::new(
                        io::ErrorKind::InvalidInput,
                        format!("{token} requires a filename"),
                    )
                })?;
                if token == "<" {
                    stdin = Some(target.clone());
                } else {
                    stdout = Some((target.clone(), token == ">>"));
                }
                index += 2;
            }
            other if other.starts_with(">>") && other.len() > 2 => {
                stdout = Some((other[2..].to_string(), true));
                index += 1;
            }
            other if other.starts_with('>') && other.len() > 1 => {
                stdout = Some((other[1..].to_string(), false));
                index += 1;
            }
            other if other.starts_with('<') && other.len() > 1 => {
                stdin = Some(other[1..].to_string());
                index += 1;
            }
            other => {
                cleaned.push(other.to_string());
                index += 1;
            }
        }
    }

    if cleaned.is_empty() {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "empty command"));
    }

    Ok(Redirect {
        argv: cleaned,
        stdin,
        stdout,
    })
}

fn prompt() -> String {
    let cwd = env::current_dir().unwrap_or_else(|_| PathBuf::from("/"));
    let home = env::var("HOME").unwrap_or_else(|_| "/root".to_string());
    let shown = if cwd == Path::new(&home) {
        "~".to_string()
    } else {
        cwd.display().to_string()
    };
    format!("\x1b[1;32mprtw\x1b[0m:\x1b[1;34m{shown}\x1b[0m# ")
}

fn dispatch(argv: &[String]) -> Option<io::Result<()>> {
    let command = argv[0].as_str();
    let args = &argv[1..];

    let result = match command {
        "help" | "?" => {
            cmd_help();
            Ok(())
        }
        "jobs" => cmd_jobs(),
        "id" => cmd_id(),
        "whoami" => cmd_whoami(),
        "chmod" => cmd_chmod(args),
        "chown" => cmd_chown(args),
        "fbinfo" => cmd_fbinfo(),
        "echo" => {
            println!("{}", args.join(" "));
            Ok(())
        }
        "pwd" => cmd_pwd(),
        "cd" => cmd_cd(args),
        "ls" | "dir" => cmd_ls(args),
        "cat" => cmd_cat(args),
        "touch" => cmd_touch(args),
        "mkdir" => cmd_mkdir(args),
        "rm" => cmd_rm(args),
        "cp" => cmd_cp(args),
        "mv" => cmd_mv(args),
        "uname" => cmd_uname(args),
        "hostname" => cmd_hostname(),
        "date" => cmd_date(),
        "free" => cmd_free(),
        "ps" => cmd_ps(),
        "mount" => cmd_mount(),
        "persist" => cmd_persist(),
        "net" => cmd_net(args),
        "sync" => {
            sys::sync();
            Ok(())
        }
        "uptime" => cmd_uptime(),
        "prtwfetch" | "neofetch" => cmd_prtwfetch(),
        "clear" => cmd_clear(),
        "sleep" => cmd_sleep(args),
        "poweroff" | "shutdown" => request_shutdown(sys::POWER_OFF),
        "halt" => request_shutdown(sys::HALT),
        "reboot" => request_shutdown(sys::RESTART),
        _ => return None,
    };

    Some(result)
}

fn request_shutdown(command: usize) -> io::Result<()> {
    let action = match command {
        sys::POWER_OFF => "powering off",
        sys::HALT => "halting",
        _ => "rebooting",
    };
    println!("PRTW: {action}...");
    io::stdout().flush()?;
    sys::sync();

    match sys::reboot(command) {
        // A successful reboot(2) does not return. If the kernel refuses to act,
        // keep PID 1 alive instead of causing a kernel panic by exiting.
        Ok(()) => loop {
            std::thread::sleep(Duration::from_secs(3_600));
        },
        Err(error) => Err(error),
    }
}

fn cmd_help() {
    println!("prtw-sh built-in commands:");
    println!("  help, ?              show this help");
    println!("  echo <text>          print text");
    println!("  pwd                  print working directory");
    println!("  cd [dir]             change directory (~ for /root)");
    println!("  ls [-l] [-a] [path]  list files");
    println!("  cat <file>...        print file contents");
    println!("  touch <file>...      create empty files");
    println!("  mkdir [-p] <dir>...  create directories");
    println!("  rm [-r] <path>...    remove files/directories");
    println!("  cp <source> <dest>   copy a file");
    println!("  mv <source> <dest>   move a file");
    println!("  uname [-a|-r|-m]     Linux kernel identity");
    println!("  hostname             host name");
    println!("  date                 UTC time");
    println!("  free                 memory usage");
    println!("  ps                   running processes");
    println!("  mount                mounted filesystems");
    println!("  persist              persistent data disk status");
    println!("  net [status]         network interfaces and routes");
    println!("  net set <if> <ip[/n]> [gw] [dns...]");
    println!("  net dhcp <if>        obtain an address via DHCP");
    println!("  net up|down <if>     enable/disable an interface");
    println!("  net dns [server...]  show or set DNS servers");
    println!("  net reload           re-apply /etc/prtw/network");
    println!("  sync                 flush data to disk");
    println!("  uptime               system uptime");
    println!("  prtwfetch            system summary");
    println!("  sleep <seconds>      wait for a while");
    println!("  cmd &                run command in the background");
    println!("  jobs                 list background jobs");
    println!("  id                   show current user and group ids");
    println!("  whoami               show current user name");
    println!("  chmod <mode> <file>  change file mode bits");
    println!("  chown <owner> <file> change file owner (numeric uid:gid)");
    println!("  fbinfo               show framebuffer device info (if present)");
    println!("  clear                clear the screen");
    println!("  poweroff | halt | reboot");
    println!("  exit                 exit (PID 1 powers off)");
    println!();
    println!("Other commands are looked up in PATH (/usr/local/bin, /bin, /usr/bin, ...).");
    println!("Packages: prtw-pkg install <file>, list, files <name>, remove <name>.");
    println!("Run 'make busybox' before building to add BusyBox applets.");
}

fn cmd_jobs() -> io::Result<()> {
    let jobs = JOBS.lock().unwrap();
    if jobs.is_empty() {
        println!("no background jobs");
    } else {
        let header = format!("{:<8} {}", "PID", "COMMAND");
        println!("{header}");
        for job in jobs.iter() {
            println!("{:<8} {}", job.pid, job.command);
        }
    }
    Ok(())
}

fn cmd_id() -> io::Result<()> {
    let uid = util::name_uid("root").unwrap_or(0);
    let gid = util::name_gid("root").unwrap_or(0);
    println!("uid={uid}(root) gid={gid}(root) groups={gid}(root)");
    Ok(())
}

fn cmd_whoami() -> io::Result<()> {
    println!("root");
    Ok(())
}

fn cmd_chmod(args: &[String]) -> io::Result<()> {
    if args.len() < 2 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "usage: chmod <mode> <file>",
        ));
    }
    let mode = u32::from_str_radix(args[0].as_str(), 8).map_err(|_| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("invalid mode: {}", args[0]),
        )
    })?;
    let path = &args[1];
    fs::set_permissions(path, std::fs::Permissions::from_mode(mode))?;
    Ok(())
}

fn cmd_chown(args: &[String]) -> io::Result<()> {
    if args.len() < 2 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "usage: chown <owner[:group]> <file>",
        ));
    }
    let owner = args[0].as_str();
    let path = &args[1];

    let (uid, gid) = if owner.contains(':') {
        let parts: Vec<&str> = owner.splitn(2, ':').collect();
        let uid = parts[0].parse::<u32>().map_err(|_| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("invalid uid: {}", parts[0]),
            )
        })?;
        let gid = parts[1].parse::<u32>().map_err(|_| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("invalid gid: {}", parts[1]),
            )
        })?;
        (uid, gid)
    } else {
        let uid = owner.parse::<u32>().map_err(|_| {
            io::Error::new(io::ErrorKind::InvalidInput, format!("invalid uid: {owner}"))
        })?;
        (uid, 0)
    };

    sys::chown(path, uid, gid)?;
    Ok(())
}

fn cmd_pwd() -> io::Result<()> {
    println!("{}", env::current_dir()?.display());
    Ok(())
}

fn cmd_fbinfo() -> io::Result<()> {
    let fb_dir = Path::new("/sys/class/graphics/fb0");
    if !fb_dir.is_dir() {
        println!("no framebuffer device found at /sys/class/graphics/fb0");
        return Ok(());
    }
    let read = |file: &str| {
        fs::read_to_string(fb_dir.join(file))
            .ok()
            .map(|s| s.trim().to_string())
            .unwrap_or_else(|| "unknown".to_string())
    };
    println!("Framebuffer device: fb0");
    println!("  name       : {}", read("name"));
    println!(
        "  size       : {} x {}",
        read("virtual_size"),
        read("virtual_size")
    );
    println!("  bits/pixel : {}", read("bits_per_pixel"));
    println!("  red        : {}", read("red"));
    println!("  green      : {}", read("green"));
    println!("  blue       : {}", read("blue"));
    if Path::new("/dev/fb0").exists() {
        println!("  device     : /dev/fb0 present");
    }
    println!();
    println!("Graphical output via framebuffer is a post-v0 goal. This command only");
    println!("reports kernel framebuffer metadata; PRTW does not yet draw to it.");
    Ok(())
}

fn cmd_cd(args: &[String]) -> io::Result<()> {
    let raw = args.first().map(String::as_str).unwrap_or("~");
    env::set_current_dir(expand_home(raw))
}

fn expand_home(input: &str) -> String {
    let home = env::var("HOME").unwrap_or_else(|_| "/root".to_string());
    if input == "~" {
        home
    } else if let Some(rest) = input.strip_prefix("~/") {
        format!("{home}/{rest}")
    } else {
        input.to_string()
    }
}

fn cmd_ls(args: &[String]) -> io::Result<()> {
    let mut long = false;
    let mut all = false;
    let mut paths = Vec::new();

    for arg in args {
        match arg.as_str() {
            "-l" => long = true,
            "-a" => all = true,
            "-la" | "-al" => {
                long = true;
                all = true;
            }
            other if other.starts_with('-') && other != "-" => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("unknown option: {other}"),
                ));
            }
            other => paths.push(other.to_string()),
        }
    }

    if paths.is_empty() {
        paths.push(".".to_string());
    }
    let multiple = paths.len() > 1;

    for (index, raw) in paths.iter().enumerate() {
        let path = Path::new(raw);
        let metadata = fs::symlink_metadata(path)?;

        if !metadata.is_dir() {
            if long {
                print_long_entry(path, &metadata)?;
            } else {
                print_name(path, &metadata);
            }
            continue;
        }

        if multiple {
            if index > 0 {
                println!();
            }
            println!("{raw}:");
        }

        let mut entries: Vec<fs::DirEntry> = fs::read_dir(path)?.filter_map(Result::ok).collect();
        entries.sort_by_key(|entry| entry.file_name());
        if long {
            println!("total {}", entries.len());
        }

        for entry in entries {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if !all && name.starts_with('.') {
                continue;
            }

            let entry_path = entry.path();
            let Ok(metadata) = fs::symlink_metadata(&entry_path) else {
                continue;
            };

            if long {
                print_long_entry(&entry_path, &metadata)?;
            } else {
                print_name(&entry_path, &metadata);
            }
        }
    }

    Ok(())
}

fn print_name(path: &Path, metadata: &fs::Metadata) {
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string());
    let color = color_for(metadata);
    if color.is_empty() {
        println!("{name}");
    } else {
        println!("{color}{name}{RESET}");
    }
}

fn print_long_entry(path: &Path, metadata: &fs::Metadata) -> io::Result<()> {
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string());
    let color = color_for(metadata);

    print!(
        "{} {:>3} {:<8} {:<8} {:>9} {} ",
        util::mode_string(metadata.mode()),
        metadata.nlink(),
        util::uid_name(metadata.uid()),
        util::gid_name(metadata.gid()),
        util::human_bytes(metadata.size()),
        util::format_epoch(metadata.mtime()),
    );
    if color.is_empty() {
        print!("{name}");
    } else {
        print!("{color}{name}{RESET}");
    }
    if metadata.file_type().is_symlink() {
        if let Ok(target) = fs::read_link(path) {
            print!(" -> {}", target.display());
        }
    }
    println!();
    Ok(())
}

fn color_for(metadata: &fs::Metadata) -> &'static str {
    let file_type = metadata.file_type();
    if file_type.is_symlink() {
        "\x1b[1;36m"
    } else if file_type.is_dir() {
        "\x1b[1;34m"
    } else if metadata.mode() & 0o111 != 0 {
        "\x1b[1;32m"
    } else {
        ""
    }
}

fn cmd_cat(args: &[String]) -> io::Result<()> {
    if args.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "usage: cat <file>...",
        ));
    }

    let stdout = io::stdout();
    let mut output = stdout.lock();
    for name in args {
        let path = Path::new(name);
        if path.is_dir() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("{name}: is a directory"),
            ));
        }
        let mut file = File::open(path)?;
        io::copy(&mut file, &mut output)?;
    }
    output.flush()
}

fn cmd_touch(args: &[String]) -> io::Result<()> {
    if args.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "usage: touch <file>...",
        ));
    }
    for name in args {
        OpenOptions::new().create(true).append(true).open(name)?;
    }
    Ok(())
}

fn cmd_mkdir(args: &[String]) -> io::Result<()> {
    let mut parents = false;
    let mut dirs = Vec::new();
    for arg in args {
        match arg.as_str() {
            "-p" => parents = true,
            other if other.starts_with('-') => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("unknown option: {other}"),
                ));
            }
            other => dirs.push(other),
        }
    }
    if dirs.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "usage: mkdir [-p] <dir>...",
        ));
    }
    for dir in dirs {
        if parents {
            fs::create_dir_all(dir)?;
        } else {
            fs::create_dir(dir)?;
        }
    }
    Ok(())
}

fn cmd_rm(args: &[String]) -> io::Result<()> {
    let mut recursive = false;
    let mut force = false;
    let mut paths = Vec::new();
    for arg in args {
        match arg.as_str() {
            "-r" | "-R" => recursive = true,
            "-f" => force = true,
            "-rf" | "-fr" => {
                recursive = true;
                force = true;
            }
            other if other.starts_with('-') => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("unknown option: {other}"),
                ));
            }
            other => paths.push(other),
        }
    }
    if paths.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "usage: rm [-r] <path>...",
        ));
    }
    for name in paths {
        let path = Path::new(name);
        let metadata = match fs::symlink_metadata(path) {
            Ok(metadata) => metadata,
            Err(error) if force && error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error),
        };
        if metadata.is_dir() {
            if recursive {
                fs::remove_dir_all(path)?;
            } else {
                fs::remove_dir(path)?;
            }
        } else {
            fs::remove_file(path)?;
        }
    }
    Ok(())
}

fn cmd_cp(args: &[String]) -> io::Result<()> {
    if args.len() != 2 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "usage: cp <source> <dest>",
        ));
    }
    let source = Path::new(&args[0]);
    if source.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "copying directories is not supported yet",
        ));
    }
    let target = destination_path(&args[1], source);
    fs::copy(source, target)?;
    Ok(())
}

fn cmd_mv(args: &[String]) -> io::Result<()> {
    if args.len() != 2 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "usage: mv <source> <dest>",
        ));
    }
    let source = Path::new(&args[0]);
    let target = destination_path(&args[1], source);
    match fs::rename(source, &target) {
        Ok(()) => Ok(()),
        // EXDEV: different filesystems. Fall back to copy + unlink for files.
        Err(error) if error.raw_os_error() == Some(18) && !source.is_dir() => {
            fs::copy(source, &target)?;
            fs::remove_file(source)?;
            Ok(())
        }
        Err(error) => Err(error),
    }
}

fn destination_path(raw: &str, source: &Path) -> PathBuf {
    let target = PathBuf::from(raw);
    if target.is_dir() {
        match source.file_name() {
            Some(name) => target.join(name),
            None => target,
        }
    } else {
        target
    }
}

fn cmd_uname(args: &[String]) -> io::Result<()> {
    let uname = sys::uname()?;
    if args.is_empty() {
        println!("{}", uname.sysname);
        return Ok(());
    }

    let mut parts = Vec::new();
    for arg in args {
        for flag in arg.trim_start_matches('-').chars() {
            match flag {
                'a' => {
                    parts.extend([
                        uname.sysname.clone(),
                        uname.nodename.clone(),
                        uname.release.clone(),
                        uname.version.clone(),
                        uname.machine.clone(),
                    ]);
                    println!("{}", parts.join(" "));
                    return Ok(());
                }
                's' => parts.push(uname.sysname.clone()),
                'n' => parts.push(uname.nodename.clone()),
                'r' => parts.push(uname.release.clone()),
                'v' => parts.push(uname.version.clone()),
                'm' => parts.push(uname.machine.clone()),
                'o' => parts.push("GNU/Linux".to_string()),
                other => {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        format!("unknown option: -{other}"),
                    ));
                }
            }
        }
    }
    println!("{}", parts.join(" "));
    Ok(())
}

fn cmd_hostname() -> io::Result<()> {
    match util::read_trim("/proc/sys/kernel/hostname") {
        Some(name) => println!("{name}"),
        None => println!("{}", sys::uname()?.nodename),
    }
    Ok(())
}

fn cmd_date() -> io::Result<()> {
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64;
    println!("{} UTC", util::format_epoch(seconds));
    Ok(())
}

fn cmd_free() -> io::Result<()> {
    let memory = util::meminfo();
    println!("{:<14}{:>10}", "", "MiB");
    println!("{:<14}{:>10}", "MemTotal", memory.total / 1024);
    println!("{:<14}{:>10}", "MemFree", memory.free / 1024);
    println!("{:<14}{:>10}", "MemAvailable", memory.available / 1024);
    println!("{:<14}{:>10}", "Buffers", memory.buffers / 1024);
    println!("{:<14}{:>10}", "Cached", memory.cached / 1024);
    println!("{:<14}{:>10}", "Shmem", memory.shmem / 1024);
    Ok(())
}

fn cmd_ps() -> io::Result<()> {
    let mut rows: Vec<(u32, String)> = Vec::new();
    for entry in fs::read_dir("/proc")?.filter_map(Result::ok) {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if let Ok(pid) = name.parse::<u32>() {
            let comm = fs::read_to_string(format!("/proc/{pid}/comm"))
                .map(|text| text.trim().to_string())
                .unwrap_or_else(|_| "?".to_string());
            rows.push((pid, comm));
        }
    }
    rows.sort_by_key(|(pid, _)| *pid);

    println!("{:>6} COMMAND", "PID");
    for (pid, comm) in rows {
        println!("{pid:>6} {comm}");
    }
    Ok(())
}

fn cmd_mount() -> io::Result<()> {
    let text = fs::read_to_string("/proc/mounts")?;
    println!("{:<22} {:<28} TYPE", "DEVICE", "MOUNTPOINT");
    for line in text.lines() {
        let fields: Vec<&str> = line.split_whitespace().collect();
        if fields.len() >= 3 {
            println!("{:<22} {:<28} {}", fields[0], fields[1], fields[2]);
        }
    }
    Ok(())
}

fn cmd_uptime() -> io::Result<()> {
    println!("up {}", util::human_duration(util::uptime_secs()));
    Ok(())
}

fn cmd_persist() -> io::Result<()> {
    let text = fs::read_to_string("/proc/mounts")?;
    let mut disk = None;
    let mut binds = Vec::new();

    for line in text.lines() {
        let fields: Vec<&str> = line.split_whitespace().collect();
        if fields.len() < 3 {
            continue;
        }
        match fields[1] {
            "/persist" => disk = Some((fields[0].to_string(), fields[2].to_string())),
            "/etc" | "/home" | "/root" | "/var/log" | "/usr/local" | "/var/lib/prtw-pkg" => {
                binds.push(fields[1].to_string())
            }
            _ => {}
        }
    }

    match disk {
        Some((device, fstype)) => {
            println!("Data disk : {device} ({fstype})");
            println!("Mount     : /persist");
            if binds.is_empty() {
                println!("Bind      : none");
            } else {
                println!("Bind      : {}", binds.join(", "));
            }
            println!("Data      : /persist/{{etc,home,root,var/log,usr/local,var/lib/prtw-pkg}}");
            println!("Changes in those directories are persistent.");
        }
        None => {
            println!("Persistent storage is not active (data disk not found).");
            println!("Boot QEMU with a disk: make disk, then make run.");
        }
    }

    Ok(())
}

fn cmd_net(args: &[String]) -> io::Result<()> {
    let action = args.first().map(String::as_str).unwrap_or("status");
    match action {
        "status" => net_status(),
        "up" => {
            let name = interface_arg(args.get(1))?;
            net::set_up(name, true)?;
            // Bringing an interface down drops its routes. Re-apply the saved
            // configuration when this is the configured interface.
            let config = net::Config::load();
            if config.interface == name {
                config.apply()?;
            }
            println!("{name}: up");
            Ok(())
        }
        "down" => {
            let name = interface_arg(args.get(1))?;
            net::set_up(name, false)?;
            println!("{name}: down");
            Ok(())
        }
        "set" => net_set(&args[1..]),
        "dhcp" => net_dhcp(&args[1..]),
        "dns" => net_dns(&args[1..]),
        "reload" => {
            let config = net::Config::load();
            config.apply()?;
            println!("applied {}", config.summary());
            Ok(())
        }
        other => Err(usage(format!("unknown action: {other}"))),
    }
}

fn usage(message: String) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, format!("usage: {message}"))
}

fn interface_arg(arg: Option<&String>) -> io::Result<&str> {
    arg.map(String::as_str)
        .ok_or_else(|| usage("net up|down|dhcp <interface>".to_string()))
}

fn net_status() -> io::Result<()> {
    let interfaces = net::list_interfaces()?;

    println!("{:<10} {:<10} {:<20} MAC", "IFACE", "STATE", "ADDRESS");
    for interface in &interfaces {
        println!(
            "{:<10} {:<10} {:<20} {}",
            interface.name,
            interface.operstate,
            interface.cidr(),
            interface.mac
        );
    }

    let gateway = net::default_gateway()
        .map(|gateway| gateway.to_string())
        .unwrap_or_else(|| "none".to_string());
    let dns = net::read_dns();
    let dns = if dns.is_empty() {
        "none".to_string()
    } else {
        dns.iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join(", ")
    };

    let mode = if net::Config::load().dhcp {
        "dhcp"
    } else {
        "static"
    };
    println!();
    println!("Gateway : {gateway}");
    println!("DNS     : {dns}");
    println!("Config  : {} ({mode})", net::CONFIG_PATH);
    Ok(())
}

fn net_set(args: &[String]) -> io::Result<()> {
    if args.len() < 2 {
        return Err(usage(
            "net set <interface> <address[/prefix]> [gateway] [dns...]".to_string(),
        ));
    }

    let iface = args[0].as_str();
    let (address, prefix) =
        net::parse_cidr(&args[1]).ok_or_else(|| usage(format!("invalid address: {}", args[1])))?;

    let mut config = net::Config::load();
    let same_interface = config.interface == iface;
    config.interface = iface.to_string();
    config.dhcp = false;
    config.address = address;
    if let Some(prefix) = prefix {
        config.netmask = net::netmask_from_prefix(prefix).unwrap();
    } else if !same_interface {
        config.netmask = "255.255.255.0".parse().unwrap();
    }

    if let Some(gateway) = args.get(2) {
        config.gateway = Some(
            gateway
                .parse()
                .map_err(|_| usage(format!("invalid gateway: {gateway}")))?,
        );
    } else if !same_interface {
        config.gateway = None;
    }

    let dns: Vec<_> = args
        .get(3..)
        .unwrap_or(&[])
        .iter()
        .map(|server| {
            server
                .parse()
                .map_err(|_| usage(format!("invalid DNS server: {server}")))
        })
        .collect::<io::Result<_>>()?;
    if !dns.is_empty() {
        config.dns = dns;
    }

    config.apply()?;
    config.save()?;
    println!("{} (saved to {})", config.summary(), net::CONFIG_PATH);
    Ok(())
}

fn net_dhcp(args: &[String]) -> io::Result<()> {
    let name = interface_arg(args.first())?;
    let lease = net::dhcp_configure(name)?;

    let mut config = net::Config::load();
    config.interface = name.to_string();
    config.dhcp = true;
    config.address = lease.address;
    config.netmask = lease.netmask;
    config.gateway = lease.gateway;
    if !lease.dns.is_empty() {
        config.dns = lease.dns.clone();
    }
    config.save()?;

    let gateway = lease
        .gateway
        .map(|gateway| gateway.to_string())
        .unwrap_or_else(|| "none".to_string());
    println!(
        "{name}: DHCP {} via {} (saved to {})",
        lease.cidr(),
        gateway,
        net::CONFIG_PATH
    );
    Ok(())
}

fn net_dns(args: &[String]) -> io::Result<()> {
    if args.is_empty() {
        let dns = net::read_dns();
        if dns.is_empty() {
            println!("DNS     : none");
        } else {
            for server in dns {
                println!("nameserver {server}");
            }
        }
        return Ok(());
    }

    let servers: Vec<_> = args
        .iter()
        .map(|server| {
            server
                .parse()
                .map_err(|_| usage(format!("invalid DNS server: {server}")))
        })
        .collect::<io::Result<_>>()?;

    net::set_dns(&servers)?;
    let mut config = net::Config::load();
    config.dns = servers;
    config.save()?;
    println!("DNS updated (saved to {})", net::CONFIG_PATH);
    Ok(())
}

fn cmd_prtwfetch() -> io::Result<()> {
    let uname = sys::uname()?;
    let memory = util::meminfo();
    let used = memory.total.saturating_sub(memory.available);

    println!();
    println!(r"{CYAN}  ____  ____  _____ __        __{RESET}");
    println!(r"{CYAN} |  _ \|  _ \|_   _|\ \      / /{RESET}");
    println!(r"{CYAN} | |_) | |_) | | |   \ \ /\ / / {RESET}");
    println!(r"{CYAN} |  __/|  _ <  | |    \ V  V /  {RESET}");
    println!(r"{CYAN} |_|   |_| \_\ |_|     \_/\_/   {RESET}");
    println!();
    println!("  {CYAN}{OS_NAME}{RESET} {OS_VERSION}  (Linux kernel + Rust userspace)");
    println!("  {CYAN}Kernel{RESET}  {} {}", uname.release, uname.machine);
    println!("  {CYAN}Host{RESET}    {}", uname.nodename);
    if let Ok(interfaces) = net::list_interfaces() {
        if let Some(interface) = interfaces.iter().find(|interface| interface.name != "lo") {
            println!(
                "  {CYAN}Network{RESET} {} {}",
                interface.name,
                interface.cidr()
            );
        }
    }
    println!(
        "  {CYAN}Uptime{RESET}  {}",
        util::human_duration(util::uptime_secs())
    );
    println!(
        "  {CYAN}Memory{RESET}  {} / {} MiB",
        used / 1024,
        memory.total / 1024
    );
    println!("  {CYAN}Shell{RESET}   prtw-sh (Rust, PID 1)");
    println!();
    Ok(())
}

fn cmd_clear() -> io::Result<()> {
    print!("\x1b[2J\x1b[H");
    io::stdout().flush()
}

fn cmd_sleep(args: &[String]) -> io::Result<()> {
    let raw = args
        .first()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "usage: sleep <seconds>"))?;
    let seconds: f64 = raw
        .parse()
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, format!("not a number: {raw}")))?;
    if !seconds.is_finite() || seconds < 0.0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid duration",
        ));
    }
    std::thread::sleep(Duration::from_secs_f64(seconds));
    Ok(())
}

fn exec_external(argv: &[String]) -> io::Result<()> {
    // A trailing `&` runs the command in the background.
    let (argv, background) = if argv.last() == Some(&"&".to_string()) {
        (argv[..argv.len() - 1].to_vec(), true)
    } else {
        (argv.to_vec(), false)
    };
    if argv.is_empty() {
        return Ok(());
    }

    let command = &argv[0];
    let args = &argv[1..];

    let path = if command.contains('/') {
        Path::new(command).to_path_buf()
    } else {
        let path_env =
            env::var("PATH").unwrap_or_else(|_| "/bin:/usr/bin:/sbin:/usr/sbin".to_string());
        let mut found = None;
        for dir in path_env.split(':') {
            if dir.is_empty() {
                continue;
            }
            let candidate = Path::new(dir).join(command);
            if candidate.is_file() {
                found = Some(candidate);
                break;
            }
        }
        found.unwrap_or_else(|| Path::new(command).to_path_buf())
    };

    if !path.is_file() && !command.contains('/') {
        return Err(io::Error::new(io::ErrorKind::NotFound, "command not found"));
    }

    let mut exec_args: Vec<&str> = vec![command];
    exec_args.extend(args.iter().map(String::as_str));

    match sys::fork() {
        Ok(0) => {
            // Child: replace ourselves with the program.
            if let Err(error) = sys::execve(path.to_str().unwrap_or(command), &exec_args) {
                eprintln!("prtw: {command}: {error}");
            }
            std::process::exit(127);
        }
        Ok(pid) => {
            // Parent.
            if background {
                JOBS.lock().unwrap().push(Job {
                    pid,
                    command: argv.join(" "),
                });
                println!("[{pid}] {}", argv.join(" "));
                Ok(())
            } else {
                match sys::wait4(pid, 0) {
                    Ok((_reaped, status)) => {
                        if status != 0 {
                            let code = (status >> 8) & 0xFF;
                            eprintln!("prtw: {command} exited with status {code}");
                        }
                    }
                    Err(error) => return Err(error),
                }
                Ok(())
            }
        }
        Err(error) => Err(error),
    }
}
