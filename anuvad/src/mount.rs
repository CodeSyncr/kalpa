//! Mounting a volume read-only with FUSE (Linux), so a Mac disk image opens
//! as an ordinary folder: Files can browse it and apps can read from it.
//!
//! As macOS does for disk images, ownership is ignored: every file belongs
//! to whoever mounted it, keeping its own permission bits otherwise.
//! Extended attributes appear under the `user.` namespace
//! (`user.com.apple.FinderInfo`, ...).

use crate::image;
use crate::vfs::{Entry, Kind, Meta, Volume};
use fuser::{
    Config, Errno, FileAttr, FileHandle, FileType, Filesystem, FopenFlags, Generation, INodeNo, LockOwner, MountOption,
    OpenFlags, ReplyAttr, ReplyData, ReplyDirectory, ReplyEmpty, ReplyEntry, ReplyOpen, ReplyStatfs, ReplyXattr,
    Request,
};
use std::collections::HashMap;
use std::ffi::OsStr;
use std::io;
use std::os::unix::fs::DirBuilderExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// Nothing on a read-only image changes, so the kernel may keep what it was
/// told for as long as it likes.
const TTL: Duration = Duration::from_secs(24 * 3600);

struct Fs {
    v: Arc<dyn Volume>,
    root: u64,
    uid: u32,
    gid: u32,
    /// Each folder's parent, learnt as folders are looked up and listed (for "..").
    parents: Mutex<HashMap<u64, u64>>,
    /// Open folders' listings, by handle.
    dirs: Mutex<HashMap<u64, Arc<Vec<Entry>>>>,
    next: AtomicU64,
}

impl Fs {
    /// FUSE's root is inode 1; the volume's root has its own number (2 on
    /// HFS+ and APFS, where 1 is the root's parent and never shown). The two
    /// swap places, which maps both ways.
    fn swap(&self, n: u64) -> u64 {
        if n == self.root {
            1
        } else if n == 1 {
            self.root
        } else {
            n
        }
    }

    fn attr(&self, m: &Meta) -> FileAttr {
        let kind = match m.kind {
            Kind::Dir => FileType::Directory,
            Kind::Symlink => FileType::Symlink,
            Kind::File | Kind::Other => FileType::RegularFile,
        };
        // Set-id bits mean nothing for files that came from another machine.
        let mut perm = m.perm & 0o777 | 0o400;
        if m.kind == Kind::Dir {
            perm |= 0o100;
        }
        FileAttr {
            ino: INodeNo(self.swap(m.id)),
            size: m.size,
            blocks: m.size.div_ceil(512),
            atime: time(m.atime),
            mtime: time(m.mtime),
            ctime: time(m.ctime),
            crtime: time(m.btime),
            kind,
            perm,
            nlink: m.nlink.max(1),
            uid: self.uid,
            gid: self.gid,
            rdev: 0,
            blksize: 64 * 1024,
            flags: 0,
        }
    }

    fn meta(&self, ino: INodeNo) -> Result<Meta, Errno> {
        self.v.meta(self.swap(ino.0)).map_err(errno)
    }
}

fn time(secs: i64) -> SystemTime {
    if secs >= 0 {
        UNIX_EPOCH + Duration::from_secs(secs as u64)
    } else {
        UNIX_EPOCH.checked_sub(Duration::from_secs(secs.unsigned_abs())).unwrap_or(UNIX_EPOCH)
    }
}

fn errno(e: io::Error) -> Errno {
    match e.kind() {
        io::ErrorKind::NotFound => Errno::ENOENT,
        io::ErrorKind::PermissionDenied => Errno::EACCES,
        io::ErrorKind::InvalidInput => Errno::EINVAL,
        io::ErrorKind::Unsupported => Errno::ENOTSUP,
        _ => {
            // A damaged image or a format we don't read yet: worth a line in the log.
            eprintln!("anuvad: {e}");
            Errno::EIO
        }
    }
}

fn file_type(k: Kind) -> FileType {
    match k {
        Kind::Dir => FileType::Directory,
        Kind::Symlink => FileType::Symlink,
        Kind::File | Kind::Other => FileType::RegularFile,
    }
}

/// Answers a getxattr/listxattr: its size when asked for 0 bytes, ERANGE
/// when it doesn't fit, else the data.
fn xattr_reply(reply: ReplyXattr, data: &[u8], size: u32) {
    if size == 0 {
        reply.size(data.len() as u32);
    } else if data.len() > size as usize {
        reply.error(Errno::ERANGE);
    } else {
        reply.data(data);
    }
}

impl Filesystem for Fs {
    fn lookup(&self, _req: &Request, parent: INodeNo, name: &OsStr, reply: ReplyEntry) {
        let Some(name) = name.to_str() else { return reply.error(Errno::ENOENT) };
        let dir = self.swap(parent.0);
        match self.v.lookup(dir, name) {
            Ok(Some(e)) => match self.v.meta(e.id) {
                Ok(m) => {
                    if m.kind == Kind::Dir {
                        self.parents.lock().unwrap().insert(e.id, dir);
                    }
                    reply.entry(&TTL, &self.attr(&m), Generation(0));
                }
                Err(e) => reply.error(errno(e)),
            },
            Ok(None) => reply.error(Errno::ENOENT),
            Err(e) => reply.error(errno(e)),
        }
    }

    fn getattr(&self, _req: &Request, ino: INodeNo, _fh: Option<FileHandle>, reply: ReplyAttr) {
        match self.meta(ino) {
            Ok(m) => reply.attr(&TTL, &self.attr(&m)),
            Err(e) => reply.error(e),
        }
    }

    fn readlink(&self, _req: &Request, ino: INodeNo, reply: ReplyData) {
        match self.v.readlink(self.swap(ino.0)) {
            Ok(t) => reply.data(t.as_bytes()),
            Err(e) => reply.error(errno(e)),
        }
    }

    fn open(&self, _req: &Request, _ino: INodeNo, flags: OpenFlags, _kill: bool, reply: ReplyOpen) {
        if flags.0 & libc::O_ACCMODE != libc::O_RDONLY {
            return reply.error(Errno::EROFS);
        }
        reply.opened(FileHandle(0), FopenFlags::FOPEN_KEEP_CACHE);
    }

    fn read(
        &self,
        _req: &Request,
        ino: INodeNo,
        _fh: FileHandle,
        offset: u64,
        size: u32,
        _flags: OpenFlags,
        _lock: Option<LockOwner>,
        reply: ReplyData,
    ) {
        // The kernel takes a short read as the end of the file, so fill the
        // buffer unless the file really ends.
        let id = self.swap(ino.0);
        let mut buf = vec![0u8; size as usize];
        let mut got = 0;
        while got < buf.len() {
            match self.v.read(id, offset + got as u64, &mut buf[got..]) {
                Ok(0) => break,
                Ok(n) => got += n,
                Err(e) => return reply.error(errno(e)),
            }
        }
        reply.data(&buf[..got]);
    }

    fn opendir(&self, _req: &Request, ino: INodeNo, _flags: OpenFlags, reply: ReplyOpen) {
        let dir = self.swap(ino.0);
        match self.v.list(dir) {
            Ok(list) => {
                {
                    let mut parents = self.parents.lock().unwrap();
                    for e in list.iter().filter(|e| e.kind == Kind::Dir) {
                        parents.insert(e.id, dir);
                    }
                }
                let h = self.next.fetch_add(1, Ordering::Relaxed);
                self.dirs.lock().unwrap().insert(h, Arc::new(list));
                reply.opened(FileHandle(h), FopenFlags::FOPEN_KEEP_CACHE | FopenFlags::FOPEN_CACHE_DIR);
            }
            Err(e) => reply.error(errno(e)),
        }
    }

    fn readdir(&self, _req: &Request, ino: INodeNo, fh: FileHandle, offset: u64, mut reply: ReplyDirectory) {
        let Some(list) = self.dirs.lock().unwrap().get(&fh.0).cloned() else { return reply.error(Errno::EBADF) };
        let dir = self.swap(ino.0);
        let parent = if dir == self.root { dir } else { self.parents.lock().unwrap().get(&dir).copied().unwrap_or(self.root) };
        let dots = [(dir, "."), (parent, "..")];
        let all = dots
            .iter()
            .map(|&(id, name)| (id, FileType::Directory, name))
            .chain(list.iter().map(|e| (e.id, file_type(e.kind), e.name.as_str())));
        for (i, (id, kind, name)) in all.enumerate().skip(offset as usize) {
            // The offset handed back is where the next call starts.
            if reply.add(INodeNo(self.swap(id)), i as u64 + 1, kind, name) {
                break;
            }
        }
        reply.ok();
    }

    fn releasedir(&self, _req: &Request, _ino: INodeNo, fh: FileHandle, _flags: OpenFlags, reply: ReplyEmpty) {
        self.dirs.lock().unwrap().remove(&fh.0);
        reply.ok();
    }

    fn statfs(&self, _req: &Request, _ino: INodeNo, reply: ReplyStatfs) {
        // Read-only: nothing free. HFS+ allows 255 UTF-16 units, which can
        // be up to 765 bytes of UTF-8; Linux caps names at 255 bytes anyway.
        reply.statfs(0, 0, 0, 0, 0, 4096, 255, 4096);
    }

    fn getxattr(&self, _req: &Request, ino: INodeNo, name: &OsStr, size: u32, reply: ReplyXattr) {
        let Some(name) = name.to_str().and_then(|n| n.strip_prefix("user.")) else { return reply.error(Errno::NO_XATTR) };
        match self.v.xattr(self.swap(ino.0), name) {
            Ok(Some(data)) => xattr_reply(reply, &data, size),
            Ok(None) => reply.error(Errno::NO_XATTR),
            Err(e) => reply.error(errno(e)),
        }
    }

    fn listxattr(&self, _req: &Request, ino: INodeNo, size: u32, reply: ReplyXattr) {
        match self.v.xattr_names(self.swap(ino.0)) {
            Ok(names) => {
                let mut out = Vec::new();
                for n in names {
                    out.extend_from_slice(b"user.");
                    out.extend_from_slice(n.as_bytes());
                    out.push(0);
                }
                xattr_reply(reply, &out, size);
            }
            Err(e) => reply.error(errno(e)),
        }
    }
}

/// Whether `dir` is a mount point now, from /proc/self/mountinfo (whose
/// paths escape space, tab, newline and backslash as octal).
pub fn mounted(dir: &Path) -> bool {
    let Ok(dir) = dir.canonicalize() else { return false };
    let want = dir.to_string_lossy().replace('\\', "\\134").replace(' ', "\\040").replace('\t', "\\011").replace('\n', "\\012");
    std::fs::read_to_string("/proc/self/mountinfo")
        .map(|t| t.lines().any(|l| l.split(' ').nth(4) == Some(want.as_str())))
        .unwrap_or(false)
}

/// Mounts `v` at `dir`, read-only. In front (`-f`), serves it until it's
/// unmounted. Otherwise this runs itself again in the background, waits
/// until the mount is up, and returns.
pub fn mount(v: Arc<dyn Volume>, dir: &Path, image: &str, front: bool, volume: Option<&str>) -> io::Result<()> {
    if !dir.is_dir() {
        return Err(io::Error::new(io::ErrorKind::NotFound, format!("{}: no such folder", dir.display())));
    }
    if mounted(dir) {
        return Err(io::Error::new(io::ErrorKind::AlreadyExists, format!("{}: something is already mounted there", dir.display())));
    }
    if !front {
        return background(dir, image, volume);
    }
    let fs = Fs {
        root: v.root(),
        v,
        uid: unsafe { libc::getuid() },
        gid: unsafe { libc::getgid() },
        parents: Mutex::new(HashMap::new()),
        dirs: Mutex::new(HashMap::new()),
        next: AtomicU64::new(1),
    };
    let mut options = vec![
        MountOption::RO,
        MountOption::NoDev,
        MountOption::NoSuid,
        MountOption::DefaultPermissions,
        MountOption::FSName(image.to_string()),
        MountOption::Subtype("anuvad".into()),
    ];
    // With fusermount3 around, the mount goes away if this process dies.
    if helper() {
        options.push(MountOption::AutoUnmount);
    }
    let mut config = Config::default();
    config.mount_options = options;
    config.n_threads = Some(4);
    fuser::mount(fs, dir, &config)
}

fn helper() -> bool {
    std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).any(|d| d.join("fusermount3").is_file() || d.join("fusermount").is_file()))
        .unwrap_or(false)
}

/// Runs `anuvad mount -f` detached, logging to a file in the runtime
/// folder ([`log_for`]), and waits for the mount to come up.
fn background(dir: &Path, image: &str, volume: Option<&str>) -> io::Result<()> {
    let log_path = log_for(dir);
    let log = std::fs::File::create(&log_path)?;
    let mut cmd = Command::new(std::env::current_exe()?);
    cmd.arg("mount").arg(image).arg(dir).arg("-f");
    if let Some(n) = volume {
        cmd.arg("--volume").arg(n);
    }
    cmd.stdin(Stdio::null()).stdout(log.try_clone()?).stderr(log);
    // Its own session, so closing the terminal doesn't take the mount with it.
    unsafe {
        cmd.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
    let mut child = cmd.spawn()?;
    let start = Instant::now();
    loop {
        if mounted(dir) {
            // Nobody waits for the server; let init reap it.
            std::mem::forget(child);
            return Ok(());
        }
        if let Some(status) = child.try_wait()? {
            let why = std::fs::read_to_string(&log_path).unwrap_or_default();
            let why = why.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("").trim_start_matches("anuvad: ").to_string();
            return Err(io::Error::other(if why.is_empty() { format!("the mount stopped ({status})") } else { why }));
        }
        if start.elapsed() > Duration::from_secs(30) {
            let _ = child.kill();
            return Err(io::Error::new(io::ErrorKind::TimedOut, "the mount didn't come up within 30 seconds"));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Where Anuvad keeps its mounts: `$XDG_RUNTIME_DIR/anuvad`, private to
/// the user and gone at log-out.
pub fn base() -> io::Result<PathBuf> {
    let root = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(format!("/tmp/anuvad-{}", unsafe { libc::getuid() })));
    let base = root.join("anuvad");
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(&base)?;
    Ok(base)
}

fn log_for(dir: &Path) -> PathBuf {
    let name = dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "mount".into());
    let base = base().unwrap_or_else(|_| std::env::temp_dir());
    base.join(format!(".{name}.log"))
}

/// The folder a volume's label gets under [`base`]: a label can hold any
/// character, a folder name can't hold '/' or be "." or "..".
fn folder_name(label: &str, image: &Path) -> String {
    let clean: String = label.chars().map(|c| if c == '/' || c.is_control() { '-' } else { c }).collect();
    let clean = clean.trim().to_string();
    if clean.is_empty() || clean == "." || clean == ".." {
        image.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "Disk Image".into())
    } else {
        clean
    }
}

/// The image a mount at `dir` serves, from mountinfo's source field.
fn source_of(dir: &Path) -> Option<String> {
    let dir = dir.canonicalize().ok()?;
    let want = dir.to_string_lossy().replace('\\', "\\134").replace(' ', "\\040");
    let text = std::fs::read_to_string("/proc/self/mountinfo").ok()?;
    let line = text.lines().find(|l| l.split(' ').nth(4) == Some(want.as_str()))?;
    // After the " - " separator: fstype, source, options.
    let tail = line.split(" - ").nth(1)?;
    let src = tail.split(' ').nth(1)?;
    Some(src.replace("\\040", " ").replace("\\011", "\t").replace("\\012", "\n").replace("\\134", "\\"))
}

/// `anuvad open`: mounts the image under [`base`] (or finds it mounted
/// already) and shows it in Files. Prints the folder.
pub fn open(path: &Path, volume: Option<String>) -> io::Result<()> {
    let full = path.canonicalize()?;
    let img = image::open(&full)?;
    let i = match &volume {
        Some(n) => n.parse::<usize>().map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "--volume takes a number"))?,
        None => 0,
    };
    let v = img.volumes.get(i).cloned().ok_or_else(|| {
        let why = img.skipped.first().cloned().unwrap_or_else(|| "this image has no volume Kalpa can read".into());
        io::Error::new(io::ErrorKind::NotFound, why)
    })?;
    let image = full.to_string_lossy().into_owned();
    let base = base()?;
    let name = folder_name(&v.label(), &full);
    // "Firefox", then "Firefox 2", ... skipping folders other images use.
    let mut n = 1;
    let dir = loop {
        let d = base.join(if n == 1 { name.clone() } else { format!("{name} {n}") });
        if mounted(&d) {
            if source_of(&d).as_deref() == Some(image.as_str()) {
                break d;
            }
        } else {
            std::fs::create_dir_all(&d)?;
            mount(v.clone(), &d, &image, false, volume.as_deref())?;
            break d;
        }
        n += 1;
    };
    println!("{}", dir.display());
    // Show it, as the Finder does when a disk image opens.
    let _ = Command::new("kalpa-files").arg(&dir).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
    Ok(())
}

/// `anuvad eject`: unmounts a mount Anuvad made (given its folder or its
/// image) and removes the folder if it's under [`base`].
pub fn eject(what: &Path) -> io::Result<()> {
    let base = base()?;
    let dir = if what.is_dir() && mounted(what) {
        what.to_path_buf()
    } else {
        // An image: find the folder serving it.
        let image = what.canonicalize()?.to_string_lossy().into_owned();
        std::fs::read_dir(&base)?
            .flatten()
            .map(|e| e.path())
            .find(|d| mounted(d) && source_of(d).as_deref() == Some(image.as_str()))
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, format!("{}: not mounted", what.display())))?
    };
    let tool = if helper_named("fusermount3") { "fusermount3" } else { "fusermount" };
    let status = Command::new(tool).arg("-u").arg(&dir).status()?;
    if !status.success() {
        return Err(io::Error::other(format!("{}: couldn't unmount (is a file on it still open?)", dir.display())));
    }
    if dir.parent() == Some(base.as_path()) {
        let _ = std::fs::remove_dir(&dir);
        if let Some(name) = dir.file_name() {
            let _ = std::fs::remove_file(base.join(format!(".{}.log", name.to_string_lossy())));
        }
    }
    Ok(())
}

fn helper_named(name: &str) -> bool {
    std::env::var_os("PATH").map(|p| std::env::split_paths(&p).any(|d| d.join(name).is_file())).unwrap_or(false)
}
