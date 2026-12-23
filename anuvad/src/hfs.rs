//! HFS+ and HFSX (Mac OS Extended), read-only: the file system of older
//! disk images and of most images made for compatibility (Apple TN1150).

use crate::dev::{bad, be16, be32, be64, Dev, Lru};
use crate::vfs::{Decmpfs, Entry, Kind, Meta, Volume, UF_COMPRESSED};
use std::collections::HashMap;
use std::io;
use std::sync::{Arc, Mutex};

/// Seconds between 1904 (HFS) and 1970 (Unix).
const EPOCH: i64 = 2_082_844_800;
const ROOT: u32 = 2;

#[derive(Clone, Default)]
struct Fork {
    size: u64,
    blocks: u32,
    extents: Vec<(u32, u32)>,
}

fn fork(b: &[u8], o: usize) -> Fork {
    let extents = (0..8).map(|i| (be32(b, o + 16 + i * 8), be32(b, o + 20 + i * 8))).filter(|e| e.1 > 0).collect();
    Fork { size: be64(b, o), blocks: be32(b, o + 12), extents }
}

#[derive(Clone)]
struct Rec {
    id: u32,
    dir: bool,
    mode: u16,
    uid: u32,
    gid: u32,
    flags: u8,
    special: u32,
    nlink: u32,
    created: u32,
    modified: u32,
    changed: u32,
    accessed: u32,
    file_type: u32,
    creator: u32,
    /// Finder information: the record's userInfo and finderInfo, 32 bytes.
    finder: [u8; 32],
    data: Fork,
    rsrc: Fork,
}

impl Rec {
    fn parse(d: &[u8]) -> Option<Rec> {
        let t = be16(d, 0);
        let dir = match t {
            1 if d.len() >= 88 => true,
            2 if d.len() >= 248 => false,
            _ => return None,
        };
        Some(Rec {
            id: be32(d, 8),
            dir,
            created: be32(d, 12),
            modified: be32(d, 16),
            changed: be32(d, 20),
            accessed: be32(d, 24),
            uid: be32(d, 32),
            gid: be32(d, 36),
            flags: d[41],
            mode: be16(d, 42),
            special: be32(d, 44),
            nlink: if dir { 2 } else { be32(d, 44).max(1) },
            file_type: be32(d, 48),
            creator: be32(d, 52),
            finder: {
                // As macOS reports it: without the extended info's document
                // id, date added and write counter, which are bookkeeping.
                let mut f: [u8; 32] = d[48..80].try_into().unwrap();
                f[16..24].fill(0);
                f[28..32].fill(0);
                f
            },
            data: if dir { Fork::default() } else { fork(d, 88) },
            rsrc: if dir { Fork::default() } else { fork(d, 168) },
        })
    }
    fn kind(&self) -> Kind {
        match self.mode & 0o170000 {
            0o040000 => Kind::Dir,
            0o120000 => Kind::Symlink,
            0o100000 => Kind::File,
            0 if self.dir => Kind::Dir,
            0 if self.file_type == u32::from_be_bytes(*b"slnk") && self.creator == u32::from_be_bytes(*b"rhap") => Kind::Symlink,
            0 => Kind::File,
            _ => Kind::Other,
        }
    }
    fn hard_link(&self) -> Option<u32> {
        (!self.dir && self.file_type == u32::from_be_bytes(*b"hlnk") && self.creator == u32::from_be_bytes(*b"hfs+")).then_some(self.special)
    }
}

/// A B-tree file (catalog, extents overflow, attributes).
struct Tree {
    fork: Fork,
    file_id: u32,
    node_size: u64,
    root: u32,
    variable_index_keys: bool,
    max_key: usize,
}

pub struct Hfs {
    dev: Dev,
    bs: u64,
    label: String,
    case_sensitive: bool,
    catalog: Tree,
    extents: Tree,
    attributes: Option<Tree>,
    nodes: Mutex<Lru<(u32, u32), Arc<Vec<u8>>>>,
    recs: Mutex<HashMap<u32, Rec>>,
    lists: Mutex<Lru<u32, Arc<Vec<Entry>>>>,
    private: Mutex<Option<Option<u32>>>,
    compressed: Mutex<Lru<u32, Arc<Decmpfs>>>,
}

fn utf16be(b: &[u8], o: usize) -> String {
    let n = be16(b, o) as usize;
    let units: Vec<u16> = (0..n).map(|i| be16(b, o + 2 + i * 2)).collect();
    // On disk, "/" stands for what POSIX calls ":", and the other way round.
    String::from_utf16_lossy(&units).replace('/', ":")
}

impl Hfs {
    pub fn open(dev: Dev) -> io::Result<Hfs> {
        let mut vh = vec![0u8; 512];
        dev.read_at(1024, &mut vh)?;
        let sig = &vh[0..2];
        if sig != b"H+" && sig != b"HX" {
            return Err(bad("not HFS+"));
        }
        let bs = be32(&vh, 40) as u64;
        if bs < 512 || !bs.is_power_of_two() {
            return Err(bad("HFS+: bad block size"));
        }
        let mut h = Hfs {
            dev,
            bs,
            label: String::new(),
            case_sensitive: false,
            catalog: Tree { fork: fork(&vh, 272), file_id: 4, node_size: 0, root: 0, variable_index_keys: true, max_key: 516 },
            extents: Tree { fork: fork(&vh, 192), file_id: 3, node_size: 0, root: 0, variable_index_keys: false, max_key: 10 },
            attributes: None,
            nodes: Mutex::new(Lru::new(256)),
            recs: Mutex::new(HashMap::new()),
            lists: Mutex::new(Lru::new(64)),
            private: Mutex::new(None),
            compressed: Mutex::new(Lru::new(64)),
        };
        h.init_tree(true)?;
        h.init_tree(false)?;
        let attr = fork(&vh, 352);
        if attr.size > 0 {
            let mut t = Tree { fork: attr, file_id: 8, node_size: 0, root: 0, variable_index_keys: true, max_key: 266 };
            h.header(&mut t)?;
            h.attributes = Some(t);
        }
        // The root folder's thread record carries the volume's name.
        let thread = h.thread(ROOT)?.ok_or_else(|| bad("HFS+: the root folder is missing"))?;
        h.label = thread.1;
        Ok(h)
    }

    fn init_tree(&mut self, catalog: bool) -> io::Result<()> {
        let mut t = std::mem::replace(if catalog { &mut self.catalog } else { &mut self.extents }, Tree { fork: Fork::default(), file_id: 0, node_size: 0, root: 0, variable_index_keys: false, max_key: 0 });
        self.header(&mut t)?;
        if catalog {
            self.catalog = t;
        } else {
            self.extents = t;
        }
        Ok(())
    }

    fn header(&mut self, t: &mut Tree) -> io::Result<()> {
        let mut n = vec![0u8; 512];
        self.read_fork(&t.fork, 0, &mut n)?;
        t.root = be32(&n, 16);
        t.node_size = be16(&n, 32) as u64;
        t.max_key = be16(&n, 34) as usize;
        t.variable_index_keys = be32(&n, 52) & 4 != 0;
        if t.file_id == 4 && n[51] == 0xBC {
            self.case_sensitive = true;
        }
        if t.node_size < 512 {
            return Err(bad("HFS+: bad B-tree node size"));
        }
        Ok(())
    }

    fn read_extents(&self, extents: &[(u32, u32)], size: u64, mut off: u64, mut buf: &mut [u8]) -> io::Result<usize> {
        if off >= size {
            return Ok(0);
        }
        let want = buf.len().min((size - off) as usize);
        buf = &mut buf[..want];
        let mut done = 0;
        let mut base = 0u64;
        for &(start, count) in extents {
            let len = count as u64 * self.bs;
            if off < base + len && !buf.is_empty() {
                let within = off - base;
                let n = (len - within).min(buf.len() as u64) as usize;
                self.dev.read_at(start as u64 * self.bs + within, &mut buf[..n])?;
                buf = &mut buf[n..];
                off += n as u64;
                done += n;
            }
            base += len;
        }
        Ok(done)
    }

    fn all_extents(&self, f: &Fork, file_id: u32, rsrc: bool) -> io::Result<Vec<(u32, u32)>> {
        let mut ex = f.extents.clone();
        let have: u32 = ex.iter().map(|e| e.1).sum();
        if have < f.blocks && file_id != 3 {
            let t = (file_id as u64) << 8 | if rsrc { 0xFF } else { 0 };
            let mut more: Vec<(u32, Vec<(u32, u32)>)> = Vec::new();
            self.scan(&self.extents, t, |k| (be32(k, 4) as u64) << 8 | k[2] as u64, |k, d| {
                let list = (0..8).map(|i| (be32(d, i * 8), be32(d, 4 + i * 8))).filter(|e| e.1 > 0).collect();
                more.push((be32(k, 8), list));
            })?;
            more.sort_by_key(|m| m.0);
            for (_, l) in more {
                ex.extend(l);
            }
        }
        Ok(ex)
    }

    fn read_fork(&self, f: &Fork, off: u64, buf: &mut [u8]) -> io::Result<usize> {
        self.read_extents(&f.extents, f.size, off, buf)
    }

    fn node(&self, t: &Tree, n: u32) -> io::Result<Arc<Vec<u8>>> {
        if let Some(v) = self.nodes.lock().unwrap().get(&(t.file_id, n)) {
            return Ok(v);
        }
        let mut b = vec![0u8; t.node_size as usize];
        let off = n as u64 * t.node_size;
        let got = if t.file_id == 3 || t.fork.extents.iter().map(|e| e.1).sum::<u32>() >= t.fork.blocks {
            self.read_fork(&t.fork, off, &mut b)?
        } else {
            let ex = self.all_extents(&t.fork, t.file_id, false)?;
            self.read_extents(&ex, t.fork.size, off, &mut b)?
        };
        if got != b.len() {
            return Err(bad("HFS+: B-tree node past the end of its file"));
        }
        let b = Arc::new(b);
        self.nodes.lock().unwrap().put((t.file_id, n), b.clone());
        Ok(b)
    }

    /// Calls `f(key, data)` for every leaf record whose key prefix (`prefix`)
    /// equals `target`, in order. Keys sort by their prefix first, so this
    /// finds them without comparing names.
    fn scan(&self, t: &Tree, target: u64, prefix: impl Fn(&[u8]) -> u64, mut f: impl FnMut(&[u8], &[u8])) -> io::Result<()> {
        if t.root == 0 {
            return Ok(());
        }
        let ns = t.node_size as usize;
        let rec = |node: &[u8], i: usize| -> (usize, usize) {
            let s = be16(node, ns - 2 * (i + 1)) as usize;
            let e = be16(node, ns - 2 * (i + 2)) as usize;
            (s, e)
        };
        let mut n = t.root;
        let mut depth = 0;
        loop {
            let node = self.node(t, n)?;
            let kind = node[8] as i8;
            let count = be16(&node, 10) as usize;
            if kind == -1 {
                break;
            }
            if kind != 0 || count == 0 || depth > 16 {
                return Err(bad("HFS+: bad index node"));
            }
            let mut pick = 0;
            for i in 0..count {
                let (s, _) = rec(&node, i);
                if prefix(&node[s..]) < target {
                    pick = i;
                } else {
                    break;
                }
            }
            let (s, _) = rec(&node, pick);
            let klen = if t.variable_index_keys { be16(&node, s) as usize } else { t.max_key };
            n = be32(&node, s + 2 + klen);
            depth += 1;
        }
        let mut guard = 0;
        while n != 0 && guard < 1_000_000 {
            guard += 1;
            let node = self.node(t, n)?;
            let count = be16(&node, 10) as usize;
            for i in 0..count {
                let (s, e) = rec(&node, i);
                if e <= s || e > ns {
                    continue;
                }
                let r = &node[s..e];
                let p = prefix(r);
                if p > target {
                    return Ok(());
                }
                if p == target {
                    let klen = be16(r, 0) as usize;
                    let d = 2 + klen + (klen & 1);
                    if d <= r.len() {
                        f(r, &r[d..]);
                    }
                }
            }
            n = be32(&node, 0);
        }
        Ok(())
    }

    /// The thread record of `id`: its parent and name.
    fn thread(&self, id: u32) -> io::Result<Option<(u32, String)>> {
        let mut out = None;
        self.scan(&self.catalog, id as u64, |k| be32(k, 2) as u64, |k, d| {
            if out.is_none() && be16(k, 6) == 0 && matches!(be16(d, 0), 3 | 4) {
                out = Some((be32(d, 4), utf16be(d, 8)));
            }
        })?;
        Ok(out)
    }

    fn children(&self, dir: u32) -> io::Result<Vec<(String, Rec)>> {
        let mut out = Vec::new();
        self.scan(&self.catalog, dir as u64, |k| be32(k, 2) as u64, |k, d| {
            if let Some(r) = Rec::parse(d) {
                out.push((utf16be(k, 6), r));
            }
        })?;
        let mut recs = self.recs.lock().unwrap();
        for (_, r) in &out {
            recs.insert(r.id, r.clone());
        }
        Ok(out)
    }

    fn rec(&self, id: u32) -> io::Result<Rec> {
        if let Some(r) = self.recs.lock().unwrap().get(&id) {
            return Ok(r.clone());
        }
        if id == ROOT || id == 1 {
            // The root's record sits under its parent, folder 1.
            self.children(1)?;
        } else if let Some((parent, _)) = self.thread(id)? {
            self.children(parent)?;
        }
        self.recs.lock().unwrap().get(&id).cloned().ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, format!("HFS+: no record {id}")))
    }

    /// Where hard-linked files keep their data.
    fn private_dir(&self) -> io::Result<Option<u32>> {
        if let Some(p) = *self.private.lock().unwrap() {
            return Ok(p);
        }
        let p = self.children(ROOT)?.into_iter().find(|(n, _)| n == "\0\0\0\0HFS+ Private Data").map(|(_, r)| r.id);
        *self.private.lock().unwrap() = Some(p);
        Ok(p)
    }

    fn data_extents(&self, r: &Rec, rsrc: bool) -> io::Result<Vec<(u32, u32)>> {
        self.all_extents(if rsrc { &r.rsrc } else { &r.data }, r.id, rsrc)
    }

    fn attr(&self, id: u32, name: &str) -> io::Result<Option<Vec<u8>>> {
        let Some(t) = &self.attributes else { return Ok(None) };
        let mut found: Option<Vec<u8>> = None;
        let mut fork_rec: Option<Fork> = None;
        self.scan(t, id as u64, |k| be32(k, 4) as u64, |k, d| {
            let n = be16(k, 12) as usize;
            let units: Vec<u16> = (0..n).map(|i| be16(k, 14 + i * 2)).collect();
            if String::from_utf16_lossy(&units) != name || found.is_some() {
                return;
            }
            match be32(d, 0) {
                0x10 => {
                    let size = be32(d, 12) as usize;
                    found = d.get(16..16 + size).map(|s| s.to_vec());
                }
                0x20 => fork_rec = Some(fork(d, 8)),
                _ => {}
            }
        })?;
        if found.is_none() {
            if let Some(f) = fork_rec {
                let mut v = vec![0u8; f.size as usize];
                let n = self.read_fork(&f, 0, &mut v)?;
                v.truncate(n);
                found = Some(v);
            }
        }
        Ok(found)
    }

    fn attr_names(&self, id: u32) -> io::Result<Vec<String>> {
        let Some(t) = &self.attributes else { return Ok(Vec::new()) };
        let mut out = Vec::new();
        self.scan(t, id as u64, |k| be32(k, 4) as u64, |k, d| {
            let n = be16(k, 12) as usize;
            let units: Vec<u16> = (0..n).map(|i| be16(k, 14 + i * 2)).collect();
            let name = String::from_utf16_lossy(&units);
            // Large attributes continue in extent records under the same name.
            if matches!(be32(d, 0), 0x10 | 0x20) && !out.contains(&name) {
                out.push(name);
            }
        })?;
        Ok(out)
    }

    fn compressed(&self, r: &Rec) -> io::Result<Arc<Decmpfs>> {
        if let Some(c) = self.compressed.lock().unwrap().get(&r.id) {
            return Ok(c);
        }
        let attr = self.attr(r.id, "com.apple.decmpfs")?.ok_or_else(|| bad("HFS+: compressed file without its header"))?;
        let ex = self.data_extents(r, true)?;
        let size = r.rsrc.size;
        let rsrc = |off: u64, buf: &mut [u8]| -> io::Result<()> {
            if self.read_extents(&ex, size, off, buf)? != buf.len() {
                return Err(bad("HFS+: compressed data past the end of the resource fork"));
            }
            Ok(())
        };
        let c = Arc::new(Decmpfs::new(attr, &rsrc)?);
        self.compressed.lock().unwrap().put(r.id, c.clone());
        Ok(c)
    }
}

fn unix(t: u32) -> i64 {
    if t == 0 {
        0
    } else {
        t as i64 - EPOCH
    }
}

impl Volume for Hfs {
    fn label(&self) -> String {
        self.label.clone()
    }
    fn fs(&self) -> &'static str {
        if self.case_sensitive {
            "HFSX"
        } else {
            "HFS+"
        }
    }
    fn root(&self) -> u64 {
        ROOT as u64
    }
    fn case_insensitive(&self) -> bool {
        !self.case_sensitive
    }

    fn meta(&self, id: u64) -> io::Result<Meta> {
        let r = self.rec(id as u32)?;
        let kind = r.kind();
        let c = if kind != Kind::Dir && r.flags as u32 & UF_COMPRESSED != 0 { self.compressed(&r).ok() } else { None };
        let size = match (&c, kind) {
            (_, Kind::Dir) => 0,
            (Some(c), _) => c.size,
            _ => r.data.size,
        };
        Ok(Meta {
            id,
            kind,
            size,
            perm: r.mode & 0o7777,
            uid: r.uid,
            gid: r.gid,
            nlink: r.nlink,
            mtime: unix(r.modified),
            ctime: unix(r.changed),
            atime: unix(r.accessed),
            btime: unix(r.created),
            compressed: c.map(|c| c.kind),
        })
    }

    fn list(&self, dir: u64) -> io::Result<Vec<Entry>> {
        if let Some(l) = self.lists.lock().unwrap().get(&(dir as u32)) {
            return Ok((*l).clone());
        }
        let kids = self.children(dir as u32)?;
        let private = if kids.iter().any(|(_, r)| r.hard_link().is_some()) { self.private_dir()? } else { None };
        let mut out = Vec::new();
        for (name, r) in kids {
            if dir as u32 == ROOT && (name.starts_with('\0') || name == ".HFS+ Private Directory Data\r" || name == ".journal" || name == ".journal_info_block") {
                continue;
            }
            let mut id = r.id;
            let mut kind = r.kind();
            if let (Some(n), Some(p)) = (r.hard_link(), private) {
                if let Some((_, inode)) = self.children(p)?.into_iter().find(|(nm, _)| *nm == format!("iNode{n}")) {
                    id = inode.id;
                    kind = inode.kind();
                }
            }
            out.push(Entry { name, id: id as u64, kind });
        }
        self.lists.lock().unwrap().put(dir as u32, Arc::new(out.clone()));
        Ok(out)
    }

    fn read(&self, id: u64, off: u64, buf: &mut [u8]) -> io::Result<usize> {
        let r = self.rec(id as u32)?;
        if r.flags as u32 & UF_COMPRESSED != 0 {
            if let Ok(c) = self.compressed(&r) {
                let ex = self.data_extents(&r, true)?;
                let size = r.rsrc.size;
                let rsrc = |o: u64, b: &mut [u8]| -> io::Result<()> {
                    if self.read_extents(&ex, size, o, b)? != b.len() {
                        return Err(bad("HFS+: compressed data past the end of the resource fork"));
                    }
                    Ok(())
                };
                return c.read(off, buf, &rsrc);
            }
        }
        let ex = self.data_extents(&r, false)?;
        self.read_extents(&ex, r.data.size, off, buf)
    }

    fn xattr_names(&self, id: u64) -> io::Result<Vec<String>> {
        let r = self.rec(id as u32)?;
        let mut out: Vec<String> = self.attr_names(r.id)?.into_iter().filter(|n| n != "com.apple.decmpfs").collect();
        let compressed = r.flags as u32 & UF_COMPRESSED != 0;
        if r.rsrc.size > 0 && !compressed && r.kind() == Kind::File {
            out.push("com.apple.ResourceFork".into());
        }
        if r.finder.iter().any(|&b| b != 0) && r.kind() != Kind::Symlink {
            out.push("com.apple.FinderInfo".into());
        }
        Ok(out)
    }

    fn xattr(&self, id: u64, name: &str) -> io::Result<Option<Vec<u8>>> {
        let r = self.rec(id as u32)?;
        match name {
            "com.apple.decmpfs" => Ok(None),
            "com.apple.FinderInfo" => Ok(r.finder.iter().any(|&b| b != 0).then(|| r.finder.to_vec())),
            "com.apple.ResourceFork" if r.rsrc.size > 0 && r.flags as u32 & UF_COMPRESSED == 0 => {
                let ex = self.data_extents(&r, true)?;
                let mut v = vec![0u8; r.rsrc.size as usize];
                let n = self.read_extents(&ex, r.rsrc.size, 0, &mut v)?;
                v.truncate(n);
                Ok(Some(v))
            }
            _ => self.attr(r.id, name),
        }
    }

    fn readlink(&self, id: u64) -> io::Result<String> {
        let r = self.rec(id as u32)?;
        let mut b = vec![0u8; r.data.size.min(4096) as usize];
        let n = self.read(id, 0, &mut b)?;
        b.truncate(n);
        Ok(String::from_utf8_lossy(&b).into_owned())
    }
}
