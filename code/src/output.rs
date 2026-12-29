//! What the app and the programs it runs have said, for the Output panel. Kept in memory only.
use std::{collections::VecDeque, sync::Mutex};

pub const CHANNELS: [&str; 4] = ["Kalpa Code", "Git", "Language servers", "Extensions"];
const KEEP: usize = 2000;
struct Log { lines: [VecDeque<String>; 4], rev: [u64; 4] }
static LOG: Mutex<Log> = Mutex::new(Log { lines: [const { VecDeque::new() }; 4], rev: [0; 4] });

pub fn say(channel: &str, text: &str) {
    let Some(i) = CHANNELS.iter().position(|c| *c == channel) else { return };
    let now = clock();
    let mut g = LOG.lock().unwrap();
    for l in text.trim_end().lines().map(|l| l.trim_end_matches('\r').rsplit('\r').next().unwrap_or(l)) {
        let l: String = l.chars().filter(|c| !c.is_control() || *c == '\t').take(2000).collect();
        g.lines[i].push_back(format!("{now}  {l}"));
        if g.lines[i].len() > KEEP { g.lines[i].pop_front(); }
    }
    g.rev[i] += 1;
}
/// How many times a channel has changed.
pub fn rev(i: usize) -> u64 { LOG.lock().unwrap().rev[i] }
pub fn text(i: usize) -> String { let g = LOG.lock().unwrap(); g.lines[i].iter().map(String::as_str).collect::<Vec<_>>().join("\n") }
pub fn clear(i: usize) { let mut g = LOG.lock().unwrap(); g.lines[i].clear(); g.rev[i] += 1; }

fn clock() -> String {
    // The start of C's `struct tm`; the rest is only room for it.
    #[repr(C)]
    struct Tm { sec: i32, min: i32, hour: i32, rest: [i64; 12] }
    unsafe extern "C" { fn localtime_r(t: *const i64, out: *mut Tm) -> *mut Tm; }
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
    let mut tm = Tm { sec: 0, min: 0, hour: 0, rest: [0; 12] };
    // Safety: both point to live values, and `Tm` is larger than the 56 bytes C writes.
    unsafe { localtime_r(&t, &mut tm) };
    format!("{:02}:{:02}:{:02}", tm.hour, tm.min, tm.sec)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn keeps_the_newest() {
        for i in 0..KEEP + 5 { say("Extensions", &format!("n{i}\n")); }
        let t = text(3);
        assert!(t.lines().count() == KEEP && t.ends_with(&format!("n{}", KEEP + 4)) && t.lines().next().unwrap().ends_with("n5"));
        assert_eq!(rev(3), KEEP as u64 + 5);
        clear(3);
        assert!(text(3).is_empty());
        say("nowhere", "x");
    }
}
