//! Mach-O, the executable format of macOS: enough of it to say what a
//! binary links against and which symbols it imports from each library
//! (and, for libraries, which it exports).

use crate::dev::{bad, be32, be64, le16, le32, le64};
use std::io;

pub const CPU_X86_64: u32 = 0x0100_0007;
pub const CPU_ARM64: u32 = 0x0100_000C;

pub fn arch_name(cpu: u32, sub: u32) -> String {
    match cpu {
        CPU_X86_64 => "x86_64".into(),
        CPU_ARM64 if sub & 0xFF == 2 => "arm64e".into(),
        CPU_ARM64 => "arm64".into(),
        7 => "i386".into(),
        12 => "arm".into(),
        0x0200_000C => "arm64_32".into(),
        18 => "ppc".into(),
        0x0100_0012 => "ppc64".into(),
        c => format!("cpu{c:#x}"),
    }
}

/// Whether these bytes start a Mach-O file (thin or universal).
pub fn is_macho(head: &[u8]) -> bool {
    head.len() >= 8
        && (matches!(&head[0..4], [0xCF, 0xFA, 0xED, 0xFE] | [0xCE, 0xFA, 0xED, 0xFE])
            // Universal: CAFEBABE is also Java's class-file magic, which has
            // a version (> 30) where the arch count would be.
            || (matches!(&head[0..4], [0xCA, 0xFE, 0xBA, 0xBE] | [0xCA, 0xFE, 0xBA, 0xBF]) && be32(head, 4) > 0 && be32(head, 4) < 20))
}

/// The architectures in a file: (cpu, subtype, offset, size).
pub fn slices(d: &[u8]) -> io::Result<Vec<(u32, u32, u64, u64)>> {
    if d.len() < 8 {
        return Err(bad("too short for Mach-O"));
    }
    let magic = be32(d, 0);
    if magic == 0xCAFE_BABE || magic == 0xCAFE_BABF {
        let n = be32(d, 4) as usize;
        let wide = magic == 0xCAFE_BABF;
        let step = if wide { 32 } else { 20 };
        let mut out = Vec::new();
        for i in 0..n.min(32) {
            let o = 8 + i * step;
            if o + step > d.len() {
                break;
            }
            let (off, size) = if wide { (be64(d, o + 8), be64(d, o + 16)) } else { (be32(d, o + 8) as u64, be32(d, o + 12) as u64) };
            out.push((be32(d, o), be32(d, o + 4), off, size));
        }
        return Ok(out);
    }
    if matches!(le32(d, 0), 0xFEED_FACF | 0xFEED_FACE) {
        return Ok(vec![(le32(d, 4), le32(d, 8), 0, d.len() as u64)]);
    }
    Err(bad("not a Mach-O file"))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Link {
    Load,
    Weak,
    Reexport,
    Lazy,
    Upward,
}

#[derive(Clone, Debug)]
pub struct Dylib {
    pub path: String,
    pub link: Link,
}

/// Where an imported symbol is looked up.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum From {
    /// One of the binary's libraries (index into `dylibs`).
    Lib(usize),
    /// The binary itself, the main executable, or any loaded image (flat namespace).
    SelfImage,
    Executable,
    Flat,
}

#[derive(Debug, Default)]
pub struct Binary {
    pub arch: String,
    pub filetype: u32,
    /// The platform it was built for (LC_BUILD_VERSION's numbering; 0 if
    /// it doesn't say).
    pub platform: u32,
    pub id: Option<String>,
    pub dylibs: Vec<Dylib>,
    pub rpaths: Vec<String>,
    pub imports: Vec<(From, String)>,
    pub exports: Vec<String>,
}

pub const PLATFORM_MACOS: u32 = 1;
pub const PLATFORM_CATALYST: u32 = 6;

pub fn platform_name(p: u32) -> &'static str {
    match p {
        0 => "unknown",
        1 => "macOS",
        2 => "iOS",
        3 => "tvOS",
        4 => "watchOS",
        5 => "bridgeOS",
        6 => "Mac Catalyst",
        7 => "iOS Simulator",
        8 => "tvOS Simulator",
        9 => "watchOS Simulator",
        10 => "DriverKit",
        11 => "visionOS",
        12 => "visionOS Simulator",
        _ => "another platform",
    }
}

pub const MH_EXECUTE: u32 = 2;
pub const MH_DYLIB: u32 = 6;
pub const MH_BUNDLE: u32 = 8;

fn cstr(d: &[u8], o: usize) -> String {
    let s = d.get(o..).unwrap_or_default();
    let end = s.iter().position(|&b| b == 0).unwrap_or(s.len());
    String::from_utf8_lossy(&s[..end]).into_owned()
}

fn uleb(d: &[u8], p: &mut usize) -> Option<u64> {
    let mut v = 0u64;
    let mut shift = 0;
    loop {
        let b = *d.get(*p)?;
        *p += 1;
        if shift < 64 {
            v |= ((b & 0x7F) as u64) << shift;
        }
        if b & 0x80 == 0 {
            return Some(v);
        }
        shift += 7;
    }
}

/// The names in an export trie.
fn trie(d: &[u8]) -> Vec<String> {
    let mut out = Vec::new();
    let mut stack = vec![(0usize, String::new())];
    let mut seen = std::collections::HashSet::new();
    while let Some((off, prefix)) = stack.pop() {
        if !seen.insert(off) || out.len() > 2_000_000 {
            continue;
        }
        let mut p = off;
        let Some(term) = uleb(d, &mut p) else { continue };
        if term > 0 {
            out.push(prefix.clone());
        }
        p += term as usize;
        let Some(&kids) = d.get(p) else { continue };
        p += 1;
        for _ in 0..kids {
            let s = cstr(d, p);
            p += s.len() + 1;
            let Some(child) = uleb(d, &mut p) else { break };
            stack.push((child as usize, format!("{prefix}{s}")));
        }
    }
    out
}

/// Parses one architecture's Mach-O image.
pub fn parse(d: &[u8]) -> io::Result<Binary> {
    if d.len() < 28 {
        return Err(bad("Mach-O: too short"));
    }
    let wide = match le32(d, 0) {
        0xFEED_FACF => true,
        0xFEED_FACE => false,
        _ if d.starts_with(b"!<arch>\n") => return Err(bad("static library")),
        _ => return Err(bad("not a Mach-O image (big-endian images aren't read)")),
    };
    let mut b = Binary { arch: arch_name(le32(d, 4), le32(d, 8)), filetype: le32(d, 12), ..Default::default() };
    let ncmds = le32(d, 16) as usize;
    let mut p = if wide { 32 } else { 28 };
    let mut symtab = None;
    let mut fixups = None;
    let mut export_trie = None;
    for _ in 0..ncmds.min(10_000) {
        if p + 8 > d.len() {
            break;
        }
        let cmd = le32(d, p);
        let size = le32(d, p + 4) as usize;
        if size < 8 || p + size > d.len() {
            break;
        }
        let c = &d[p..p + size];
        match cmd {
            0xC | 0x8000_0018 | 0x8000_001F | 0x20 | 0x8000_0023 => {
                let link = match cmd {
                    0xC => Link::Load,
                    0x8000_0018 => Link::Weak,
                    0x8000_001F => Link::Reexport,
                    0x20 => Link::Lazy,
                    _ => Link::Upward,
                };
                b.dylibs.push(Dylib { path: cstr(c, le32(c, 8) as usize), link });
            }
            0xD => b.id = Some(cstr(c, le32(c, 8) as usize)),
            0x8000_001C => b.rpaths.push(cstr(c, le32(c, 8) as usize)),
            0x2 => symtab = Some((le32(c, 8) as usize, le32(c, 12) as usize, le32(c, 16) as usize, le32(c, 20) as usize)),
            0x8000_0034 => fixups = Some((le32(c, 8) as usize, le32(c, 12) as usize)),
            0x22 | 0x8000_0022 if size >= 48 => export_trie = Some((le32(c, 40) as usize, le32(c, 44) as usize)),
            0x8000_0033 => export_trie = Some((le32(c, 8) as usize, le32(c, 12) as usize)),
            0x32 if size >= 12 && b.platform == 0 => b.platform = le32(c, 8),
            0x24 if b.platform == 0 => b.platform = PLATFORM_MACOS,
            0x25 if b.platform == 0 => b.platform = 2,
            0x2F if b.platform == 0 => b.platform = 3,
            0x30 if b.platform == 0 => b.platform = 4,
            _ => {}
        }
        p += size;
    }
    let from = |ord: u64| match ord {
        0 => From::SelfImage,
        0xFE | 0xFFFE => From::Executable,
        0xFF | 0xFFFF => From::Flat,
        n => From::Lib(n as usize - 1),
    };
    // Imports: the chained-fixups table when there is one, else the
    // undefined symbols of the symbol table.
    if let Some((off, len)) = fixups {
        if let Some(f) = d.get(off..off + len).filter(|f| f.len() >= 28) {
            let imports_off = le32(f, 8) as usize;
            let symbols_off = le32(f, 12) as usize;
            let count = le32(f, 16) as usize;
            let format = le32(f, 20);
            for i in 0..count.min(1_000_000) {
                let (ord, name) = match format {
                    1 => {
                        let Some(v) = f.get(imports_off + i * 4..imports_off + i * 4 + 4) else { break };
                        let v = le32(v, 0);
                        ((v & 0xFF) as u64, (v >> 9) as usize)
                    }
                    2 => {
                        let Some(v) = f.get(imports_off + i * 8..imports_off + i * 8 + 4) else { break };
                        let v = le32(v, 0);
                        ((v & 0xFF) as u64, (v >> 9) as usize)
                    }
                    3 => {
                        let Some(v) = f.get(imports_off + i * 16..imports_off + i * 16 + 8) else { break };
                        let v = le64(v, 0);
                        ((v & 0xFFFF) as u64, (v >> 32) as usize)
                    }
                    _ => break,
                };
                // Ordinals are signed 8- (or 16-) bit: -1 main, -2 flat, -3 weak.
                let ord = match (format, ord) {
                    (1 | 2, 0xFD) | (3, 0xFFFD) => 0xFF,
                    (_, o) => o,
                };
                b.imports.push((from(ord), cstr(f, symbols_off + name)));
            }
        }
    }
    if let Some((symoff, nsyms, stroff, strsize)) = symtab {
        let entry = if wide { 16 } else { 12 };
        let strs = d.get(stroff..stroff + strsize).unwrap_or_default();
        let from_table = b.imports.is_empty();
        for i in 0..nsyms.min(5_000_000) {
            let Some(e) = d.get(symoff + i * entry..symoff + (i + 1) * entry) else { break };
            let strx = le32(e, 0) as usize;
            let ty = e[4];
            let desc = le16(e, 6);
            let value = if wide { le64(e, 8) } else { le32(e, 8) as u64 };
            if ty & 0xE0 != 0 || ty & 1 == 0 {
                continue;
            }
            let name = cstr(strs, strx);
            match ty & 0x0E {
                0 if from_table && value == 0 => b.imports.push((from(((desc >> 8) & 0xFF) as u64), name)),
                0x0E if export_trie.is_none() => b.exports.push(name),
                _ => {}
            }
        }
    }
    if let Some((off, len)) = export_trie {
        if let Some(t) = d.get(off..off + len) {
            b.exports = trie(t);
        }
    }
    Ok(b)
}

/// Parses the slice for `arch` (or the first one) of a thin or universal file.
pub fn parse_arch(d: &[u8], arch: Option<&str>) -> io::Result<Binary> {
    let s = slices(d)?;
    let pick = arch
        .and_then(|a| s.iter().find(|(c, sub, _, _)| arch_name(*c, *sub) == a || (a == "arm64" && *c == CPU_ARM64)))
        .or_else(|| s.first())
        .ok_or_else(|| bad("Mach-O: no architectures"))?;
    let (_, _, off, size) = *pick;
    let img = d.get(off as usize..(off + size) as usize).ok_or_else(|| bad("Mach-O: slice past the end of the file"))?;
    parse(img)
}

/// The architectures of a file, by name.
pub fn archs(d: &[u8]) -> Vec<String> {
    slices(d).map(|s| s.iter().map(|(c, sub, _, _)| arch_name(*c, *sub)).collect()).unwrap_or_default()
}
