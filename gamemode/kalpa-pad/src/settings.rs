//! What the player chose: one default layout, and per game only what differs.

use crate::pad::Button;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, path::Path};

/// What a button does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    None,
    Pad(Button),
    /// A key, or a mouse button, by its evdev code
    Key(u16),
}

/// Mouse buttons, and the keys games bind most.
const KEYS: &[(&str, u16)] = &[
    ("mouse-left", 0x110), ("mouse-right", 0x111), ("mouse-middle", 0x112),
    ("esc", 1), ("tab", 15), ("enter", 28), ("space", 57), ("backspace", 14),
    ("ctrl", 29), ("shift", 42), ("alt", 56), ("super", 125),
    ("key-up", 103), ("key-down", 108), ("key-left", 105), ("key-right", 106),
    ("page-up", 104), ("page-down", 109), ("home-key", 102), ("end", 107), ("insert", 110), ("delete", 111),
    ("f1", 59), ("f2", 60), ("f3", 61), ("f4", 62), ("f5", 63), ("f6", 64), ("f7", 65), ("f8", 66), ("f9", 67), ("f10", 68),
    ("f11", 87), ("f12", 88),
    ("key-1", 2), ("key-2", 3), ("key-3", 4), ("key-4", 5), ("key-5", 6), ("key-6", 7), ("key-7", 8), ("key-8", 9), ("key-9", 10), ("key-0", 11),
    ("key-q", 16), ("key-w", 17), ("key-e", 18), ("key-r", 19), ("key-t", 20), ("key-y", 21), ("key-u", 22), ("key-i", 23), ("key-o", 24), ("key-p", 25),
    ("key-a", 30), ("key-s", 31), ("key-d", 32), ("key-f", 33), ("key-g", 34), ("key-h", 35), ("key-j", 36), ("key-k", 37), ("key-l", 38),
    ("key-z", 44), ("key-x", 45), ("key-c", 46), ("key-v", 47), ("key-b", 48), ("key-n", 49), ("key-m", 50),
];

impl Target {
    pub fn parse(s: &str) -> Result<Target, String> {
        if s == "none" {
            return Ok(Target::None);
        }
        if let Some(b) = Button::parse(s).filter(|b| !matches!(b, Button::LPad | Button::RPad | Button::Home | Button::Quick | Button::R6)) {
            return Ok(Target::Pad(b));
        }
        KEYS.iter().find(|(n, _)| *n == s).map(|(_, c)| Target::Key(*c)).ok_or_else(|| format!("a button can't be {s:?}"))
    }

    pub fn name(self) -> &'static str {
        match self {
            Target::None => "none",
            Target::Pad(b) => b.name(),
            Target::Key(c) => KEYS.iter().find(|(_, k)| *k == c).map_or("none", |(n, _)| n),
        }
    }

    pub fn all_keys() -> impl Iterator<Item = u16> {
        KEYS.iter().map(|(_, c)| *c)
    }
}

impl Serialize for Target {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(self.name())
    }
}

impl<'de> Deserialize<'de> for Target {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Target::parse(&String::deserialize(d)?).map_err(serde::de::Error::custom)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum GyroAs {
    #[default]
    Off,
    Mouse,
    Stick,
}

impl GyroAs {
    pub fn parse(s: &str) -> Result<GyroAs, String> {
        Ok(match s {
            "off" => GyroAs::Off,
            "mouse" => GyroAs::Mouse,
            "stick" => GyroAs::Stick,
            _ => return Err(format!("the gyro is off, mouse or stick, not {s:?}")),
        })
    }

    pub fn name(self) -> &'static str {
        match self {
            GyroAs::Off => "off",
            GyroAs::Mouse => "mouse",
            GyroAs::Stick => "stick",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Gyro {
    #[serde(rename = "as")]
    pub mode: GyroAs,
    /// Only while this is held; None is always.
    #[serde(with = "hold")]
    pub hold: Option<Button>,
    /// 1 is the usual, 0.1 to 10
    pub sensitivity: f32,
    pub invert_x: bool,
    pub invert_y: bool,
}

/// A button's name, or "always": left out, it would be read back as the default.
mod hold {
    use super::Button;
    use serde::{Deserialize, Deserializer, Serializer, de::Error};

    pub fn serialize<S: Serializer>(b: &Option<Button>, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(b.map_or("always", Button::name))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Button>, D::Error> {
        match String::deserialize(d)?.as_str() {
            "always" => Ok(None),
            b => Button::parse(b).map(Some).ok_or_else(|| Error::custom(format!("no button {b:?}"))),
        }
    }
}

impl Default for Gyro {
    fn default() -> Self {
        Gyro { mode: GyroAs::Off, hold: Some(Button::Lt), sensitivity: 1.0, invert_x: false, invert_y: false }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Profile {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gyro: Option<Gyro>,
    /// Only the buttons that do something other than usual
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub buttons: BTreeMap<Button, Target>,
}

/// The settings in force.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Active {
    /// Kalpa's own screen is in front, not a game.
    pub menu: bool,
    pub gyro: Gyro,
    pub buttons: BTreeMap<Button, Target>,
}

impl Active {
    pub fn target(&self, b: Button) -> Target {
        self.buttons.get(&b).copied().unwrap_or(match b {
            Button::RPad => Target::Key(0x110),
            Button::LPad | Button::R6 => Target::None,
            _ => Target::Pad(b),
        })
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub default: Profile,
    /// By the library's game id ("steam:620"), as kalpa-hw has them
    pub games: BTreeMap<String, Profile>,
}

impl Settings {
    pub fn load(path: &Path) -> Settings {
        let Ok(text) = std::fs::read_to_string(path) else { return Settings::default() };
        toml::from_str(&text).unwrap_or_else(|e| {
            eprintln!("kalpa-pad: {}: {e}; using defaults", path.display());
            // Keep the file for a person to look at: the next save replaces it.
            let _ = std::fs::rename(path, path.with_extension("toml.bad"));
            Settings::default()
        })
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        let text = toml::to_string(self).map_err(|e| e.to_string())?;
        let tmp = path.with_extension("toml.new");
        std::fs::write(&tmp, text).and_then(|()| std::fs::rename(&tmp, path)).map_err(|e| format!("{}: {e}", path.display()))
    }

    pub fn active(&self, game: &str) -> Active {
        let own = self.games.get(game);
        let mut buttons = self.default.buttons.clone();
        buttons.extend(own.iter().flat_map(|p| p.buttons.iter().map(|(b, t)| (*b, *t))));
        Active { menu: false, gyro: own.and_then(|p| p.gyro.clone()).or_else(|| self.default.gyro.clone()).unwrap_or_default(), buttons }
    }

    /// Where a change goes while `game` runs: its own profile if it has one.
    pub fn target(&mut self, game: &str) -> &mut Profile {
        if self.games.contains_key(game) { self.games.get_mut(game).unwrap() } else { &mut self.default }
    }
}
