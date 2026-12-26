//! The controls of a handheld, whichever one it is, and how each device
//! reports them. Codes and report layouts are the kernel drivers' (7.3.5:
//! hid-steam, xpad, hid-asus) except where a comment says otherwise.

use serde::{Deserialize, Serialize};

macro_rules! buttons {
    ($($id:ident $name:literal),* $(,)?) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
        #[repr(u8)]
        pub enum Button { $($id),* }
        impl Button {
            pub const ALL: &[Button] = &[$(Button::$id),*];
            pub fn name(self) -> &'static str { match self { $(Button::$id => $name),* } }
        }
    };
}

buttons! {
    A "a", B "b", X "x", Y "y", Lb "lb", Rb "rb", Lt "lt", Rt "rt",
    View "view", Menu "menu", Ls "ls", Rs "rs",
    Up "up", Down "down", Left "left", Right "right",
    // Back buttons, upper then lower. R6 is the Legion Go's third on the right.
    L4 "l4", R4 "r4", L5 "l5", R5 "r5", R6 "r6",
    // Pressing the Deck's trackpads
    LPad "lpad", RPad "rpad",
    // The Xbox button. Only a remap presses it: the device's own opens the library.
    Guide "guide",
    // Kalpa's: the library, and the Quick Access overlay
    Home "home", Quick "quick",
}

impl Button {
    pub fn parse(s: &str) -> Option<Button> {
        Button::ALL.iter().copied().find(|b| b.name() == s)
    }

    pub fn bit(self) -> u32 {
        1 << self as u8
    }

    /// Buttons the player may give another job.
    pub fn remappable(self) -> bool {
        !matches!(self, Button::Lt | Button::Rt | Button::Guide | Button::Home | Button::Quick)
    }
}

impl TryFrom<String> for Button {
    type Error = String;
    fn try_from(s: String) -> Result<Self, String> {
        Button::parse(&s).ok_or_else(|| format!("no button {s:?}"))
    }
}

impl From<Button> for String {
    fn from(b: Button) -> String {
        b.name().into()
    }
}

impl Serialize for Button {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(self.name())
    }
}

impl<'de> Deserialize<'de> for Button {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        String::deserialize(d)?.try_into().map_err(serde::de::Error::custom)
    }
}

/// Everything held or turned right now.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    /// Button::bit
    pub buttons: u32,
    /// -1 to 1; right and down are positive, as evdev has it.
    pub left: (f32, f32),
    pub right: (f32, f32),
    /// 0 to 1
    pub lt: f32,
    pub rt: f32,
    /// A finger on the Deck's right trackpad: -1 to 1, right and up positive.
    pub rpad: Option<(f32, f32)>,
    /// Degrees per second about the axes that point right, up and at the player.
    pub gyro: [f32; 3],
}

impl State {
    pub fn set(&mut self, b: Button, down: bool) {
        if down { self.buttons |= b.bit() } else { self.buttons &= !b.bit() }
    }

    pub fn held(&self, b: Button) -> bool {
        self.buttons & b.bit() != 0
    }
}

/// How one input device reports its controls.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layout {
    /// The xpad driver: the Ally's and the Legion Go's pads
    Xbox,
    /// The Ally X's pad, which has no driver of its own: HID buttons 1 to 11 in order
    AllyX,
    /// The Ally's extra buttons, which are keys on a keyboard
    AllyKeys,
    Deck,
    DeckMotion,
}

impl Layout {
    pub fn is_pad(self) -> bool {
        matches!(self, Layout::Xbox | Layout::AllyX | Layout::Deck)
    }
}

pub const EV_KEY: u16 = 1;
pub const EV_ABS: u16 = 3;

pub const BTN_SOUTH: u16 = 0x130;
pub const KEY_PROG1: u16 = 148;
pub const KEY_F14: u16 = 184;
pub const KEY_F15: u16 = 185;
pub const KEY_F16: u16 = 186;
pub const KEY_F17: u16 = 187;
pub const KEY_F18: u16 = 188;

pub mod abs {
    pub const X: u16 = 0;
    pub const Y: u16 = 1;
    pub const Z: u16 = 2;
    pub const RX: u16 = 3;
    pub const RY: u16 = 4;
    pub const RZ: u16 = 5;
    pub const HAT0X: u16 = 0x10;
    pub const HAT0Y: u16 = 0x11;
    pub const HAT1X: u16 = 0x12;
    pub const HAT1Y: u16 = 0x13;
    pub const HAT2X: u16 = 0x14;
    pub const HAT2Y: u16 = 0x15;
}

/// hid-steam: STEAM_GYRO_RES_PER_DPS
const DECK_GYRO_PER_DPS: f32 = 16.0;

fn button(layout: Layout, code: u16) -> Option<Button> {
    use Button::*;
    Some(match (layout, code) {
        (Layout::Xbox | Layout::Deck, _) => match code {
            0x130 => A,
            0x131 => B,
            0x133 => X,
            0x134 => Y,
            0x136 => Lb,
            0x137 => Rb,
            0x13a => View,
            0x13b => Menu,
            0x13c => Home,
            0x13d => Ls,
            0x13e => Rs,
            _ if layout == Layout::Xbox => return None,
            0x121 => LPad,
            0x122 => RPad,
            0x126 => Quick,
            0x220 => Up,
            0x221 => Down,
            0x222 => Left,
            0x223 => Right,
            0x224 => L4,
            0x225 => R4,
            0x226 => L5,
            0x227 => R5,
            _ => return None,
        },
        (Layout::AllyX, _) => match code {
            0x130 => A,
            0x131 => B,
            0x132 => X,
            0x133 => Y,
            0x134 => Lb,
            0x135 => Rb,
            0x136 => View,
            0x137 => Menu,
            0x138 => Ls,
            0x139 => Rs,
            0x13a => Home,
            _ => return None,
        },
        (Layout::AllyKeys, _) => match code {
            // Armoury Crate and Command Center
            KEY_PROG1 => Quick,
            KEY_F16 => Home,
            // What ally_setup() gives the back buttons
            KEY_F14 => L4,
            KEY_F15 => R4,
            _ => return None,
        },
        (Layout::DeckMotion, _) => return None,
    })
}

/// What a device's event did.
#[derive(Debug, PartialEq, Eq)]
pub enum Did {
    Changed,
    Nothing,
    /// A key we have no use for, which must still reach the desktop.
    Pass(u16, bool),
}

impl State {
    /// Take one evdev event; `range` is the axis's (min, max).
    pub fn event(&mut self, layout: Layout, kind: u16, code: u16, value: i32, range: (i32, i32)) -> Did {
        match kind {
            // 2 is the keyboard repeating itself.
            EV_KEY if value == 2 => return Did::Nothing,
            EV_KEY => match button(layout, code) {
                Some(b) => self.set(b, value != 0),
                // Long presses of Armoury Crate: neither wanted nor to be passed on.
                None if layout == Layout::AllyKeys && !matches!(code, KEY_F17 | KEY_F18) => return Did::Pass(code, value != 0),
                None => return Did::Nothing,
            },
            EV_ABS => return self.axis(layout, code, value, range),
            _ => return Did::Nothing,
        }
        Did::Changed
    }

    fn axis(&mut self, layout: Layout, code: u16, value: i32, (min, max): (i32, i32)) -> Did {
        let part = (value.clamp(min, max) as f32 - min as f32) / (max as f32 - min as f32).max(1.0);
        let stick = part * 2.0 - 1.0;
        match (layout, code) {
            (Layout::DeckMotion, abs::RX..=abs::RZ) => self.gyro[(code - abs::RX) as usize] = value as f32 / DECK_GYRO_PER_DPS,
            (Layout::DeckMotion | Layout::AllyKeys, _) => return Did::Nothing,
            (_, abs::X) => self.left.0 = stick,
            (_, abs::Y) => self.left.1 = stick,
            (_, abs::RX) => self.right.0 = stick,
            (_, abs::RY) => self.right.1 = stick,
            (Layout::Xbox | Layout::AllyX, abs::Z) | (Layout::Deck, abs::HAT2Y) => {
                self.lt = part;
                self.set(Button::Lt, part > 0.5);
            }
            (Layout::Xbox | Layout::AllyX, abs::RZ) | (Layout::Deck, abs::HAT2X) => {
                self.rt = part;
                self.set(Button::Rt, part > 0.5);
            }
            (Layout::Xbox | Layout::AllyX, abs::HAT0X) => {
                self.set(Button::Left, value < 0);
                self.set(Button::Right, value > 0);
            }
            (Layout::Xbox | Layout::AllyX, abs::HAT0Y) => {
                self.set(Button::Up, value < 0);
                self.set(Button::Down, value > 0);
            }
            // The driver reports 0, 0 when no finger is there.
            (Layout::Deck, abs::HAT1X | abs::HAT1Y) => {
                let (mut x, mut y) = self.rpad.unwrap_or_default();
                if code == abs::HAT1X { x = value as f32 / 32767.0 } else { y = value as f32 / 32767.0 }
                self.rpad = (x != 0.0 || y != 0.0).then_some((x, y));
            }
            _ => return Did::Nothing,
        }
        Did::Changed
    }

    /// The Legion Go's own report, on hidraw: the buttons its Xbox pad leaves
    /// out, and the right controller's gyro. No kernel driver decodes it; the
    /// layout is what InputPlumber and Handheld Daemon both document.
    pub fn legion_report(&mut self, r: &[u8]) -> bool {
        if r.len() < 60 || r[0] != 0x04 || r[2] != 0x74 {
            return false;
        }
        use Button::*;
        for (byte, bit, b) in [(18, 0x80, Home), (18, 0x40, Quick), (20, 0x80, L4), (20, 0x40, L5), (20, 0x20, R4), (20, 0x04, R5), (20, 0x08, R6)] {
            self.set(b, r[byte] & bit != 0);
        }
        // ±2000 degrees per second in 16 bits
        let rate = |i: usize| i16::from_be_bytes([r[i], r[i + 1]]) as f32 * 2000.0 / 32768.0;
        self.gyro = [-rate(56), -rate(58), rate(54)];
        true
    }
}
