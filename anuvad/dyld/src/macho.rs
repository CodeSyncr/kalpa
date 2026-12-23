//! What dyld needs from a Mach-O file's headers and load commands.

use alloc::vec::Vec;

pub const MH_MAGIC_64: u32 = 0xfeed_facf;
pub const FAT_MAGIC: u32 = 0xcafe_babe;
pub const FAT_MAGIC_64: u32 = 0xcafe_babf;

#[cfg(target_arch = "x86_64")]
pub const CPU_TYPE_X86_64: u32 = 0x0100_0007;
pub const CPU_TYPE_ARM64: u32 = 0x0100_000c;
pub const CPU_SUBTYPE_ARM64E: u32 = 2;

#[cfg(target_arch = "aarch64")]
pub const HOST_CPU: u32 = CPU_TYPE_ARM64;
#[cfg(target_arch = "x86_64")]
pub const HOST_CPU: u32 = CPU_TYPE_X86_64;

pub const MH_EXECUTE: u32 = 2;
pub const MH_DYLIB: u32 = 6;
pub const MH_BUNDLE: u32 = 8;
pub const MH_PIE: u32 = 0x20_0000;

const LC_REQ_DYLD: u32 = 0x8000_0000;
const LC_SYMTAB: u32 = 0x2;
const LC_UNIXTHREAD: u32 = 0x5;
const LC_LOAD_DYLIB: u32 = 0xc;
const LC_ID_DYLIB: u32 = 0xd;
const LC_SEGMENT_64: u32 = 0x19;
const LC_LOAD_WEAK_DYLIB: u32 = 0x18 | LC_REQ_DYLD;
const LC_RPATH: u32 = 0x1c | LC_REQ_DYLD;
const LC_REEXPORT_DYLIB: u32 = 0x1f | LC_REQ_DYLD;
const LC_LAZY_LOAD_DYLIB: u32 = 0x20;
const LC_DYLD_INFO: u32 = 0x22;
const LC_DYLD_INFO_ONLY: u32 = 0x22 | LC_REQ_DYLD;
const LC_LOAD_UPWARD_DYLIB: u32 = 0x23 | LC_REQ_DYLD;
const LC_MAIN: u32 = 0x28 | LC_REQ_DYLD;
const LC_DYLD_EXPORTS_TRIE: u32 = 0x33 | LC_REQ_DYLD;
const LC_DYLD_CHAINED_FIXUPS: u32 = 0x34 | LC_REQ_DYLD;

/// Section types (the low byte of a section's flags).
pub const S_MOD_INIT_FUNC_POINTERS: u32 = 0x9;
pub const S_INIT_FUNC_OFFSETS: u32 = 0x16;

/// A segment that dyld makes read-only once fixups are done (__DATA_CONST).
pub const SG_READ_ONLY: u32 = 0x10;

pub fn le16(b: &[u8], o: usize) -> u16 {
    u16::from_le_bytes([b[o], b[o + 1]])
}
pub fn le32(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]])
}
pub fn le64(b: &[u8], o: usize) -> u64 {
    let mut a = [0u8; 8];
    a.copy_from_slice(&b[o..o + 8]);
    u64::from_le_bytes(a)
}
fn be32(b: &[u8], o: usize) -> u32 {
    u32::from_be_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]])
}
fn be64(b: &[u8], o: usize) -> u64 {
    let mut a = [0u8; 8];
    a.copy_from_slice(&b[o..o + 8]);
    u64::from_be_bytes(a)
}

/// A 16-byte segment or section name, as the load command holds it.
fn name16(b: &[u8], o: usize) -> [u8; 16] {
    let mut n = [0u8; 16];
    n.copy_from_slice(&b[o..o + 16]);
    n
}

/// A 16-byte name without its padding.
pub fn name(n: &[u8; 16]) -> &[u8] {
    &n[..n.iter().position(|&c| c == 0).unwrap_or(16)]
}

/// A NUL-terminated name inside a buffer.
pub fn cstr(b: &[u8], o: usize) -> &[u8] {
    let b = b.get(o..).unwrap_or(&[]);
    let end = b.iter().position(|&c| c == 0).unwrap_or(b.len());
    &b[..end]
}

#[derive(Clone)]
pub struct Section {
    pub name: [u8; 16],
    pub addr: u64,
    pub size: u64,
    pub flags: u32,
}

#[derive(Clone)]
pub struct Segment {
    pub name: [u8; 16],
    pub vmaddr: u64,
    pub vmsize: u64,
    pub fileoff: u64,
    pub filesize: u64,
    pub initprot: u32,
    pub flags: u32,
    pub sections: Vec<Section>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum DylibKind {
    Normal,
    Weak,
    Reexport,
    Upward,
}

#[derive(Clone)]
pub struct DylibRef {
    pub name: Vec<u8>,
    pub kind: DylibKind,
}

#[derive(Clone, Copy, Default)]
pub struct Range {
    pub off: u32,
    pub size: u32,
}

#[derive(Clone, Copy, Default)]
pub struct Symtab {
    pub symoff: u32,
    pub nsyms: u32,
    pub stroff: u32,
    pub strsize: u32,
}

/// The parts of a Mach-O image's header and load commands dyld uses.
#[derive(Clone)]
pub struct Header {
    pub filetype: u32,
    pub flags: u32,
    pub segments: Vec<Segment>,
    pub dylibs: Vec<DylibRef>,
    pub rpaths: Vec<Vec<u8>>,
    pub id: Option<Vec<u8>>,
    /// LC_MAIN: main's offset from the start of __TEXT.
    pub entry: Option<u64>,
    pub unixthread: bool,
    pub chained: Option<Range>,
    pub exports: Option<Range>,
    /// LC_DYLD_INFO(_ONLY): the older rebase and bind opcodes.
    pub dyld_info: bool,
    pub symtab: Option<Symtab>,
}

pub enum Error {
    NotMachO,
    WrongArch,
    Arm64e,
    Bad(&'static str),
}

/// The slice of a (possibly fat) file for this computer's CPU: its offset
/// and size. Plain arm64 is preferred to arm64e, which needs pointer
/// authentication.
pub fn slice(file: &[u8]) -> Result<(usize, usize), Error> {
    if file.len() < 8 {
        return Err(Error::NotMachO);
    }
    let magic = be32(file, 0);
    if magic == FAT_MAGIC || magic == FAT_MAGIC_64 {
        let n = be32(file, 4) as usize;
        let wide = magic == FAT_MAGIC_64;
        let step = if wide { 32 } else { 20 };
        let mut best: Option<(usize, usize, bool)> = None;
        for i in 0..n {
            let o = 8 + i * step;
            if o + step > file.len() {
                return Err(Error::Bad("truncated fat header"));
            }
            let cpu = be32(file, o);
            let sub = be32(file, o + 4) & 0xff;
            let (off, size) =
                if wide { (be64(file, o + 8) as usize, be64(file, o + 16) as usize) } else { (be32(file, o + 8) as usize, be32(file, o + 12) as usize) };
            if cpu != HOST_CPU {
                continue;
            }
            let e = cpu == CPU_TYPE_ARM64 && sub == CPU_SUBTYPE_ARM64E;
            if best.is_none() || (best.unwrap().2 && !e) {
                best = Some((off, size, e));
            }
        }
        return match best {
            Some((_, _, true)) => Err(Error::Arm64e),
            Some((off, size, _)) if off.checked_add(size).map_or(false, |end| end <= file.len()) => Ok((off, size)),
            Some(_) => Err(Error::Bad("fat slice past the end of the file")),
            None => Err(Error::WrongArch),
        };
    }
    if le32(file, 0) == MH_MAGIC_64 {
        return Ok((0, file.len()));
    }
    Err(Error::NotMachO)
}

pub fn parse(m: &[u8]) -> Result<Header, Error> {
    if m.len() < 32 || le32(m, 0) != MH_MAGIC_64 {
        return Err(Error::NotMachO);
    }
    let cputype = le32(m, 4);
    let cpusubtype = le32(m, 8) & 0xff;
    if cputype != HOST_CPU {
        return Err(Error::WrongArch);
    }
    if cputype == CPU_TYPE_ARM64 && cpusubtype == CPU_SUBTYPE_ARM64E {
        return Err(Error::Arm64e);
    }
    let mut h = Header {
        filetype: le32(m, 12),
        flags: le32(m, 24),
        segments: Vec::new(),
        dylibs: Vec::new(),
        rpaths: Vec::new(),
        id: None,
        entry: None,
        unixthread: false,
        chained: None,
        exports: None,
        dyld_info: false,
        symtab: None,
    };
    let ncmds = le32(m, 16) as usize;
    let sizeofcmds = le32(m, 20) as usize;
    if 32 + sizeofcmds > m.len() {
        return Err(Error::Bad("load commands past the end of the file"));
    }
    let mut o = 32;
    for _ in 0..ncmds {
        if o + 8 > 32 + sizeofcmds {
            return Err(Error::Bad("truncated load command"));
        }
        let cmd = le32(m, o);
        let size = le32(m, o + 4) as usize;
        if size < 8 || o + size > 32 + sizeofcmds {
            return Err(Error::Bad("bad load command size"));
        }
        let c = &m[o..o + size];
        match cmd {
            LC_SEGMENT_64 => {
                if size < 72 {
                    return Err(Error::Bad("short segment command"));
                }
                let nsects = le32(c, 64) as usize;
                if 72 + nsects * 80 > size {
                    return Err(Error::Bad("segment's sections past its command"));
                }
                let mut sections = Vec::with_capacity(nsects);
                for i in 0..nsects {
                    let s = &c[72 + i * 80..72 + (i + 1) * 80];
                    sections.push(Section { name: name16(s, 0), addr: le64(s, 32), size: le64(s, 40), flags: le32(s, 64) });
                }
                h.segments.push(Segment {
                    name: name16(c, 8),
                    vmaddr: le64(c, 24),
                    vmsize: le64(c, 32),
                    fileoff: le64(c, 40),
                    filesize: le64(c, 48),
                    initprot: le32(c, 60),
                    flags: le32(c, 68),
                    sections,
                });
            }
            LC_LOAD_DYLIB | LC_LOAD_WEAK_DYLIB | LC_REEXPORT_DYLIB | LC_LOAD_UPWARD_DYLIB | LC_LAZY_LOAD_DYLIB => {
                let kind = match cmd {
                    LC_LOAD_WEAK_DYLIB => DylibKind::Weak,
                    LC_REEXPORT_DYLIB => DylibKind::Reexport,
                    LC_LOAD_UPWARD_DYLIB => DylibKind::Upward,
                    _ => DylibKind::Normal,
                };
                h.dylibs.push(DylibRef { name: cstr(c, le32(c, 8) as usize).into(), kind });
            }
            LC_ID_DYLIB => h.id = Some(cstr(c, le32(c, 8) as usize).into()),
            LC_RPATH => h.rpaths.push(cstr(c, le32(c, 8) as usize).into()),
            LC_MAIN => h.entry = Some(le64(c, 8)),
            LC_UNIXTHREAD => h.unixthread = true,
            LC_DYLD_CHAINED_FIXUPS => h.chained = Some(Range { off: le32(c, 8), size: le32(c, 12) }),
            LC_DYLD_EXPORTS_TRIE => h.exports = Some(Range { off: le32(c, 8), size: le32(c, 12) }),
            LC_DYLD_INFO | LC_DYLD_INFO_ONLY => {
                h.dyld_info = le32(c, 12) != 0 || le32(c, 20) != 0 || le32(c, 36) != 0;
                if h.exports.is_none() && le32(c, 44) != 0 {
                    h.exports = Some(Range { off: le32(c, 40), size: le32(c, 44) });
                }
            }
            LC_SYMTAB => h.symtab = Some(Symtab { symoff: le32(c, 8), nsyms: le32(c, 12), stroff: le32(c, 16), strsize: le32(c, 20) }),
            _ => {}
        }
        o += size;
    }
    Ok(h)
}

impl Header {
    /// The segment holding the Mach-O header (file offset 0): __TEXT.
    pub fn text(&self) -> Option<&Segment> {
        self.segments.iter().find(|s| s.fileoff == 0 && s.filesize > 0)
    }

    /// Whether the image has Objective-C metadata: an __objc_imageinfo
    /// section in a __DATA segment, as dyld decides.
    pub fn has_objc(&self) -> bool {
        self.segments.iter().filter(|s| name(&s.name).starts_with(b"__DATA")).any(|s| {
            s.sections.iter().any(|c| name(&c.name) == b"__objc_imageinfo")
        })
    }

    /// The span of memory the image occupies, without __PAGEZERO.
    pub fn span(&self) -> (u64, u64) {
        let mut lo = u64::MAX;
        let mut hi = 0;
        for s in self.segments.iter().filter(|s| !is_pagezero(s)) {
            lo = lo.min(s.vmaddr);
            hi = hi.max(s.vmaddr + s.vmsize);
        }
        (lo, hi)
    }
}

pub fn is_pagezero(s: &Segment) -> bool {
    s.filesize == 0 && s.initprot == 0 && s.vmaddr == 0
}

/// An unsigned LEB128 number at `*o`, which moves past it.
pub fn uleb(b: &[u8], o: &mut usize) -> Option<u64> {
    let mut v = 0u64;
    let mut shift = 0;
    loop {
        let byte = *b.get(*o)?;
        *o += 1;
        if shift < 64 {
            v |= ((byte & 0x7f) as u64) << shift;
        }
        if byte & 0x80 == 0 {
            return Some(v);
        }
        shift += 7;
    }
}
