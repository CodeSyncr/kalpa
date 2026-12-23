//! `anuvad missing`: what a Mac app needs from macOS that Anuvad doesn't
//! provide yet. Every Mach-O file in the app is read; what it imports from
//! the app's own libraries is the app's business, and what it imports from
//! the system (/System/Library, /usr/lib) is Anuvad's to-do list.
//!
//! What Anuvad provides is read from its own libraries, installed under
//! its root with the same paths as on macOS; a symbol counts as provided
//! when the library there exports it.

use crate::macho::{self, From, Link};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};

#[derive(Default)]
pub struct Report {
    pub arch: String,
    pub binaries: usize,
    pub skipped: Vec<(PathBuf, String)>,
    /// Binaries for other platforms (iOS devices, simulators...): not Mac
    /// programs, so not counted.
    pub other_platforms: BTreeMap<&'static str, usize>,
    /// System library → symbol → how many binaries import it.
    pub system: BTreeMap<String, BTreeMap<String, usize>>,
    /// System library → how many binaries link it.
    pub users: HashMap<String, usize>,
    /// Libraries the app refers to but doesn't contain (`@rpath/...` that
    /// resolve nowhere): how many binaries.
    pub absent: BTreeMap<String, usize>,
    /// Symbols looked up in every loaded image (flat namespace).
    pub flat: BTreeMap<String, usize>,
    /// Library → symbols Anuvad's library exports.
    pub provided: HashMap<String, HashSet<String>>,
}

/// One name per library, whatever path a binary used for it: a framework
/// by its bundle ("/System/Library/Frameworks/Foundation.framework"),
/// a library by its path.
pub fn canonical(path: &str) -> String {
    if let Some(i) = path.find(".framework/") {
        return path[..i + ".framework".len()].to_string();
    }
    path.to_string()
}

pub fn is_system(path: &str) -> bool {
    path.starts_with("/System/") || path.starts_with("/usr/lib/") || path.starts_with("/Library/Apple/")
}

/// A short name: "Foundation" for /System/Library/Frameworks/Foundation.framework/Versions/C/Foundation.
pub fn short(path: &str) -> String {
    let file = path.rsplit('/').next().unwrap_or(path);
    let name = file.trim_end_matches(".framework").trim_end_matches(".dylib").to_string();
    if path.starts_with("/System/iOSSupport/") {
        return format!("{name}, Mac Catalyst");
    }
    name
}

pub fn kind(path: &str) -> &'static str {
    let path = path.strip_prefix("/System/iOSSupport").unwrap_or(path);
    if path.starts_with("/System/Library/Frameworks/") {
        "framework"
    } else if path.starts_with("/System/Library/PrivateFrameworks/") {
        "private framework"
    } else if path.starts_with("/usr/lib/swift/") {
        "Swift runtime"
    } else {
        "library"
    }
}

fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let Ok(t) = e.file_type() else { continue };
        if t.is_dir() {
            walk(&e.path(), out);
        } else if t.is_file() {
            out.push(e.path());
        }
    }
}

fn head(p: &Path) -> Option<[u8; 8]> {
    use std::io::Read;
    let mut f = std::fs::File::open(p).ok()?;
    let mut h = [0u8; 8];
    f.read_exact(&mut h).ok()?;
    Some(h)
}

/// Resolves `@rpath`, `@loader_path` and `@executable_path` inside the
/// scanned tree. `None` when it isn't there.
struct Files {
    all: HashSet<PathBuf>,
    by_name: HashMap<std::ffi::OsString, Vec<PathBuf>>,
}

impl Files {
    fn contains(&self, p: &Path) -> bool {
        self.all.contains(p)
    }
}

fn resolve(lib: &str, loader: &Path, exe: Option<&Path>, rpaths: &[String], files: &Files) -> Option<PathBuf> {
    let sub = |prefix: &str, base: &Path| -> Option<PathBuf> {
        let rest = lib.strip_prefix(prefix)?;
        Some(normalize(&base.join(rest.trim_start_matches('/'))))
    };
    let loader_dir = loader.parent()?;
    let exe_dir = exe.and_then(|e| e.parent()).unwrap_or(loader_dir);
    if let Some(p) = sub("@loader_path", loader_dir).or_else(|| sub("@executable_path", exe_dir)) {
        return files.contains(&p).then_some(p);
    }
    if let Some(rest) = lib.strip_prefix("@rpath/") {
        for r in rpaths {
            let base = if let Some(x) = r.strip_prefix("@loader_path") {
                loader_dir.join(x.trim_start_matches('/'))
            } else if let Some(x) = r.strip_prefix("@executable_path") {
                exe_dir.join(x.trim_start_matches('/'))
            } else {
                continue;
            };
            let p = normalize(&base.join(rest));
            if files.contains(&p) {
                return Some(p);
            }
        }
        // Apps often find @rpath libraries in their Frameworks folders,
        // through an rpath set on the main executable only.
        let name = normalize(Path::new(rest));
        let last = name.file_name()?;
        let found = files.by_name.get(last)?;
        return found.iter().find(|f| f.ends_with(&name)).or_else(|| found.first()).cloned();
    }
    None
}

fn normalize(p: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            std::path::Component::ParentDir => {
                out.pop();
            }
            std::path::Component::CurDir => {}
            c => out.push(c),
        }
    }
    out
}

/// The symbols Anuvad's own copy of `lib` exports, if it has one.
fn provided(root: &Path, lib: &str, arch: &str) -> HashSet<String> {
    let mut p = root.join(lib.trim_start_matches('/'));
    if lib.ends_with(".framework") {
        let name = Path::new(lib).file_stem().unwrap_or_default().to_os_string();
        p = p.join(name);
    }
    let Ok(d) = std::fs::read(&p) else { return HashSet::new() };
    macho::parse_arch(&d, Some(arch)).map(|b| b.exports.into_iter().collect()).unwrap_or_default()
}

pub fn scan(target: &Path, arch: &str, root: &Path) -> io::Result<Report> {
    let mut files = Vec::new();
    if target.is_dir() {
        walk(target, &mut files);
    } else {
        files.push(target.to_path_buf());
    }
    let machos: Vec<PathBuf> = files.iter().filter(|f| head(f).is_some_and(|h| macho::is_macho(&h))).cloned().collect();
    let mut all = Files { all: HashSet::new(), by_name: HashMap::new() };
    for f in &files {
        let n = normalize(f);
        if let Some(name) = n.file_name() {
            all.by_name.entry(name.to_os_string()).or_default().push(n.clone());
        }
        all.all.insert(n);
    }
    // The app's main executable, for @executable_path.
    let exe = if target.is_dir() {
        bundle_executable(target)
    } else {
        Some(target.to_path_buf())
    };
    let mut r = Report { arch: arch.to_string(), ..Default::default() };
    for f in &machos {
        let data = match std::fs::read(f) {
            Ok(d) => d,
            Err(e) => {
                r.skipped.push((f.clone(), e.to_string()));
                continue;
            }
        };
        let archs = macho::archs(&data);
        if !archs.iter().any(|a| a == arch || (arch == "arm64" && a == "arm64e")) {
            r.skipped.push((f.clone(), format!("no {arch} slice ({})", archs.join(", "))));
            continue;
        }
        let b = match macho::parse_arch(&data, Some(arch)) {
            Ok(b) => b,
            Err(e) => {
                r.skipped.push((f.clone(), e.to_string()));
                continue;
            }
        };
        if b.platform != 0 && b.platform != macho::PLATFORM_MACOS && b.platform != macho::PLATFORM_CATALYST {
            *r.other_platforms.entry(macho::platform_name(b.platform)).or_default() += 1;
            continue;
        }
        r.binaries += 1;
        let loader = normalize(f);
        let mut libs: Vec<Option<String>> = Vec::new();
        for d in &b.dylibs {
            if is_system(&d.path) {
                let lib = canonical(&d.path);
                *r.users.entry(lib.clone()).or_default() += 1;
                libs.push(Some(lib));
            } else {
                if resolve(&d.path, &loader, exe.as_deref(), &b.rpaths, &all).is_none() && d.link != Link::Weak {
                    *r.absent.entry(d.path.clone()).or_default() += 1;
                }
                libs.push(None);
            }
        }
        let mut seen = HashSet::new();
        for (from, sym) in &b.imports {
            if !seen.insert((*from, sym.as_str())) {
                continue;
            }
            match from {
                From::Lib(i) => {
                    if let Some(Some(lib)) = libs.get(*i) {
                        *r.system.entry(lib.clone()).or_default().entry(sym.clone()).or_default() += 1;
                    }
                }
                From::Flat => *r.flat.entry(sym.clone()).or_default() += 1,
                _ => {}
            }
        }
    }
    for lib in r.system.keys() {
        r.provided.insert(lib.clone(), provided(root, lib, arch));
    }
    Ok(r)
}

impl Report {
    pub fn totals(&self) -> (usize, usize) {
        let mut all = 0;
        let mut have = 0;
        for (lib, syms) in &self.system {
            let p = &self.provided[lib];
            all += syms.len();
            have += syms.keys().filter(|s| p.contains(*s)).count();
        }
        (all, have)
    }

    /// The summary: per library, symbols missing and how many binaries use it.
    pub fn text(&self, name: &str, top: usize) -> String {
        let (all, have) = self.totals();
        let mut s = String::new();
        s += &format!("{name} ({}): {} Mach-O files read", self.arch, self.binaries);
        s += "\n";
        if !self.other_platforms.is_empty() {
            let parts: Vec<String> = self.other_platforms.iter().map(|(p, n)| format!("{n} {p}")).collect();
            s += &format!("Not counted, built for other platforms: {}\n", parts.join(", "));
        }
        if !self.skipped.is_empty() {
            let mut why: BTreeMap<String, usize> = BTreeMap::new();
            for (_, w) in &self.skipped {
                let w = if w.starts_with("no ") {
                    format!("without {}", self.arch)
                } else if w == "static library" {
                    "static libraries (used when building, not loaded)".into()
                } else {
                    w.clone()
                };
                *why.entry(w).or_default() += 1;
            }
            let parts: Vec<String> = why.iter().map(|(w, n)| format!("{n} {w}")).collect();
            s += &format!("Not read: {}\n", parts.join(", "));
        }
        s += &format!("System libraries and frameworks it links: {}\n", self.system.len().max(self.users.len()));
        let pct = if all == 0 { 100.0 } else { have as f64 * 100.0 / all as f64 };
        s += &format!("Anuvad provides {have} of the {all} system symbols it imports ({pct:.1}%); {} missing.\n", all - have);
        let mut rows: Vec<(&String, usize, usize)> = self
            .system
            .iter()
            .map(|(lib, syms)| (lib, syms.keys().filter(|k| !self.provided[lib].contains(*k)).count(), self.users.get(lib).copied().unwrap_or(0)))
            .filter(|r| r.1 > 0)
            .collect();
        rows.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
        let mut by_kind: BTreeMap<&str, (usize, usize)> = BTreeMap::new();
        for (lib, n, _) in &rows {
            let e = by_kind.entry(kind(lib)).or_default();
            e.0 += 1;
            e.1 += n;
        }
        s += "\nMissing, by kind:\n";
        for (k, (libs, n)) in &by_kind {
            s += &format!("  {k:<18} {libs:>5} libraries  {n:>8} symbols\n");
        }
        s += &format!("\nMissing, by library (top {}):\n", top.min(rows.len()));
        s += &format!("  {:<44} {:>8}  {:>8}\n", "library", "symbols", "binaries");
        for (lib, n, users) in rows.iter().take(top) {
            let label = format!("{} ({})", short(lib), kind(lib));
            s += &format!("  {label:<44} {n:>8}  {users:>8}\n");
        }
        if !self.flat.is_empty() {
            s += &format!("\nLooked up in any loaded image (flat namespace): {} symbols\n", self.flat.len());
        }
        if !self.absent.is_empty() {
            s += &format!("\nReferred to but not in the app ({}):\n", self.absent.len());
            for (lib, n) in self.absent.iter().take(10) {
                s += &format!("  {lib} ({n})\n");
            }
        }
        s
    }

    /// Every missing symbol: library, symbol, binaries that import it.
    pub fn tsv(&self) -> String {
        let mut s = String::from("library\tsymbol\tbinaries\n");
        for (lib, syms) in &self.system {
            for (sym, n) in syms {
                if !self.provided[lib].contains(sym) {
                    s += &format!("{lib}\t{sym}\t{n}\n");
                }
            }
        }
        s
    }
}

/// An app bundle's main program: Info.plist's CFBundleExecutable, or else
/// Contents/MacOS/ named like the bundle.
pub fn bundle_executable(bundle: &Path) -> Option<PathBuf> {
    let named = plist::Value::from_file(bundle.join("Contents/Info.plist"))
        .ok()
        .and_then(|v| v.as_dictionary().and_then(|d| d.get("CFBundleExecutable")).and_then(|e| e.as_string()).map(str::to_owned));
    let name = named.or_else(|| bundle.file_stem().map(|s| s.to_string_lossy().into_owned()))?;
    let exe = bundle.join("Contents/MacOS").join(name);
    exe.is_file().then_some(exe)
}
