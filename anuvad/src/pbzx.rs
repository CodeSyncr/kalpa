//! pbzx: Apple's chunked XZ stream, used for the payloads of its own
//! packages and for Xcode's `.xip` ("Content"). Read as a stream, one chunk
//! (usually 16 MiB) at a time, so a 10 GB Xcode never has to fit in memory.

use crate::dev::bad;
use std::io::{self, Read};

pub struct Pbzx<R: Read> {
    src: R,
    more: bool,
    buf: Vec<u8>,
    pos: usize,
}

impl<R: Read> Pbzx<R> {
    pub fn new(mut src: R) -> io::Result<Pbzx<R>> {
        let mut h = [0u8; 12];
        src.read_exact(&mut h)?;
        if &h[0..4] != b"pbzx" {
            return Err(bad("not a pbzx stream"));
        }
        let flags = u64::from_be_bytes(h[4..12].try_into().unwrap());
        Ok(Pbzx { src, more: flags & 1 << 24 != 0, buf: Vec::new(), pos: 0 })
    }

    fn next_chunk(&mut self) -> io::Result<bool> {
        if !self.more {
            return Ok(false);
        }
        let mut h = [0u8; 16];
        match self.src.read_exact(&mut h) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(false),
            Err(e) => return Err(e),
        }
        let flags = u64::from_be_bytes(h[0..8].try_into().unwrap());
        let len = u64::from_be_bytes(h[8..16].try_into().unwrap());
        if len > 1 << 30 {
            return Err(bad("pbzx: chunk too large"));
        }
        self.more = flags & 1 << 24 != 0;
        let mut data = vec![0u8; len as usize];
        self.src.read_exact(&mut data)?;
        self.buf.clear();
        self.pos = 0;
        if data.starts_with(&[0xFD, b'7', b'z', b'X', b'Z', 0]) {
            lzma_rs::xz_decompress(&mut &data[..], &mut self.buf).map_err(|e| bad(format!("pbzx: XZ: {e:?}")))?;
        } else {
            self.buf = data;
        }
        Ok(true)
    }
}

impl<R: Read> Read for Pbzx<R> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        while self.pos >= self.buf.len() {
            if !self.next_chunk()? {
                return Ok(0);
            }
        }
        let n = out.len().min(self.buf.len() - self.pos);
        out[..n].copy_from_slice(&self.buf[self.pos..self.pos + n]);
        self.pos += n;
        Ok(n)
    }
}

/// Wraps a payload in whatever decoder its first bytes call for: gzip,
/// bzip2, pbzx, XZ, or none (a bare cpio archive).
pub fn payload(mut r: Box<dyn Read + Send>) -> io::Result<Box<dyn Read + Send>> {
    let mut head = [0u8; 6];
    let mut n = 0;
    while n < head.len() {
        let k = r.read(&mut head[n..])?;
        if k == 0 {
            break;
        }
        n += k;
    }
    let chained: Box<dyn Read + Send> = Box::new(io::Cursor::new(head[..n].to_vec()).chain(r));
    Ok(match &head[..n.min(6)] {
        [0x1F, 0x8B, ..] => Box::new(flate2::read::MultiGzDecoder::new(chained)),
        [b'B', b'Z', b'h', ..] => Box::new(bzip2::read::MultiBzDecoder::new(chained)),
        [b'p', b'b', b'z', b'x', ..] => Box::new(Pbzx::new(chained)?),
        [0xFD, b'7', b'z', b'X', b'Z', 0] => {
            // Whole-stream XZ: rare in payloads, decoded at once.
            let mut all = Vec::new();
            let mut c = chained;
            c.read_to_end(&mut all)?;
            let mut out = Vec::new();
            lzma_rs::xz_decompress(&mut &all[..], &mut out).map_err(|e| bad(format!("XZ: {e:?}")))?;
            Box::new(io::Cursor::new(out))
        }
        _ => chained,
    })
}
