//! Linux system calls, made directly (no C library).

#[cfg(target_arch = "aarch64")]
pub mod nr {
    pub const OPENAT: usize = 56;
    pub const CLOSE: usize = 57;
    pub const WRITE: usize = 64;
    pub const FSTAT: usize = 80;
    pub const EXIT_GROUP: usize = 94;
    pub const MUNMAP: usize = 215;
    pub const MMAP: usize = 222;
    pub const MPROTECT: usize = 226;
    pub const GETRANDOM: usize = 278;
}

#[cfg(target_arch = "x86_64")]
pub mod nr {
    pub const WRITE: usize = 1;
    pub const CLOSE: usize = 3;
    pub const FSTAT: usize = 5;
    pub const MMAP: usize = 9;
    pub const MPROTECT: usize = 10;
    pub const MUNMAP: usize = 11;
    pub const EXIT_GROUP: usize = 231;
    pub const OPENAT: usize = 257;
    pub const GETRANDOM: usize = 318;
}

#[cfg(target_arch = "aarch64")]
#[inline(always)]
pub unsafe fn syscall6(n: usize, a: usize, b: usize, c: usize, d: usize, e: usize, f: usize) -> isize {
    let ret: isize;
    core::arch::asm!("svc 0", in("x8") n, inlateout("x0") a => ret, in("x1") b, in("x2") c, in("x3") d, in("x4") e, in("x5") f,
        options(nostack));
    ret
}

#[cfg(target_arch = "x86_64")]
#[inline(always)]
pub unsafe fn syscall6(n: usize, a: usize, b: usize, c: usize, d: usize, e: usize, f: usize) -> isize {
    let ret: isize;
    core::arch::asm!("syscall", inlateout("rax") n as isize => ret, in("rdi") a, in("rsi") b, in("rdx") c, in("r10") d, in("r8") e,
        in("r9") f, lateout("rcx") _, lateout("r11") _, options(nostack));
    ret
}

pub const AT_FDCWD: isize = -100;
pub const O_RDONLY: usize = 0;
pub const O_CLOEXEC: usize = 0o2000000;

pub const PROT_NONE: usize = 0;
pub const PROT_READ: usize = 1;
pub const PROT_WRITE: usize = 2;
pub const PROT_EXEC: usize = 4;
pub const MAP_PRIVATE: usize = 0x02;
pub const MAP_FIXED: usize = 0x10;
pub const MAP_ANONYMOUS: usize = 0x20;
pub const MAP_FIXED_NOREPLACE: usize = 0x100000;

/// A failed call's error number.
#[derive(Clone, Copy, Debug)]
pub struct Errno(pub isize);

fn check(r: isize) -> Result<usize, Errno> {
    if (-4095..0).contains(&r) {
        Err(Errno(-r))
    } else {
        Ok(r as usize)
    }
}

/// `path` must end in a NUL.
pub fn open(path: &[u8]) -> Result<usize, Errno> {
    debug_assert!(path.last() == Some(&0));
    check(unsafe { syscall6(nr::OPENAT, AT_FDCWD as usize, path.as_ptr() as usize, O_RDONLY | O_CLOEXEC, 0, 0, 0) })
}

pub fn close(fd: usize) {
    unsafe { syscall6(nr::CLOSE, fd, 0, 0, 0, 0, 0) };
}

pub fn write(fd: usize, buf: &[u8]) -> Result<usize, Errno> {
    check(unsafe { syscall6(nr::WRITE, fd, buf.as_ptr() as usize, buf.len(), 0, 0, 0) })
}

/// The size of an open file (st_size of fstat, at the same offset on both architectures).
pub fn file_size(fd: usize) -> Result<u64, Errno> {
    let mut st = [0u64; 32];
    check(unsafe { syscall6(nr::FSTAT, fd, st.as_mut_ptr() as usize, 0, 0, 0, 0) })?;
    // struct stat: x86_64 has st_size at byte 48; aarch64 (asm-generic) also at 48.
    Ok(st[6])
}

pub fn mmap(addr: usize, len: usize, prot: usize, flags: usize, fd: isize, off: u64) -> Result<usize, Errno> {
    check(unsafe { syscall6(nr::MMAP, addr, len, prot, flags, fd as usize, off as usize) })
}

pub fn munmap(addr: usize, len: usize) {
    unsafe { syscall6(nr::MUNMAP, addr, len, 0, 0, 0, 0) };
}

pub fn mprotect(addr: usize, len: usize, prot: usize) -> Result<usize, Errno> {
    check(unsafe { syscall6(nr::MPROTECT, addr, len, prot, 0, 0, 0) })
}

pub fn getrandom(buf: &mut [u8]) {
    unsafe { syscall6(nr::GETRANDOM, buf.as_mut_ptr() as usize, buf.len(), 0, 0, 0, 0) };
}

pub fn exit(code: i32) -> ! {
    loop {
        unsafe { syscall6(nr::EXIT_GROUP, code as usize, 0, 0, 0, 0, 0) };
    }
}

/// The message for an error number, for the few dyld meets.
pub fn strerror(e: Errno) -> &'static str {
    match e.0 {
        1 => "operation not permitted",
        2 => "no such file or folder",
        12 => "out of memory",
        13 => "permission denied",
        17 => "address already in use",
        20 => "not a folder",
        21 => "is a folder",
        22 => "invalid argument",
        _ => "error",
    }
}

#[cfg(target_arch = "aarch64")]
mod nr2 {
    pub const GETCWD: usize = 17;
    pub const GETTID: usize = 178;
    pub const PRLIMIT64: usize = 261;
}
#[cfg(target_arch = "x86_64")]
mod nr2 {
    pub const GETCWD: usize = 79;
    pub const GETTID: usize = 186;
}

/// The current folder, without a NUL.
pub fn getcwd(buf: &mut [u8]) -> Result<&[u8], Errno> {
    let n = check(unsafe { syscall6(nr2::GETCWD, buf.as_mut_ptr() as usize, buf.len(), 0, 0, 0, 0) })?;
    // The kernel returns the length including the NUL.
    Ok(&buf[..n.saturating_sub(1)])
}

pub fn gettid() -> usize {
    unsafe { syscall6(nr2::GETTID, 0, 0, 0, 0, 0, 0) as usize }
}

/// x86_64: where %fs points (ARCH_SET_FS).
#[cfg(target_arch = "x86_64")]
pub fn arch_prctl_set_fs(addr: usize) {
    unsafe { syscall6(158, 0x1002, addr, 0, 0, 0, 0) };
}

/// The stack's size limit, or None for unlimited.
#[cfg(target_arch = "aarch64")]
pub fn stack_limit() -> Option<usize> {
    const RLIMIT_STACK: usize = 3;
    let mut lim = [0u64; 2];
    let r = unsafe { syscall6(nr2::PRLIMIT64, 0, RLIMIT_STACK, 0, lim.as_mut_ptr() as usize, 0, 0) };
    if r < 0 || lim[0] == u64::MAX {
        None
    } else {
        Some(lim[0] as usize)
    }
}
