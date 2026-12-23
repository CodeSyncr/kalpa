//! UDIF, the format of `.dmg` files: a run of compressed chunks, then an XML
//! property list ("blkx" tables) saying which sectors each chunk holds, then
//! a 512-byte `koly` trailer pointing at both.
//!
//! The result is a [`Device`]: the disk inside, decompressed on demand.

use crate::compress;
use crate::dev::{bad, be32, be64, eof, Dev, Device, Lru};
use std::io;
use std::sync::Mutex;

const SECTOR: u64 = 512;

/// What a chunk holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Zero,
    Raw,
    Ignore,
    Adc,
    Zlib,
    Bzip2,
    Lzfse,
    Lzma,
}

impl Kind {
    fn from(t: u32) -> Option<Option<Kind>> {
        Some(Some(match t {
            0x0000_0000 => Kind::Zero,
            0x0000_0001 => Kind::Raw,
            0x0000_0002 => Kind::Ignore,
            0x8000_0004 => Kind::Adc,
            0x8000_0005 => Kind::Zlib,
            0x8000_0006 => Kind::Bzip2,
            0x8000_0007 => Kind::Lzfse,
            0x8000_0008 => Kind::Lzma,
            // Comments and the end marker hold no sectors.
            0x7FFF_FFFE | 0xFFFF_FFFF => return Some(None),
            _ => return None,
        }))
    }
    pub fn name(self) -> &'static str {
        match self {
            Kind::Zero => "zero",
            Kind::Raw => "raw",
            Kind::Ignore => "ignored",
            Kind::Adc => "ADC",
            Kind::Zlib => "zlib",
            Kind::Bzip2 => "bzip2",
            Kind::Lzfse => "LZFSE",
            Kind::Lzma => "LZMA",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Chunk {
    pub kind: Kind,
    /// Where it goes on the disk, in bytes.
    pub start: u64,
    pub len: u64,
    /// Where its data is in the image file.
    pub src: u64,
    pub src_len: u64,
}

/// One "blkx" entry: usually a partition, or a piece of the partition map.
#[derive(Clone, Debug)]
pub struct Part {
    pub name: String,
    pub start: u64,
    pub len: u64,
}

pub struct Udif {
    file: Dev,
    pub chunks: Vec<Chunk>,
    pub parts: Vec<Part>,
    size: u64,
    cache: Mutex<Lru<usize, std::sync::Arc<Vec<u8>>>>,
}

/// Whether the file ends in a UDIF trailer.
pub fn is_udif(file: &dyn Device) -> bool {
    let n = file.size();
    if n < 512 {
        return false;
    }
    let mut m = [0u8; 4];
    file.read_at(n - 512, &mut m).is_ok() && &m == b"koly"
}

/// Encrypted images start with this; Anuvad doesn't open them.
pub fn is_encrypted(file: &dyn Device) -> bool {
    let mut m = [0u8; 8];
    file.read_at(0, &mut m).is_ok() && &m == b"encrcdsa"
}

impl Udif {
    pub fn open(file: Dev) -> io::Result<Udif> {
        let n = file.size();
        if !is_udif(&*file) {
            return Err(bad("not a UDIF disk image (no koly trailer)"));
        }
        let mut k = vec![0u8; 512];
        file.read_at(n - 512, &mut k)?;
        let data_fork = be64(&k, 24);
        let xml_off = be64(&k, 216);
        let xml_len = be64(&k, 224);
        if xml_len == 0 || xml_off + xml_len > n {
            return Err(bad("the image has no XML block table (an old resource-fork-only image)"));
        }
        let mut xml = vec![0u8; xml_len as usize];
        file.read_at(xml_off, &mut xml)?;
        let pl = plist::Value::from_reader_xml(&xml[..]).map_err(|e| bad(format!("block table: {e}")))?;
        let blkx = pl
            .as_dictionary()
            .and_then(|d| d.get("resource-fork"))
            .and_then(|r| r.as_dictionary())
            .and_then(|r| r.get("blkx"))
            .and_then(|b| b.as_array())
            .ok_or_else(|| bad("block table has no blkx"))?;

        let mut chunks = Vec::new();
        let mut parts = Vec::new();
        for e in blkx {
            let Some(d) = e.as_dictionary() else { continue };
            let name = d.get("CFName").or_else(|| d.get("Name")).and_then(|v| v.as_string()).unwrap_or("").to_string();
            let Some(m) = d.get("Data").and_then(|v| v.as_data()) else { continue };
            if m.len() < 204 || &m[0..4] != b"mish" {
                return Err(bad("a blkx table isn't a mish block"));
            }
            let first = be64(m, 8);
            let count = be64(m, 16);
            let data_off = be64(m, 24);
            let n_chunks = be32(m, 200) as usize;
            parts.push(Part { name, start: first * SECTOR, len: count * SECTOR });
            for i in 0..n_chunks {
                let c = 204 + i * 40;
                let Some(row) = m.get(c..c + 40) else { return Err(bad("blkx table ends early")) };
                let t = be32(row, 0);
                let Some(kind) = Kind::from(t) else {
                    return Err(bad(format!("unknown chunk type {t:#010x}")));
                };
                let Some(kind) = kind else { continue };
                let len = be64(row, 16) * SECTOR;
                if len == 0 {
                    continue;
                }
                chunks.push(Chunk {
                    kind,
                    start: (first + be64(row, 8)) * SECTOR,
                    len,
                    src: data_fork + data_off + be64(row, 24),
                    src_len: be64(row, 32),
                });
            }
        }
        chunks.sort_by_key(|c| c.start);
        let size = chunks.iter().map(|c| c.start + c.len).max().unwrap_or(0).max(be64(&k, 492) * SECTOR);
        Ok(Udif { file, chunks, parts, size, cache: Mutex::new(Lru::new(48)) })
    }

    fn chunk(&self, i: usize) -> io::Result<std::sync::Arc<Vec<u8>>> {
        if let Some(c) = self.cache.lock().unwrap().get(&i) {
            return Ok(c);
        }
        let c = &self.chunks[i];
        let n = c.len as usize;
        let data = match c.kind {
            Kind::Zero | Kind::Ignore => vec![0; n],
            _ => {
                let mut src = vec![0u8; c.src_len as usize];
                self.file.read_at(c.src, &mut src)?;
                match c.kind {
                    Kind::Raw => src,
                    Kind::Adc => compress::adc(&src, n)?,
                    Kind::Zlib => compress::zlib(&src, n)?,
                    Kind::Bzip2 => compress::bzip2(&src, n)?,
                    Kind::Lzfse => compress::lzfse(&src, n)?,
                    Kind::Lzma => compress::lzma(&src, n)?,
                    Kind::Zero | Kind::Ignore => unreachable!(),
                }
            }
        };
        let mut data = data;
        data.resize(n, 0);
        let data = std::sync::Arc::new(data);
        self.cache.lock().unwrap().put(i, data.clone());
        Ok(data)
    }
}

impl Device for Udif {
    fn size(&self) -> u64 {
        self.size
    }
    fn read_at(&self, mut off: u64, mut buf: &mut [u8]) -> io::Result<()> {
        if off + buf.len() as u64 > self.size {
            return Err(eof());
        }
        while !buf.is_empty() {
            // The chunk holding `off`, or a gap (zeros) before the next one.
            let i = self.chunks.partition_point(|c| c.start + c.len <= off);
            let (n, data) = match self.chunks.get(i) {
                Some(c) if c.start <= off => {
                    let within = (off - c.start) as usize;
                    let n = buf.len().min(c.len as usize - within);
                    (n, Some((self.chunk(i)?, within)))
                }
                Some(c) => ((c.start - off).min(buf.len() as u64) as usize, None),
                None => (buf.len(), None),
            };
            match data {
                Some((d, within)) => buf[..n].copy_from_slice(&d[within..within + n]),
                None => buf[..n].fill(0),
            }
            off += n as u64;
            buf = &mut buf[n..];
        }
        Ok(())
    }
}
