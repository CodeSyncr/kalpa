//! cpio archives, as inside package payloads and `.xip` files: the "odc"
//! format (`070707`, octal) Apple's tools write, and "newc" (`070701`/`070702`).
//! Extraction streams, so archives of any size work.

use crate::dev::bad;
use std::collections::HashMap;
use std::io::{self, Read};
use std::path::{Component, Path, PathBuf};

pub struct Header {
    pub name: String,
    pub mode: u32,
    pub ino: u64,
    pub dev: u64,
    pub nlink: u32,
    pub mtime: i64,
    pub size: u64,
}

fn num(b: &[u8], radix: u32) -> io::Result<u64> {
    let s = std::str::from_utf8(b).map_err(|_| bad("cpio: bad header"))?;
    u64::from_str_radix(s.trim_matches(|c: char| c == '\0' || c == ' '), radix).map_err(|_| bad("cpio: bad number in header"))
}

fn skip(r: &mut dyn Read, n: u64) -> io::Result<()> {
    io::copy(&mut r.take(n), &mut io::sink()).and_then(|k| if k == n { Ok(()) } else { Err(bad("cpio: archive ends early")) })
}

/// Reads the next header; `None` at the trailer.
pub fn next(r: &mut dyn Read) -> io::Result<Option<(Header, u64)>> {
    let mut magic = [0u8; 6];
    r.read_exact(&mut magic)?;
    let (h, pad) = match &magic {
        b"070707" => {
            let mut b = [0u8; 70];
            r.read_exact(&mut b)?;
            let namesize = num(&b[53..59], 8)?;
            let mut name = vec![0u8; namesize as usize];
            r.read_exact(&mut name)?;
            let h = Header {
                dev: num(&b[0..6], 8)?,
                ino: num(&b[6..12], 8)?,
                mode: num(&b[12..18], 8)? as u32,
                nlink: num(&b[30..36], 8)? as u32,
                mtime: num(&b[42..53], 8)? as i64,
                size: num(&b[59..70], 8)?,
                name: cstr(&name),
            };
            (h, 0)
        }
        b"070701" | b"070702" => {
            let mut b = [0u8; 104];
            r.read_exact(&mut b)?;
            // ino mode uid gid nlink mtime filesize devmajor devminor
            // rdevmajor rdevminor namesize check, 8 hex digits each.
            let f = |i: usize| num(&b[i * 8..i * 8 + 8], 16);
            let namesize = f(11)?;
            let mut name = vec![0u8; namesize as usize];
            r.read_exact(&mut name)?;
            // The header and name are padded to 4 bytes, and so is the data.
            skip(r, (4 - (110 + namesize) % 4) % 4)?;
            let size = f(6)?;
            let h = Header { ino: f(0)?, mode: f(1)? as u32, nlink: f(4)? as u32, mtime: f(5)? as i64, size, dev: f(7)? << 32 | f(8)?, name: cstr(&name) };
            (h, (4 - size % 4) % 4)
        }
        _ => return Err(bad("cpio: not an odc or newc archive")),
    };
    if h.name == "TRAILER!!!" {
        return Ok(None);
    }
    Ok(Some((h, pad)))
}

fn cstr(b: &[u8]) -> String {
    let end = b.iter().position(|&c| c == 0).unwrap_or(b.len());
    String::from_utf8_lossy(&b[..end]).into_owned()
}

/// Where an archive path goes under `dest`, or `None` if it would leave it.
pub fn safe_join(dest: &Path, name: &str) -> Option<PathBuf> {
    let mut p = dest.to_path_buf();
    let mut any = false;
    for c in Path::new(name).components() {
        match c {
            Component::Normal(s) => {
                p.push(s);
                any = true;
            }
            Component::CurDir | Component::RootDir => {}
            Component::ParentDir | Component::Prefix(_) => return None,
        }
    }
    any.then_some(p)
}

pub struct Stats {
    pub files: u64,
    pub dirs: u64,
    pub links: u64,
    pub bytes: u64,
}

/// Extracts the whole archive into `dest`.
pub fn extract(r: &mut dyn Read, dest: &Path, progress: &mut dyn FnMut(&Stats, &str)) -> io::Result<Stats> {
    std::fs::create_dir_all(dest)?;
    let mut st = Stats { files: 0, dirs: 0, links: 0, bytes: 0 };
    // Hard links: the first path written for each (device, inode).
    let mut seen: HashMap<(u64, u64), (PathBuf, bool)> = HashMap::new();
    let mut dirs: Vec<(PathBuf, u32, i64)> = Vec::new();
    while let Some((h, pad)) = next(r)? {
        let Some(path) = safe_join(dest, &h.name) else {
            skip(r, h.size + pad)?;
            continue;
        };
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        match h.mode & 0o170000 {
            0o040000 => {
                std::fs::create_dir_all(&path)?;
                dirs.push((path.clone(), h.mode, h.mtime));
                st.dirs += 1;
                skip(r, h.size + pad)?;
            }
            0o120000 => {
                let mut t = vec![0u8; h.size as usize];
                r.read_exact(&mut t)?;
                skip(r, pad)?;
                let _ = std::fs::remove_file(&path);
                #[cfg(unix)]
                std::os::unix::fs::symlink(cstr(&t), &path)?;
                st.links += 1;
            }
            0o100000 | 0 => {
                let key = (h.dev, h.ino);
                if h.nlink > 1 {
                    if let Some((first, empty)) = seen.get(&key).cloned() {
                        // Another name for a file already written. Formats
                        // differ on which name carries the data (odc: each;
                        // newc: the last), so write it once, to the first.
                        if h.size > 0 && empty {
                            let mut f = std::fs::File::create(&first)?;
                            if io::copy(&mut r.take(h.size), &mut f)? != h.size {
                                return Err(bad("cpio: archive ends inside a file"));
                            }
                            seen.insert(key, (first.clone(), false));
                            st.bytes += h.size;
                        } else {
                            skip(r, h.size)?;
                        }
                        skip(r, pad)?;
                        let _ = std::fs::remove_file(&path);
                        if std::fs::hard_link(&first, &path).is_err() {
                            std::fs::copy(&first, &path)?;
                        }
                        st.files += 1;
                        progress(&st, &h.name);
                        continue;
                    }
                }
                let mut f = std::fs::File::create(&path)?;
                let n = io::copy(&mut r.take(h.size), &mut f)?;
                if n != h.size {
                    return Err(bad("cpio: archive ends inside a file"));
                }
                skip(r, pad)?;
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    f.set_permissions(std::fs::Permissions::from_mode((h.mode & 0o777) | 0o600))?;
                }
                let _ = f.set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(h.mtime.max(0) as u64));
                if h.nlink > 1 {
                    seen.insert(key, (path.clone(), h.size == 0));
                }
                st.files += 1;
                st.bytes += h.size;
            }
            _ => skip(r, h.size + pad)?,
        }
        progress(&st, &h.name);
    }
    // Folders last, so writing into them didn't change their times.
    #[cfg(unix)]
    for (p, mode, mtime) in dirs.into_iter().rev() {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&p, std::fs::Permissions::from_mode((mode & 0o777) | 0o700));
        if let Ok(f) = std::fs::File::open(&p) {
            let _ = f.set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(mtime.max(0) as u64));
        }
    }
    Ok(st)
}

/// Lists the archive: (name, mode, size) for each entry.
pub fn list(r: &mut dyn Read) -> io::Result<Vec<(String, u32, u64)>> {
    let mut out = Vec::new();
    while let Some((h, pad)) = next(r)? {
        skip(r, h.size + pad)?;
        out.push((h.name, h.mode, h.size));
    }
    Ok(out)
}
