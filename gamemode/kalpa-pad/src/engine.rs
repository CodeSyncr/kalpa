//! From what the player does to what Kalpa and the game see.

use crate::{
    pad::{Button, State},
    settings::{Active, GyroAs, Target},
};
use std::collections::BTreeSet;

/// xkb's XF86Launch5 and XF86Launch6, which kalpa-compositor binds. They
/// are F14 and F15, which no keyboard sold today has.
pub const KEY_HOME: u16 = 184;
pub const KEY_QUICK: u16 = 185;
const KEY_SUPER: u16 = 125;
const KEY_SPACE: u16 = 57;

const DEADZONE: f32 = 0.15;
/// The desktop's pointer with the stick fully over, in counts per second
const POINTER: f32 = 1100.0;
/// Wheel notches per second, likewise
const SCROLL: f32 = 14.0;
/// Counts for the whole width of the Deck's trackpad
const TRACKPAD: f32 = 900.0;
/// Counts for turning the device by one degree, at sensitivity 1
const GYRO_MOUSE: f32 = 14.0;
/// Degrees per second that push the stick all the way, at sensitivity 1
const GYRO_STICK: f32 = 120.0;
/// Holding Menu this long on the desktop swaps mouse and gamepad.
const HOLD: f32 = 0.7;
/// How long a key we press and release ourselves stays down
const TAP: f32 = 0.03;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    /// The controls move the pointer.
    #[default]
    Desktop,
    /// The controls are a gamepad.
    Game,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Out {
    /// The gamepad: Button::bit
    pub buttons: u32,
    pub left: (f32, f32),
    pub right: (f32, f32),
    pub lt: f32,
    pub rt: f32,
    /// Keys and mouse buttons held
    pub keys: BTreeSet<u16>,
    /// Pointer motion since the last step
    pub motion: (i32, i32),
    /// Wheel motion in 120ths of a notch: right and up
    pub wheel: (i32, i32),
}

#[derive(Default)]
pub struct Engine {
    mode: Mode,
    /// Menu was held: a gamepad on the desktop, for a game in a window
    swapped: bool,
    menu: Option<f32>,
    launcher: f32,
    /// Between a game and a screen of Kalpa's
    in_menu: bool,
    /// Held when the mode changed: silent until let go
    stale: u32,
    /// Held at the last step
    before: u32,
    rpad: Option<(f32, f32)>,
    motion: (f32, f32),
    wheel: (f32, f32),
    still: Still,
}

/// Finds the gyro's zero whenever the device lies still.
#[derive(Default)]
struct Still {
    mean: [f32; 3],
    time: f32,
    zero: [f32; 3],
}

impl Still {
    fn correct(&mut self, rate: [f32; 3], dt: f32) -> [f32; 3] {
        let near = (0..3).all(|i| (rate[i] - self.mean[i]).abs() < 0.6);
        if near {
            self.time += dt;
            for i in 0..3 {
                self.mean[i] += (rate[i] - self.mean[i]) * (dt * 4.0).min(1.0);
            }
            // Slow and steady is a player's hand if it is faster than any gyro drifts.
            if self.time > 1.5 && self.mean.iter().all(|m| m.abs() < 3.0) {
                self.zero = self.mean;
            }
        } else {
            self.mean = rate;
            self.time = 0.0;
        }
        std::array::from_fn(|i| rate[i] - self.zero[i])
    }
}

/// Past the dead zone, from 0 at its edge to 1; finer near the middle.
fn curve((x, y): (f32, f32)) -> (f32, f32) {
    let len = x.hypot(y);
    if len <= DEADZONE {
        return (0.0, 0.0);
    }
    let v = ((len - DEADZONE) / (1.0 - DEADZONE)).min(1.0);
    (x / len * v * v, y / len * v * v)
}

/// Whole counts now, the rest later.
fn whole(v: &mut (f32, f32)) -> (i32, i32) {
    let out = (v.0.trunc(), v.1.trunc());
    v.0 -= out.0;
    v.1 -= out.1;
    (out.0 as i32, out.1 as i32)
}

impl Engine {
    fn as_pad(&self) -> bool {
        (self.mode == Mode::Game) != self.swapped
    }

    fn gyro_on(&self, s: &State, a: &Active) -> bool {
        self.as_pad() && a.gyro.mode != GyroAs::Off && a.gyro.hold.is_none_or(|b| s.held(b))
    }

    /// Must step() be called again soon, though nothing changes?
    pub fn moving(&self, s: &State, a: &Active) -> bool {
        self.launcher > 0.0
            || self.menu.is_some()
            || self.gyro_on(s, a)
            || !self.as_pad() && (curve(s.left) != (0.0, 0.0) || curve(s.right) != (0.0, 0.0))
    }

    /// The zero only settles while someone looks: keep reading a gyro that is in use.
    pub fn uses_gyro(&self, a: &Active) -> bool {
        self.as_pad() && a.gyro.mode != GyroAs::Off
    }

    pub fn step(&mut self, s: &State, a: &Active, mode: Mode, dt: f32) -> Out {
        // A change may only be seen with the first press after it, which is a new one.
        let still_held = std::mem::replace(&mut self.before, s.buttons);
        if mode != self.mode {
            self.mode = mode;
            self.swapped = false;
            self.menu = None;
            self.stale = still_held;
        }
        // The B that closed the overlay may be another button in the game.
        if a.menu != self.in_menu {
            self.in_menu = a.menu;
            self.stale = still_held;
        }
        self.stale &= s.buttons;
        let mut out = Out::default();
        let gyro = self.still.correct(s.gyro, dt);

        let was = std::mem::replace(&mut self.rpad, s.rpad);
        if let (Some(from), Some(to)) = (was, s.rpad) {
            self.motion.0 += (to.0 - from.0) / 2.0 * TRACKPAD;
            self.motion.1 -= (to.1 - from.1) / 2.0 * TRACKPAD;
        }

        let live = s.buttons & !self.stale;
        let held = |b: Button| live & b.bit() != 0;
        for (b, key) in [(Button::Home, KEY_HOME), (Button::Quick, KEY_QUICK)] {
            if held(b) {
                out.keys.insert(key);
            }
        }
        // Nothing below may see these, nor a Menu that has just swapped the modes.
        if self.mode == Mode::Desktop && self.menu_button(held(Button::Menu), dt) {
            self.swapped = !self.swapped;
            self.stale = s.buttons;
            self.menu = None;
        }

        if self.as_pad() {
            self.pad(s, a, gyro, dt, &mut out);
        } else {
            self.desktop(s, dt, &mut out);
        }
        out.motion = whole(&mut self.motion);
        out.wheel = whole(&mut self.wheel);
        out
    }

    /// On the desktop a tap of Menu opens the launcher, and a long press
    /// swaps mouse and gamepad: that is `true`.
    fn menu_button(&mut self, down: bool, dt: f32) -> bool {
        match (&mut self.menu, down) {
            (None, true) => self.menu = Some(0.0),
            (Some(t), true) => {
                *t += dt;
                return *t >= HOLD;
            }
            (Some(_), false) => {
                self.menu = None;
                if !self.as_pad() {
                    self.launcher = TAP;
                }
            }
            (None, false) => {}
        }
        false
    }

    fn pad(&mut self, s: &State, a: &Active, gyro: [f32; 3], dt: f32, out: &mut Out) {
        (out.left, out.right, out.lt, out.rt) = (s.left, s.right, s.lt, s.rt);
        for &b in Button::ALL.iter().filter(|b| b.remappable() && s.buttons & !self.stale & b.bit() != 0) {
            match a.target(b) {
                Target::None => {}
                Target::Pad(Button::Lt) => out.lt = 1.0,
                Target::Pad(Button::Rt) => out.rt = 1.0,
                Target::Pad(t) => out.buttons |= t.bit(),
                Target::Key(k) => {
                    out.keys.insert(k);
                }
            }
        }
        if !self.gyro_on(s, a) {
            return;
        }
        // Turning left is positive about the axis that points up, and tipping
        // the top towards you about the one that points right: both go the
        // other way on the screen.
        let sign = |invert: bool| if invert { a.gyro.sensitivity } else { -a.gyro.sensitivity };
        let turn = (gyro[1] * sign(a.gyro.invert_x), gyro[0] * sign(a.gyro.invert_y));
        match a.gyro.mode {
            GyroAs::Mouse => {
                self.motion.0 += turn.0 * dt * GYRO_MOUSE;
                self.motion.1 += turn.1 * dt * GYRO_MOUSE;
            }
            GyroAs::Stick => {
                out.right.0 = (out.right.0 + turn.0 / GYRO_STICK).clamp(-1.0, 1.0);
                out.right.1 = (out.right.1 + turn.1 / GYRO_STICK).clamp(-1.0, 1.0);
            }
            GyroAs::Off => {}
        }
    }

    fn desktop(&mut self, s: &State, dt: f32, out: &mut Out) {
        let (x, y) = curve(s.right);
        self.motion.0 += x * POINTER * dt;
        self.motion.1 += y * POINTER * dt;
        let (x, y) = curve(s.left);
        self.wheel.0 += x * SCROLL * 120.0 * dt;
        self.wheel.1 -= y * SCROLL * 120.0 * dt;
        use Button::*;
        let keys = [
            (Rt, 0x110), (RPad, 0x110), (Lt, 0x111), (LPad, 0x111), (Rs, 0x112),
            (Up, 103), (Down, 108), (Left, 105), (Right, 106),
            // Enter, Escape, Backspace, Space, Tab, Page Up, Page Down
            (A, 28), (B, 1), (X, 14), (Y, 57), (View, 15), (Lb, 104), (Rb, 109),
        ];
        for (b, key) in keys {
            if s.buttons & !self.stale & b.bit() != 0 {
                out.keys.insert(key);
            }
        }
        if self.launcher > 0.0 {
            self.launcher -= dt;
            out.keys.extend([KEY_SUPER, KEY_SPACE]);
        }
    }
}
