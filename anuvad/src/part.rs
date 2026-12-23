//! Finding the file systems on a disk: GUID (GPT), Apple (APM) or MBR
//! partition maps, or a file system that fills the whole disk.

use crate::dev::{be16, be32, le32, le64, Dev, Slice};
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fs {
    HfsPlus,
    Apfs,
}

impl Fs {
    pub fn name(self) -> &'static str {
        match self {
            Fs::HfsPlus => "HFS+",
            Fs::Apfs => "APFS",
        }
    }
}

pub struct Found {
    pub fs: Fs,
    pub start: u64,
    pub dev: Dev,
}

/// What file system starts at the beginning of `d`, if any.
pub fn probe(d: &Dev) -> Option<Fs> {
    let mut b = [0u8; 4096];
    let n = (d.size().min(4096)) as usize;
    d.read_at(0, &mut b[..n]).ok()?;
    if n >= 36 && &b[32..36] == b"NXSB" {
        return Some(Fs::Apfs);
    }
    if n >= 1026 && matches!(&b[1024..1026], b"H+" | b"HX") {
        return Some(Fs::HfsPlus);
    }
    None
}

fn slice(d: &Dev, start: u64, len: u64) -> Dev {
    let len = len.min(d.size().saturating_sub(start));
    Arc::new(Slice { inner: d.clone(), start, len })
}

/// Every file system on the disk.
pub fn find(d: &Dev) -> Vec<Found> {
    let mut out = Vec::new();
    let mut add = |start: u64, len: u64| {
        if start >= d.size() || len == 0 {
            return;
        }
        let s = slice(d, start, len);
        if let Some(fs) = probe(&s) {
            if !out.iter().any(|f: &Found| f.start == start) {
                out.push(Found { fs, start, dev: s });
            }
        }
    };
    if let Some(fs) = probe(d) {
        out.push(Found { fs, start: 0, dev: d.clone() });
        return out;
    }
    let mut s = vec![0u8; 4096];
    let n = d.size().min(4096) as usize;
    if d.read_at(0, &mut s[..n]).is_err() {
        return out;
    }
    // GPT, at LBA 1 (512-byte sectors; disk images also use 4096).
    for sector in [512u64, 4096] {
        let mut h = vec![0u8; 92];
        if d.read_at(sector, &mut h).is_ok() && &h[0..8] == b"EFI PART" {
            let table = le64(&h, 72) * sector;
            let count = le32(&h, 80) as u64;
            let size = le32(&h, 84) as u64;
            for i in 0..count.min(256) {
                let mut e = vec![0u8; size as usize];
                if d.read_at(table + i * size, &mut e).is_err() || e[..16].iter().all(|&b| b == 0) {
                    continue;
                }
                let first = le64(&e, 32);
                let last = le64(&e, 40);
                add(first * sector, (last + 1 - first) * sector);
            }
            return out;
        }
    }
    // Apple Partition Map: "ER" in block 0, "PM" entries from block 1.
    if &s[0..2] == b"ER" {
        let bs = be16(&s, 2).max(512) as u64;
        let mut e = vec![0u8; 512];
        if d.read_at(bs, &mut e).is_ok() && &e[0..2] == b"PM" {
            let count = be32(&e, 4) as u64;
            for i in 1..=count.min(64) {
                if d.read_at(i * bs, &mut e).is_err() || &e[0..2] != b"PM" {
                    break;
                }
                add(be32(&e, 8) as u64 * bs, be32(&e, 12) as u64 * bs);
            }
            return out;
        }
    }
    // MBR.
    if s[510] == 0x55 && s[511] == 0xAA {
        for i in 0..4 {
            let e = 446 + i * 16;
            let start = le32(&s, e + 8) as u64 * 512;
            let len = le32(&s, e + 12) as u64 * 512;
            add(start, len);
        }
    }
    out
}
