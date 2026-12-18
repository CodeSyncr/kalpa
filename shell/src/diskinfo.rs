//! Disks and their partitions, from /sys, udev's database and the mount
//! table, for the Disks app. Read-only: nothing here changes a disk.

use crate::sysinfo;
use std::{collections::HashMap, path::Path};

#[derive(Clone, Debug, Default)]
pub struct Part {
    pub dev: String,
    pub number: u32,
    /// Offset and length, in bytes.
    pub start: u64,
    pub size: u64,
    pub name: String,
    pub fs: String,
    pub label: String,
    pub type_guid: String,
    /// Where it is mounted, directly or through a device-mapper device
    /// (Kalpa's /usr is read through dm-verity).
    pub mount: String,
    pub used: Option<(u64, u64)>,
}

#[derive(Clone, Debug, Default)]
pub struct Disk {
    pub dev: String,
    pub size: u64,
    pub model: String,
    pub kind: String,
    pub table: String,
    pub removable: bool,
    pub parts: Vec<Part>,
}

/// What a partition is for, in words, and a colour index (see PALETTE in
/// the app): 0 system, 1 checksums, 2 data, 3 startup, 4 other.
pub struct Role {
    pub title: String,
    pub detail: String,
    pub colour: usize,
}

const ESP: &str = "c12a7328-f81f-11d2-ba4b-00a0c93ec93b";

/// The slot this boot runs from ("a" or "b").
pub fn running_slot() -> Option<String> {
    std::fs::read_to_string("/proc/cmdline")
        .ok()?
        .split_whitespace()
        .find_map(|a| a.strip_prefix("systemd.verity_usr_data=PARTLABEL=kalpa-usr-"))
        .map(String::from)
}

pub fn role(p: &Part, slot: Option<&str>) -> Role {
    let n = p.name.as_str();
    let ours = |s: &str| slot.is_some_and(|x| x == s);
    if let Some(s) = n.strip_prefix("kalpa-usr-") {
        if let Some(s) = s.strip_suffix("-v") {
            return Role { title: format!("Checks for slot {}", s.to_uppercase()), detail: "Proves the system files in that slot are untouched".into(), colour: 1 };
        }
        let state = if ours(s) {
            "Running now"
        } else if p.fs.is_empty() {
            "Empty until the next update"
        } else {
            "The other version, kept for going back"
        };
        return Role { title: format!("Kalpa system · slot {}", s.to_uppercase()), detail: state.into(), colour: 0 };
    }
    if n == "kalpa-var" || n == "kalpa-root" || p.mount == "/" {
        return Role { title: "Your data".into(), detail: "Settings, apps and your files".into(), colour: 2 };
    }
    if p.type_guid == ESP || n.eq_ignore_ascii_case("esp") {
        return Role { title: "Startup".into(), detail: "What the firmware starts: the boot menu and Kalpa's kernel".into(), colour: 3 };
    }
    let title = [&p.label, &p.name].iter().find(|s| !s.is_empty()).map(|s| s.to_string()).unwrap_or_else(|| format!("Partition {}", p.number));
    let detail = if p.fs.is_empty() { "Not formatted, or not one Kalpa can read".to_string() } else { format!("{} file system", fs_name(&p.fs)) };
    Role { title, detail, colour: 4 }
}

pub fn fs_name(fs: &str) -> String {
    match fs {
        "vfat" => "FAT".into(),
        "erofs" => "EROFS (read-only)".into(),
        "btrfs" => "Btrfs".into(),
        "ext4" => "ext4".into(),
        "exfat" => "exFAT".into(),
        "ntfs" | "ntfs3" => "NTFS".into(),
        "apfs" => "APFS".into(),
        "hfsplus" => "Mac OS Extended".into(),
        "swap" => "Swap".into(),
        "crypto_LUKS" => "Encrypted (LUKS)".into(),
        "" => "".into(),
        f => f.to_string(),
    }
}

fn read(p: impl AsRef<Path>) -> String {
    std::fs::read_to_string(p).map(|s| s.trim().to_string()).unwrap_or_default()
}

/// udev's properties for a block device ("E:KEY=VALUE" lines).
pub fn parse_udev(s: &str) -> HashMap<String, String> {
    s.lines()
        .filter_map(|l| l.strip_prefix("E:"))
        .filter_map(|l| l.split_once('='))
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

fn udev(dev: &str) -> HashMap<String, String> {
    let majmin = read(Path::new("/sys/class/block").join(dev).join("dev"));
    parse_udev(&std::fs::read_to_string(format!("/run/udev/data/b{majmin}")).unwrap_or_default())
}

/// Mount points by block device name. A device-mapper device counts for
/// the partitions under it (its "slaves").
fn mounts() -> HashMap<String, String> {
    let mut by_dev = HashMap::new();
    for l in read("/proc/mounts").lines() {
        let f: Vec<&str> = l.split_whitespace().collect();
        let (Some(src), Some(at)) = (f.first(), f.get(1)) else { continue };
        let Some(name) = src.strip_prefix("/dev/") else { continue };
        let at = at.replace("\\040", " ");
        let dev = match name.strip_prefix("mapper/") {
            Some(m) => dm_device(m).unwrap_or_default(),
            None => name.to_string(),
        };
        if dev.is_empty() {
            continue;
        }
        if dev.starts_with("dm-") {
            if let Ok(rd) = std::fs::read_dir(format!("/sys/block/{dev}/slaves")) {
                for s in rd.flatten() {
                    by_dev.entry(s.file_name().to_string_lossy().into_owned()).or_insert_with(|| at.clone());
                }
            }
        }
        // The shortest mount point wins: / over /var/lib/x on the same device.
        let e = by_dev.entry(dev).or_insert_with(|| at.clone());
        if at.len() < e.len() {
            *e = at;
        }
    }
    by_dev
}

/// "usr" → "dm-0", through /sys/block/dm-*/dm/name.
fn dm_device(mapped: &str) -> Option<String> {
    std::fs::read_dir("/sys/block").ok()?.flatten().find_map(|e| {
        let n = e.file_name().to_string_lossy().into_owned();
        (n.starts_with("dm-") && read(e.path().join("dm/name")) == mapped).then_some(n)
    })
}

fn kind(dev: &str, dir: &Path, removable: bool) -> String {
    if removable {
        "Removable drive"
    } else if dev.starts_with("vd") {
        "Virtual disk"
    } else if dev.starts_with("nvme") {
        "NVMe SSD"
    } else if dev.starts_with("mmcblk") {
        "SD card or eMMC"
    } else if read(dir.join("queue/rotational")) == "1" {
        "Hard disk"
    } else {
        "SSD"
    }
    .into()
}

pub fn disks() -> Vec<Disk> {
    let m = mounts();
    let mut out = Vec::new();
    let Ok(rd) = std::fs::read_dir("/sys/block") else { return out };
    let mut names: Vec<String> = rd.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    names.sort();
    for dev in names {
        if ["loop", "ram", "zram", "dm-", "sr"].iter().any(|p| dev.starts_with(p)) {
            continue;
        }
        let dir = Path::new("/sys/block").join(&dev);
        let size = read(dir.join("size")).parse::<u64>().unwrap_or(0) * 512;
        if size == 0 {
            continue;
        }
        let removable = read(dir.join("removable")) == "1";
        let u = udev(&dev);
        let model = [read(dir.join("device/model")), u.get("ID_MODEL").cloned().unwrap_or_default().replace('_', " ")]
            .into_iter()
            .find(|s| !s.is_empty())
            .unwrap_or_default();
        let mut parts = Vec::new();
        if let Ok(rd) = std::fs::read_dir(&dir) {
            for e in rd.flatten() {
                let pd = e.path();
                if !pd.join("partition").exists() {
                    continue;
                }
                let pdev = e.file_name().to_string_lossy().into_owned();
                let pu = udev(&pdev);
                let get = |k: &str| pu.get(k).cloned().unwrap_or_default();
                let mount = m.get(&pdev).cloned().unwrap_or_default();
                let used = if mount.is_empty() { None } else { sysinfo::disk(&mount) };
                parts.push(Part {
                    number: read(pd.join("partition")).parse().unwrap_or(0),
                    start: read(pd.join("start")).parse::<u64>().unwrap_or(0) * 512,
                    size: read(pd.join("size")).parse::<u64>().unwrap_or(0) * 512,
                    name: get("ID_PART_ENTRY_NAME"),
                    fs: get("ID_FS_TYPE"),
                    label: get("ID_FS_LABEL"),
                    type_guid: get("ID_PART_ENTRY_TYPE").to_lowercase(),
                    mount,
                    used,
                    dev: pdev,
                });
            }
        }
        parts.sort_by_key(|p| p.start);
        let table = match u.get("ID_PART_TABLE_TYPE").map(String::as_str) {
            Some("gpt") => "GUID partition table",
            Some("dos") => "MBR partition table",
            _ if parts.is_empty() => "No partitions",
            _ => "Partitioned",
        };
        out.push(Disk { kind: kind(&dev, &dir, removable), dev, size, model, table: table.into(), removable, parts });
    }
    out
}

/// Gaps between partitions worth showing (over 1% of the disk), as
/// (start, size).
pub fn free_space(d: &Disk) -> Vec<(u64, u64)> {
    let mut gaps = Vec::new();
    // GPT keeps the first 1 MiB and the last 33 sectors.
    let mut at = 1 << 20;
    for p in &d.parts {
        if p.start > at {
            gaps.push((at, p.start - at));
        }
        at = at.max(p.start + p.size);
    }
    let end = d.size.saturating_sub(33 * 512);
    if end > at {
        gaps.push((at, end - at));
    }
    gaps.retain(|(_, s)| *s * 100 > d.size);
    gaps
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roles_for_kalpa_partitions() {
        let a = Part { name: "kalpa-usr-a".into(), fs: "erofs".into(), ..Default::default() };
        assert_eq!(role(&a, Some("a")).detail, "Running now");
        let b = Part { name: "kalpa-usr-b".into(), ..Default::default() };
        assert_eq!(role(&b, Some("a")).detail, "Empty until the next update");
        assert_eq!(role(&Part { name: "kalpa-usr-b-v".into(), ..Default::default() }, Some("a")).title, "Checks for slot B");
        assert_eq!(role(&Part { type_guid: ESP.into(), ..Default::default() }, None).title, "Startup");
        assert_eq!(role(&Part { name: "kalpa-var".into(), ..Default::default() }, None).title, "Your data");
    }

    #[test]
    fn udev_lines() {
        let u = parse_udev("S:disk/by-label/x\nE:ID_FS_TYPE=btrfs\nE:ID_FS_LABEL=kalpa-var\n");
        assert_eq!(u.get("ID_FS_TYPE").map(String::as_str), Some("btrfs"));
        assert_eq!(u.len(), 2);
    }

    #[test]
    fn free_space_at_the_end() {
        let gib = 1u64 << 30;
        let d = Disk { size: 10 * gib, parts: vec![Part { start: 1 << 20, size: 4 * gib, ..Default::default() }], ..Default::default() };
        let gaps = free_space(&d);
        assert_eq!(gaps.len(), 1);
        assert!(gaps[0].1 > 5 * gib);
    }
}
