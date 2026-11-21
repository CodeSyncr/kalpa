//! `kalpad etc-merge`: three-way merge of /etc against the defaults in
//! /usr/share/factory/etc (ADR-0013). Runs in the initrd on /sysroot.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

/// A file's identity for comparison: content hash, or symlink target.
#[derive(PartialEq, Eq, Clone, Debug)]
enum Id {
    File(String),
    Link(String),
}

fn id(p: &Path) -> Option<Id> {
    let md = fs::symlink_metadata(p).ok()?;
    if md.file_type().is_symlink() {
        return Some(Id::Link(fs::read_link(p).ok()?.to_string_lossy().into_owned()));
    }
    if md.is_file() {
        return Some(Id::File(crate::manifest::hex(&Sha256::digest(fs::read(p).ok()?))));
    }
    None
}

/// Every file and symlink under `dir`, by path relative to it.
fn tree(dir: &Path) -> io::Result<BTreeMap<PathBuf, Id>> {
    let mut out = BTreeMap::new();
    fn walk(base: &Path, dir: &Path, out: &mut BTreeMap<PathBuf, Id>) -> io::Result<()> {
        let rd = match fs::read_dir(dir) {
            Ok(rd) => rd,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(e),
        };
        for e in rd {
            let p = e?.path();
            let ft = fs::symlink_metadata(&p)?.file_type();
            if ft.is_dir() {
                walk(base, &p, out)?;
            } else if let Some(i) = id(&p) {
                out.insert(p.strip_prefix(base).unwrap().to_path_buf(), i);
            }
        }
        Ok(())
    }
    walk(dir, dir, &mut out)?;
    Ok(out)
}

fn copy(src: &Path, dst: &Path) -> io::Result<()> {
    if let Some(d) = dst.parent() {
        fs::create_dir_all(d)?;
    }
    let md = fs::symlink_metadata(src)?;
    let tmp = dst.with_file_name(format!(".{}.kalpa-tmp", dst.file_name().unwrap().to_string_lossy()));
    let _ = fs::remove_file(&tmp);
    if md.file_type().is_symlink() {
        symlink(fs::read_link(src)?, &tmp)?;
    } else {
        fs::copy(src, &tmp)?;
        fs::set_permissions(&tmp, fs::Permissions::from_mode(md.permissions().mode()))?;
    }
    if fs::symlink_metadata(dst).map(|m| m.is_dir()).unwrap_or(false) {
        fs::remove_dir_all(dst)?;
    }
    fs::rename(&tmp, dst)
}

#[derive(Default, Debug)]
pub struct Report {
    pub installed: usize,
    pub updated: usize,
    pub removed: usize,
    pub kept_local: usize,
    pub conflicts: Vec<PathBuf>,
    pub skipped: bool,
}

/// Merges `factory` (new defaults) into `etc`, with `base` holding the
/// defaults applied last time. `base` becomes a copy of `factory`.
pub fn merge(factory: &Path, etc: &Path, base: &Path, stamp: &Path) -> io::Result<Report> {
    let new = tree(factory)?;
    let mut h = Sha256::new();
    for (p, i) in &new {
        h.update(format!("{}\0{:?}\0", p.display(), i));
    }
    let digest = crate::manifest::hex(&h.finalize());
    let mut r = Report::default();
    if fs::read_to_string(stamp).map(|s| s.trim() == digest).unwrap_or(false) {
        r.skipped = true;
        return Ok(r);
    }
    let old = tree(base)?;
    let applied_before = base.exists();

    for (rel, new_id) in &new {
        let local = etc.join(rel);
        let local_id = id(&local);
        let base_id = old.get(rel);
        match (local_id, base_id) {
            (None, None) => {
                copy(&factory.join(rel), &local)?;
                r.installed += 1;
            }
            (None, Some(_)) => {} // the user deleted it: leave it deleted
            (Some(l), None) if !applied_before || &l == new_id => {
                // First merge on a system set up some other way: same file, or adopt the default.
                if &l != new_id {
                    copy(&factory.join(rel), &local)?;
                    r.updated += 1;
                }
            }
            (Some(_), None) => r.kept_local += 1, // the user created it before we shipped one
            (Some(l), Some(b)) if &l == b => {
                if new_id != b {
                    copy(&factory.join(rel), &local)?;
                    r.updated += 1;
                }
            }
            (Some(l), Some(b)) => {
                if new_id != b && &l != new_id {
                    let side = local.with_file_name(format!("{}.kalpa-new", local.file_name().unwrap().to_string_lossy()));
                    copy(&factory.join(rel), &side)?;
                    r.conflicts.push(rel.clone());
                } else {
                    r.kept_local += 1;
                }
            }
        }
    }
    for (rel, b) in &old {
        if new.contains_key(rel) {
            continue;
        }
        let local = etc.join(rel);
        if id(&local).as_ref() == Some(b) {
            fs::remove_file(&local)?;
            r.removed += 1;
        }
    }

    // base := factory, replaced as a whole.
    let next = base.with_file_name("etc-base.new");
    let _ = fs::remove_dir_all(&next);
    for rel in new.keys() {
        copy(&factory.join(rel), &next.join(rel))?;
    }
    fs::create_dir_all(&next)?;
    let _ = fs::remove_dir_all(base);
    fs::rename(&next, base)?;
    fs::write(stamp, format!("{digest}\n"))?;
    Ok(r)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn w(p: &Path, s: &str) {
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, s).unwrap();
    }
    fn r(p: &Path) -> Option<String> {
        fs::read_to_string(p).ok()
    }

    #[test]
    fn three_way() {
        let t = std::env::temp_dir().join(format!("kalpad-etc-{}", std::process::id()));
        let _ = fs::remove_dir_all(&t);
        let (f, e, b, s) = (t.join("factory"), t.join("etc"), t.join("var/etc-base"), t.join("var/stamp"));
        fs::create_dir_all(t.join("var")).unwrap();

        // First boot: everything installed.
        w(&f.join("hostname"), "kalpa\n");
        w(&f.join("ssh/sshd_config"), "v1\n");
        w(&f.join("profile"), "p1\n");
        w(&f.join("gone"), "g\n");
        let rep = merge(&f, &e, &b, &s).unwrap();
        assert_eq!(rep.installed, 4);
        assert_eq!(r(&e.join("ssh/sshd_config")).as_deref(), Some("v1\n"));

        // Unchanged factory: skipped.
        assert!(merge(&f, &e, &b, &s).unwrap().skipped);

        // The user edits hostname and profile, deletes nothing.
        w(&e.join("hostname"), "mybox\n");
        w(&e.join("profile"), "mine\n");
        // A new release changes sshd_config and profile, drops "gone".
        w(&f.join("ssh/sshd_config"), "v2\n");
        w(&f.join("profile"), "p2\n");
        fs::remove_file(f.join("gone")).unwrap();
        let rep = merge(&f, &e, &b, &s).unwrap();
        assert_eq!(r(&e.join("ssh/sshd_config")).as_deref(), Some("v2\n"), "untouched file follows the defaults");
        assert_eq!(r(&e.join("hostname")).as_deref(), Some("mybox\n"), "user's change kept");
        assert_eq!(r(&e.join("profile")).as_deref(), Some("mine\n"), "conflict keeps the user's file");
        assert_eq!(r(&e.join("profile.kalpa-new")).as_deref(), Some("p2\n"), "and saves the new default beside it");
        assert_eq!(rep.conflicts, vec![PathBuf::from("profile")]);
        assert!(!e.join("gone").exists(), "dropped default removed");

        // The user deletes hostname: it stays deleted across releases.
        fs::remove_file(e.join("hostname")).unwrap();
        w(&f.join("hostname"), "kalpa2\n");
        merge(&f, &e, &b, &s).unwrap();
        assert!(!e.join("hostname").exists());
        let _ = fs::remove_dir_all(&t);
    }
}
