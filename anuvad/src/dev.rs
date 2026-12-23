//! Block devices: anything a file system can be read from. A disk image's
//! contents, a partition of it, or a plain file.

use std::fs::File;
use std::io;
use std::sync::Arc;

/// Random-access, read-only bytes. Implementations are shared between
/// threads (the FUSE mount reads from several at once).
pub trait Device: Send + Sync {
    fn size(&self) -> u64;
    /// Fills `buf` from `off`. Reading past the end is an error.
    fn read_at(&self, off: u64, buf: &mut [u8]) -> io::Result<()>;
}

pub type Dev = Arc<dyn Device>;

pub fn read_vec(d: &dyn Device, off: u64, len: usize) -> io::Result<Vec<u8>> {
    let mut v = vec![0; len];
    d.read_at(off, &mut v)?;
    Ok(v)
}

pub fn eof() -> io::Error {
    io::Error::new(io::ErrorKind::UnexpectedEof, "read past the end of the device")
}

pub fn bad(what: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, what.into())
}

/// A file on disk.
pub struct FileDev {
    file: File,
    size: u64,
}

impl FileDev {
    pub fn open(path: &std::path::Path) -> io::Result<FileDev> {
        let file = File::open(path)?;
        let size = file.metadata()?.len();
        Ok(FileDev { file, size })
    }
}

impl Device for FileDev {
    fn size(&self) -> u64 {
        self.size
    }
    fn read_at(&self, off: u64, buf: &mut [u8]) -> io::Result<()> {
        if off.checked_add(buf.len() as u64).is_none_or(|end| end > self.size) {
            return Err(eof());
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::FileExt;
            self.file.read_exact_at(buf, off)
        }
        #[cfg(not(unix))]
        {
            compile_error!("anuvad reads files with positioned reads (unix only)");
        }
    }
}

/// Part of another device: a partition.
pub struct Slice {
    pub inner: Dev,
    pub start: u64,
    pub len: u64,
}

impl Device for Slice {
    fn size(&self) -> u64 {
        self.len
    }
    fn read_at(&self, off: u64, buf: &mut [u8]) -> io::Result<()> {
        if off.checked_add(buf.len() as u64).is_none_or(|end| end > self.len) {
            return Err(eof());
        }
        self.inner.read_at(self.start + off, buf)
    }
}

/// Bytes in memory.
pub struct Mem(pub Vec<u8>);

impl Device for Mem {
    fn size(&self) -> u64 {
        self.0.len() as u64
    }
    fn read_at(&self, off: u64, buf: &mut [u8]) -> io::Result<()> {
        let s = off as usize;
        let src = self.0.get(s..s + buf.len()).ok_or_else(eof)?;
        buf.copy_from_slice(src);
        Ok(())
    }
}

// Byte helpers. Apple's on-disk formats are big-endian (UDIF, HFS+, xar,
// Mach-O fat headers) or little-endian (APFS, Mach-O itself).

pub fn be16(b: &[u8], o: usize) -> u16 {
    u16::from_be_bytes([b[o], b[o + 1]])
}
pub fn be32(b: &[u8], o: usize) -> u32 {
    u32::from_be_bytes(b[o..o + 4].try_into().unwrap())
}
pub fn be64(b: &[u8], o: usize) -> u64 {
    u64::from_be_bytes(b[o..o + 8].try_into().unwrap())
}
pub fn le16(b: &[u8], o: usize) -> u16 {
    u16::from_le_bytes([b[o], b[o + 1]])
}
pub fn le32(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes(b[o..o + 4].try_into().unwrap())
}
pub fn le64(b: &[u8], o: usize) -> u64 {
    u64::from_le_bytes(b[o..o + 8].try_into().unwrap())
}

/// A small least-recently-used cache, for decompressed chunks and B-tree
/// nodes.
pub struct Lru<K, V> {
    cap: usize,
    tick: u64,
    map: std::collections::HashMap<K, (u64, V)>,
}

impl<K: std::hash::Hash + Eq + Clone, V: Clone> Lru<K, V> {
    pub fn new(cap: usize) -> Self {
        Lru { cap, tick: 0, map: Default::default() }
    }
    pub fn get(&mut self, k: &K) -> Option<V> {
        self.tick += 1;
        let t = self.tick;
        self.map.get_mut(k).map(|e| {
            e.0 = t;
            e.1.clone()
        })
    }
    pub fn put(&mut self, k: K, v: V) {
        if self.map.len() >= self.cap {
            if let Some(old) = self.map.iter().min_by_key(|(_, e)| e.0).map(|(k, _)| k.clone()) {
                self.map.remove(&old);
            }
        }
        self.tick += 1;
        self.map.insert(k, (self.tick, v));
    }
}
