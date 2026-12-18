//! What the machine is made of, from /sys and /proc, for System Info.
//! Each function returns groups of label/value rows for one section.

use crate::sysinfo;
use std::path::{Path, PathBuf};

pub struct Group {
    pub title: String,
    pub rows: Vec<(String, String)>,
    pub note: String,
}

fn group(title: &str, rows: Vec<(String, String)>) -> Group {
    Group { title: title.into(), rows, note: String::new() }
}

fn r(label: impl Into<String>, value: impl Into<String>) -> (String, String) {
    (label.into(), value.into())
}

fn read(p: impl AsRef<Path>) -> String {
    std::fs::read_to_string(p).map(|s| s.trim().to_string()).unwrap_or_default()
}

fn entries(dir: &str) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir).map(|d| d.flatten().map(|e| e.path()).collect()).unwrap_or_default();
    v.sort();
    v
}

fn name_of(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

/// The basename a /sys link points at (a device's driver, say).
fn link_name(p: impl AsRef<Path>) -> String {
    std::fs::read_link(p).ok().as_deref().map(name_of).unwrap_or_default()
}

/// "0-3,6" → 5.
pub fn count_cpu_list(s: &str) -> usize {
    s.trim()
        .split(',')
        .filter(|p| !p.is_empty())
        .map(|p| match p.split_once('-') {
            Some((a, b)) => b.parse::<usize>().unwrap_or(0).saturating_sub(a.parse().unwrap_or(0)) + 1,
            None => 1,
        })
        .sum()
}

/// A cache size from sysfs ("512K", "32768K") in words.
pub fn cache_size(s: &str) -> String {
    let s = s.trim();
    match s.strip_suffix('K').and_then(|n| n.parse::<u64>().ok()) {
        Some(k) if k >= 1024 && k % 1024 == 0 => format!("{} MB", k / 1024),
        Some(k) => format!("{k} KB"),
        None => s.to_string(),
    }
}

/// The machine: its maker and model, from SMBIOS on PCs and virtual
/// machines, or the device tree on boards such as the Raspberry Pi.
pub fn model() -> String {
    let dt = read("/proc/device-tree/model").trim_end_matches('\0').to_string();
    if !dt.is_empty() {
        return dt;
    }
    let vendor = read("/sys/class/dmi/id/sys_vendor");
    let product = read("/sys/class/dmi/id/product_name");
    let useless = |s: &str| s.is_empty() || s.contains("To Be Filled") || s.contains("System Product Name") || s == "Default string";
    match (useless(&vendor), useless(&product)) {
        (false, false) if product.starts_with(&vendor) => product,
        (false, false) => format!("{vendor} {product}"),
        (true, false) => product,
        (false, true) => vendor,
        _ => "This computer".into(),
    }
}

pub fn arch_words(machine: &str) -> String {
    match machine {
        "aarch64" => "64-bit ARM (aarch64)".into(),
        "x86_64" => "64-bit x86 (x86_64)".into(),
        "riscv64" => "64-bit RISC-V (riscv64)".into(),
        m => m.to_string(),
    }
}

pub fn processor() -> Vec<Group> {
    let (_, machine) = sysinfo::uname();
    let mut rows = vec![r("Processor", sysinfo::processor()), r("Architecture", arch_words(&machine))];
    let online = count_cpu_list(&read("/sys/devices/system/cpu/online"));
    if online > 0 {
        rows.push(r("Cores", online.to_string()));
    }
    let max = read("/sys/devices/system/cpu/cpu0/cpufreq/cpuinfo_max_freq").parse::<u64>().unwrap_or(0);
    if max > 0 {
        rows.push(r("Top speed", format!("{:.2} GHz", max as f64 / 1_000_000.0)));
    }
    let mut caches = Vec::new();
    for idx in entries("/sys/devices/system/cpu/cpu0/cache") {
        if !name_of(&idx).starts_with("index") {
            continue;
        }
        let level = read(idx.join("level"));
        let kind = match read(idx.join("type")).as_str() {
            "Data" => "d",
            "Instruction" => "i",
            _ => "",
        };
        let size = read(idx.join("size"));
        if !level.is_empty() && !size.is_empty() {
            caches.push(r(format!("L{level}{kind} cache"), cache_size(&size)));
        }
    }
    let mut g = vec![group("", rows)];
    if !caches.is_empty() {
        g.push(group("CACHES (EACH CORE OR CLUSTER)", caches));
    }
    g
}

fn meminfo(field: &str) -> u64 {
    read("/proc/meminfo")
        .lines()
        .find(|l| l.starts_with(field))
        .and_then(|l| l.split_whitespace().nth(1)?.parse::<u64>().ok())
        .unwrap_or(0)
        * 1024
}

pub fn memory() -> Vec<Group> {
    let (total, avail) = sysinfo::memory();
    let mut rows = vec![
        r("Installed", sysinfo::memory_size()),
        r("Usable", sysinfo::human_size(total)),
        r("In use", sysinfo::human_size(total.saturating_sub(avail))),
        r("Available", sysinfo::human_size(avail)),
        r("Cached files", sysinfo::human_size(meminfo("Cached:"))),
    ];
    let swap = meminfo("SwapTotal:");
    rows.push(r("Swap", if swap == 0 { "None".into() } else { format!("{} ({} used)", sysinfo::human_size(swap), sysinfo::human_size(swap.saturating_sub(meminfo("SwapFree:")))) }));
    let mut g = group("", rows);
    g.note = "Installed is the memory fitted; the firmware and kernel keep a little of it, so less is usable.".into();
    vec![g]
}

/// PCI vendors seen in PCs, phones' SoCs aside, and virtual machines.
pub fn pci_vendor(id: &str) -> &'static str {
    match id.trim_start_matches("0x") {
        "8086" | "8087" => "Intel",
        "10de" => "NVIDIA",
        "1002" | "1022" => "AMD",
        "1af4" => "Virtio (Red Hat)",
        "1b36" => "QEMU (Red Hat)",
        "1234" => "QEMU",
        "15ad" => "VMware",
        "80ee" => "VirtualBox",
        "14e4" => "Broadcom",
        "10ec" => "Realtek",
        "168c" => "Qualcomm Atheros",
        "17cb" => "Qualcomm",
        "144d" => "Samsung",
        "15b7" => "SanDisk",
        "1987" => "Phison",
        "1c5c" => "SK hynix",
        "c0a9" => "Micron",
        "1b21" => "ASMedia",
        "1106" => "VIA",
        "1912" => "Renesas",
        "106b" => "Apple",
        "1414" => "Microsoft",
        _ => "",
    }
}

/// A PCI class code ("0x030000") in words.
pub fn pci_class(class: &str) -> &'static str {
    let c = u32::from_str_radix(class.trim_start_matches("0x"), 16).unwrap_or(0);
    match (c >> 16, (c >> 8) & 0xff) {
        (0x01, 0x06) => "SATA controller",
        (0x01, 0x08) => "NVMe storage",
        (0x01, 0x00) => "SCSI storage",
        (0x01, _) => "Storage controller",
        (0x02, 0x80) => "Network controller",
        (0x02, _) => "Ethernet",
        (0x03, _) => "Graphics",
        (0x04, 0x03) => "Audio",
        (0x04, _) => "Multimedia",
        (0x05, _) => "Memory controller",
        (0x06, 0x00) => "Host bridge",
        (0x06, 0x01) => "ISA bridge",
        (0x06, 0x04) => "PCI bridge",
        (0x06, _) => "Bridge",
        (0x07, _) => "Communication controller",
        (0x08, _) => "System peripheral",
        (0x09, _) => "Input controller",
        (0x0c, 0x03) => "USB controller",
        (0x0c, 0x05) => "SMBus",
        (0x0c, _) => "Serial bus controller",
        (0x0d, _) => "Wireless controller",
        (0x10, _) => "Encryption controller",
        (0x11, _) => "Signal processing",
        (0x12, _) => "Accelerator",
        _ => "Device",
    }
}

/// A DRM card's device in words: "Virtio GPU", "Intel graphics (i915)".
fn gpu_name(card: &Path) -> String {
    let dev = card.join("device");
    let driver = link_name(dev.join("driver"));
    let vendor = pci_vendor(&read(dev.join("vendor")));
    let pretty = match driver.as_str() {
        "virtio-pci" | "virtio_gpu" | "virtio-gpu" => "Virtio GPU".to_string(),
        "i915" | "xe" => "Intel graphics".to_string(),
        "amdgpu" | "radeon" => "AMD graphics".to_string(),
        "nouveau" | "nvidia" => "NVIDIA graphics".to_string(),
        "vc4-drm" | "v3d" => "Broadcom VideoCore".to_string(),
        "simple-framebuffer" | "simpledrm" => "Firmware framebuffer".to_string(),
        _ if !vendor.is_empty() => format!("{vendor} graphics"),
        "" => {
            // Virtio devices hang off a virtio bus device, not PCI.
            let sub = link_name(dev.join("subsystem"));
            if sub == "virtio" { "Virtio GPU".into() } else { "Graphics".into() }
        }
        d => d.to_string(),
    };
    if driver.is_empty() || pretty.contains(&driver) { pretty } else { format!("{pretty} ({driver})") }
}

pub fn graphics() -> Vec<Group> {
    let mut out = Vec::new();
    let mut gpus = Vec::new();
    for card in entries("/sys/class/drm") {
        let n = name_of(&card);
        if n.starts_with("card") && !n.contains('-') {
            gpus.push(r(format!("Card {}", n.trim_start_matches("card")), gpu_name(&card)));
        }
    }
    if gpus.is_empty() {
        gpus.push(r("Graphics", "None found"));
    }
    out.push(group("GRAPHICS", gpus));
    let mut screens = Vec::new();
    for conn in entries("/sys/class/drm") {
        let n = name_of(&conn);
        let Some((_, c)) = n.split_once('-') else { continue };
        if read(conn.join("status")) != "connected" {
            continue;
        }
        let modes: Vec<String> = read(conn.join("modes")).lines().map(String::from).collect();
        let best = modes.first().cloned().unwrap_or_default().replace('x', " × ");
        let extra = if modes.len() > 1 { format!(" · {} modes", modes.len()) } else { String::new() };
        screens.push(r(format!("{} ({c})", sysinfo::screen_name(c)), format!("{best}{extra}")));
    }
    if screens.is_empty() {
        screens.push(r("Screens", "None connected"));
    }
    let mut g = group("SCREENS", screens);
    let now = sysinfo::display_mode();
    if !now.is_empty() {
        g.note = format!("The desktop is drawn at {now}.");
    }
    out.push(g);
    out
}

/// A whole disk's kind in words, from its name and sysfs flags.
fn disk_kind(name: &str, dir: &Path) -> &'static str {
    if read(dir.join("removable")) == "1" {
        "Removable"
    } else if name.starts_with("vd") {
        "Virtual disk"
    } else if name.starts_with("nvme") {
        "NVMe SSD"
    } else if name.starts_with("mmcblk") {
        "SD card or eMMC"
    } else if read(dir.join("queue/rotational")) == "1" {
        "Hard disk"
    } else {
        "SSD"
    }
}

pub fn storage() -> Vec<Group> {
    let mut disks = Vec::new();
    for d in entries("/sys/block") {
        let n = name_of(&d);
        if ["loop", "ram", "zram", "dm-", "sr"].iter().any(|p| n.starts_with(p)) {
            continue;
        }
        let size = read(d.join("size")).parse::<u64>().unwrap_or(0) * 512;
        if size == 0 {
            continue;
        }
        let model = read(d.join("device/model"));
        let kind = disk_kind(&n, &d);
        let what = if model.is_empty() { kind.to_string() } else { format!("{model} · {kind}") };
        disks.push(r(n, format!("{} · {what}", sysinfo::human_size(size))));
    }
    if disks.is_empty() {
        disks.push(r("Disks", "None found"));
    }
    let mut mounts = Vec::new();
    for l in read("/proc/mounts").lines() {
        let f: Vec<&str> = l.split_whitespace().collect();
        let (Some(dev), Some(at), Some(fs)) = (f.first(), f.get(1), f.get(2)) else { continue };
        if !dev.starts_with("/dev/") || !["/", "/usr", "/home", "/var", "/boot", "/efi"].contains(at) {
            continue;
        }
        let usage = sysinfo::disk(at).map(|(t, free)| format!("{} free of {}", sysinfo::human_size(free), sysinfo::human_size(t))).unwrap_or_default();
        let what = match *at {
            "/usr" => "Kalpa's system files",
            "/" => "Settings, apps' data and your files",
            "/home" => "Your files",
            "/boot" | "/efi" => "Startup files",
            _ => "",
        };
        mounts.push(r(at.to_string(), format!("{usage} · {} · {what}", fs.to_uppercase())));
    }
    vec![group("DISKS", disks), group("IN USE", mounts)]
}

pub fn network() -> Vec<Group> {
    let mut out = Vec::new();
    for i in sysinfo::interfaces() {
        let mut rows = vec![
            r("Kind", if i.wifi { "Wi-Fi" } else { "Wired" }),
            r("Status", if i.up { "Connected" } else { "Not connected" }),
        ];
        if !i.speed.is_empty() {
            rows.push(r("Speed", i.speed.clone()));
        }
        if !i.mac.is_empty() {
            rows.push(r("Hardware address", i.mac.clone()));
        }
        for a in &i.addrs {
            rows.push(r(if a.contains(':') { "IPv6 address" } else { "IPv4 address" }, a.clone()));
        }
        out.push(group(&i.name.to_uppercase(), rows));
    }
    let mut rows = Vec::new();
    if let Some(gw) = sysinfo::default_gateway() {
        rows.push(r("Router", gw));
    }
    let dns = sysinfo::dns_servers();
    if !dns.is_empty() {
        rows.push(r("Name servers", dns.join(", ")));
    }
    let bt = sysinfo::bluetooth_adapters();
    rows.push(r("Bluetooth", if bt == 0 { "None".to_string() } else { format!("{bt} adapter{}", if bt == 1 { "" } else { "s" }) }));
    out.push(group("CONNECTIONS", rows));
    out
}

/// A USB device's speed in Mb/s, as its USB version.
pub fn usb_speed(mbps: &str) -> String {
    match mbps.trim() {
        "1.5" => "USB 1 (low speed)".into(),
        "12" => "USB 1 (full speed)".into(),
        "480" => "USB 2".into(),
        "5000" => "USB 3 (5 Gb/s)".into(),
        "10000" => "USB 3 (10 Gb/s)".into(),
        "20000" => "USB 3 (20 Gb/s)".into(),
        s if s.is_empty() => String::new(),
        s => format!("{s} Mb/s"),
    }
}

pub fn usb() -> Vec<Group> {
    let mut rows = Vec::new();
    let mut hubs = 0;
    for d in entries("/sys/bus/usb/devices") {
        let vid = read(d.join("idVendor"));
        if vid.is_empty() {
            continue; // an interface, not a device
        }
        let product = read(d.join("product"));
        if read(d.join("bDeviceClass")) == "09" {
            hubs += 1;
            continue;
        }
        let maker = read(d.join("manufacturer"));
        let name = match (product.is_empty(), maker.is_empty()) {
            (false, false) if !product.contains(&maker) => format!("{maker} {product}"),
            (false, _) => product,
            (true, false) => maker,
            _ => format!("USB device {vid}:{}", read(d.join("idProduct"))),
        };
        let speed = usb_speed(&read(d.join("speed")));
        rows.push(r(name, format!("{speed}{}{vid}:{}", if speed.is_empty() { "" } else { " · " }, read(d.join("idProduct")))));
    }
    if rows.is_empty() {
        rows.push(r("Devices", "Nothing plugged in"));
    }
    let mut g = group("DEVICES", rows);
    g.note = format!("Plus {hubs} hub{} (the ports themselves).", if hubs == 1 { "" } else { "s" });
    vec![g]
}

pub fn pci() -> Vec<Group> {
    let mut rows = Vec::new();
    for d in entries("/sys/bus/pci/devices") {
        let class = pci_class(&read(d.join("class")));
        let vid = read(d.join("vendor"));
        let did = read(d.join("device"));
        let vendor = pci_vendor(&vid);
        let driver = link_name(d.join("driver"));
        let who = if vendor.is_empty() { vid.trim_start_matches("0x").to_string() } else { vendor.to_string() };
        let mut v = format!("{who} · {}:{}", vid.trim_start_matches("0x"), did.trim_start_matches("0x"));
        if !driver.is_empty() {
            v.push_str(&format!(" · {driver}"));
        }
        rows.push(r(class, v));
    }
    if rows.is_empty() {
        rows.push(r("PCI", "This machine has no PCI bus"));
    }
    vec![group("DEVICES", rows)]
}

/// Sound cards from /proc/asound/cards: "0 [PCH ]: HDA-Intel - HDA Intel PCH".
pub fn parse_asound_cards(s: &str) -> Vec<String> {
    s.lines()
        .filter(|l| l.trim_start().chars().next().is_some_and(|c| c.is_ascii_digit()))
        .filter_map(|l| l.split_once(" - ").map(|(_, name)| name.trim().to_string()))
        .collect()
}

pub fn audio() -> Vec<Group> {
    let cards = parse_asound_cards(&read("/proc/asound/cards"));
    let mut rows: Vec<(String, String)> = cards.iter().enumerate().map(|(i, c)| r(format!("Card {}", i + 1), c.clone())).collect();
    if rows.is_empty() {
        rows.push(r("Sound cards", "None found"));
    }
    let mut out = vec![group("SOUND CARDS", rows)];
    if let Some(v) = sysinfo::volume() {
        out.push(group("OUTPUT", vec![r("Volume", format!("{:.0}%", v * 100.0))]));
    }
    out
}

/// Input devices from /proc/bus/input/devices: (name, kind).
pub fn parse_input_devices(s: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for block in s.split("\n\n") {
        let mut name = String::new();
        let mut handlers = String::new();
        for l in block.lines() {
            if let Some(n) = l.strip_prefix("N: Name=") {
                name = n.trim_matches('"').to_string();
            } else if let Some(h) = l.strip_prefix("H: Handlers=") {
                handlers = h.to_string();
            }
        }
        if name.is_empty() {
            continue;
        }
        let has = |w: &str| handlers.split_whitespace().any(|h| h == w || (w == "mouse" && h.starts_with("mouse")) || (w == "js" && h.starts_with("js")));
        let lower = name.to_lowercase();
        let kind = if lower.contains("touchpad") || lower.contains("trackpad") {
            "Touchpad"
        } else if lower.contains("tablet") || lower.contains("touchscreen") {
            "Pointer (absolute)"
        } else if has("js") {
            "Game controller"
        } else if has("mouse") {
            "Pointer"
        } else if has("kbd") && (lower.contains("button") || lower.contains("switch")) {
            "Buttons"
        } else if has("kbd") {
            "Keyboard"
        } else {
            "Other"
        };
        out.push((name, kind.to_string()));
    }
    out
}

pub fn input() -> Vec<Group> {
    let mut rows: Vec<(String, String)> = parse_input_devices(&read("/proc/bus/input/devices")).into_iter().map(|(n, k)| r(n, k)).collect();
    if rows.is_empty() {
        rows.push(r("Input", "None found"));
    }
    vec![group("DEVICES", rows)]
}

/// The boot slot from the kernel command line: "A" or "B".
pub fn boot_slot(cmdline: &str) -> Option<String> {
    cmdline
        .split_whitespace()
        .find_map(|a| a.strip_prefix("systemd.verity_usr_data=PARTLABEL=kalpa-usr-"))
        .map(|s| s.to_uppercase())
}

pub fn firmware() -> Vec<Group> {
    let efi = Path::new("/sys/firmware/efi").exists();
    let mut rows = vec![r("Firmware", if efi { "UEFI" } else if Path::new("/proc/device-tree").exists() { "Device tree" } else { "BIOS" })];
    let vendor = read("/sys/class/dmi/id/bios_vendor");
    let version = read("/sys/class/dmi/id/bios_version");
    let date = read("/sys/class/dmi/id/bios_date");
    if !vendor.is_empty() {
        rows.push(r("Made by", vendor));
    }
    if !version.is_empty() {
        rows.push(r("Version", if date.is_empty() { version } else { format!("{version} ({date})") }));
    }
    let mut sec = Vec::new();
    if efi {
        // The variable is 4 bytes of attributes, then 1 for on or off.
        let sb = std::fs::read("/sys/firmware/efi/efivars/SecureBoot-8be4df61-93ca-11d2-aa0d-00e098032b8c").ok().and_then(|b| b.get(4).copied());
        sec.push(r("Secure Boot", match sb {
            Some(1) => "On",
            Some(_) => "Off",
            None => "Not supported",
        }));
    }
    let tpm = read("/sys/class/tpm/tpm0/tpm_version_major");
    sec.push(r("Security chip (TPM)", if !tpm.is_empty() { format!("TPM {tpm}.0") } else if Path::new("/sys/class/tpm/tpm0").exists() { "Present".into() } else { "None".into() }));
    let cmdline = read("/proc/cmdline");
    if cmdline.contains("usrhash=") {
        sec.push(r("System files", "Signed and checked as they're read (dm-verity)"));
    }
    if let Some(s) = boot_slot(&cmdline) {
        sec.push(r("Running from", format!("Slot {s}")));
    }
    let mut g = group("SECURITY", sec);
    g.note = "Kalpa has two copies of its system: an update goes into the other one, and if it fails to start, Kalpa starts the old one again.".into();
    vec![group("FIRMWARE", rows), g]
}

pub fn software() -> Vec<Group> {
    let os = sysinfo::os_release();
    let get = |k: &str| os.get(k).cloned().unwrap_or_default();
    let (kernel, machine) = sysinfo::uname();
    let name = get("NAME");
    let mut rows = vec![r("System", if name.is_empty() { "Kalpa OS".into() } else { name })];
    let build = get("IMAGE_VERSION");
    if !build.is_empty() {
        rows.push(r("Build", build));
    }
    rows.push(r("Kernel", format!("Linux {kernel}")));
    rows.push(r("Architecture", arch_words(&machine)));
    rows.push(r("Desktop", format!("Kalpa shell {}", env!("CARGO_PKG_VERSION"))));
    let mut env = vec![
        r("Computer name", sysinfo::hostname()),
        r("Time zone", sysinfo::timezone_name()),
        r("Language", std::env::var("LANG").unwrap_or_else(|_| "Not set".into())),
        r("Up for", sysinfo::human_duration(sysinfo::uptime())),
    ];
    if let Ok(u) = std::env::var("USER") {
        env.insert(1, r("You are", u));
    }
    vec![group("KALPA", rows), group("THIS SESSION", env)]
}

/// The whole report, as plain text.
pub fn report(sections: &[(&str, fn() -> Vec<Group>)]) -> String {
    let mut s = format!("System report · {}\n{}\n", model(), "=".repeat(40));
    for (title, f) in sections {
        s.push_str(&format!("\n{title}\n{}\n", "-".repeat(title.chars().count())));
        for g in f() {
            if !g.title.is_empty() {
                s.push_str(&format!("\n  {}\n", g.title));
            }
            for (l, v) in &g.rows {
                s.push_str(&format!("  {l:<28} {v}\n"));
            }
            if !g.note.is_empty() {
                s.push_str(&format!("  ({})\n", g.note));
            }
        }
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cpu_lists() {
        assert_eq!(count_cpu_list("0-3\n"), 4);
        assert_eq!(count_cpu_list("0-3,6,8-9"), 7);
        assert_eq!(count_cpu_list("0"), 1);
    }

    #[test]
    fn caches_and_speeds() {
        assert_eq!(cache_size("512K"), "512 KB");
        assert_eq!(cache_size("32768K"), "32 MB");
        assert_eq!(usb_speed("480"), "USB 2");
        assert_eq!(pci_class("0x030000"), "Graphics");
        assert_eq!(pci_class("0x0c0330"), "USB controller");
        assert_eq!(pci_vendor("0x8086"), "Intel");
    }

    #[test]
    fn sound_cards() {
        let s = " 0 [PCH            ]: HDA-Intel - HDA Intel PCH\n                      HDA Intel PCH at 0xf7f10000 irq 32\n 1 [Headset        ]: USB-Audio - USB Headset\n";
        assert_eq!(parse_asound_cards(s), vec!["HDA Intel PCH", "USB Headset"]);
    }

    #[test]
    fn input_kinds() {
        let s = "I: Bus=0019\nN: Name=\"Power Button\"\nH: Handlers=kbd event0\n\nI: Bus=0003\nN: Name=\"QEMU QEMU USB Tablet\"\nH: Handlers=mouse0 event2\n\nI: Bus=0003\nN: Name=\"QEMU QEMU USB Keyboard\"\nH: Handlers=sysrq kbd leds event1\n";
        let d = parse_input_devices(s);
        assert_eq!(d[0], ("Power Button".into(), "Buttons".into()));
        assert_eq!(d[1].1, "Pointer (absolute)");
        assert_eq!(d[2].1, "Keyboard");
    }

    #[test]
    fn slot_from_cmdline() {
        assert_eq!(boot_slot("usrhash=ab systemd.verity_usr_data=PARTLABEL=kalpa-usr-b rw").as_deref(), Some("B"));
        assert_eq!(boot_slot("root=/dev/sda2"), None);
    }
}
