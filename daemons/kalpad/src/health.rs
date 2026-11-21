//! `kalpad health`: decides whether this boot is good (ADR-0011). It runs from
//! kalpa-health.service before boot-complete.target; a failure reboots without
//! blessing the boot entry, so systemd-boot counts the try down.

use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const CHECK_DIR: &str = "/usr/lib/kalpa/health.d";
const TIMEOUT: Duration = Duration::from_secs(90);

/// Built-in check: /usr must come from the verity device, never the raw partition.
fn usr_is_verified(mountinfo: &str) -> Result<(), String> {
    for line in mountinfo.lines() {
        let f: Vec<&str> = line.split_whitespace().collect();
        let Some(sep) = f.iter().position(|x| *x == "-") else { continue };
        if f.get(4) == Some(&"/usr") {
            let source = f.get(sep + 2).copied().unwrap_or("");
            return if source == "/dev/mapper/usr" || source.starts_with("/dev/dm-") {
                Ok(())
            } else {
                Err(format!("/usr is mounted from {source}, not the verity device"))
            };
        }
    }
    Err("/usr is not mounted".into())
}

/// Built-in check: no failed units (other than this check itself).
fn no_failed_units() -> Result<(), String> {
    let out = Command::new("systemctl")
        .args(["list-units", "--failed", "--no-legend", "--plain", "--quiet"])
        .output()
        .map_err(|e| format!("systemctl: {e}"))?;
    let failed: Vec<String> = String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|l| l.split_whitespace().next().map(str::to_string))
        .filter(|u| u != "kalpa-health.service")
        .collect();
    if failed.is_empty() { Ok(()) } else { Err(format!("failed units: {}", failed.join(", "))) }
}

fn run_script(path: &Path) -> Result<(), String> {
    let mut child = Command::new(path)
        .stdin(Stdio::null())
        .spawn()
        .map_err(|e| format!("{}: {e}", path.display()))?;
    let start = Instant::now();
    loop {
        if let Some(st) = child.try_wait().map_err(|e| e.to_string())? {
            return if st.success() { Ok(()) } else { Err(format!("{} exited with {st}", path.display())) };
        }
        if start.elapsed() > TIMEOUT {
            let _ = child.kill();
            return Err(format!("{} took longer than {}s", path.display(), TIMEOUT.as_secs()));
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

/// Runs every check; returns the failures.
pub fn run() -> Vec<String> {
    let mut failures = Vec::new();
    let mi = fs::read_to_string("/proc/self/mountinfo").unwrap_or_default();
    if let Err(e) = usr_is_verified(&mi) {
        failures.push(e);
    }
    if let Err(e) = no_failed_units() {
        failures.push(e);
    }
    let mut scripts: Vec<_> = fs::read_dir(CHECK_DIR)
        .map(|d| d.filter_map(Result::ok).map(|e| e.path()).collect())
        .unwrap_or_default();
    scripts.sort();
    for s in scripts {
        match run_script(&s) {
            Ok(()) => println!("kalpad health: {} passed", s.display()),
            Err(e) => failures.push(e),
        }
    }
    failures
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verity_mount_detection() {
        let ok = "30 1 254:0 / /usr ro,relatime shared:2 - erofs /dev/mapper/usr ro\n";
        assert!(usr_is_verified(ok).is_ok());
        let raw = "30 1 8:2 / /usr ro,relatime shared:2 - erofs /dev/sda2 ro\n";
        assert!(usr_is_verified(raw).is_err());
        assert!(usr_is_verified("").is_err());
    }
}
