//! Gamepads for Kalpa's own screens: any pad, built in or plugged in, as a
//! few steps through a menu. Read straight from evdev, which logind lets the
//! person at the screen do.

use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Nav {
    Up,
    Down,
    Left,
    Right,
    /// A, B and Menu
    Accept,
    Back,
    Menu,
    X,
    Y,
    /// The shoulder buttons
    Prev,
    Next,
}

const EV_KEY: u16 = 1;
const EV_ABS: u16 = 3;
/// Holding a direction repeats it, after this long, this often.
const DELAY: Duration = Duration::from_millis(400);
const REPEAT: Duration = Duration::from_millis(110);

/// One pad's directions, and what is due to repeat.
#[derive(Default)]
pub struct Pad {
    /// Of the left stick's X and Y
    ranges: [(i32, i32); 2],
    stick: (f32, f32),
    dpad: (i32, i32),
    going: Option<(Nav, Instant)>,
}

impl Pad {
    pub fn new(ranges: [(i32, i32); 2]) -> Pad {
        Pad { ranges, ..Pad::default() }
    }

    pub fn event(&mut self, kind: u16, code: u16, value: i32, now: Instant) -> Option<Nav> {
        match (kind, code) {
            (EV_KEY, 0x130) if value == 1 => return Some(Nav::Accept),
            (EV_KEY, 0x131) if value == 1 => return Some(Nav::Back),
            // As Linux's Xbox driver has them, and kalpa-pad's gamepad
            (EV_KEY, 0x133) if value == 1 => return Some(Nav::X),
            (EV_KEY, 0x134) if value == 1 => return Some(Nav::Y),
            (EV_KEY, 0x136) if value == 1 => return Some(Nav::Prev),
            (EV_KEY, 0x137) if value == 1 => return Some(Nav::Next),
            (EV_KEY, 0x13b) if value == 1 => return Some(Nav::Menu),
            // Pads whose D-pad is four buttons
            (EV_KEY, 0x220) => self.dpad.1 = -value,
            (EV_KEY, 0x221) => self.dpad.1 = value,
            (EV_KEY, 0x222) => self.dpad.0 = -value,
            (EV_KEY, 0x223) => self.dpad.0 = value,
            (EV_ABS, 0x10) => self.dpad.0 = value.signum(),
            (EV_ABS, 0x11) => self.dpad.1 = value.signum(),
            (EV_ABS, 0 | 1) => {
                let (min, max) = self.ranges[code as usize];
                let v = (value - min) as f32 / (max - min).max(1) as f32 * 2.0 - 1.0;
                if code == 0 { self.stick.0 = v } else { self.stick.1 = v }
            }
            _ => return None,
        }
        let to = self.direction();
        if to == self.going.map(|g| g.0) {
            return None;
        }
        self.going = to.map(|n| (n, now + DELAY));
        to
    }

    /// Which way, if any: the D-pad, else the stick where it leans most. It
    /// must come back further than it had to go, so that it doesn't flutter.
    fn direction(&self) -> Option<Nav> {
        let (x, y) = match self.dpad {
            (0, 0) => self.stick,
            (x, y) => (x as f32, y as f32),
        };
        let edge = if self.going.is_some() { 0.4 } else { 0.6 };
        if x.abs().max(y.abs()) < edge {
            return None;
        }
        Some(match (x.abs() > y.abs(), x > 0.0, y > 0.0) {
            (true, true, _) => Nav::Right,
            (true, false, _) => Nav::Left,
            (false, _, true) => Nav::Down,
            (false, _, false) => Nav::Up,
        })
    }

    pub fn repeat(&mut self, now: Instant) -> Option<Nav> {
        let (nav, due) = self.going.as_mut()?;
        (now >= *due).then(|| {
            *due = now + REPEAT;
            *nav
        })
    }
}

/// Watch every pad there is and every one that comes, on a thread of its own.
#[cfg(target_os = "linux")]
pub fn watch(tell: impl Fn(Nav) + Send + 'static) {
    std::thread::spawn(move || linux::run(&tell, false));
}

/// Likewise, and nobody else hears them meanwhile: for a screen over a game.
/// Each pad is taken once nothing on it is held, so that the game isn't left
/// believing it still is.
#[cfg(target_os = "linux")]
pub fn watch_alone(tell: impl Fn(Nav) + Send + 'static) {
    std::thread::spawn(move || linux::run(&tell, true));
}

#[cfg(not(target_os = "linux"))]
pub fn watch_alone(_: impl Fn(Nav) + Send + 'static) {}

#[cfg(not(target_os = "linux"))]
pub fn watch(_: impl Fn(Nav) + Send + 'static) {}

#[cfg(target_os = "linux")]
mod linux {
    use super::{Nav, Pad, REPEAT};
    use std::{
        collections::HashSet,
        fs::{File, OpenOptions},
        io::{ErrorKind, Read},
        mem::size_of,
        os::{fd::AsRawFd, unix::fs::OpenOptionsExt},
        path::PathBuf,
        time::{Duration, Instant},
    };

    const LOOK: Duration = Duration::from_secs(1);
    /// How often to see whether a pad has been let go of
    const LET_GO: Duration = Duration::from_millis(30);
    /// EVIOCGRAB
    const GRAB: u32 = 1 << 30 | 4 << 16 | (b'E' as u32) << 8 | 0x90;

    /// Nothing held, no stick pushed.
    fn at_rest(f: &File) -> bool {
        let mut keys = [0u8; 96];
        // EVIOCGKEY
        ask(f, 0x18, &mut keys);
        if keys[0x120 / 8..0x140 / 8].iter().chain(&keys[0x220 / 8..=0x220 / 8]).any(|b| *b != 0) {
            return false;
        }
        [0, 1, 2, 3, 4, 5, 0x10, 0x11].into_iter().all(|axis| {
            let mut info = [0i32; 6];
            if !ask(f, 0x40 + axis, &mut info) || info[2] <= info[1] {
                return true;
            }
            let at = (info[0] - info[1]) as f32 / (info[2] - info[1]) as f32;
            // 2 and 5 are triggers on most pads, and a stick on some.
            (at - 0.5).abs() < 0.2 || matches!(axis, 2 | 5) && at < 0.2
        })
    }

    /// Nobody else gets its events until we close it. If someone was faster, neither do we.
    fn take(f: &File) {
        // SAFETY: EVIOCGRAB takes its argument by value.
        unsafe { libc::ioctl(f.as_raw_fd(), GRAB as _, 1) };
    }

    /// EVIOCG...: read `len` bytes with request `nr`.
    fn ask<T>(f: &File, nr: u32, out: &mut [T]) -> bool {
        let request = 2u32 << 30 | (std::mem::size_of_val(out) as u32) << 16 | (b'E' as u32) << 8 | nr;
        // SAFETY: the request carries the buffer's own length, and T is plain integers.
        unsafe { libc::ioctl(f.as_raw_fd(), request as _, out.as_mut_ptr()) >= 0 }
    }

    fn open(path: &PathBuf) -> std::io::Result<Option<(File, Pad)>> {
        let f = OpenOptions::new().read(true).custom_flags(libc::O_NONBLOCK | libc::O_CLOEXEC).open(path)?;
        let mut keys = [0u8; 96];
        // EVIOCGBIT(EV_KEY)
        if !ask(&f, 0x21, &mut keys) || keys[0x130 / 8] & 1 == 0 {
            return Ok(None);
        }
        let ranges = [0, 1].map(|axis| {
            // EVIOCGABS: value, minimum, maximum, fuzz, flat, resolution
            let mut info = [0i32; 6];
            if ask(&f, 0x40 + axis, &mut info) { (info[1], info[2]) } else { (-1, 1) }
        });
        Ok(Some((f, Pad::new(ranges))))
    }

    pub fn run(tell: &dyn Fn(Nav), alone: bool) {
        // The last: whether it is ours to listen to.
        let mut pads: Vec<(PathBuf, File, Pad, bool)> = Vec::new();
        let mut others = HashSet::new();
        let mut looked = None::<Instant>;
        loop {
            if looked.is_none_or(|t| t.elapsed() >= LOOK) {
                looked = Some(Instant::now());
                let nodes: HashSet<PathBuf> = std::fs::read_dir("/dev/input")
                    .map(|d| d.flatten().map(|e| e.path()).filter(|p| p.to_string_lossy().contains("/event")).collect())
                    .unwrap_or_default();
                others.retain(|p| nodes.contains(p));
                for path in nodes {
                    if others.contains(&path) || pads.iter().any(|(p, ..)| *p == path) {
                        continue;
                    }
                    // One we may not open yet may be ours once udev is done with it.
                    match open(&path) {
                        Ok(Some((f, pad))) => pads.push((path, f, pad, !alone)),
                        Ok(None) => {
                            others.insert(path);
                        }
                        Err(_) => {}
                    }
                }
            }
            let mut fds: Vec<libc::pollfd> = pads.iter().map(|(_, f, ..)| libc::pollfd { fd: f.as_raw_fd(), events: libc::POLLIN, revents: 0 }).collect();
            let wait = if pads.iter().any(|p| !p.3) {
                LET_GO
            } else if pads.iter().any(|p| p.2.going.is_some()) {
                REPEAT / 4
            } else {
                LOOK
            };
            // SAFETY: the pointer and length are the vector's.
            unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as _, wait.as_millis() as _) };
            let now = Instant::now();
            // A pad that is being used wakes poll at once: don't look at it more often than that.
            if pads.iter().any(|p| !p.3) {
                std::thread::sleep(LET_GO / 3);
            }
            pads.retain_mut(|(_, f, pad, ours)| {
                const EVENT: usize = size_of::<libc::input_event>();
                let mut buf = [0u8; EVENT * 32];
                loop {
                    match f.read(&mut buf) {
                        Ok(n) if n >= EVENT => {
                            for e in buf[..n].chunks_exact(EVENT) {
                                // The time, whose size varies, comes first.
                                let e = &e[EVENT - 8..];
                                let nav = pad.event(
                                    u16::from_ne_bytes([e[0], e[1]]),
                                    u16::from_ne_bytes([e[2], e[3]]),
                                    i32::from_ne_bytes([e[4], e[5], e[6], e[7]]),
                                    now,
                                );
                                nav.into_iter().filter(|_| *ours).for_each(tell);
                            }
                        }
                        Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                        Err(e) if e.kind() == ErrorKind::Interrupted => {}
                        _ => return false,
                    }
                }
                if !*ours && at_rest(f) {
                    take(f);
                    *ours = true;
                }
                pad.repeat(now).into_iter().filter(|_| *ours).for_each(tell);
                true
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const STICK: [(i32, i32); 2] = [(-32768, 32767); 2];

    #[test]
    fn buttons_and_dpad() {
        let (mut p, t) = (Pad::new(STICK), Instant::now());
        assert_eq!(p.event(EV_KEY, 0x130, 1, t), Some(Nav::Accept));
        assert_eq!(p.event(EV_KEY, 0x130, 0, t), None);
        assert_eq!(p.event(EV_ABS, 0x11, 1, t), Some(Nav::Down));
        assert_eq!(p.event(EV_ABS, 0x11, 0, t), None);
        assert_eq!(p.event(EV_KEY, 0x222, 1, t), Some(Nav::Left));
        assert_eq!(p.event(EV_KEY, 0x222, 0, t), None);
        assert_eq!(p.repeat(t + DELAY * 9), None, "let go");
    }

    #[test]
    fn stick_steps_once_then_repeats() {
        let (mut p, t) = (Pad::new(STICK), Instant::now());
        assert_eq!(p.event(EV_ABS, 0, 15000, t), None, "not far enough");
        assert_eq!(p.event(EV_ABS, 0, 21000, t), Some(Nav::Right));
        assert_eq!(p.event(EV_ABS, 0, 32767, t), None);
        // Wavering near the edge isn't a second step.
        assert_eq!(p.event(EV_ABS, 0, 18000, t), None);
        assert_eq!(p.event(EV_ABS, 0, 21000, t), None);
        assert_eq!(p.repeat(t + DELAY / 2), None);
        assert_eq!(p.repeat(t + DELAY), Some(Nav::Right));
        assert_eq!(p.repeat(t + DELAY), None);
        assert_eq!(p.repeat(t + DELAY + REPEAT), Some(Nav::Right));
        assert_eq!(p.event(EV_ABS, 0, 0, t), None);
        assert_eq!(p.repeat(t + DELAY * 9), None);
        // A pad whose sticks start at 0
        let mut p = Pad::new([(0, 65535); 2]);
        assert_eq!(p.event(EV_ABS, 1, 0, t), Some(Nav::Up));
    }
}
