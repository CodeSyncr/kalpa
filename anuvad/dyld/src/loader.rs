//! Images: finding them, mapping them, fixing them up, binding their
//! imports and running their initializers, the way macOS's dyld does.

use crate::macho::{self, cstr, le16, le32, le64, uleb, DylibKind, Header};
use crate::out::Show;
use crate::sys;
use alloc::vec::Vec;
use core::cell::UnsafeCell;

pub const LIBSYSTEM: &[u8] = b"/usr/lib/libSystem.B.dylib";
const PAGE: usize = 4096;
/// Images go at 16 KiB boundaries, as on Apple silicon.
const ALIGN: usize = 16384;

pub struct Image {
    /// Where it was loaded from, NUL-terminated.
    pub path: Vec<u8>,
    pub h: Header,
    /// The file's slice for this CPU, mapped read-only: __LINKEDIT is read from here.
    pub file: &'static [u8],
    /// The Mach-O header's address in memory.
    pub base: usize,
    pub slide: isize,
    /// The image each of its LC_*_DYLIB commands loaded (None: a weak one that's absent).
    pub deps: Vec<Option<usize>>,
    pub loaded_by: Option<usize>,
    pub fixed: bool,
    pub inited: bool,
}

impl Image {
    pub fn path(&self) -> &[u8] {
        &self.path[..self.path.len() - 1]
    }
    pub fn id(&self) -> &[u8] {
        self.h.id.as_deref().unwrap_or(self.path())
    }
}

pub struct Missing {
    pub symbol: Vec<u8>,
    pub expected_in: Vec<u8>,
    pub referenced_from: usize,
}

pub struct Loader {
    pub images: Vec<Image>,
    pub root: Vec<u8>,
    pub main: usize,
    pub missing: Vec<Missing>,
    pub trap: bool,
    pub print_libraries: bool,
}

struct Global(UnsafeCell<Option<Loader>>);
unsafe impl Sync for Global {}
static STATE: Global = Global(UnsafeCell::new(None));

pub fn init(l: Loader) {
    unsafe { *STATE.0.get() = Some(l) };
}

#[allow(clippy::mut_from_ref)]
pub fn st() -> &'static mut Loader {
    unsafe { (*STATE.0.get()).as_mut().unwrap() }
}

fn round_up(n: usize, to: usize) -> usize {
    (n + to - 1) & !(to - 1)
}

fn with_nul(p: &[u8]) -> Vec<u8> {
    let mut v = p.to_vec();
    v.push(0);
    v
}

fn join(a: &[u8], b: &[u8]) -> Vec<u8> {
    let mut v = a.to_vec();
    if !v.ends_with(b"/") {
        v.push(b'/');
    }
    v.extend_from_slice(b.strip_prefix(b"/").unwrap_or(b));
    v
}

fn dir(p: &[u8]) -> &[u8] {
    match p.iter().rposition(|&c| c == b'/') {
        Some(0) => b"/",
        Some(i) => &p[..i],
        None => b".",
    }
}

pub struct LoadError {
    pub what: Vec<u8>,
    pub why: Vec<u8>,
}

impl Loader {
    /// The files a library name may be, in the order dyld tries them.
    fn candidates(&self, name: &[u8], from: Option<usize>) -> Vec<Vec<u8>> {
        let mut out = Vec::new();
        let main_dir = self.images.get(self.main).map(|i| dir(i.path()).to_vec()).unwrap_or_else(|| b".".to_vec());
        let expand = |p: &[u8], owner: Option<usize>| -> Vec<u8> {
            if let Some(rest) = p.strip_prefix(b"@loader_path") {
                let d = owner.map(|o| dir(self.images[o].path()).to_vec()).unwrap_or_else(|| main_dir.clone());
                return join(&d, rest);
            }
            if let Some(rest) = p.strip_prefix(b"@executable_path") {
                return join(&main_dir, rest);
            }
            p.to_vec()
        };
        if let Some(rest) = name.strip_prefix(b"@rpath/") {
            // The loading image's LC_RPATHs, then those of whatever loaded it, up to the program.
            let mut at = from;
            while let Some(i) = at {
                for rp in &self.images[i].h.rpaths {
                    let base = expand(rp, Some(i));
                    let full = join(&base, rest);
                    if full.starts_with(b"/System/") || full.starts_with(b"/usr/lib/") {
                        out.push(join(&self.root, &full));
                    }
                    out.push(full);
                }
                at = self.images[i].loaded_by;
            }
        } else if name.starts_with(b"@loader_path") || name.starts_with(b"@executable_path") {
            out.push(expand(name, from));
        } else if name.starts_with(b"/") {
            // A Mac's own libraries come from the Anuvad root; anything else from where it says.
            out.push(join(&self.root, name));
            out.push(name.to_vec());
        } else {
            out.push(name.to_vec());
        }
        out
    }

    fn find_loaded(&self, name: &[u8], cands: &[Vec<u8>]) -> Option<usize> {
        self.images.iter().position(|i| i.id() == name || cands.iter().any(|c| c.as_slice() == i.path()))
    }

    /// Loads `name` (as an LC_*_DYLIB command spells it) and everything it needs.
    pub fn load(&mut self, name: &[u8], from: Option<usize>) -> Result<usize, LoadError> {
        let cands = self.candidates(name, from);
        if let Some(i) = self.find_loaded(name, &cands) {
            return Ok(i);
        }
        let mut tried = Vec::new();
        for c in &cands {
            match self.map(c, from) {
                Ok(i) => return Ok(i),
                Err(why) => {
                    if !tried.is_empty() {
                        tried.extend_from_slice(b", ");
                    }
                    tried.push(b'\'');
                    tried.extend_from_slice(c);
                    tried.extend_from_slice(b"' (");
                    tried.extend_from_slice(why.as_bytes());
                    tried.push(b')');
                }
            }
        }
        Err(LoadError { what: name.to_vec(), why: tried })
    }

    /// Loads the program itself, from exactly the path given.
    pub fn load_main(&mut self, path: &[u8]) -> Result<(), &'static str> {
        self.main = self.map(path, None)?;
        Ok(())
    }

    /// Maps one file and then loads its dependencies.
    fn map(&mut self, path: &[u8], from: Option<usize>) -> Result<usize, &'static str> {
        let pz = with_nul(path);
        let fd = sys::open(&pz).map_err(sys::strerror)?;
        let r = self.map_fd(fd, pz, from);
        sys::close(fd);
        let idx = r?;
        if self.print_libraries {
            crate::eprintln!("anuvad-dyld: loaded: {}", Show(self.images[idx].path()));
        }
        let dylibs = self.images[idx].h.dylibs.clone();
        let mut deps = Vec::with_capacity(dylibs.len());
        for d in &dylibs {
            match self.load(&d.name, Some(idx)) {
                Ok(i) => deps.push(Some(i)),
                Err(_) if d.kind == DylibKind::Weak => deps.push(None),
                Err(e) => {
                    crate::die!(
                        "Library not loaded: {}\n  Referenced from: {}\n  Reason: tried: {}",
                        Show(&e.what),
                        Show(self.images[idx].path()),
                        Show(&e.why)
                    );
                }
            }
        }
        self.images[idx].deps = deps;
        Ok(idx)
    }

    fn map_fd(&mut self, fd: usize, path: Vec<u8>, from: Option<usize>) -> Result<usize, &'static str> {
        let size = sys::file_size(fd).map_err(sys::strerror)? as usize;
        if size < 32 {
            return Err("not a Mach-O file");
        }
        let whole = sys::mmap(0, size, sys::PROT_READ, sys::MAP_PRIVATE, fd as isize, 0).map_err(sys::strerror)?;
        let whole: &'static [u8] = unsafe { core::slice::from_raw_parts(whole as *const u8, size) };
        let (off, len) = macho::slice(whole).map_err(describe)?;
        let file = &whole[off..off + len];
        let h = macho::parse(file).map_err(describe)?;
        if self.images.is_empty() && h.filetype != macho::MH_EXECUTE {
            return Err("not a program (it's a library or a bundle)");
        }
        if !self.images.is_empty() && h.filetype != macho::MH_DYLIB && h.filetype != macho::MH_BUNDLE {
            return Err("not a library");
        }
        if h.unixthread && h.entry.is_none() {
            return Err("an old program that starts with LC_UNIXTHREAD, which isn't supported yet");
        }
        if h.dyld_info && h.chained.is_none() {
            return Err("uses the older rebase and bind opcodes (LC_DYLD_INFO), which aren't supported yet");
        }
        let text = h.text().ok_or("no __TEXT segment")?.vmaddr;
        let (lo, hi) = h.span();
        let span = round_up((hi - lo) as usize, ALIGN);
        let start = self.reserve(&h, lo as usize, span)?;
        for s in h.segments.iter().filter(|s| !macho::is_pagezero(s)) {
            let addr = start + (s.vmaddr - lo) as usize;
            let fsz = s.filesize as usize;
            let mapped = round_up(fsz, PAGE);
            // Data stays writable until its fixups are done.
            let prot = if s.initprot & 2 != 0 || s.flags & macho::SG_READ_ONLY != 0 { sys::PROT_READ | sys::PROT_WRITE } else { s.initprot as usize & 7 };
            if fsz > 0 {
                let foff = off as u64 + s.fileoff;
                if foff % PAGE as u64 == 0 {
                    sys::mmap(addr, mapped, prot, sys::MAP_PRIVATE | sys::MAP_FIXED, fd as isize, foff).map_err(sys::strerror)?;
                } else {
                    sys::mmap(addr, mapped, sys::PROT_READ | sys::PROT_WRITE, sys::MAP_PRIVATE | sys::MAP_FIXED | sys::MAP_ANONYMOUS, -1, 0)
                        .map_err(sys::strerror)?;
                    let buf = unsafe { core::slice::from_raw_parts_mut(addr as *mut u8, fsz) };
                    buf.copy_from_slice(&file[s.fileoff as usize..s.fileoff as usize + fsz]);
                    sys::mprotect(addr, mapped, prot).map_err(sys::strerror)?;
                }
                if fsz % PAGE != 0 && prot & sys::PROT_WRITE != 0 {
                    unsafe { core::ptr::write_bytes((addr + fsz) as *mut u8, 0, mapped - fsz) };
                }
            }
            if (s.vmsize as usize) > mapped {
                sys::mmap(addr + mapped, s.vmsize as usize - mapped, prot, sys::MAP_PRIVATE | sys::MAP_FIXED | sys::MAP_ANONYMOUS, -1, 0)
                    .map_err(sys::strerror)?;
            }
        }
        let base = start + (text - lo) as usize;
        self.images.push(Image {
            path,
            file,
            base,
            slide: base as isize - text as isize,
            h,
            deps: Vec::new(),
            loaded_by: from,
            fixed: false,
            inited: false,
        });
        Ok(self.images.len() - 1)
    }

    /// Address space for an image: a program built without PIE where it was
    /// linked; a PIE program near 4 GiB with a random slide; libraries
    /// wherever the kernel has room.
    fn reserve(&self, h: &Header, lo: usize, span: usize) -> Result<usize, &'static str> {
        let flags = sys::MAP_PRIVATE | sys::MAP_ANONYMOUS;
        if h.filetype == macho::MH_EXECUTE && h.flags & macho::MH_PIE == 0 {
            return sys::mmap(lo, span, sys::PROT_NONE, flags | sys::MAP_FIXED_NOREPLACE, -1, 0)
                .map_err(|_| "its fixed address is taken");
        }
        if h.filetype == macho::MH_EXECUTE {
            let mut r = [0u8; 2];
            sys::getrandom(&mut r);
            let hint = 0x1_0000_0000 + (u16::from_le_bytes(r) as usize % 4096) * ALIGN;
            if let Ok(a) = sys::mmap(hint, span, sys::PROT_NONE, flags | sys::MAP_FIXED_NOREPLACE, -1, 0) {
                return Ok(a);
            }
        }
        let a = sys::mmap(0, span + ALIGN, sys::PROT_NONE, flags, -1, 0).map_err(sys::strerror)?;
        let aligned = round_up(a, ALIGN);
        if aligned > a {
            sys::munmap(a, aligned - a);
        }
        if a + ALIGN > aligned {
            sys::munmap(aligned + span, a + ALIGN - aligned);
        }
        Ok(aligned)
    }

    /// Fixes up every image not yet done, dependencies first.
    pub fn fixup_all(&mut self) {
        for i in (0..self.images.len()).rev() {
            self.fixup_tree(i);
        }
    }

    fn fixup_tree(&mut self, i: usize) {
        if self.images[i].fixed {
            return;
        }
        self.images[i].fixed = true;
        for d in self.images[i].deps.clone().into_iter().flatten() {
            self.fixup_tree(d);
        }
        self.fixup(i);
    }

    fn fixup(&mut self, i: usize) {
        if let Some(r) = self.images[i].h.chained {
            let file: &'static [u8] = self.images[i].file;
            let d = &file[r.off as usize..(r.off + r.size) as usize];
            if let Err(e) = self.chained(i, d) {
                crate::die!("{}: chained fixups: {}", Show(self.images[i].path()), e);
            }
        }
        // Now the data that's read-only after fixups can be.
        self.protect_after_fixups(i, false);
    }

    /// Gives the image's segments their protection once fixups are done:
    /// __DATA_CONST (SG_READ_ONLY) read-only, unless `writable`, which
    /// objc's map_images needs while it runs, as dyld does for it.
    pub fn protect_after_fixups(&self, i: usize, writable: bool) {
        let img = &self.images[i];
        let (lo, _) = img.h.span();
        let text = img.h.text().unwrap().vmaddr;
        let start = img.base - (text - lo) as usize;
        for s in img.h.segments.iter().filter(|s| !macho::is_pagezero(s)) {
            let addr = start + (s.vmaddr - lo) as usize;
            let rw = sys::PROT_READ | sys::PROT_WRITE;
            if s.flags & macho::SG_READ_ONLY != 0 {
                let _ = sys::mprotect(addr, s.vmsize as usize, if writable { rw } else { sys::PROT_READ });
            } else if s.initprot & 2 != 0 && s.initprot as usize & 7 != rw {
                // Mapped read-write for its fixups; its own protection (rwx, say) back.
                let _ = sys::mprotect(addr, s.vmsize as usize, s.initprot as usize & 7);
            }
        }
    }

    fn chained(&mut self, i: usize, d: &[u8]) -> Result<(), &'static str> {
        if d.len() < 28 {
            return Err("short header");
        }
        let starts = le32(d, 4) as usize;
        let imports_off = le32(d, 8) as usize;
        let symbols_off = le32(d, 12) as usize;
        let count = le32(d, 16) as usize;
        let format = le32(d, 20);
        if le32(d, 24) != 0 {
            return Err("compressed symbol names aren't supported");
        }
        // Each import's address, with its addend.
        let mut targets = Vec::with_capacity(count);
        for k in 0..count {
            let (ord, weak, name_off, addend): (i64, bool, usize, i64) = match format {
                1 => {
                    let v = le32(d, imports_off + 4 * k);
                    ((v & 0xff) as u8 as i8 as i64, v >> 8 & 1 != 0, (v >> 9) as usize, 0)
                }
                2 => {
                    let v = le32(d, imports_off + 8 * k);
                    ((v & 0xff) as u8 as i8 as i64, v >> 8 & 1 != 0, (v >> 9) as usize, le32(d, imports_off + 8 * k + 4) as i32 as i64)
                }
                3 => {
                    let v = le64(d, imports_off + 16 * k);
                    ((v & 0xffff) as u16 as i16 as i64, v >> 16 & 1 != 0, (v >> 32) as usize, le64(d, imports_off + 16 * k + 8) as i64)
                }
                _ => return Err("unknown import format"),
            };
            let name = cstr(d, symbols_off + name_off);
            let addr = self.bind(i, ord, name, weak);
            targets.push((addr as i64).wrapping_add(addend) as u64);
        }
        let base = self.images[i].base;
        let slide = self.images[i].slide;
        let segs = le32(d, starts) as usize;
        for s in 0..segs {
            let info = le32(d, starts + 4 + 4 * s) as usize;
            if info == 0 {
                continue;
            }
            let sb = starts + info;
            let page_size = le16(d, sb + 4) as usize;
            let fmt = le16(d, sb + 6);
            let seg_off = le64(d, sb + 8) as usize;
            let pages = le16(d, sb + 20) as usize;
            for p in 0..pages {
                let first = le16(d, sb + 22 + 2 * p);
                if first == 0xffff {
                    continue;
                }
                let mut at = base + seg_off + p * page_size + first as usize;
                loop {
                    let raw = unsafe { core::ptr::read_unaligned(at as *const u64) };
                    let (value, next) = match fmt {
                        // DYLD_CHAINED_PTR_64 (rebase targets are addresses as linked) and
                        // DYLD_CHAINED_PTR_64_OFFSET (offsets from the image's start).
                        2 | 6 => {
                            let next = (raw >> 51 & 0xfff) as usize;
                            let v = if raw >> 63 != 0 {
                                let ord = (raw & 0xff_ffff) as usize;
                                let addend = raw >> 24 & 0xff;
                                targets.get(ord).ok_or("bind to an import that isn't there")?.wrapping_add(addend)
                            } else {
                                let target = raw & 0xf_ffff_ffff;
                                let high8 = raw >> 36 & 0xff;
                                let v = if fmt == 2 { (target as i64 + slide as i64) as u64 } else { base as u64 + target };
                                v | high8 << 56
                            };
                            (v, next * 4)
                        }
                        1 | 9 | 12 => return Err("arm64e pointer authentication isn't supported yet"),
                        _ => return Err("unknown pointer format"),
                    };
                    unsafe { core::ptr::write_unaligned(at as *mut u64, value) };
                    if next == 0 {
                        break;
                    }
                    at += next;
                }
            }
        }
        Ok(())
    }

    /// The address an import binds to: 0 for a weak import that's absent; a
    /// missing one is noted (and gets a trap if traps are on).
    fn bind(&mut self, i: usize, ord: i64, name: &[u8], weak: bool) -> u64 {
        let found = match ord {
            0 => self.lookup(i, name, 0),
            -1 => self.lookup(self.main, name, 0),
            -2 | -3 => (0..self.images.len()).find_map(|k| self.lookup(k, name, 0)),
            o if o > 0 => match self.images[i].deps.get(o as usize - 1) {
                Some(Some(d)) => self.lookup(*d, name, 0),
                _ => None,
            },
            _ => None,
        };
        if let Some(a) = found {
            return a;
        }
        if weak {
            return 0;
        }
        let expected_in = match ord {
            o if o > 0 => self.images[i].h.dylibs.get(o as usize - 1).map(|d| d.name.clone()).unwrap_or_default(),
            -1 => b"the program".to_vec(),
            _ => b"any loaded image (flat namespace)".to_vec(),
        };
        self.missing.push(Missing { symbol: name.to_vec(), expected_in, referenced_from: i });
        if self.trap {
            return crate::trap::stub(name);
        }
        0
    }

    /// Finds an exported symbol in image `i` (following re-exports).
    pub fn lookup(&self, i: usize, name: &[u8], depth: u32) -> Option<u64> {
        if depth > 16 {
            return None;
        }
        let img = &self.images[i];
        if let Some(r) = img.h.exports {
            let file: &'static [u8] = img.file;
            let trie = &file[r.off as usize..(r.off + r.size) as usize];
            if let Some(node) = trie_find(trie, name) {
                let mut p = node;
                uleb(trie, &mut p)?;
                let flags = uleb(trie, &mut p)?;
                if flags & 0x08 != 0 {
                    // Re-exported from one of its dependencies, perhaps by another name.
                    let ord = uleb(trie, &mut p)? as usize;
                    let other = cstr(trie, p);
                    let other = if other.is_empty() { name.to_vec() } else { other.to_vec() };
                    let dep = (*img.deps.get(ord.checked_sub(1)?)?)?;
                    return self.lookup(dep, &other, depth + 1);
                }
                let addr = uleb(trie, &mut p)?;
                let base = img.base as u64;
                return Some(match flags & 3 {
                    2 => addr,
                    _ => base + addr,
                });
            }
        } else if let Some(st) = img.h.symtab {
            if let Some(a) = symtab_find(img, st, name) {
                return Some(a);
            }
        }
        let reexports: Vec<usize> = img
            .h
            .dylibs
            .iter()
            .zip(&img.deps)
            .filter(|(d, _)| d.kind == DylibKind::Reexport)
            .filter_map(|(_, dep)| *dep)
            .collect();
        for d in reexports {
            if let Some(a) = self.lookup(d, name, depth + 1) {
                return Some(a);
            }
        }
        None
    }

    /// Initialization order: what an image depends on before the image.
    pub fn init_order(&self, from: usize, seen: &mut Vec<bool>, out: &mut Vec<usize>) {
        if seen[from] {
            return;
        }
        seen[from] = true;
        for (d, k) in self.images[from].deps.iter().zip(&self.images[from].h.dylibs) {
            // Upward links point back at something that depends on this one.
            if let (Some(d), false) = (d, k.kind == DylibKind::Upward) {
                self.init_order(*d, seen, out);
            }
        }
        out.push(from);
    }

    /// The image whose memory holds `addr`.
    pub fn image_at(&self, addr: usize) -> Option<usize> {
        self.images.iter().position(|img| {
            let (lo, hi) = img.h.span();
            let text = img.h.text().map(|t| t.vmaddr).unwrap_or(lo);
            let start = img.base - (text - lo) as usize;
            addr >= start && addr < start + (hi - lo) as usize
        })
    }
}

fn describe(e: macho::Error) -> &'static str {
    match e {
        macho::Error::NotMachO => "not a Mach-O file",
        macho::Error::WrongArch => {
            if cfg!(target_arch = "aarch64") {
                "has no arm64 code"
            } else {
                "has no x86_64 code"
            }
        }
        macho::Error::Arm64e => "is arm64e only (pointer authentication isn't supported yet)",
        macho::Error::Bad(why) => why,
    }
}

/// The terminal node for `name` in an export trie.
fn trie_find(t: &[u8], name: &[u8]) -> Option<usize> {
    let mut node = 0usize;
    let mut rest = name;
    for _ in 0..4096 {
        let mut p = node;
        let term = uleb(t, &mut p)? as usize;
        if rest.is_empty() {
            return if term != 0 { Some(node) } else { None };
        }
        let mut c = p + term;
        let n = *t.get(c)?;
        c += 1;
        let mut next = None;
        for _ in 0..n {
            let edge = cstr(t, c);
            c += edge.len() + 1;
            let child = uleb(t, &mut c)? as usize;
            if !edge.is_empty() && rest.starts_with(edge) {
                rest = &rest[edge.len()..];
                next = Some(child);
                break;
            }
        }
        node = next?;
    }
    None
}

/// An external symbol defined in a section, from the symbol table (for images without an export trie).
fn symtab_find(img: &Image, st: macho::Symtab, name: &[u8]) -> Option<u64> {
    let syms = img.file.get(st.symoff as usize..st.symoff as usize + st.nsyms as usize * 16)?;
    let strs = img.file.get(st.stroff as usize..st.stroff as usize + st.strsize as usize)?;
    for k in 0..st.nsyms as usize {
        let e = &syms[k * 16..k * 16 + 16];
        let ty = e[4];
        if ty & 0xe0 != 0 || ty & 0x0e != 0x0e || ty & 0x01 == 0 {
            continue;
        }
        if cstr(strs, le32(e, 0) as usize) == name {
            return Some((le64(e, 8) as i64 + img.slide as i64) as u64);
        }
    }
    None
}
