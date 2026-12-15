//! Popups (Kalpa Bar, the control centre) run one at a time, and a click on
//! the button that opened one closes it rather than opening it again: the
//! press closes it (the compositor closes popups on a press outside them),
//! then the button's click would start it again, so a popup that closed a
//! moment ago doesn't start.

use std::{
    fs::File,
    os::fd::AsRawFd,
    path::PathBuf,
    time::{Duration, SystemTime},
};

fn runtime_dir() -> PathBuf {
    std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).unwrap_or_else(|| "/tmp".into())
}

/// Held while the popup runs; marks it closed when dropped.
pub struct Guard {
    name: &'static str,
    _lock: File,
}

impl Drop for Guard {
    fn drop(&mut self) {
        let _ = File::create(runtime_dir().join(format!("{}.closed", self.name)));
    }
}

/// None if this popup is already open, or closed less than a moment ago.
pub fn start(name: &'static str) -> Option<Guard> {
    let dir = runtime_dir();
    let closed = dir.join(format!("{name}.closed"));
    if let Ok(t) = std::fs::metadata(&closed).and_then(|m| m.modified()) {
        if SystemTime::now().duration_since(t).unwrap_or(Duration::MAX) < Duration::from_millis(700) {
            return None;
        }
    }
    let f = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(dir.join(format!("{name}.lock"))).ok()?;
    let ok = unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0;
    ok.then_some(Guard { name, _lock: f })
}
