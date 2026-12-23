//! APFS, read-only: the file system of modern disk images (Apple File System
//! Reference). One container can hold several volumes; each is a [`Volume`].
//! Encrypted volumes aren't supported.

use crate::dev::{bad, le16, le32, le64, Dev, Lru};
use crate::vfs::{Decmpfs, Entry, Kind, Meta, Volume, UF_COMPRESSED};
use std::io;
use std::sync::{Arc, Mutex};

const ROOT: u64 = 2;
const T_INODE: u8 = 3;
const T_XATTR: u8 = 4;
const T_EXTENT: u8 = 8;
const T_DIR: u8 = 9;
const BT_ROOT: u16 = 1;
const BT_FIXED: u16 = 4;

fn fletcher64(b: &[u8]) -> u64 {
    let (mut s1, mut s2) = (0u64, 0u64);
    for c in b[8..].chunks_exact(4) {
        s1 = (s1 + u32::from_le_bytes(c.try_into().unwrap()) as u64) % 0xFFFF_FFFF;
        s2 = (s2 + s1) % 0xFFFF_FFFF;
    }
    let c1 = 0xFFFF_FFFF - (s1 + s2) % 0xFFFF_FFFF;
    let c2 = 0xFFFF_FFFF - (s1 + c1) % 0xFFFF_FFFF;
    c2 << 32 | c1
}

/// The container: block size, newest checkpoint, its object map.
struct Container {
    dev: Dev,
    bs: u64,
    xid: u64,
    omap_root: u64,
    nodes: Mutex<Lru<u64, Arc<Vec<u8>>>>,
}

struct Node<'a> {
    b: &'a [u8],
    leaf: bool,
    fixed: bool,
    count: usize,
    toc: usize,
    keys: usize,
    vals_end: usize,
}

impl<'a> Node<'a> {
    fn new(b: &'a [u8]) -> io::Result<Node<'a>> {
        if b.len() < 64 {
            return Err(bad("APFS: short node"));
        }
        let flags = le16(b, 32);
        let level = le16(b, 34);
        let toc = 56 + le16(b, 40) as usize;
        let keys = toc + le16(b, 42) as usize;
        let vals_end = if flags & BT_ROOT != 0 { b.len() - 40 } else { b.len() };
        Ok(Node { b, leaf: level == 0, fixed: flags & BT_FIXED != 0, count: le32(b, 36) as usize, toc, keys, vals_end })
    }
    /// Key and value of entry `i`. Fixed-size entries are object-map ones
    /// (16-byte keys; 16-byte values in leaves, 8 in index nodes).
    fn entry(&self, i: usize) -> Option<(&'a [u8], &'a [u8])> {
        let (ko, kl, vo, vl) = if self.fixed {
            let t = self.toc + i * 4;
            (le16(self.b, t) as usize, 16, le16(self.b, t + 2) as usize, if self.leaf { 16 } else { 8 })
        } else {
            let t = self.toc + i * 8;
            (le16(self.b, t) as usize, le16(self.b, t + 2) as usize, le16(self.b, t + 4) as usize, le16(self.b, t + 6) as usize)
        };
        let k = self.b.get(self.keys + ko..self.keys + ko + kl)?;
        let vs = self.vals_end.checked_sub(vo)?;
        let v = self.b.get(vs..vs + vl)?;
        Some((k, v))
    }
}

impl Container {
    fn open(dev: Dev) -> io::Result<Container> {
        let mut b0 = vec![0u8; 4096];
        dev.read_at(0, &mut b0)?;
        if &b0[32..36] != b"NXSB" {
            return Err(bad("not an APFS container"));
        }
        let bs = le32(&b0, 36) as u64;
        if !(4096..=65536).contains(&bs) || !bs.is_power_of_two() {
            return Err(bad("APFS: bad block size"));
        }
        let mut c = Container { dev, bs, xid: 0, omap_root: 0, nodes: Mutex::new(Lru::new(512)) };
        let mut best = c.block(0)?;
        // The newest valid superblock in the checkpoint area.
        let desc_blocks = le32(&best, 104);
        let desc_base = le64(&best, 112);
        if desc_blocks & 0x8000_0000 == 0 {
            for i in 0..desc_blocks.min(4096) as u64 {
                let Ok(b) = c.block(desc_base + i) else { continue };
                if le32(&b, 24) & 0xFFFF == 1 && &b[32..36] == b"NXSB" && fletcher64(&b) == le64(&b, 0) && le64(&b, 16) > le64(&best, 16) {
                    best = b;
                }
            }
        }
        c.xid = le64(&best, 16);
        let omap = c.block(le64(&best, 160))?;
        c.omap_root = le64(&omap, 48);
        c.nodes.lock().unwrap().put(u64::MAX, best);
        Ok(c)
    }

    fn superblock(&self) -> Arc<Vec<u8>> {
        self.nodes.lock().unwrap().get(&u64::MAX).expect("container superblock")
    }

    fn block(&self, n: u64) -> io::Result<Arc<Vec<u8>>> {
        if let Some(b) = self.nodes.lock().unwrap().get(&n) {
            return Ok(b);
        }
        let mut b = vec![0u8; self.bs as usize];
        self.dev.read_at(n * self.bs, &mut b)?;
        let b = Arc::new(b);
        self.nodes.lock().unwrap().put(n, b.clone());
        Ok(b)
    }

    /// Where a virtual object lives, from an object map's B-tree.
    fn omap(&self, root: u64, oid: u64) -> io::Result<u64> {
        let mut n = root;
        for _ in 0..16 {
            let b = self.block(n)?;
            let node = Node::new(&b)?;
            if node.leaf {
                let mut best: Option<(u64, u64)> = None;
                for i in 0..node.count {
                    let Some((k, v)) = node.entry(i) else { continue };
                    let (ko, kx) = (le64(k, 0), le64(k, 8));
                    if ko == oid && kx <= self.xid && best.is_none_or(|b| kx >= b.0) {
                        best = Some((kx, le64(v, 8)));
                    }
                }
                return best.map(|b| b.1).ok_or_else(|| bad(format!("APFS: object {oid} isn't in the object map")));
            }
            let mut pick = None;
            for i in 0..node.count {
                let Some((k, v)) = node.entry(i) else { continue };
                if (le64(k, 0), le64(k, 8)) <= (oid, self.xid) {
                    pick = Some(le64(v, 0));
                } else {
                    break;
                }
            }
            n = pick.ok_or_else(|| bad(format!("APFS: object {oid} isn't in the object map")))?;
        }
        Err(bad("APFS: object map too deep"))
    }
}

#[derive(Clone)]
struct Inode {
    parent: u64,
    dstream: u64,
    size: u64,
    mode: u16,
    uid: u32,
    gid: u32,
    flags: u32,
    nlink: u32,
    times: [i64; 4],
}

#[derive(Clone, Copy)]
struct Ext {
    logical: u64,
    len: u64,
    phys: u64,
}

pub struct Apfs {
    c: Arc<Container>,
    omap_root: u64,
    tree: u64,
    label: String,
    insensitive: bool,
    hashed: bool,
    inodes: Mutex<Lru<u64, Arc<Inode>>>,
    lists: Mutex<Lru<u64, Arc<Vec<Entry>>>>,
    extents: Mutex<Lru<u64, Arc<Vec<Ext>>>>,
    compressed: Mutex<Lru<u64, Arc<Decmpfs>>>,
}

/// Each volume in the container, or why it can't be opened.
pub fn volumes(dev: Dev) -> io::Result<Vec<io::Result<Apfs>>> {
    let c = Arc::new(Container::open(dev)?);
    let sb = c.superblock();
    let max = le32(&sb, 180).min(100) as usize;
    let mut out = Vec::new();
    for i in 0..max {
        let oid = le64(&sb, 184 + i * 8);
        if oid != 0 {
            out.push(Apfs::open(c.clone(), oid));
        }
    }
    Ok(out)
}

impl Apfs {
    fn open(c: Arc<Container>, oid: u64) -> io::Result<Apfs> {
        let at = c.omap(c.omap_root, oid)?;
        let sb = c.block(at)?;
        if &sb[32..36] != b"APSB" {
            return Err(bad("APFS: not a volume superblock"));
        }
        let name_end = sb[704..960].iter().position(|&b| b == 0).unwrap_or(256);
        let label = String::from_utf8_lossy(&sb[704..704 + name_end]).into_owned();
        if le64(&sb, 264) & 1 == 0 {
            return Err(bad(format!("APFS volume \"{label}\" is encrypted")));
        }
        let incompat = le64(&sb, 56);
        let omap = c.block(le64(&sb, 128))?;
        Ok(Apfs {
            omap_root: le64(&omap, 48),
            tree: le64(&sb, 136),
            label,
            insensitive: incompat & 1 != 0,
            hashed: incompat & (1 | 8) != 0,
            c,
            inodes: Mutex::new(Lru::new(4096)),
            lists: Mutex::new(Lru::new(256)),
            extents: Mutex::new(Lru::new(1024)),
            compressed: Mutex::new(Lru::new(64)),
        })
    }

    fn vnode(&self, oid: u64) -> io::Result<Arc<Vec<u8>>> {
        let at = self.c.omap(self.omap_root, oid)?;
        self.c.block(at)
    }

    /// Calls `f(key, value)` for each file-system record of object `obj`
    /// and type `t`.
    fn scan(&self, obj: u64, t: u8, mut f: impl FnMut(&[u8], &[u8])) -> io::Result<()> {
        let target = (obj, t);
        let part = |k: &[u8]| {
            let v = le64(k, 0);
            (v & 0x0FFF_FFFF_FFFF_FFFF, (v >> 60) as u8)
        };
        let mut stack = vec![self.tree];
        let mut guard = 0;
        while let Some(oid) = stack.pop() {
            guard += 1;
            if guard > 1_000_000 {
                return Err(bad("APFS: file-system tree loops"));
            }
            let b = self.vnode(oid)?;
            let node = Node::new(&b)?;
            if node.leaf {
                for i in 0..node.count {
                    if let Some((k, v)) = node.entry(i) {
                        if part(k) == target {
                            f(k, v);
                        }
                    }
                }
                continue;
            }
            let mut kids = Vec::new();
            for i in 0..node.count {
                let Some((k, v)) = node.entry(i) else { continue };
                let next = (i + 1 < node.count).then(|| node.entry(i + 1)).flatten().map(|(k, _)| part(k));
                if part(k) <= target && next.is_none_or(|n| n >= target) {
                    kids.push(le64(v, 0));
                }
            }
            // Visit children in order.
            stack.extend(kids.into_iter().rev());
        }
        Ok(())
    }

    fn inode(&self, id: u64) -> io::Result<Arc<Inode>> {
        if let Some(i) = self.inodes.lock().unwrap().get(&id) {
            return Ok(i);
        }
        let mut found = None;
        self.scan(id, T_INODE, |_, v| {
            if v.len() < 92 {
                return;
            }
            let mut size = 0;
            // Extended fields: the data stream's size among them.
            if v.len() >= 96 {
                let n = le16(v, 92) as usize;
                let mut data = 96 + n * 4;
                for i in 0..n {
                    let (t, sz) = (v[96 + i * 4], le16(v, 96 + i * 4 + 2) as usize);
                    if t == 8 && data + 8 <= v.len() {
                        size = le64(v, data);
                    }
                    data += sz.div_ceil(8) * 8;
                }
            }
            let ns = |o: usize| (le64(v, o) / 1_000_000_000) as i64;
            found = Some(Inode {
                parent: le64(v, 0),
                dstream: le64(v, 8),
                size,
                mode: le16(v, 80),
                uid: le32(v, 72),
                gid: le32(v, 76),
                flags: le32(v, 68),
                nlink: le32(v, 56),
                times: [ns(24), ns(32), ns(40), ns(16)],
            });
        })?;
        let i = Arc::new(found.ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, format!("APFS: no inode {id}")))?);
        self.inodes.lock().unwrap().put(id, i.clone());
        Ok(i)
    }

    fn extents(&self, stream: u64) -> io::Result<Arc<Vec<Ext>>> {
        if let Some(e) = self.extents.lock().unwrap().get(&stream) {
            return Ok(e);
        }
        let mut v = Vec::new();
        self.scan(stream, T_EXTENT, |k, val| {
            if k.len() >= 16 && val.len() >= 16 {
                v.push(Ext { logical: le64(k, 8), len: le64(val, 0) & 0x00FF_FFFF_FFFF_FFFF, phys: le64(val, 8) });
            }
        })?;
        v.sort_by_key(|e| e.logical);
        let v = Arc::new(v);
        self.extents.lock().unwrap().put(stream, v.clone());
        Ok(v)
    }

    fn read_stream(&self, stream: u64, size: u64, off: u64, buf: &mut [u8]) -> io::Result<usize> {
        if off >= size {
            return Ok(0);
        }
        let n = buf.len().min((size - off) as usize);
        let ex = self.extents(stream)?;
        let mut done = 0;
        while done < n {
            let pos = off + done as u64;
            let i = ex.partition_point(|e| e.logical + e.len <= pos);
            let take;
            match ex.get(i) {
                Some(e) if e.logical <= pos => {
                    let within = pos - e.logical;
                    take = ((e.len - within) as usize).min(n - done);
                    if e.phys == 0 {
                        buf[done..done + take].fill(0);
                    } else {
                        self.c.dev.read_at(e.phys * self.c.bs + within, &mut buf[done..done + take])?;
                    }
                }
                Some(e) => {
                    take = ((e.logical - pos) as usize).min(n - done);
                    buf[done..done + take].fill(0);
                }
                None => {
                    take = n - done;
                    buf[done..done + take].fill(0);
                }
            }
            done += take;
        }
        Ok(done)
    }

    /// An extended attribute: embedded, or a data stream (id, size).
    fn xattr(&self, id: u64, name: &str) -> io::Result<Option<Result<Vec<u8>, (u64, u64)>>> {
        let mut out = None;
        self.scan(id, T_XATTR, |k, v| {
            if out.is_some() || k.len() < 10 || v.len() < 4 {
                return;
            }
            let n = le16(k, 8) as usize;
            let kn = k.get(10..10 + n).unwrap_or_default();
            let kn = kn.strip_suffix(&[0]).unwrap_or(kn);
            if kn != name.as_bytes() {
                return;
            }
            let flags = le16(v, 0);
            let len = le16(v, 2) as usize;
            let data = v.get(4..4 + len).unwrap_or_default();
            out = Some(if flags & 1 != 0 && data.len() >= 16 { Err((le64(data, 0), le64(data, 8))) } else { Ok(data.to_vec()) });
        })?;
        Ok(out)
    }

    fn xattr_bytes(&self, id: u64, name: &str) -> io::Result<Option<Vec<u8>>> {
        Ok(match self.xattr(id, name)? {
            None => None,
            Some(Ok(v)) => Some(v),
            Some(Err((s, size))) => {
                let mut v = vec![0u8; size as usize];
                let n = self.read_stream(s, size, 0, &mut v)?;
                v.truncate(n);
                Some(v)
            }
        })
    }

    fn compressed(&self, id: u64) -> io::Result<Arc<Decmpfs>> {
        if let Some(c) = self.compressed.lock().unwrap().get(&id) {
            return Ok(c);
        }
        let attr = self.xattr_bytes(id, "com.apple.decmpfs")?.ok_or_else(|| bad("APFS: compressed file without its header"))?;
        let fork = match self.xattr(id, "com.apple.ResourceFork")? {
            Some(Err(s)) => Some(s),
            _ => None,
        };
        let rsrc = |off: u64, buf: &mut [u8]| -> io::Result<()> {
            let (s, size) = fork.ok_or_else(|| bad("APFS: compressed file without its resource fork"))?;
            if self.read_stream(s, size, off, buf)? != buf.len() {
                return Err(bad("APFS: compressed data past the end of the resource fork"));
            }
            Ok(())
        };
        let c = Arc::new(Decmpfs::new(attr, &rsrc)?);
        self.compressed.lock().unwrap().put(id, c.clone());
        Ok(c)
    }
}

fn kind(mode: u16) -> Kind {
    match mode & 0o170000 {
        0o040000 => Kind::Dir,
        0o100000 => Kind::File,
        0o120000 => Kind::Symlink,
        _ => Kind::Other,
    }
}

impl Volume for Apfs {
    fn label(&self) -> String {
        self.label.clone()
    }
    fn fs(&self) -> &'static str {
        "APFS"
    }
    fn root(&self) -> u64 {
        ROOT
    }
    fn case_insensitive(&self) -> bool {
        self.insensitive
    }

    fn meta(&self, id: u64) -> io::Result<Meta> {
        let i = self.inode(id)?;
        let k = kind(i.mode);
        let c = if k == Kind::File && i.flags & UF_COMPRESSED != 0 { self.compressed(id).ok() } else { None };
        let size = match (&c, k) {
            (_, Kind::Dir) => 0,
            (_, Kind::Symlink) => self.readlink(id).map(|s| s.len() as u64).unwrap_or(0),
            (Some(c), _) => c.size,
            _ => i.size,
        };
        Ok(Meta {
            id,
            kind: k,
            size,
            perm: i.mode & 0o7777,
            uid: i.uid,
            gid: i.gid,
            nlink: if k == Kind::Dir { 2 } else { i.nlink.max(1) },
            mtime: i.times[0],
            ctime: i.times[1],
            atime: i.times[2],
            btime: i.times[3],
            compressed: c.map(|c| c.kind),
        })
    }

    fn list(&self, dir: u64) -> io::Result<Vec<Entry>> {
        if let Some(l) = self.lists.lock().unwrap().get(&dir) {
            return Ok((*l).clone());
        }
        let mut out = Vec::new();
        let hashed = self.hashed;
        self.scan(dir, T_DIR, |k, v| {
            let (name, ok) = if hashed {
                let n = (le32(k, 8) & 0x3FF) as usize;
                (k.get(12..12 + n), true)
            } else {
                let n = le16(k, 8) as usize;
                (k.get(10..10 + n), true)
            };
            let Some(name) = name.filter(|_| ok && v.len() >= 18) else { return };
            let name = name.strip_suffix(&[0]).unwrap_or(name);
            let t = match le16(v, 16) & 0xF {
                4 => Kind::Dir,
                8 => Kind::File,
                10 => Kind::Symlink,
                _ => Kind::Other,
            };
            out.push(Entry { name: String::from_utf8_lossy(name).into_owned(), id: le64(v, 0), kind: t });
        })?;
        out.sort_by(|a, b| a.name.cmp(&b.name));
        self.lists.lock().unwrap().put(dir, Arc::new(out.clone()));
        Ok(out)
    }

    fn read(&self, id: u64, off: u64, buf: &mut [u8]) -> io::Result<usize> {
        let i = self.inode(id)?;
        if i.flags & UF_COMPRESSED != 0 {
            if let Ok(c) = self.compressed(id) {
                let fork = match self.xattr(id, "com.apple.ResourceFork")? {
                    Some(Err(s)) => Some(s),
                    _ => None,
                };
                let rsrc = |o: u64, b: &mut [u8]| -> io::Result<()> {
                    let (s, size) = fork.ok_or_else(|| bad("APFS: compressed file without its resource fork"))?;
                    if self.read_stream(s, size, o, b)? != b.len() {
                        return Err(bad("APFS: compressed data past the end of the resource fork"));
                    }
                    Ok(())
                };
                return c.read(off, buf, &rsrc);
            }
        }
        self.read_stream(i.dstream, i.size, off, buf)
    }

    fn xattr_names(&self, id: u64) -> io::Result<Vec<String>> {
        let compressed = self.inode(id)?.flags & UF_COMPRESSED != 0;
        let mut out = Vec::new();
        self.scan(id, T_XATTR, |k, _| {
            if k.len() < 10 {
                return;
            }
            let n = le16(k, 8) as usize;
            let raw = k.get(10..10 + n).unwrap_or_default();
            let name = String::from_utf8_lossy(raw.strip_suffix(&[0]).unwrap_or(raw)).into_owned();
            let internal = name == "com.apple.fs.symlink" || name == "com.apple.decmpfs" || (compressed && name == "com.apple.ResourceFork");
            if !internal {
                out.push(name);
            }
        })?;
        Ok(out)
    }

    fn xattr(&self, id: u64, name: &str) -> io::Result<Option<Vec<u8>>> {
        if name == "com.apple.fs.symlink" || name == "com.apple.decmpfs" {
            return Ok(None);
        }
        self.xattr_bytes(id, name)
    }

    fn readlink(&self, id: u64) -> io::Result<String> {
        let v = self.xattr_bytes(id, "com.apple.fs.symlink")?.ok_or_else(|| bad("APFS: link without a target"))?;
        let v = v.strip_suffix(&[0]).unwrap_or(&v);
        Ok(String::from_utf8_lossy(v).into_owned())
    }
}

impl Apfs {
    /// The folder holding `id` (for "..").
    pub fn parent(&self, id: u64) -> io::Result<u64> {
        Ok(self.inode(id)?.parent)
    }
}
