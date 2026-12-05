//! Raw Linux syscalls.
//!
//! PRTW does not bring its own kernel: it runs as userspace on top of Linux.
//! The stable x86_64 syscall ABI is therefore our "kernel API". Only the few
//! calls needed by PID 1 are wrapped here, so the init binary has no external
//! crate dependencies.

use std::ffi::CString;
use std::io;
use std::os::raw::c_char;

const SYS_CLOSE: usize = 3;
const SYS_POLL: usize = 7;
const SYS_IOCTL: usize = 16;
const SYS_DUP: usize = 32;
const SYS_DUP2: usize = 33;
const SYS_SOCKET: usize = 41;
const SYS_SENDTO: usize = 44;
const SYS_RECVFROM: usize = 45;
const SYS_BIND: usize = 49;
const SYS_SETSOCKOPT: usize = 54;
const SYS_UNAME: usize = 63;
const SYS_INIT_MODULE: usize = 175;
const SYS_MOUNT: usize = 165;
const SYS_PRCTL: usize = 157;
const SYS_REBOOT: usize = 169;
const SYS_SETHOSTNAME: usize = 170;
const SYS_SYNC: usize = 162;

/// Process management syscalls (x86_64).
const SYS_FORK: usize = 57;
const SYS_EXECVE: usize = 59;
const SYS_WAIT4: usize = 61;
#[allow(dead_code)]
const SYS_KILL: usize = 62;
#[allow(dead_code)]
const SYS_GETPID: usize = 39;
#[allow(dead_code)]
const SYS_GETPPID: usize = 110;
#[allow(dead_code)]
const SYS_CHOWN: usize = 102;

pub const MS_NOSUID: usize = 1 << 1;
pub const MS_NODEV: usize = 1 << 2;
pub const MS_NOEXEC: usize = 1 << 3;
pub const MS_BIND: usize = 1 << 12;

/// MATCH: linux/reboot.h
const LINUX_REBOOT_MAGIC1: usize = 0xfee1_dead;
const LINUX_REBOOT_MAGIC2: usize = 672_274_793; // 0x28121969
pub const RESTART: usize = 0x0123_4567;
pub const HALT: usize = 0xcdef_0123;
pub const POWER_OFF: usize = 0x4321_fedc;

#[inline]
unsafe fn syscall0(nr: usize) -> isize {
    let ret: isize;
    core::arch::asm!(
        "syscall",
        inlateout("rax") nr as isize => ret,
        lateout("rcx") _,
        lateout("r11") _,
        options(nostack),
    );
    ret
}

#[inline]
unsafe fn syscall1(nr: usize, a1: usize) -> isize {
    let ret: isize;
    core::arch::asm!(
        "syscall",
        inlateout("rax") nr as isize => ret,
        in("rdi") a1,
        lateout("rcx") _,
        lateout("r11") _,
        options(nostack),
    );
    ret
}

#[inline]
unsafe fn syscall2(nr: usize, a1: usize, a2: usize) -> isize {
    let ret: isize;
    core::arch::asm!(
        "syscall",
        inlateout("rax") nr as isize => ret,
        in("rdi") a1,
        in("rsi") a2,
        lateout("rcx") _,
        lateout("r11") _,
        options(nostack),
    );
    ret
}

#[inline]
unsafe fn syscall3(nr: usize, a1: usize, a2: usize, a3: usize) -> isize {
    let ret: isize;
    core::arch::asm!(
        "syscall",
        inlateout("rax") nr as isize => ret,
        in("rdi") a1,
        in("rsi") a2,
        in("rdx") a3,
        lateout("rcx") _,
        lateout("r11") _,
        options(nostack),
    );
    ret
}

#[inline]
unsafe fn syscall4(nr: usize, a1: usize, a2: usize, a3: usize, a4: usize) -> isize {
    let ret: isize;
    core::arch::asm!(
        "syscall",
        inlateout("rax") nr as isize => ret,
        in("rdi") a1,
        in("rsi") a2,
        in("rdx") a3,
        in("r10") a4,
        lateout("rcx") _,
        lateout("r11") _,
        options(nostack),
    );
    ret
}

#[inline]
unsafe fn syscall5(nr: usize, a1: usize, a2: usize, a3: usize, a4: usize, a5: usize) -> isize {
    let ret: isize;
    core::arch::asm!(
        "syscall",
        inlateout("rax") nr as isize => ret,
        in("rdi") a1,
        in("rsi") a2,
        in("rdx") a3,
        in("r10") a4,
        in("r8") a5,
        lateout("rcx") _,
        lateout("r11") _,
        options(nostack),
    );
    ret
}

#[inline]
unsafe fn syscall6(
    nr: usize,
    a1: usize,
    a2: usize,
    a3: usize,
    a4: usize,
    a5: usize,
    a6: usize,
) -> isize {
    let ret: isize;
    core::arch::asm!(
        "syscall",
        inlateout("rax") nr as isize => ret,
        in("rdi") a1,
        in("rsi") a2,
        in("rdx") a3,
        in("r10") a4,
        in("r8") a5,
        in("r9") a6,
        lateout("rcx") _,
        lateout("r11") _,
        options(nostack),
    );
    ret
}

/// Raw syscalls return `-errno` on failure, unlike the libc wrappers.
fn check(ret: isize) -> io::Result<()> {
    if ret < 0 {
        Err(io::Error::from_raw_os_error((-ret) as i32))
    } else {
        Ok(())
    }
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message)
}

pub fn mount(
    source: &str,
    target: &str,
    fstype: &str,
    flags: usize,
    data: Option<&str>,
) -> io::Result<()> {
    let source = CString::new(source).map_err(|_| invalid("source contains NUL"))?;
    let target = CString::new(target).map_err(|_| invalid("target contains NUL"))?;
    let fstype = CString::new(fstype).map_err(|_| invalid("fstype contains NUL"))?;
    let data = CString::new(data.unwrap_or("")).map_err(|_| invalid("data contains NUL"))?;

    let ret = unsafe {
        syscall5(
            SYS_MOUNT,
            source.as_ptr() as usize,
            target.as_ptr() as usize,
            fstype.as_ptr() as usize,
            flags,
            data.as_ptr() as usize,
        )
    };
    check(ret)
}

pub fn sethostname(name: &str) -> io::Result<()> {
    let ret = unsafe { syscall2(SYS_SETHOSTNAME, name.as_ptr() as usize, name.len()) };
    check(ret)
}

/// prctl(PR_SET_NAME): give PID 1 a proper name in `ps` and /proc/1/comm.
pub fn set_process_name(name: &str) -> io::Result<()> {
    const PR_SET_NAME: usize = 15;
    let name = CString::new(name).map_err(|_| invalid("name contains NUL"))?;
    check(unsafe { syscall5(SYS_PRCTL, PR_SET_NAME, name.as_ptr() as usize, 0, 0, 0) })
}

/// socket(2). PRTW only needs datagram sockets for `ioctl` network setup.
pub fn socket(domain: i32, kind: i32, protocol: i32) -> io::Result<i32> {
    let ret = unsafe {
        syscall3(
            SYS_SOCKET,
            domain as usize,
            kind as usize,
            protocol as usize,
        )
    };
    if ret < 0 {
        Err(io::Error::from_raw_os_error((-ret) as i32))
    } else {
        Ok(ret as i32)
    }
}

/// ioctl(2). The caller owns the pointed-to structure.
pub fn ioctl(fd: i32, request: usize, arg: usize) -> io::Result<()> {
    check(unsafe { syscall3(SYS_IOCTL, fd as usize, request, arg) })
}

pub fn bind(fd: i32, address: &[u8]) -> io::Result<()> {
    check(unsafe {
        syscall3(
            SYS_BIND,
            fd as usize,
            address.as_ptr() as usize,
            address.len(),
        )
    })
}

pub fn sendto(fd: i32, buffer: &[u8], address: &[u8]) -> io::Result<usize> {
    let ret = unsafe {
        syscall6(
            SYS_SENDTO,
            fd as usize,
            buffer.as_ptr() as usize,
            buffer.len(),
            0,
            address.as_ptr() as usize,
            address.len(),
        )
    };
    if ret < 0 {
        Err(io::Error::from_raw_os_error((-ret) as i32))
    } else {
        Ok(ret as usize)
    }
}

pub fn recvfrom(
    fd: i32,
    buffer: &mut [u8],
    address: &mut [u8],
    address_len: &mut u32,
) -> io::Result<usize> {
    let ret = unsafe {
        syscall6(
            SYS_RECVFROM,
            fd as usize,
            buffer.as_mut_ptr() as usize,
            buffer.len(),
            0,
            address.as_mut_ptr() as usize,
            address_len as *mut u32 as usize,
        )
    };
    if ret < 0 {
        Err(io::Error::from_raw_os_error((-ret) as i32))
    } else {
        Ok(ret as usize)
    }
}

pub fn setsockopt(fd: i32, level: i32, name: i32, value: &[u8]) -> io::Result<()> {
    check(unsafe {
        syscall5(
            SYS_SETSOCKOPT,
            fd as usize,
            level as usize,
            name as usize,
            value.as_ptr() as usize,
            value.len(),
        )
    })
}

/// poll(2) for a single file descriptor, waiting for readability.
pub fn poll_readable(fd: i32, timeout_ms: i32) -> io::Result<bool> {
    #[repr(C)]
    struct PollFd {
        fd: i32,
        events: i16,
        revents: i16,
    }

    let mut poll_fd = PollFd {
        fd,
        events: 1, // POLLIN
        revents: 0,
    };
    let ret = unsafe {
        syscall3(
            SYS_POLL,
            &mut poll_fd as *mut PollFd as usize,
            1,
            timeout_ms as usize,
        )
    };
    if ret < 0 {
        Err(io::Error::from_raw_os_error((-ret) as i32))
    } else {
        Ok(ret > 0 && poll_fd.revents != 0)
    }
}

pub fn dup(fd: i32) -> io::Result<i32> {
    let ret = unsafe { syscall1(SYS_DUP, fd as usize) };
    if ret < 0 {
        Err(io::Error::from_raw_os_error((-ret) as i32))
    } else {
        Ok(ret as i32)
    }
}

pub fn dup2(old_fd: i32, new_fd: i32) -> io::Result<()> {
    check(unsafe { syscall2(SYS_DUP2, old_fd as usize, new_fd as usize) })
}

pub fn close(fd: i32) -> io::Result<()> {
    check(unsafe { syscall1(SYS_CLOSE, fd as usize) })
}

/// Load a kernel module from a memory image. `init_module(2)` is used instead
/// of `finit_module(2)` because some kernels return EFAULT for the latter when
/// called from a static binary without libc.
pub fn init_module(image: &[u8], params: Option<&str>) -> io::Result<()> {
    let params = CString::new(params.unwrap_or("")).map_err(|_| invalid("params contains NUL"))?;
    check(unsafe {
        syscall3(
            SYS_INIT_MODULE,
            image.as_ptr() as usize,
            image.len(),
            params.as_ptr() as usize,
        )
    })
}

/// Flush dirty pages and filesystem metadata to disk.
pub fn sync() {
    let _ = unsafe { syscall1(SYS_SYNC, 0) };
}

#[repr(C)]
struct Utsname {
    sysname: [u8; 65],
    nodename: [u8; 65],
    release: [u8; 65],
    version: [u8; 65],
    machine: [u8; 65],
    domainname: [u8; 65],
}

pub struct Uname {
    pub sysname: String,
    pub nodename: String,
    pub release: String,
    pub version: String,
    pub machine: String,
    #[allow(dead_code)]
    pub domainname: String,
}

/// uname(2): the running kernel identity, straight from the kernel.
pub fn uname() -> io::Result<Uname> {
    let mut raw = Utsname {
        sysname: [0; 65],
        nodename: [0; 65],
        release: [0; 65],
        version: [0; 65],
        machine: [0; 65],
        domainname: [0; 65],
    };
    let ret = unsafe { syscall1(SYS_UNAME, &mut raw as *mut Utsname as usize) };
    check(ret)?;

    Ok(Uname {
        sysname: field(&raw.sysname),
        nodename: field(&raw.nodename),
        release: field(&raw.release),
        version: field(&raw.version),
        machine: field(&raw.machine),
        domainname: field(&raw.domainname),
    })
}

fn field(buf: &[u8]) -> String {
    let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
    String::from_utf8_lossy(&buf[..end]).into_owned()
}

/// reboot(2). A successful call never returns.
pub fn reboot(cmd: usize) -> io::Result<()> {
    check(unsafe { syscall4(SYS_REBOOT, LINUX_REBOOT_MAGIC1, LINUX_REBOOT_MAGIC2, cmd, 0) })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fork_and_wait4_reap_child() {
        match fork().unwrap() {
            0 => std::process::exit(42),
            pid => {
                let (reaped, status) = wait4(pid, 0).unwrap();
                assert_eq!(reaped, pid);
                assert_eq!((status >> 8) & 0xFF, 42);
            }
        }
    }

    #[test]
    fn execve_runs_true_with_exit_zero() {
        match fork().unwrap() {
            0 => {
                let _ = execve("/bin/true", &["true"]);
                std::process::exit(127);
            }
            pid => {
                let (reaped, status) = wait4(pid, 0).unwrap();
                assert_eq!(reaped, pid);
                assert_eq!(status & 0x7F, 0); // not killed by a signal
                assert_eq!((status >> 8) & 0xFF, 0); // /bin/true exits 0
            }
        }
    }
}

/// fork(2): create a child process. Returns the child pid to the parent and 0
/// to the child.
pub fn fork() -> io::Result<i32> {
    let ret = unsafe { syscall0(SYS_FORK) };
    if ret < 0 {
        Err(io::Error::from_raw_os_error((-ret) as i32))
    } else {
        Ok(ret as i32)
    }
}

/// execve(2): replace the current process image. On success this never returns;
/// only an error is returned as `Err`.
pub fn execve(path: &str, args: &[&str]) -> io::Result<()> {
    let cpath = CString::new(path).map_err(|_| invalid("path contains NUL"))?;
    let mut cargs = Vec::with_capacity(args.len() + 1);
    for arg in args {
        cargs.push(CString::new(*arg).map_err(|_| invalid("argument contains NUL"))?);
    }
    let mut argv: Vec<*const c_char> = cargs.iter().map(|s| s.as_ptr()).collect();
    argv.push(std::ptr::null());
    let ret = unsafe {
        syscall3(
            SYS_EXECVE,
            cpath.as_ptr() as usize,
            argv.as_ptr() as usize,
            0, // envp: inherit current environment
        )
    };
    // execve only returns on failure.
    check(ret)
}

/// wait4(2): wait for a child process to change state. Returns the reaped
/// child pid and its exit status, or an error (e.g. ECHILD when there are no
/// children).
pub fn wait4(pid: i32, options: i32) -> io::Result<(i32, i32)> {
    let mut status: i32 = 0;
    let ret = unsafe {
        syscall4(
            SYS_WAIT4,
            pid as usize,
            &mut status as *mut i32 as usize,
            options as usize,
            0, // rusage: not collected
        )
    };
    if ret < 0 {
        Err(io::Error::from_raw_os_error((-ret) as i32))
    } else {
        Ok((ret as i32, status))
    }
}

/// kill(2): send a signal to a process.
#[allow(dead_code)]
pub fn kill(pid: i32, sig: i32) -> io::Result<()> {
    check(unsafe { syscall2(SYS_KILL, pid as usize, sig as usize) })
}

/// getpid(2): the caller's process id.
#[allow(dead_code)]
pub fn getpid() -> i32 {
    unsafe { syscall0(SYS_GETPID) as i32 }
}

/// getppid(2): the caller's parent process id.
#[allow(dead_code)]
pub fn getppid() -> i32 {
    unsafe { syscall0(SYS_GETPPID) as i32 }
}

/// chown(2): change file owner and group.
#[allow(dead_code)]
pub fn chown(path: &str, uid: u32, gid: u32) -> io::Result<()> {
    let cpath = CString::new(path).map_err(|_| invalid("path contains NUL"))?;
    check(unsafe {
        syscall3(
            SYS_CHOWN,
            cpath.as_ptr() as usize,
            uid as usize,
            gid as usize,
        )
    })
}
