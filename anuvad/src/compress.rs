//! The compression schemes Apple's formats use: zlib, bzip2, LZFSE, LZVN,
//! LZMA/XZ, and Apple Data Compression (ADC, from classic Mac OS disk
//! images).

use crate::dev::bad;
use std::io::{self, Read};

pub fn zlib(src: &[u8], out_len: usize) -> io::Result<Vec<u8>> {
    let mut out = Vec::with_capacity(out_len);
    flate2::read::ZlibDecoder::new(src).read_to_end(&mut out)?;
    Ok(out)
}

pub fn gzip(src: &[u8]) -> io::Result<Vec<u8>> {
    let mut out = Vec::new();
    flate2::read::MultiGzDecoder::new(src).read_to_end(&mut out)?;
    Ok(out)
}

pub fn bzip2(src: &[u8], out_len: usize) -> io::Result<Vec<u8>> {
    let mut out = Vec::with_capacity(out_len);
    bzip2::read::MultiBzDecoder::new(src).read_to_end(&mut out)?;
    Ok(out)
}

/// An LZFSE stream (`bvx2`/`bvx1`/`bvxn`/`bvx-` blocks, ending in `bvx$`).
pub fn lzfse(src: &[u8], out_len: usize) -> io::Result<Vec<u8>> {
    let mut out = Vec::with_capacity(out_len);
    lzfse_rust::decode_bytes(src, &mut out).map_err(|e| bad(format!("LZFSE: {e:?}")))?;
    Ok(out)
}

/// Raw LZVN, as in compressed files' chunks: wrapped in an LZFSE `bvxn`
/// block so the LZFSE decoder reads it.
pub fn lzvn(src: &[u8], out_len: usize) -> io::Result<Vec<u8>> {
    let mut s = Vec::with_capacity(src.len() + 16);
    s.extend_from_slice(b"bvxn");
    s.extend_from_slice(&(out_len as u32).to_le_bytes());
    s.extend_from_slice(&(src.len() as u32).to_le_bytes());
    s.extend_from_slice(src);
    s.extend_from_slice(b"bvx$");
    let mut out = lzfse(&s, out_len)?;
    out.truncate(out_len);
    Ok(out)
}

/// XZ, or LZMA in the older `.lzma` ("alone") container.
pub fn lzma(src: &[u8], out_len: usize) -> io::Result<Vec<u8>> {
    let mut out = Vec::with_capacity(out_len);
    let mut r = io::BufReader::new(src);
    if src.starts_with(&[0xFD, b'7', b'z', b'X', b'Z', 0]) {
        lzma_rs::xz_decompress(&mut r, &mut out).map_err(|e| bad(format!("XZ: {e:?}")))?;
    } else {
        lzma_rs::lzma_decompress(&mut r, &mut out).map_err(|e| bad(format!("LZMA: {e:?}")))?;
    }
    Ok(out)
}

/// Apple Data Compression.
pub fn adc(src: &[u8], out_len: usize) -> io::Result<Vec<u8>> {
    let mut out: Vec<u8> = Vec::with_capacity(out_len);
    let mut i = 0;
    let short = || bad("ADC: data ends early");
    while i < src.len() && out.len() < out_len {
        let b = src[i];
        if b & 0x80 != 0 {
            let n = (b & 0x7F) as usize + 1;
            out.extend_from_slice(src.get(i + 1..i + 1 + n).ok_or_else(short)?);
            i += 1 + n;
            continue;
        }
        let (n, dist) = if b & 0x40 != 0 {
            let hi = *src.get(i + 1).ok_or_else(short)? as usize;
            let lo = *src.get(i + 2).ok_or_else(short)? as usize;
            i += 3;
            ((b & 0x3F) as usize + 4, (hi << 8 | lo) + 1)
        } else {
            let lo = *src.get(i + 1).ok_or_else(short)? as usize;
            i += 2;
            (((b & 0x3C) >> 2) as usize + 3, (((b & 0x03) as usize) << 8 | lo) + 1)
        };
        if dist > out.len() {
            return Err(bad("ADC: a copy reaches before the start"));
        }
        let from = out.len() - dist;
        for k in 0..n {
            let c = out[from + k];
            out.push(c);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adc_literals_and_copies() {
        // "abcabcabcX": 3 literals, then copy 6 from 3 back (2-byte form), then a literal.
        let src = [0x82, b'a', b'b', b'c', 0b0000_1100, 2, 0x80, b'X'];
        assert_eq!(adc(&src, 10).unwrap(), b"abcabcabcX");
    }

    #[test]
    fn zlib_and_bzip2_round_trip() {
        use std::io::Write;
        let text = b"Anuvad reads disk images. ".repeat(100);
        let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
        z.write_all(&text).unwrap();
        assert_eq!(zlib(&z.finish().unwrap(), text.len()).unwrap(), text);
        let mut b = bzip2::write::BzEncoder::new(Vec::new(), bzip2::Compression::default());
        b.write_all(&text).unwrap();
        assert_eq!(bzip2(&b.finish().unwrap(), text.len()).unwrap(), text);
    }
}
