//! `kalpad update`: fetch a signed release and write it into the inactive slot
//! (ADR-0010, ADR-0011). Safe against power loss at any point: the inactive
//! slot's boot entry is removed first and the new one appears last.

use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use crate::fastcdc;
use crate::manifest::{self, Manifest, PublicKey};
use crate::system::{self, Slot};

pub struct Config {
    pub server: String,
    pub channel: String,
}

/// Reads `/etc/kalpa/update.conf`, falling back to `/usr/lib/kalpa/update.conf`.
pub fn load_config(root: &Path) -> Result<Config, String> {
    let mut server = String::new();
    let mut channel = "stable".to_string();
    for p in ["usr/lib/kalpa/update.conf", "etc/kalpa/update.conf"] {
        let Ok(text) = fs::read_to_string(root.join(p)) else { continue };
        for line in text.lines() {
            let line = line.trim();
            if line.starts_with('#') {
                continue;
            }
            if let Some((k, v)) = line.split_once('=') {
                match k.trim() {
                    "server" => server = v.trim().trim_end_matches('/').to_string(),
                    "channel" => channel = v.trim().to_string(),
                    _ => {}
                }
            }
        }
    }
    if server.is_empty() {
        return Err("no update server set (server = ... in /etc/kalpa/update.conf)".into());
    }
    Ok(Config { server, channel })
}

fn get(url: &str) -> Result<Vec<u8>, String> {
    let mut resp = ureq::get(url).call().map_err(|e| format!("{url}: {e}"))?;
    resp.body_mut()
        .with_config()
        .limit(64 << 20)
        .read_to_vec()
        .map_err(|e| format!("{url}: {e}"))
}

/// Where each chunk of the running release can be read locally.
type Index = HashMap<String, (PathBuf, u64, usize)>;

fn index_device(index: &mut Index, dev: &Path, len: u64) -> io::Result<()> {
    let f = File::open(dev)?;
    fastcdc::chunks(f.take(len), |off, c| {
        let sha = manifest::hex(&Sha256::digest(c));
        index.entry(sha).or_insert((dev.to_path_buf(), off, c.len()));
        Ok(())
    })
}

fn read_local(path: &Path, off: u64, len: usize) -> io::Result<Vec<u8>> {
    let mut f = File::open(path)?;
    f.seek(SeekFrom::Start(off))?;
    let mut b = vec![0u8; len];
    f.read_exact(&mut b)?;
    Ok(b)
}

pub struct Stats {
    pub local: u64,
    pub downloaded: u64,
}

/// Writes one manifest file to `dst`, taking chunks from the index or the server.
fn write_file(cfg: &Config, file: &manifest::File, index: &Index, dst: &Path, what: &str, stats: &mut Stats) -> Result<(), String> {
    let mut out = OpenOptions::new().write(true).open(dst).map_err(|e| format!("{}: {e}", dst.display()))?;
    let room = out.seek(SeekFrom::End(0)).map_err(|e| e.to_string())?;
    out.seek(SeekFrom::Start(0)).map_err(|e| e.to_string())?;
    if dst.starts_with("/dev") && room < file.size {
        return Err(format!("{} holds {} bytes; {what} needs {}", dst.display(), room, file.size));
    }
    let mut whole = Sha256::new();
    let total = file.chunks.len().max(1);
    let mut last_pct = usize::MAX;
    for (i, c) in file.chunks.iter().enumerate() {
        let data = match index.get(&c.sha256) {
            Some((p, off, len)) if *len == c.size => {
                stats.local += c.size as u64;
                read_local(p, *off, *len).map_err(|e| e.to_string())?
            }
            _ => {
                let z = get(&format!("{}/chunks/{}/{}.zst", cfg.server, &c.sha256[..2], c.sha256))?;
                let mut d = Vec::with_capacity(c.size);
                ruzstd::decoding::StreamingDecoder::new(&mut &z[..])
                    .map_err(|e| format!("chunk {}: {e}", c.sha256))?
                    .read_to_end(&mut d)
                    .map_err(|e| format!("chunk {}: {e}", c.sha256))?;
                stats.downloaded += z.len() as u64;
                d
            }
        };
        if data.len() != c.size || manifest::hex(&Sha256::digest(&data)) != c.sha256 {
            return Err(format!("chunk {} failed its hash check: refusing the update", c.sha256));
        }
        whole.update(&data);
        out.write_all(&data).map_err(|e| format!("{}: {e}", dst.display()))?;
        let pct = (i + 1) * 100 / total;
        if pct / 10 != last_pct / 10 {
            println!("kalpad: writing {what}: {pct}%");
            last_pct = pct;
        }
    }
    out.sync_all().map_err(|e| e.to_string())?;
    let written: u64 = file.chunks.iter().map(|c| c.size as u64).sum();
    if written != file.size || manifest::hex(&whole.finalize()) != file.sha256 {
        return Err(format!("{what} does not match the manifest: refusing the update"));
    }
    Ok(())
}

fn sync_dir(dir: &Path) {
    if let Ok(d) = File::open(dir) {
        let _ = d.sync_all();
    }
}

pub struct Current {
    pub version: String,
    pub image: String,
    pub arch: String,
    pub slot: Slot,
}

pub fn current() -> Result<Current, String> {
    let osr = fs::read_to_string("/usr/lib/os-release").map_err(|e| e.to_string())?;
    let cmdline = fs::read_to_string("/proc/cmdline").map_err(|e| e.to_string())?;
    let slot = system::active_slot(&cmdline).ok_or("this boot has no A/B slot on its command line")?;
    Ok(Current {
        version: system::os_release(&osr, "IMAGE_VERSION").unwrap_or_default(),
        image: system::os_release(&osr, "IMAGE_ID").unwrap_or_default(),
        arch: std::env::consts::ARCH.to_string(),
        slot,
    })
}

/// The release last written to a slot: its version and that slot's letter.
fn pending() -> Option<(String, String)> {
    let text = fs::read_to_string("/var/lib/kalpa/pending").ok()?;
    let of = |k: &str| text.lines().find_map(|l| l.strip_prefix(k)).map(str::to_string);
    Some((of("version=")?, of("slot=")?))
}

/// What became of it, by its boot entry: systemd-boot counts the tries down in
/// the name, "kalpa-b+0-3.efi" being out of them.
#[derive(Debug, PartialEq)]
pub enum Fate {
    /// Starts at the next restart, or is being tried
    Waiting,
    Failed,
}

fn fate(entries: &[PathBuf]) -> Option<Fate> {
    let name = entries.first()?.file_name()?.to_str()?;
    Some(if name.contains("+0-") || name.contains("+0.") { Fate::Failed } else { Fate::Waiting })
}

/// What became of `version`, if it is the one last written and isn't running.
pub fn tried(cur: &Current, version: &str) -> Option<Fate> {
    let (v, slot) = pending()?;
    let slot = [Slot::A, Slot::B].into_iter().find(|s| s.letter() == slot)?;
    if v != version || cur.version == v || cur.slot == slot {
        return None;
    }
    fate(&system::slot_entries(&system::esp_linux_dir().ok()?, slot).ok()?)
}

/// The version of an update that didn't start, and was given up.
pub fn failed() -> Option<String> {
    let (v, _) = pending()?;
    (tried(&current().ok()?, &v) == Some(Fate::Failed)).then_some(v)
}

/// Fetches and verifies the channel's latest manifest.
pub fn check(cfg: &Config, cur: &Current) -> Result<Manifest, String> {
    let key_text = fs::read_to_string("/usr/lib/kalpa/keys/release.pub").map_err(|e| format!("release key: {e}"))?;
    let key = PublicKey::parse(&key_text)?;
    let base = format!("{}/{}/{}/{}", cfg.server, cfg.channel, cur.image, cur.arch);
    let body = get(&format!("{base}/manifest.json"))?;
    let sig = get(&format!("{base}/manifest.json.sig"))?;
    let m = key.verify(&body, &sig).map_err(|e| format!("manifest refused: {e}"))?;
    if m.channel != cfg.channel {
        return Err(format!("manifest is for channel {}, not {}", m.channel, cfg.channel));
    }
    if m.image != cur.image || m.arch != cur.arch {
        return Err(format!("manifest is for {} {}, this is {} {}", m.image, m.arch, cur.image, cur.arch));
    }
    Ok(m)
}

/// Applies `m` to the inactive slot. Returns the new boot entry's path.
pub fn apply(cfg: &Config, cur: &Current, m: &Manifest) -> Result<PathBuf, String> {
    let target = cur.slot.other();
    let esp = system::esp_linux_dir().map_err(|e| e.to_string())?;

    // 1. The inactive slot can no longer be booted while we overwrite it.
    for p in system::slot_entries(&esp, target).map_err(|e| e.to_string())? {
        fs::remove_file(&p).map_err(|e| format!("{}: {e}", p.display()))?;
    }
    sync_dir(&esp);

    // 2. Chunks we already have, from the running slot.
    let sizes = system::slot_sizes(&cur.slot.verity_dev()).map_err(|e| format!("running slot: {e}"))?;
    let mut index = Index::new();
    index_device(&mut index, &cur.slot.usr_dev(), sizes.usr).map_err(|e| e.to_string())?;
    index_device(&mut index, &cur.slot.verity_dev(), sizes.verity).map_err(|e| e.to_string())?;

    // 3. Write and check the slot.
    let mut stats = Stats { local: 0, downloaded: 0 };
    println!("kalpad: updating slot {} to {} ({} {})", target.letter(), m.version, m.image, m.arch);
    write_file(cfg, &m.usr, &index, &target.usr_dev(), "usr", &mut stats)?;
    write_file(cfg, &m.verity, &index, &target.verity_dev(), "verity", &mut stats)?;

    // 4. The boot entry last, under a temporary name until it is complete.
    let entry = esp.join(format!("kalpa-{}+3.efi", target.letter()));
    let tmp = esp.join(format!(".kalpa-{}.efi.tmp", target.letter()));
    File::create(&tmp).map_err(|e| e.to_string())?;
    let uki = m.ukis.get(target.letter()).ok_or(format!("manifest has no boot entry for slot {}", target.letter()))?;
    write_file(cfg, uki, &Index::new(), &tmp, "boot entry", &mut stats)?;
    fs::rename(&tmp, &entry).map_err(|e| e.to_string())?;
    sync_dir(&esp);

    let _ = fs::create_dir_all("/var/lib/kalpa");
    let _ = fs::write(
        "/var/lib/kalpa/pending",
        format!("version={}\nslot={}\n", m.version, target.letter()),
    );
    println!(
        "kalpad: {} ready in slot {}: {} MiB reused, {} MiB downloaded. Reboot to start it.",
        m.version,
        target.letter(),
        stats.local >> 20,
        stats.downloaded >> 20
    );
    Ok(entry)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_boot_entry_says_what_became_of_it() {
        let of = |n: &str| fate(&[PathBuf::from("/efi/EFI/Linux").join(n)]);
        assert_eq!(of("kalpa-b+3.efi"), Some(Fate::Waiting));
        assert_eq!(of("kalpa-b+1-2.efi"), Some(Fate::Waiting));
        assert_eq!(of("kalpa-b+0-3.efi"), Some(Fate::Failed));
        assert_eq!(of("kalpa-b.efi"), Some(Fate::Waiting));
        assert_eq!(fate(&[]), None);
    }
}
