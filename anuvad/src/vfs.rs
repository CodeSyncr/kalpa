//! What every file system reader offers ([`Volume`]), and what they share:
//! paths, copying out, and transparently compressed files (`decmpfs`).

use crate::compress;
use crate::dev::{bad, be32, le32, le64};
use std::io;
use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    File,
    Dir,
    Symlink,
    Other,
}

#[derive(Clone, Debug)]
pub struct Meta {
    pub id: u64,
    pub kind: Kind,
    pub size: u64,
    /// Permission bits (07777).
    pub perm: u16,
    pub uid: u32,
    pub gid: u32,
    pub nlink: u32,
    /// Seconds since 1970.
    pub mtime: i64,
    pub ctime: i64,
    pub atime: i64,
    pub btime: i64,
    /// For transparently compressed files: the decmpfs method.
    pub compressed: Option<u32>,
}

/// A decmpfs method's name.
pub fn method(kind: u32) -> &'static str {
    match kind {
        1 | 9 | 10 => "uncompressed",
        3 | 4 => "zlib",
        7 | 8 => "LZVN",
        11 | 12 => "LZFSE",
        13 | 14 => "LZBITMAP",
        _ => "unknown",
    }
}

#[derive(Clone, Debug)]
pub struct Entry {
    pub name: String,
    pub id: u64,
    pub kind: Kind,
}

/// A name as lookups compare it: decomposed (NFD), and lower-cased when
/// `case` is set.
pub fn fold(name: &str, case: bool) -> String {
    use unicode_normalization::UnicodeNormalization;
    if case {
        name.nfd().flat_map(char::to_lowercase).collect()
    } else {
        name.nfd().collect()
    }
}

pub trait Volume: Send + Sync {
    /// The volume's name, as the Finder shows it.
    fn label(&self) -> String;
    fn fs(&self) -> &'static str;
    fn root(&self) -> u64;
    fn case_insensitive(&self) -> bool;
    fn meta(&self, id: u64) -> io::Result<Meta>;
    fn list(&self, dir: u64) -> io::Result<Vec<Entry>>;
    /// Reads from `off`; returns how much was read (0 at the end).
    fn read(&self, id: u64, off: u64, buf: &mut [u8]) -> io::Result<usize>;
    fn readlink(&self, id: u64) -> io::Result<String>;
    /// Extended attributes (com.apple.FinderInfo, com.apple.ResourceFork,
    /// code signatures of non-program files, ...). The file system's own
    /// bookkeeping (compression headers, link targets) isn't listed.
    fn xattr_names(&self, _id: u64) -> io::Result<Vec<String>> {
        Ok(Vec::new())
    }
    fn xattr(&self, _id: u64, _name: &str) -> io::Result<Option<Vec<u8>>> {
        Ok(None)
    }

    /// Finds `name` in `dir` as macOS does. An exact match first; then one
    /// in any Unicode form, since HFS+ stores names decomposed ("e" and a
    /// combining accent) while Linux programs type them composed, and macOS
    /// treats both as one name on HFS+ and APFS alike; then, on a
    /// case-insensitive volume, one in any case.
    fn lookup(&self, dir: u64, name: &str) -> io::Result<Option<Entry>> {
        let list = self.list(dir)?;
        if let Some(e) = list.iter().find(|e| e.name == name) {
            return Ok(Some(e.clone()));
        }
        let want = fold(name, false);
        if let Some(e) = list.iter().find(|e| fold(&e.name, false) == want) {
            return Ok(Some(e.clone()));
        }
        if self.case_insensitive() {
            let want = fold(name, true);
            return Ok(list.into_iter().find(|e| fold(&e.name, true) == want));
        }
        Ok(None)
    }

    /// The id at a path inside the volume ("/" or "" is the root). Symbolic
    /// links along the way aren't followed.
    fn resolve(&self, path: &str) -> io::Result<u64> {
        let mut id = self.root();
        for part in path.split('/').filter(|p| !p.is_empty() && *p != ".") {
            match self.lookup(id, part)? {
                Some(e) => id = e.id,
                None => return Err(io::Error::new(io::ErrorKind::NotFound, format!("{path}: no such file or folder"))),
            }
        }
        Ok(id)
    }
}

/// Copies `id` (a file, folder or link) out of the volume to `dest`.
/// Calls `progress` with each path copied.
pub fn extract(v: &dyn Volume, id: u64, dest: &Path, progress: &mut dyn FnMut(&Path)) -> io::Result<u64> {
    let m = v.meta(id)?;
    let mut count = 1;
    progress(dest);
    match m.kind {
        Kind::Dir => {
            std::fs::create_dir_all(dest)?;
            for e in v.list(id)? {
                // Names come from the image: never let one climb out of `dest`.
                if e.name.is_empty() || e.name == "." || e.name == ".." || e.name.contains('/') || e.name.contains('\0') {
                    continue;
                }
                count += extract(v, e.id, &dest.join(&e.name), progress)?;
            }
        }
        Kind::File => {
            let mut f = std::fs::File::create(dest)?;
            let mut buf = vec![0u8; 1 << 20];
            let mut off = 0;
            loop {
                let n = v.read(id, off, &mut buf)?;
                if n == 0 {
                    break;
                }
                std::io::Write::write_all(&mut f, &buf[..n])?;
                off += n as u64;
            }
        }
        Kind::Symlink => {
            let target = v.readlink(id)?;
            let _ = std::fs::remove_file(dest);
            #[cfg(unix)]
            std::os::unix::fs::symlink(target, dest)?;
            return Ok(count);
        }
        Kind::Other => return Ok(count),
    }
    for name in v.xattr_names(id).unwrap_or_default() {
        if let Ok(Some(value)) = v.xattr(id, &name) {
            let _ = set_xattr(dest, &name, &value);
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let perm = if m.perm == 0 { if m.kind == Kind::Dir { 0o755 } else { 0o644 } } else { m.perm & 0o7777 };
        // Readable by whoever extracted it, whatever the image says.
        let perm = perm | if m.kind == Kind::Dir { 0o700 } else { 0o600 };
        std::fs::set_permissions(dest, std::fs::Permissions::from_mode(perm as u32 & 0o777))?;
    }
    let t = std::time::UNIX_EPOCH + std::time::Duration::from_secs(m.mtime.max(0) as u64);
    if let Ok(f) = std::fs::File::options().read(true).open(dest) {
        let _ = f.set_modified(t);
    }
    Ok(count)
}

/// Sets an extended attribute on a host file: under its own name on macOS,
/// in the "user." namespace on Linux.
pub fn set_xattr(path: &Path, name: &str, value: &[u8]) -> io::Result<()> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    let p = CString::new(path.as_os_str().as_bytes()).map_err(|_| bad("path has a NUL"))?;
    #[cfg(target_os = "linux")]
    let name = format!("user.{name}");
    let n = CString::new(name).map_err(|_| bad("attribute name has a NUL"))?;
    #[cfg(target_os = "macos")]
    let r = unsafe { libc::setxattr(p.as_ptr(), n.as_ptr(), value.as_ptr().cast(), value.len(), 0, 0) };
    #[cfg(target_os = "linux")]
    let r = unsafe { libc::setxattr(p.as_ptr(), n.as_ptr(), value.as_ptr().cast(), value.len(), 0) };
    if r != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// Reads all of a file.
pub fn read_all(v: &dyn Volume, id: u64) -> io::Result<Vec<u8>> {
    let size = v.meta(id)?.size;
    let mut out = vec![0u8; size as usize];
    let mut off = 0;
    while off < out.len() {
        let n = v.read(id, off as u64, &mut out[off..])?;
        if n == 0 {
            break;
        }
        off += n;
    }
    out.truncate(off);
    Ok(out)
}

// ------------------------------------------------------------ compression

/// A file whose data is compressed into the `com.apple.decmpfs` extended
/// attribute, or into its resource fork (macOS "transparent compression",
/// common on system and App Store apps).
pub struct Decmpfs {
    pub kind: u32,
    pub size: u64,
    attr: Vec<u8>,
    /// For data kept in the resource fork: each 64 KiB block's place in it.
    blocks: Vec<(u64, u64)>,
}

pub const UF_COMPRESSED: u32 = 0x20;
const BLOCK: u64 = 0x10000;

impl Decmpfs {
    /// `attr` is the `com.apple.decmpfs` attribute; `rsrc` reads the
    /// resource fork (`com.apple.ResourceFork`).
    pub fn new(attr: Vec<u8>, rsrc: &dyn Fn(u64, &mut [u8]) -> io::Result<()>) -> io::Result<Decmpfs> {
        if attr.len() < 16 || &attr[0..4] != b"fpmc" {
            return Err(bad("compressed file without a decmpfs header"));
        }
        let kind = le32(&attr, 4);
        let size = le64(&attr, 8);
        let mut d = Decmpfs { kind, size, attr, blocks: Vec::new() };
        let nblocks = size.div_ceil(BLOCK) as usize;
        match kind {
            1 | 3 | 7 | 9 | 11 => {}
            4 => {
                // A classic resource fork holding one 'cmpf' resource.
                let mut h = [0u8; 16];
                rsrc(0, &mut h)?;
                let data = be32(&h, 0) as u64 + 4;
                let mut n = [0u8; 4];
                rsrc(data, &mut n)?;
                let count = le32(&n, 0) as usize;
                let mut t = vec![0u8; count * 8];
                rsrc(data + 4, &mut t)?;
                d.blocks = (0..count).map(|i| (data + le32(&t, i * 8) as u64, le32(&t, i * 8 + 4) as u64)).collect();
            }
            8 | 10 | 12 => {
                // A table of offsets, one more than there are blocks.
                let mut t = vec![0u8; (nblocks + 1) * 4];
                rsrc(0, &mut t)?;
                d.blocks = (0..nblocks).map(|i| {
                    let a = le32(&t, i * 4) as u64;
                    (a, (le32(&t, i * 4 + 4) as u64).saturating_sub(a))
                }).collect();
            }
            k => return Err(bad(format!("compressed with an unknown method ({k})"))),
        }
        Ok(d)
    }

    fn inline(&self) -> io::Result<Vec<u8>> {
        let data = &self.attr[16..];
        let n = self.size as usize;
        Ok(match self.kind {
            1 | 9 => data.get(..n).or_else(|| data.get(1..1 + n)).unwrap_or(data).to_vec(),
            3 if data.first().is_some_and(|b| b & 0x0F == 0x0F) => data[1..].to_vec(),
            3 => compress::zlib(data, n)?,
            7 if data.first() == Some(&0x06) => data[1..].to_vec(),
            7 => compress::lzvn(data, n)?,
            11 if !data.starts_with(b"bvx") => data.get(1..).unwrap_or_default().to_vec(),
            11 => compress::lzfse(data, n)?,
            _ => unreachable!(),
        })
    }

    /// Block `i` of the file (64 KiB, the last one shorter).
    pub fn block(&self, i: usize, rsrc: &dyn Fn(u64, &mut [u8]) -> io::Result<()>) -> io::Result<Vec<u8>> {
        if self.blocks.is_empty() {
            let all = self.inline()?;
            let s = (i as u64 * BLOCK) as usize;
            return Ok(all.get(s..all.len().min(s + BLOCK as usize)).unwrap_or_default().to_vec());
        }
        let (off, len) = *self.blocks.get(i).ok_or_else(|| bad("compressed block out of range"))?;
        let want = (self.size - i as u64 * BLOCK).min(BLOCK) as usize;
        let mut src = vec![0u8; len as usize];
        rsrc(off, &mut src)?;
        let raw = |skip: usize| src.get(skip..).unwrap_or_default().to_vec();
        let mut out = match self.kind {
            4 if src.first().is_some_and(|b| b & 0x0F == 0x0F) => raw(1),
            4 => compress::zlib(&src, want)?,
            8 if src.first() == Some(&0x06) => raw(1),
            8 => compress::lzvn(&src, want)?,
            12 if !src.starts_with(b"bvx") => raw(1),
            12 => compress::lzfse(&src, want)?,
            _ => raw(0),
        };
        out.truncate(want);
        Ok(out)
    }

    pub fn read(&self, off: u64, buf: &mut [u8], rsrc: &dyn Fn(u64, &mut [u8]) -> io::Result<()>) -> io::Result<usize> {
        if off >= self.size {
            return Ok(0);
        }
        let n = buf.len().min((self.size - off) as usize);
        let mut done = 0;
        while done < n {
            let pos = off + done as u64;
            let b = (pos / BLOCK) as usize;
            let data = self.block(b, rsrc)?;
            let within = (pos % BLOCK) as usize;
            let take = (n - done).min(data.len().saturating_sub(within));
            if take == 0 {
                break;
            }
            buf[done..done + take].copy_from_slice(&data[within..within + take]);
            done += take;
        }
        Ok(done)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    /// One folder holding a decomposed "café.txt" (as HFS+ stores it) and "Read Me".
    struct Names(bool);
    impl Volume for Names {
        fn label(&self) -> String {
            "names".into()
        }
        fn fs(&self) -> &'static str {
            "test"
        }
        fn root(&self) -> u64 {
            2
        }
        fn case_insensitive(&self) -> bool {
            self.0
        }
        fn meta(&self, _id: u64) -> io::Result<Meta> {
            Err(io::ErrorKind::Unsupported.into())
        }
        fn list(&self, _dir: u64) -> io::Result<Vec<Entry>> {
            Ok(vec![
                Entry { name: "cafe\u{301}.txt".into(), id: 3, kind: Kind::File },
                Entry { name: "Read Me".into(), id: 4, kind: Kind::File },
            ])
        }
        fn read(&self, _id: u64, _off: u64, _buf: &mut [u8]) -> io::Result<usize> {
            Ok(0)
        }
        fn readlink(&self, _id: u64) -> io::Result<String> {
            Err(io::ErrorKind::Unsupported.into())
        }
    }

    #[test]
    fn lookup_ignores_unicode_form_and_case_where_macos_does() {
        let id = |v: &Names, n: &str| v.lookup(2, n).unwrap().map(|e| e.id);
        let sensitive = Names(false);
        // Composed (as typed on Linux) finds the decomposed name; so does the name as stored.
        assert_eq!(id(&sensitive, "caf\u{e9}.txt"), Some(3));
        assert_eq!(id(&sensitive, "cafe\u{301}.txt"), Some(3));
        assert_eq!(id(&sensitive, "read me"), None);
        let insensitive = Names(true);
        assert_eq!(id(&insensitive, "read me"), Some(4));
        assert_eq!(id(&insensitive, "CAF\u{c9}.TXT"), Some(3));
        assert_eq!(id(&insensitive, "cafe.txt"), None);
    }

    fn header(kind: u32, size: u64) -> Vec<u8> {
        let mut h = b"fpmc".to_vec();
        h.extend_from_slice(&kind.to_le_bytes());
        h.extend_from_slice(&size.to_le_bytes());
        h
    }

    fn zlib(d: &[u8]) -> Vec<u8> {
        let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
        z.write_all(d).unwrap();
        z.finish().unwrap()
    }

    fn lzfse(d: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        lzfse_rust::encode_bytes(d, &mut out).unwrap();
        out
    }

    fn data() -> Vec<u8> {
        (0..150_000u32).flat_map(|i| (i % 251).to_le_bytes()).take(150_000).collect()
    }

    fn all(c: &Decmpfs, rsrc: &dyn Fn(u64, &mut [u8]) -> io::Result<()>) -> Vec<u8> {
        let mut v = vec![0u8; c.size as usize + 10];
        let n = c.read(0, &mut v, rsrc).unwrap();
        v.truncate(n);
        v
    }

    fn none(_: u64, _: &mut [u8]) -> io::Result<()> {
        Err(io::Error::other("no resource fork"))
    }

    #[test]
    fn inline_zlib_and_lzfse() {
        let d = b"a small file, compressed into its attribute ".repeat(20);
        let mut a = header(3, d.len() as u64);
        a.extend(zlib(&d));
        assert_eq!(all(&Decmpfs::new(a, &none).unwrap(), &none), d);
        let mut a = header(11, d.len() as u64);
        a.extend(lzfse(&d));
        assert_eq!(all(&Decmpfs::new(a, &none).unwrap(), &none), d);
        // Stored as is, behind a marker byte.
        let mut a = header(3, 5);
        a.extend(b"\x0Fhello");
        assert_eq!(all(&Decmpfs::new(a, &none).unwrap(), &none), b"hello");
    }

    #[test]
    fn resource_fork_zlib() {
        // A classic resource fork: 256-byte header, then the resource's
        // length and the block table, then the blocks.
        let d = data();
        let blocks: Vec<Vec<u8>> = d.chunks(0x10000).map(zlib).collect();
        let table_len = 4 + blocks.len() * 8;
        let mut res = (blocks.len() as u32).to_le_bytes().to_vec();
        let mut off = table_len as u32;
        for b in &blocks {
            res.extend_from_slice(&off.to_le_bytes());
            res.extend_from_slice(&(b.len() as u32).to_le_bytes());
            off += b.len() as u32;
        }
        for b in &blocks {
            res.extend_from_slice(b);
        }
        let mut fork = vec![0u8; 0x100];
        fork[0..4].copy_from_slice(&0x100u32.to_be_bytes());
        fork.extend_from_slice(&(res.len() as u32).to_be_bytes());
        fork.extend_from_slice(&res);
        let rsrc = |o: u64, b: &mut [u8]| -> io::Result<()> {
            b.copy_from_slice(&fork[o as usize..o as usize + b.len()]);
            Ok(())
        };
        let c = Decmpfs::new(header(4, d.len() as u64), &rsrc).unwrap();
        assert_eq!(all(&c, &rsrc), d);
        // Reads that start mid-block and cross blocks.
        let mut part = vec![0u8; 70_000];
        assert_eq!(c.read(60_000, &mut part, &rsrc).unwrap(), 70_000);
        assert_eq!(part, d[60_000..130_000]);
    }

    #[test]
    fn resource_fork_lzfse() {
        let d = data();
        let blocks: Vec<Vec<u8>> = d.chunks(0x10000).map(lzfse).collect();
        let mut fork = Vec::new();
        let mut off = ((blocks.len() + 1) * 4) as u32;
        for b in &blocks {
            fork.extend_from_slice(&off.to_le_bytes());
            off += b.len() as u32;
        }
        fork.extend_from_slice(&off.to_le_bytes());
        for b in &blocks {
            fork.extend_from_slice(b);
        }
        let rsrc = |o: u64, b: &mut [u8]| -> io::Result<()> {
            b.copy_from_slice(&fork[o as usize..o as usize + b.len()]);
            Ok(())
        };
        let c = Decmpfs::new(header(12, d.len() as u64), &rsrc).unwrap();
        assert_eq!(all(&c, &rsrc), d);
    }
}
