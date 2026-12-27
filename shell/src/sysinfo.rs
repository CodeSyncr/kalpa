//! What the control centre and Settings show about this machine, read from
//! /proc, /sys and a few files, and the few things they change (volume,
//! power).

use std::{
    collections::BTreeMap,
    ffi::CStr,
    io::{Read, Write},
    os::unix::net::UnixStream,
    path::Path,
    process::Command,
    time::Duration,
};

fn read(p: impl AsRef<Path>) -> String {
    std::fs::read_to_string(p).map(|s| s.trim().to_string()).unwrap_or_default()
}

/// Fields of /usr/lib/os-release (or /etc/os-release).
pub fn os_release() -> BTreeMap<String, String> {
    let text = std::fs::read_to_string("/etc/os-release").or_else(|_| std::fs::read_to_string("/usr/lib/os-release")).unwrap_or_default();
    text.lines()
        .filter_map(|l| l.split_once('='))
        .map(|(k, v)| (k.trim().to_string(), v.trim().trim_matches('"').to_string()))
        .collect()
}

/// (kernel release, machine), from uname.
pub fn uname() -> (String, String) {
    let mut u: libc::utsname = unsafe { std::mem::zeroed() };
    if unsafe { libc::uname(&mut u) } != 0 {
        return (String::new(), String::new());
    }
    let s = |b: &[libc::c_char]| unsafe { CStr::from_ptr(b.as_ptr()) }.to_string_lossy().into_owned();
    (s(&u.release), s(&u.machine))
}

pub fn hostname() -> String {
    let h = read("/proc/sys/kernel/hostname");
    if h.is_empty() {
        "kalpa".into()
    } else {
        h
    }
}

pub fn cpu() -> String {
    let info = std::fs::read_to_string("/proc/cpuinfo").unwrap_or_default();
    let model = info
        .lines()
        .find(|l| l.starts_with("model name"))
        .and_then(|l| l.split_once(':'))
        .map(|(_, v)| v.trim().to_string());
    let cores = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1);
    let (_, machine) = uname();
    match model {
        Some(m) => format!("{m} · {cores} cores"),
        None => format!("{cores} cores ({machine})"),
    }
}

/// The processor in words: its model where the CPU names itself (PCs),
/// otherwise its core count and family, as "4-core ARM processor".
pub fn processor() -> String {
    let info = std::fs::read_to_string("/proc/cpuinfo").unwrap_or_default();
    let model = info
        .lines()
        .find(|l| l.starts_with("model name"))
        .and_then(|l| l.split_once(':'))
        .map(|(_, v)| v.split_whitespace().collect::<Vec<_>>().join(" "));
    let cores = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1);
    let family = match uname().1.as_str() {
        "aarch64" => "ARM",
        "x86_64" => "x86-64",
        "riscv64" => "RISC-V",
        m => return model.unwrap_or_else(|| format!("{cores}-core {m} processor")),
    };
    model.unwrap_or_else(|| format!("{cores}-core {family} processor"))
}

/// Installed memory as people count it: MemTotal leaves out what the
/// firmware and kernel keep, so round up to whole gigabytes ("4 GB").
pub fn memory_size() -> String {
    let gib = memory().0 as f64 / (1u64 << 30) as f64;
    format!("{} GB", gib.ceil().max(1.0))
}

/// A screen's name for people, from its connector ("eDP-1" is built in).
pub fn screen_name(connector: &str) -> String {
    let kind = connector.split('-').next().unwrap_or(connector);
    match kind {
        "eDP" | "LVDS" | "DSI" => "Built-in display".into(),
        "HDMI" => "HDMI display".into(),
        "DP" => "DisplayPort display".into(),
        "DVI" => "DVI display".into(),
        _ => "Display".into(),
    }
}

/// (total, available) memory in bytes.
pub fn memory() -> (u64, u64) {
    let info = std::fs::read_to_string("/proc/meminfo").unwrap_or_default();
    let field = |name: &str| {
        info.lines()
            .find(|l| l.starts_with(name))
            .and_then(|l| l.split_whitespace().nth(1))
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(0)
            * 1024
    };
    (field("MemTotal:"), field("MemAvailable:"))
}

pub fn uptime() -> Duration {
    let s = read("/proc/uptime");
    let secs = s.split_whitespace().next().and_then(|v| v.parse::<f64>().ok()).unwrap_or(0.0);
    Duration::from_secs(secs as u64)
}

pub fn human_duration(d: Duration) -> String {
    let m = d.as_secs() / 60;
    let (days, h, m) = (m / 1440, (m / 60) % 24, m % 60);
    if days > 0 {
        format!("{days} d {h} h")
    } else if h > 0 {
        format!("{h} h {m} min")
    } else {
        format!("{m} min")
    }
}

/// (total, free) bytes of the file system holding `path`.
pub fn disk(path: &str) -> Option<(u64, u64)> {
    let c = std::ffi::CString::new(path).ok()?;
    let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(c.as_ptr(), &mut st) } != 0 {
        return None;
    }
    let f = st.f_frsize as u64;
    Some((st.f_blocks as u64 * f, st.f_bavail as u64 * f))
}

pub fn human_size(b: u64) -> String {
    const UNITS: [&str; 5] = ["bytes", "KB", "MB", "GB", "TB"];
    if b < 1000 {
        return if b == 1 { "1 byte".into() } else { format!("{b} bytes") };
    }
    let mut v = b as f64;
    let mut i = 0;
    while v >= 1000.0 && i < UNITS.len() - 1 {
        v /= 1000.0;
        i += 1;
    }
    if v >= 100.0 {
        format!("{v:.0} {}", UNITS[i])
    } else {
        format!("{v:.1} {}", UNITS[i])
    }
}

#[derive(Debug, Clone, Default)]
pub struct Iface {
    pub name: String,
    pub wifi: bool,
    pub up: bool,
    pub mac: String,
    pub speed: String,
    pub addrs: Vec<String>,
}

/// Network interfaces other than loopback, with their addresses.
pub fn interfaces() -> Vec<Iface> {
    let mut out: Vec<Iface> = Vec::new();
    let Ok(dir) = std::fs::read_dir("/sys/class/net") else { return out };
    for e in dir.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if name == "lo" {
            continue;
        }
        let base = e.path();
        let speed = read(base.join("speed"));
        out.push(Iface {
            wifi: base.join("wireless").exists() || base.join("phy80211").exists(),
            up: read(base.join("operstate")) == "up",
            mac: read(base.join("address")),
            speed: match speed.parse::<i64>() {
                Ok(s) if s > 0 && s < 1000 => format!("{s} Mb/s"),
                Ok(s) if s >= 1000 => format!("{} Gb/s", s / 1000),
                _ => String::new(),
            },
            addrs: Vec::new(),
            name,
        });
    }
    // Addresses, from getifaddrs.
    unsafe {
        let mut list: *mut libc::ifaddrs = std::ptr::null_mut();
        if libc::getifaddrs(&mut list) == 0 {
            let mut p = list;
            while !p.is_null() {
                let ifa = &*p;
                p = ifa.ifa_next;
                if ifa.ifa_addr.is_null() {
                    continue;
                }
                let name = CStr::from_ptr(ifa.ifa_name).to_string_lossy();
                let Some(i) = out.iter_mut().find(|i| i.name == name) else { continue };
                match (*ifa.ifa_addr).sa_family as i32 {
                    libc::AF_INET => {
                        let a = &*(ifa.ifa_addr as *const libc::sockaddr_in);
                        let ip = std::net::Ipv4Addr::from(u32::from_be(a.sin_addr.s_addr));
                        i.addrs.insert(0, ip.to_string());
                    }
                    libc::AF_INET6 => {
                        let a = &*(ifa.ifa_addr as *const libc::sockaddr_in6);
                        let ip = std::net::Ipv6Addr::from(a.sin6_addr.s6_addr);
                        i.addrs.push(ip.to_string());
                    }
                    _ => {}
                }
            }
            libc::freeifaddrs(list);
        }
    }
    out.sort_by_key(|i| (!i.up, i.name.clone()));
    out
}

/// The DNS servers systemd-resolved uses.
pub fn dns_servers() -> Vec<String> {
    std::fs::read_to_string("/run/systemd/resolve/resolv.conf")
        .unwrap_or_default()
        .lines()
        .filter_map(|l| l.strip_prefix("nameserver "))
        .map(|s| s.trim().to_string())
        .collect()
}

pub fn default_gateway() -> Option<String> {
    let routes = std::fs::read_to_string("/proc/net/route").ok()?;
    for l in routes.lines().skip(1) {
        let f: Vec<&str> = l.split_whitespace().collect();
        if f.len() > 2 && f[1] == "00000000" {
            let g = u32::from_str_radix(f[2], 16).ok()?;
            return Some(std::net::Ipv4Addr::from(u32::from_be(g)).to_string());
        }
    }
    None
}

/// The time zone, from where /etc/localtime points.
pub fn timezone() -> String {
    std::fs::read_link("/etc/localtime")
        .ok()
        .and_then(|p| {
            let s = p.to_string_lossy().into_owned();
            s.split_once("zoneinfo/").map(|(_, z)| z.to_string())
        })
        .unwrap_or_else(|| "UTC".into())
}

/// The time zone as people say it: "Kolkata · GMT+5:30", or "GMT" for UTC.
pub fn timezone_name() -> String {
    let zone = timezone();
    let secs = chrono::Local::now().offset().local_minus_utc();
    let (sign, abs) = if secs < 0 { ('−', -secs) } else { ('+', secs) };
    let (h, m) = (abs / 3600, abs % 3600 / 60);
    let gmt = match (h, m) {
        (0, 0) => "GMT".to_string(),
        (h, 0) => format!("GMT{sign}{h}"),
        (h, m) => format!("GMT{sign}{h}:{m:02}"),
    };
    match zone.rsplit_once('/') {
        Some((_, city)) => format!("{} · {gmt}", city.replace('_', " ")),
        None => gmt,
    }
}

pub fn clock_synced() -> bool {
    Path::new("/run/systemd/timesync/synchronized").exists()
}

/// Bluetooth controllers (hci0, ...).
pub fn bluetooth_adapters() -> usize {
    std::fs::read_dir("/sys/class/bluetooth")
        .map(|d| d.flatten().filter(|e| e.file_name().to_string_lossy().starts_with("hci")).count())
        .unwrap_or(0)
}

/// The default output's volume (0..1, more when boosted), through WirePlumber.
pub fn volume() -> Option<f32> {
    let out = Command::new("wpctl").args(["get-volume", "@DEFAULT_AUDIO_SINK@"]).output().ok()?;
    if !out.status.success() {
        return None;
    }
    let s = String::from_utf8_lossy(&out.stdout);
    s.split_whitespace().nth(1)?.parse().ok()
}

pub fn set_volume(v: f32) {
    let _ = Command::new("wpctl")
        .args(["set-volume", "@DEFAULT_AUDIO_SINK@", &format!("{:.2}", v.clamp(0.0, 1.0))])
        .status();
}

/// Sound cards the kernel found.
pub fn sound_cards() -> usize {
    std::fs::read_to_string("/proc/asound/cards")
        .map(|s| s.lines().filter(|l| l.trim_start().chars().next().is_some_and(|c| c.is_ascii_digit())).count())
        .unwrap_or(0)
}

/// The screen as the session was told to drive it, else what DRM reports.
pub fn display_mode() -> String {
    if let Ok(m) = std::env::var("KALPA_MODE") {
        if !m.is_empty() {
            return m.replace('x', " × ");
        }
    }
    let Ok(dir) = std::fs::read_dir("/sys/class/drm") else { return String::new() };
    for e in dir.flatten() {
        if read(e.path().join("status")) == "connected" {
            if let Some(m) = read(e.path().join("modes")).lines().next() {
                return m.replace('x', " × ");
            }
        }
    }
    String::new()
}

/// Connected screens: (connector, first mode).
pub fn screens() -> Vec<(String, String)> {
    let mut out = Vec::new();
    let Ok(dir) = std::fs::read_dir("/sys/class/drm") else { return out };
    for e in dir.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if read(e.path().join("status")) == "connected" {
            let mode = read(e.path().join("modes")).lines().next().unwrap_or("").replace('x', " × ");
            let connector = name.split_once('-').map(|(_, c)| c.to_string()).unwrap_or(name);
            out.push((connector, mode));
        }
    }
    out.sort();
    out
}

/// Ask the system to restart or shut down, through kalpa-power.socket
/// (members of the `power` group may).
pub fn power(what: &str) -> Result<(), String> {
    let mut s = UnixStream::connect("/run/kalpa/power").map_err(|e| format!("can't reach the power service: {e}"))?;
    s.set_read_timeout(Some(Duration::from_secs(5))).ok();
    writeln!(s, "{what}").map_err(|e| e.to_string())?;
    let mut reply = String::new();
    let _ = s.read_to_string(&mut reply);
    let reply = reply.trim();
    if reply.is_empty() || reply == "ok" {
        Ok(())
    } else {
        Err(reply.to_string())
    }
}

/// The running compositor's pid, to restart the session.
pub fn compositor_pid() -> Option<i32> {
    let me = unsafe { libc::getuid() };
    for e in std::fs::read_dir("/proc").ok()?.flatten() {
        let Ok(pid) = e.file_name().to_string_lossy().parse::<i32>() else { continue };
        if read(e.path().join("comm")) != "kalpa-composito" {
            continue;
        }
        let status = std::fs::read_to_string(e.path().join("status")).unwrap_or_default();
        let uid = status
            .lines()
            .find(|l| l.starts_with("Uid:"))
            .and_then(|l| l.split_whitespace().nth(1))
            .and_then(|v| v.parse::<u32>().ok());
        if uid == Some(me) {
            return Some(pid);
        }
    }
    None
}

/// "SOUND CARDS" as "Sound cards", for group titles written in capitals;
/// names that are acronyms keep theirs.
pub fn sentence_case(s: &str) -> String {
    if s.chars().any(|c| c.is_lowercase()) {
        return s.to_string();
    }
    const KEEP: [&str; 10] = ["BIOS", "UEFI", "NVIDIA", "QEMU", "USB", "CPU", "GPU", "PCI", "IP", "OS"];
    let words: Vec<String> = s
        .split(' ')
        .map(|w| match w {
            w if KEEP.contains(&w) => w.to_string(),
            "KALPA" => "Kalpa".into(),
            "WI-FI" => "Wi-Fi".into(),
            w => w.to_lowercase(),
        })
        .collect();
    let joined = words.join(" ");
    let mut c = joined.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => joined,
    }
}
