//! Processes and whole-system counters from /proc, for Activity.

use std::collections::HashMap;

/// One process, as /proc shows it at one moment.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Proc {
    pub pid: i32,
    pub ppid: i32,
    /// The kernel's short name (comm), at most 15 bytes.
    pub comm: String,
    /// The command line, arguments joined by spaces; empty for kernel threads.
    pub cmd: String,
    pub uid: u32,
    /// User plus system CPU time, in clock ticks.
    pub ticks: u64,
    pub rss: u64,
    pub threads: u32,
}

impl Proc {
    /// Kernel threads have no command line and descend from kthreadd (pid 2).
    pub fn is_kernel(&self) -> bool {
        self.pid == 2 || self.ppid == 2 || (self.cmd.is_empty() && self.ppid == 0 && self.pid != 1)
    }

    /// The program's file name: argv[0] without its folder, else comm.
    pub fn program(&self) -> String {
        let first = self.cmd.split(' ').next().unwrap_or("");
        let base = first.rsplit('/').next().unwrap_or("");
        if base.is_empty() { self.comm.clone() } else { base.to_string() }
    }
}

/// Fields of /proc/PID/stat: (comm, ppid, utime+stime, threads, rss pages).
/// comm is in parentheses and may itself contain spaces or parentheses, so
/// the rest is read after the last ')'.
pub fn parse_stat(s: &str) -> Option<(String, i32, u64, u32, u64)> {
    let open = s.find('(')?;
    let close = s.rfind(')')?;
    let comm = s.get(open + 1..close)?.to_string();
    let f: Vec<&str> = s.get(close + 1..)?.split_whitespace().collect();
    // f[0] is the state (field 3), so field N is f[N - 3].
    let n = |i: usize| f.get(i - 3).and_then(|v| v.parse::<u64>().ok());
    Some((comm, n(4)? as i32, n(14)? + n(15)?, n(20)? as u32, n(24)?))
}

fn page_size() -> u64 {
    let p = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
    if p > 0 { p as u64 } else { 4096 }
}

/// Clock ticks per second (USER_HZ), for turning ticks into CPU time.
pub fn ticks_per_second() -> f64 {
    let t = unsafe { libc::sysconf(libc::_SC_CLK_TCK) };
    if t > 0 { t as f64 } else { 100.0 }
}

pub fn list() -> Vec<Proc> {
    let page = page_size();
    let mut out = Vec::new();
    let Ok(rd) = std::fs::read_dir("/proc") else { return out };
    for e in rd.flatten() {
        let Some(pid) = e.file_name().to_str().and_then(|n| n.parse::<i32>().ok()) else { continue };
        let dir = e.path();
        // A process can exit between reading the folder and its files.
        let Ok(stat) = std::fs::read_to_string(dir.join("stat")) else { continue };
        let Some((comm, ppid, ticks, threads, rss)) = parse_stat(&stat) else { continue };
        let cmd = std::fs::read(dir.join("cmdline"))
            .map(|b| String::from_utf8_lossy(&b).split('\0').filter(|a| !a.is_empty()).collect::<Vec<_>>().join(" "))
            .unwrap_or_default();
        let uid = std::fs::read_to_string(dir.join("status"))
            .ok()
            .and_then(|s| s.lines().find(|l| l.starts_with("Uid:")).and_then(|l| l.split_whitespace().nth(1)?.parse().ok()))
            .unwrap_or(0);
        out.push(Proc { pid, ppid, comm, cmd, uid, ticks, rss: rss * page, threads });
    }
    out
}

/// User names by uid, from /etc/passwd.
pub fn users() -> HashMap<u32, String> {
    std::fs::read_to_string("/etc/passwd")
        .unwrap_or_default()
        .lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split(':').collect();
            Some((f.get(2)?.parse().ok()?, f.first()?.to_string()))
        })
        .collect()
}

/// Whole-system counters; differences between two samples give rates.
#[derive(Clone, Copy, Debug, Default)]
pub struct Totals {
    pub cpu_busy: u64,
    pub cpu_all: u64,
    pub cpus: usize,
    pub read_bytes: u64,
    pub written_bytes: u64,
    pub rx_bytes: u64,
    pub tx_bytes: u64,
}

/// (busy, all) ticks from the "cpu" line of /proc/stat. Idle and iowait
/// count as not busy.
pub fn parse_cpu_line(l: &str) -> Option<(u64, u64)> {
    let v: Vec<u64> = l.split_whitespace().skip(1).filter_map(|x| x.parse().ok()).collect();
    if v.len() < 4 {
        return None;
    }
    // user nice system idle iowait irq softirq steal (guest time is
    // already in user and nice).
    let all: u64 = v.iter().take(8).sum();
    let idle = v[3] + v.get(4).copied().unwrap_or(0);
    Some((all - idle, all))
}

/// Bytes read and written by whole disks in /proc/diskstats (not their
/// partitions, which would count twice; not loop or zram devices).
pub fn parse_diskstats(s: &str) -> (u64, u64) {
    let mut r = 0;
    let mut w = 0;
    for l in s.lines() {
        let f: Vec<&str> = l.split_whitespace().collect();
        let Some(name) = f.get(2) else { continue };
        let whole = std::path::Path::new("/sys/block").join(name).exists();
        if !whole || name.starts_with("loop") || name.starts_with("zram") || name.starts_with("dm-") || name.starts_with("ram") {
            continue;
        }
        // Sectors here are always 512 bytes.
        r += f.get(5).and_then(|v| v.parse::<u64>().ok()).unwrap_or(0) * 512;
        w += f.get(9).and_then(|v| v.parse::<u64>().ok()).unwrap_or(0) * 512;
    }
    (r, w)
}

/// Bytes received and sent on every interface but loopback.
pub fn parse_net_dev(s: &str) -> (u64, u64) {
    let mut rx = 0;
    let mut tx = 0;
    for l in s.lines().skip(2) {
        let Some((name, rest)) = l.split_once(':') else { continue };
        if name.trim() == "lo" {
            continue;
        }
        let f: Vec<u64> = rest.split_whitespace().filter_map(|v| v.parse().ok()).collect();
        rx += f.first().copied().unwrap_or(0);
        tx += f.get(8).copied().unwrap_or(0);
    }
    (rx, tx)
}

pub fn totals() -> Totals {
    let stat = std::fs::read_to_string("/proc/stat").unwrap_or_default();
    let (cpu_busy, cpu_all) = stat.lines().next().and_then(parse_cpu_line).unwrap_or((0, 0));
    let cpus = stat.lines().filter(|l| l.starts_with("cpu") && l.as_bytes().get(3).is_some_and(|b| b.is_ascii_digit())).count().max(1);
    let (read_bytes, written_bytes) = parse_diskstats(&std::fs::read_to_string("/proc/diskstats").unwrap_or_default());
    let (rx_bytes, tx_bytes) = parse_net_dev(&std::fs::read_to_string("/proc/net/dev").unwrap_or_default());
    Totals { cpu_busy, cpu_all, cpus, read_bytes, written_bytes, rx_bytes, tx_bytes }
}

/// What people call a program: its app's name if it has one, a plain name
/// for Kalpa's own parts, else the program's file name.
pub fn friendly(p: &Proc, apps: &[crate::apps::DesktopApp]) -> String {
    let prog = p.program();
    let known = match prog.as_str() {
        "kalpa-compositor" => "Kalpa compositor",
        "kalpa-shell" => "Desktop",
        "kalpa-launcher" => "Kalpa Bar",
        "kalpa-power" => "Power service",
        "kalpa-splash" => "Boot screen",
        "WPEWebProcess" => "Browser page",
        "WPENetworkProcess" => "Browser network",
        "Xwayland" => "X11 apps",
        "pipewire" => "Sound",
        "pipewire-pulse" => "Sound (PulseAudio apps)",
        "wireplumber" => "Sound sessions",
        "systemd" if p.pid == 1 => "System",
        "systemd" => "Session manager",
        "systemd-journald" => "System log",
        "systemd-logind" => "Logins",
        "systemd-udevd" => "Device manager",
        "systemd-networkd" => "Network",
        "systemd-resolved" => "Name lookups",
        "systemd-timesyncd" => "Clock sync",
        "dbus-daemon" | "dbus-broker" | "dbus-broker-launch" => "Message bus",
        "iwd" => "Wi-Fi",
        "bluetoothd" => "Bluetooth",
        "sshd" => "Remote login",
        "agetty" => "Text console",
        "bash" | "sh" => "Shell",
        "bwrap" => "Sandbox",
        _ => "",
    };
    if !known.is_empty() {
        return known.to_string();
    }
    for a in apps {
        let exe = crate::apps::command(a);
        let exe = exe.split_whitespace().next().unwrap_or("");
        if exe.rsplit('/').next() == Some(prog.as_str()) {
            return a.name.clone();
        }
    }
    prog
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stat_with_spaces_and_parens_in_comm() {
        let s = "1234 (Web Content (x)) S 1 1234 1234 0 -1 4194560 100 0 0 0 250 50 0 0 20 0 7 0 500 1000000 300 18446744073709551615";
        let (comm, ppid, ticks, threads, rss) = parse_stat(s).unwrap();
        assert_eq!(comm, "Web Content (x)");
        assert_eq!(ppid, 1);
        assert_eq!(ticks, 300);
        assert_eq!(threads, 7);
        assert_eq!(rss, 300);
    }

    #[test]
    fn cpu_line_counts_idle_and_iowait_as_free() {
        let (busy, all) = parse_cpu_line("cpu  100 0 50 800 50 0 0 0 0 0").unwrap();
        assert_eq!((busy, all), (150, 1000));
    }

    #[test]
    fn net_dev_skips_loopback() {
        let s = "Inter-|   Receive\n face |bytes\n    lo: 500 5 0 0 0 0 0 0 500 5 0 0 0 0 0 0\n  eth0: 1000 10 0 0 0 0 0 0 200 2 0 0 0 0 0 0\n";
        assert_eq!(parse_net_dev(s), (1000, 200));
    }

    #[test]
    fn program_and_kernel_threads() {
        let p = Proc { pid: 40, ppid: 1, comm: "kalpa-shell".into(), cmd: "/usr/bin/kalpa-shell --x".into(), ..Default::default() };
        assert_eq!(p.program(), "kalpa-shell");
        assert!(!p.is_kernel());
        let k = Proc { pid: 12, ppid: 2, comm: "kworker/0:1".into(), ..Default::default() };
        assert!(k.is_kernel());
        assert_eq!(friendly(&p, &[]), "Desktop");
    }
}
