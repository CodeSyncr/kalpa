//! Reading and writing sysfs, under a root that tests can replace.

use std::path::{Path, PathBuf};

#[derive(Clone, Debug)]
pub struct Sysfs(PathBuf);

impl Sysfs {
    pub fn new(root: impl Into<PathBuf>) -> Sysfs {
        Sysfs(root.into())
    }

    /// `rel` ("sys/class/...") under the root.
    pub fn path(&self, rel: &str) -> PathBuf {
        self.0.join(rel)
    }

    /// The entries of a directory, sorted; none if it isn't there.
    pub fn list(&self, rel: &str) -> Vec<PathBuf> {
        let mut v: Vec<PathBuf> = std::fs::read_dir(self.path(rel)).map(|d| d.flatten().map(|e| e.path()).collect()).unwrap_or_default();
        v.sort();
        v
    }

    /// The hwmon device a driver registered under `name`.
    pub fn hwmon(&self, name: &str) -> Option<PathBuf> {
        self.list("sys/class/hwmon").into_iter().find(|d| read(&d.join("name")).as_deref() == Some(name))
    }
}

pub fn read(p: &Path) -> Option<String> {
    std::fs::read_to_string(p).ok().map(|s| s.trim().to_string())
}

pub fn read_num(p: &Path) -> Option<i64> {
    read(p)?.parse().ok()
}

pub fn write(p: &Path, value: impl ToString) -> Result<(), String> {
    use std::io::Write;
    // Never create: a missing attribute means the driver doesn't have it.
    std::fs::OpenOptions::new()
        .write(true)
        .truncate(true)
        .open(p)
        .and_then(|mut f| f.write_all(value.to_string().as_bytes()))
        .map_err(|e| format!("{}: {e}", p.display()))
}
