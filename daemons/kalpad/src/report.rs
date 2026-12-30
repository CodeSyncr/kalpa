//! `kalpad report`: what went wrong on this device, for the people who fix it
//! (ADR-0054). Crashes, updates that didn't start, and hardware without its
//! driver or firmware. Nothing leaves the device unless its owner turned that
//! on, and `kalpad report` alone shows every word of it.

use std::fs;
use std::io::Write;
use std::net::{Ipv4Addr, Ipv6Addr};
use std::path::{Path, PathBuf};
use std::process::Command;

use serde::Serialize;
use sha2::{Digest, Sha256};

use crate::manifest::hex;
use crate::update::{self, Current};

const SENT: &str = "/var/lib/kalpa/reports-sent";
/// The server takes 64 KiB of log.
const LOG: usize = 48 << 10;

#[derive(Serialize, Clone, Debug, Default, PartialEq)]
pub struct Report {
    format: u32,
    pub kind: &'static str,
    image: String,
    version: String,
    arch: String,
    kernel: String,
    vendor: String,
    product: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    reason: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    log: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    firmware: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    devices: Vec<Device>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    units: Vec<String>,
}

#[derive(Serialize, Clone, Debug, PartialEq, PartialOrd, Eq, Ord)]
pub struct Device {
    bus: &'static str,
    id: String,
    class: String,
}

/// `send = yes` in /etc/kalpa/report.conf, or in /usr/lib/kalpa/report.conf on
/// images that say so. Anything else is no.
pub fn wanted(root: &Path) -> bool {
    let mut yes = false;
    for p in ["usr/lib/kalpa/report.conf", "etc/kalpa/report.conf"] {
        for l in fs::read_to_string(root.join(p)).unwrap_or_default().lines() {
            if let Some((k, v)) = l.split_once('=')
                && k.trim() == "send"
            {
                yes = v.trim() == "yes";
            }
        }
    }
    yes
}

pub fn want(root: &Path, yes: bool) -> Result<(), String> {
    let dir = root.join("etc/kalpa");
    let text = format!("# Set by kalpad report --on or --off\nsend = {}\n", if yes { "yes" } else { "no" });
    fs::create_dir_all(&dir).and_then(|()| fs::write(dir.join("report.conf"), text)).map_err(|e| format!("report.conf: {e}"))
}

fn is_hex(s: &str, n: usize) -> bool {
    s.len() == n && s.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Whether a word names this device, its network or its disk.
fn private(w: &str) -> bool {
    let groups: Vec<&str> = w.split([':', '-']).collect();
    (groups.len() == 6 && groups.iter().all(|g| is_hex(g, 2)))
        || (groups.len() == 5 && groups.iter().zip([8, 4, 4, 4, 12]).all(|(g, n)| is_hex(g, n)))
        || (w.len() >= 32 && w.bytes().all(|b| b.is_ascii_hexdigit()))
        || w.parse::<Ipv4Addr>().is_ok()
        || (w.matches(':').count() >= 2 && w.parse::<Ipv6Addr>().is_ok())
}

/// `text` without addresses, serial numbers, disk ids and the kernel's command
/// line, and with nothing a terminal would act on.
pub fn redact(text: &str) -> String {
    let mut out = String::new();
    for line in text.lines() {
        let low = line.to_ascii_lowercase();
        if low.contains("command line") {
            continue;
        }
        if let Some(i) = low.find("serialnumber:").or_else(|| low.find("serial number")) {
            out.extend(line[..i].chars().filter(|c| !c.is_control()));
            out.push_str("serial number removed\n");
            continue;
        }
        let word = |c: char| c.is_ascii_alphanumeric() || matches!(c, ':' | '-' | '.');
        let mut rest = line;
        while !rest.is_empty() {
            let end = rest.find(|c| !word(c)).unwrap_or(rest.len());
            let w = rest[..end].trim_end_matches([':', '.', '-']);
            if private(w) {
                out.push_str("[removed]");
            } else {
                out.push_str(w);
            }
            out.push_str(&rest[w.len()..end]);
            rest = &rest[end..];
            if let Some(c) = rest.chars().next() {
                if c == '\t' || !(c.is_control() || c == '\u{fffd}') {
                    out.push(c);
                }
                rest = &rest[c.len_utf8()..];
            }
        }
        out.push('\n');
    }
    out
}

fn line(s: &str, most: usize) -> String {
    redact(s).trim().chars().filter(|c| !c.is_control()).take(most).collect()
}

/// Why the kernel stopped, out of its log.
fn reason(log: &str) -> String {
    let found = ["Kernel panic - not syncing: ", "BUG: ", "Oops: "].iter().find_map(|m| log.lines().find_map(|l| l.find(m).map(|i| &l[i..])));
    // The server allows 300 bytes, and a character has four at most.
    line(found.unwrap_or("The kernel crashed"), 75)
}

/// The logs systemd-pstore saved, wherever it put them below `dir`.
fn crash_logs(dir: &Path) -> Vec<String> {
    let mut files = Vec::new();
    let mut dirs = vec![dir.to_path_buf()];
    while let Some(d) = dirs.pop() {
        for e in fs::read_dir(d).into_iter().flatten().flatten() {
            match e.file_type() {
                Ok(t) if t.is_dir() => dirs.push(e.path()),
                Ok(t) if t.is_file() && e.file_name() == "dmesg.txt" => files.push(e.path()),
                _ => {}
            }
        }
    }
    files.sort();
    let text = |p: &PathBuf| fs::read(p).map(|b| String::from_utf8_lossy(&b).into_owned()).ok();
    files.iter().rev().take(5).filter_map(text).collect()
}

fn tail(s: &str, most: usize) -> &str {
    if s.len() <= most {
        return s;
    }
    let mut from = s.len() - most;
    while !s.is_char_boundary(from) {
        from += 1;
    }
    s[from..].split_once('\n').map_or("", |(_, whole)| whole)
}

/// The firmware files a driver asked for and didn't get.
fn missing_firmware(log: &str) -> Vec<String> {
    let mut v: Vec<String> = log
        .lines()
        .filter_map(|l| l.split_once("Direct firmware load for ")?.1.split_once(" failed").map(|(name, _)| line(name, 50)))
        .filter(|n| !n.is_empty())
        .collect();
    v.sort();
    v.dedup();
    v.truncate(100);
    v
}

/// Bridges, memory and the like, which work without a driver
const NO_DRIVER_NEEDED: [&str; 6] = ["0500", "0580", "0600", "0601", "0880", "1300"];

/// Hardware no driver took.
fn without_driver(sys: &Path) -> Vec<Device> {
    let read = |p: &Path, f: &str| fs::read_to_string(p.join(f)).unwrap_or_default().trim().trim_start_matches("0x").to_ascii_lowercase();
    let entries = |bus: &str| fs::read_dir(sys.join("bus").join(bus).join("devices")).into_iter().flatten().flatten().map(|e| e.path());
    let mut v = Vec::new();
    for d in entries("pci").filter(|d| !d.join("driver").exists()) {
        let class = read(&d, "class");
        if !NO_DRIVER_NEEDED.iter().any(|c| class.starts_with(c)) {
            v.push(Device { bus: "pci", id: format!("{}:{}", read(&d, "vendor"), read(&d, "device")), class });
        }
    }
    // A USB device's interfaces, "1-2:1.0", have the drivers.
    for d in entries("usb").filter(|d| !d.join("driver").exists()) {
        let name = d.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let Some((device, _)) = name.split_once(':') else { continue };
        let of = sys.join("bus/usb/devices").join(device);
        v.push(Device { bus: "usb", id: format!("{}:{}", read(&of, "idVendor"), read(&of, "idProduct")), class: read(&d, "bInterfaceClass") });
    }
    v.retain(|d| d.id.split(':').all(|x| is_hex(x, 4)) && (2..=8).contains(&d.class.len()) && is_hex(&d.class, d.class.len()));
    v.sort();
    v.dedup();
    v.truncate(100);
    v
}

fn output(cmd: &str, args: &[&str]) -> String {
    Command::new(cmd).args(args).output().map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default()
}

/// Everything there is to report now.
pub fn collect(cur: &Current) -> Vec<Report> {
    let file = |p: &str| fs::read_to_string(p).unwrap_or_default();
    let base = Report {
        format: 1,
        image: cur.image.clone(),
        version: cur.version.clone(),
        arch: cur.arch.clone(),
        kernel: file("/proc/sys/kernel/osrelease").trim().to_string(),
        vendor: line(&file("/sys/class/dmi/id/sys_vendor"), 16),
        product: line(&file("/sys/class/dmi/id/product_name"), 16),
        ..Report::default()
    };
    let mut all: Vec<Report> = crash_logs(Path::new("/var/lib/systemd/pstore"))
        .iter()
        .map(|log| Report { kind: "crash", reason: reason(log), log: tail(&redact(log), LOG).to_string(), ..base.clone() })
        .collect();
    if let Some(v) = update::failed() {
        all.push(Report { kind: "update", reason: line(&v, 64), ..base.clone() });
    }
    let units = output("systemctl", &["list-units", "--failed", "--no-legend", "--plain", "--quiet"]);
    let hardware = Report {
        kind: "hardware",
        firmware: missing_firmware(&output("journalctl", &["-k", "-b", "-o", "cat", "--no-pager"])),
        devices: without_driver(Path::new("/sys")),
        units: units.lines().filter_map(|l| l.split_whitespace().next()).map(|u| line(u, 50)).filter(|u| !u.is_empty()).take(100).collect(),
        ..base
    };
    if !(hardware.firmware.is_empty() && hardware.devices.is_empty() && hardware.units.is_empty()) {
        all.push(hardware);
    }
    all
}

/// Reports go out encrypted, or stay on a private network (tests).
fn safe(server: &str) -> bool {
    if server.starts_with("https://") {
        return true;
    }
    let Some(host) = server.strip_prefix("http://").and_then(|r| r.split(['/', ':']).next()) else { return false };
    host == "localhost" || host.parse::<Ipv4Addr>().is_ok_and(|a| a.is_loopback() || a.is_private())
}

/// Sends what the server hasn't had from this device yet; how many that was.
pub fn send(server: &str, all: &[Report]) -> Result<usize, String> {
    if !safe(server) {
        return Err(format!("{server} isn't https; not sending"));
    }
    let had = fs::read_to_string(SENT).unwrap_or_default();
    let mut n = 0;
    for r in all {
        let body = serde_json::to_vec(r).map_err(|e| e.to_string())?;
        let id = hex(&Sha256::digest(&body));
        if had.lines().any(|l| l == id) {
            continue;
        }
        let url = format!("{server}/reports");
        ureq::post(&url).header("Content-Type", "application/json").send(&body[..]).map_err(|e| format!("{url}: {e}"))?;
        let mut f = fs::OpenOptions::new().create(true).append(true).open(SENT).map_err(|e| format!("{SENT}: {e}"))?;
        writeln!(f, "{id}").map_err(|e| format!("{SENT}: {e}"))?;
        n += 1;
    }
    Ok(n)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("kalpad-report-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn nothing_is_sent_unless_asked() {
        let d = dir("conf");
        assert!(!wanted(&d));
        want(&d, true).unwrap();
        assert!(wanted(&d));
        // The owner's word is above the image's.
        fs::create_dir_all(d.join("usr/lib/kalpa")).unwrap();
        fs::write(d.join("usr/lib/kalpa/report.conf"), "send = yes\n").unwrap();
        want(&d, false).unwrap();
        assert!(!wanted(&d));
    }

    #[test]
    fn what_names_a_device_is_removed() {
        let log = "wlan0: authenticate with 9c:b6:d0:1a:2b:3c (local address=02:00:00:00:00:00)\n\
            BTRFS: device fsid 0c1d25f4-f461-49e6-bdc8-ae8d94feb8fc devid 1\n\
            Kernel command line: usrhash=46ec passwd.hashed-password.root:$6$x\n\
            usb 1-1: SerialNumber: ABC123\n\
            eth0: 192.168.77.61, fe80::1ff:fe23:4567:890a.\n\
            id 0c1d25f4f46149e6bdc8ae8d94feb8fc\n\
            pci 0000:00:1f.2: [8086:2922] type 00 v7.3.5 RIP: 0010:panic+0x2f/0x40 \x1b[2J";
        let r = redact(log);
        for gone in ["9c:b6", "02:00:00", "0c1d25f4", "$6$", "ABC123", "192.168", "fe80", "\x1b"] {
            assert!(!r.contains(gone), "{gone} is still in {r}");
        }
        for kept in ["authenticate with [removed] (", "0000:00:1f.2", "[8086:2922]", "v7.3.5", "RIP: 0010:panic+0x2f/0x40"] {
            assert!(r.contains(kept), "{kept} went from {r}");
        }
    }

    #[test]
    fn crashes_are_found_and_explained() {
        let d = dir("pstore");
        fs::create_dir_all(d.join("1767090000/001")).unwrap();
        fs::write(d.join("1767090000/001/dmesg.txt"), "Panic#1 Part1\n<0>[    2.1] Kernel panic - not syncing: VFS: Unable to mount root fs\n").unwrap();
        fs::write(d.join("1767090000/dmesg-efi_pstore-1"), "a part").unwrap();
        let logs = crash_logs(&d);
        assert_eq!(logs.len(), 1);
        assert_eq!(reason(&logs[0]), "Kernel panic - not syncing: VFS: Unable to mount root fs");
        assert_eq!(tail("one\ntwo\nthree\n", 8), "three\n");
    }

    #[test]
    fn firmware_the_kernel_missed() {
        let log = "amdgpu 0000:04:00.0: Direct firmware load for amdgpu/x.bin failed with error -2\nother\n\
            amdgpu 0000:04:00.0: Direct firmware load for amdgpu/x.bin failed with error -2\n";
        assert_eq!(missing_firmware(log), ["amdgpu/x.bin"]);
    }

    #[test]
    fn hardware_without_a_driver() {
        let d = dir("sys");
        let pci = |name: &str, id: (&str, &str), class: &str, driver: bool| {
            let p = d.join("bus/pci/devices").join(name);
            fs::create_dir_all(&p).unwrap();
            fs::write(p.join("vendor"), format!("0x{}\n", id.0)).unwrap();
            fs::write(p.join("device"), format!("0x{}\n", id.1)).unwrap();
            fs::write(p.join("class"), format!("0x{class}\n")).unwrap();
            if driver {
                fs::create_dir(p.join("driver")).unwrap();
            }
        };
        pci("0000:01:00.0", ("14c3", "0616"), "028000", false);
        pci("0000:02:00.0", ("8086", "2723"), "028000", true);
        pci("0000:00:00.0", ("1022", "1630"), "060000", false);
        let usb = d.join("bus/usb/devices");
        fs::create_dir_all(usb.join("1-2:1.0")).unwrap();
        fs::create_dir_all(usb.join("1-2/driver")).unwrap();
        fs::write(usb.join("1-2/idVendor"), "28DE\n").unwrap();
        fs::write(usb.join("1-2/idProduct"), "1205\n").unwrap();
        fs::write(usb.join("1-2:1.0/bInterfaceClass"), "ff\n").unwrap();
        let of = |bus, id: &str, class: &str| Device { bus, id: id.into(), class: class.into() };
        assert_eq!(without_driver(&d), [of("pci", "14c3:0616", "028000"), of("usb", "28de:1205", "ff")]);
    }

    #[test]
    fn only_encrypted_or_at_home() {
        for (s, ok) in [("https://k.example/v1", true), ("http://k.example/v1", false), ("http://10.0.2.2:8090/v1", true), ("http://8.8.8.8/v1", false), ("ftp://10.0.0.1", false)] {
            assert_eq!(safe(s), ok, "{s}");
        }
    }
}
