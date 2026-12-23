//! Opening a disk image: which format it is, the disk inside, and the
//! volumes on that disk.

use crate::dev::{bad, Dev, FileDev};
use crate::part::{self, Fs};
use crate::udif::{self, Udif};
use crate::vfs::Volume;
use crate::{apfs, hfs};
use std::io;
use std::path::Path;
use std::sync::Arc;

pub struct Image {
    /// "UDIF" (a .dmg), or "raw" (.cdr, .iso, .img).
    pub format: &'static str,
    /// For UDIF: each compression method used and how many bytes it holds.
    pub methods: Vec<(&'static str, u64)>,
    pub disk: Dev,
    pub volumes: Vec<Arc<dyn Volume>>,
    /// Volumes found that couldn't be opened, and why.
    pub skipped: Vec<String>,
}

pub fn open(path: &Path) -> io::Result<Image> {
    let file: Dev = Arc::new(FileDev::open(path)?);
    if udif::is_encrypted(&*file) {
        return Err(bad("the image is encrypted; Anuvad can't open encrypted images yet"));
    }
    let mut head = [0u8; 4];
    if file.size() >= 4 {
        file.read_at(0, &mut head)?;
    }
    if &head == b"sprs" {
        return Err(bad("sparse images (.sparseimage) aren't supported yet; convert with hdiutil on a Mac"));
    }
    let (format, methods, disk): (_, _, Dev) = if udif::is_udif(&*file) {
        let u = Udif::open(file)?;
        let mut methods: Vec<(&'static str, u64)> = Vec::new();
        for c in &u.chunks {
            match methods.iter_mut().find(|m| m.0 == c.kind.name()) {
                Some(m) => m.1 += c.len,
                None => methods.push((c.kind.name(), c.len)),
            }
        }
        ("UDIF", methods, Arc::new(u))
    } else {
        ("raw", Vec::new(), file)
    };
    let mut volumes: Vec<Arc<dyn Volume>> = Vec::new();
    let mut skipped = Vec::new();
    for f in part::find(&disk) {
        match f.fs {
            Fs::HfsPlus => match hfs::Hfs::open(f.dev) {
                Ok(v) => volumes.push(Arc::new(v)),
                Err(e) => skipped.push(format!("HFS+ at {}: {e}", f.start)),
            },
            Fs::Apfs => match apfs::volumes(f.dev) {
                Ok(vs) => {
                    for v in vs {
                        match v {
                            Ok(v) => volumes.push(Arc::new(v)),
                            Err(e) => skipped.push(e.to_string()),
                        }
                    }
                }
                Err(e) => skipped.push(format!("APFS at {}: {e}", f.start)),
            },
        }
    }
    if volumes.is_empty() && skipped.is_empty() {
        return Err(bad("not a Mac disk image: there's no HFS+ or APFS volume in it"));
    }
    Ok(Image { format, methods, disk, volumes, skipped })
}
