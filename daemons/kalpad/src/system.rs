//! What the running system looks like: slots, the ESP, os-release.

use std::fs;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

pub const BLOCK: u64 = 4096;

/// A/B slot letter ("a" or "b").
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Slot {
    A,
    B,
}

impl Slot {
    pub fn letter(self) -> &'static str {
        match self {
            Slot::A => "a",
            Slot::B => "b",
        }
    }
    pub fn other(self) -> Slot {
        match self {
            Slot::A => Slot::B,
            Slot::B => Slot::A,
        }
    }
    pub fn usr_dev(self) -> PathBuf {
        PathBuf::from(format!("/dev/disk/by-partlabel/kalpa-usr-{}", self.letter()))
    }
    pub fn verity_dev(self) -> PathBuf {
        PathBuf::from(format!("/dev/disk/by-partlabel/kalpa-usr-{}-v", self.letter()))
    }
}

/// The slot this boot runs from, from the kernel command line the UKI set.
pub fn active_slot(cmdline: &str) -> Option<Slot> {
    for w in cmdline.split_whitespace() {
        match w {
            "systemd.verity_usr_data=PARTLABEL=kalpa-usr-a" => return Some(Slot::A),
            "systemd.verity_usr_data=PARTLABEL=kalpa-usr-b" => return Some(Slot::B),
            _ => {}
        }
    }
    None
}

/// Reads KEY from an os-release file.
pub fn os_release(text: &str, key: &str) -> Option<String> {
    text.lines().find_map(|l| {
        let v = l.strip_prefix(key)?.strip_prefix('=')?;
        Some(v.trim_matches('"').to_string())
    })
}

/// The mounted EFI system partition's `EFI/Linux` folder.
pub fn esp_linux_dir() -> io::Result<PathBuf> {
    for base in ["/efi", "/boot"] {
        let d = Path::new(base).join("EFI/Linux");
        if d.is_dir() {
            return Ok(d);
        }
    }
    Err(io::Error::new(io::ErrorKind::NotFound, "EFI system partition not mounted at /efi or /boot"))
}

/// UKIs in `dir` that boot `slot`: kalpa-<slot>.efi, with or without a boot counter.
pub fn slot_entries(dir: &Path, slot: Slot) -> io::Result<Vec<PathBuf>> {
    let stem = format!("kalpa-{}", slot.letter());
    let mut out = Vec::new();
    for e in fs::read_dir(dir)? {
        let e = e?;
        let name = e.file_name().to_string_lossy().into_owned();
        if let Some(rest) = name.strip_suffix(".efi")
            && (rest == stem || rest.starts_with(&format!("{stem}+")))
        {
            out.push(e.path());
        }
    }
    Ok(out)
}

/// Sizes of the image in a slot, from its verity superblock: the data covered
/// and the hash device's length (same layout as kalpa compose writes).
pub struct SlotSizes {
    pub usr: u64,
    pub verity: u64,
}

pub fn slot_sizes(verity_dev: &Path) -> io::Result<SlotSizes> {
    let mut f = fs::File::open(verity_dev)?;
    let mut sb = [0u8; 512];
    f.seek(SeekFrom::Start(0))?;
    f.read_exact(&mut sb)?;
    if &sb[0..8] != b"verity\0\0" {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "no verity superblock"));
    }
    let blocks = u64::from_le_bytes(sb[72..80].try_into().unwrap());
    Ok(SlotSizes { usr: blocks * BLOCK, verity: verity_hash_size(blocks) })
}

/// Bytes of a verity hash device for `blocks` data blocks (superblock + tree).
pub fn verity_hash_size(blocks: u64) -> u64 {
    let per = BLOCK / 32;
    let mut total = 1; // superblock block
    let mut n = blocks;
    while n > 1 {
        n = n.div_ceil(per);
        total += n;
    }
    total * BLOCK
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slots_from_cmdline() {
        let c = "quiet usrhash=ab systemd.verity_usr_data=PARTLABEL=kalpa-usr-b mount.usr=/dev/mapper/usr";
        assert_eq!(active_slot(c), Some(Slot::B));
        assert_eq!(active_slot("root=x"), None);
        assert_eq!(Slot::B.other(), Slot::A);
    }

    #[test]
    fn hash_sizes_match_veritysetup() {
        assert_eq!(verity_hash_size(1), 4096);
        assert_eq!(verity_hash_size(128), 8192);
        assert_eq!(verity_hash_size(129), 4 * 4096);
    }

    #[test]
    fn os_release_values() {
        let t = "NAME=\"Kalpa OS\"\nIMAGE_VERSION=20261121.1\n";
        assert_eq!(os_release(t, "IMAGE_VERSION").as_deref(), Some("20261121.1"));
        assert_eq!(os_release(t, "NAME").as_deref(), Some("Kalpa OS"));
    }
}
