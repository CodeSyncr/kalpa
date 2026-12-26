//! What the player chose: one default, and per game only what differs.

use crate::fan::Point;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, path::Path};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Profile {
    /// Watts
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tdp: Option<u32>,
    /// Frames per second; 0 is no limit. The compositor applies it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fps: Option<u32>,
    /// Hz; 0 is to suit the frame limit. This and the three below are the
    /// compositor's to apply, as the frame limit is.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub refresh: Option<u32>,
    /// Lines the game draws; 0 is the screen's.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
    /// smooth, sharp or pixel
    #[serde(skip_serializing_if = "Option::is_none")]
    pub filter: Option<String>,
    /// For games that have it, on screens that do; on if not set.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hdr: Option<bool>,
    /// The CPU's energy_performance_preference
    #[serde(skip_serializing_if = "Option::is_none")]
    pub epp: Option<String>,
    /// Empty: the firmware's own curve.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fan: Option<Vec<Point>>,
}

impl Profile {
    /// These settings, with `base` for those not set.
    fn over(&self, base: &Profile) -> Profile {
        Profile {
            tdp: self.tdp.or(base.tdp),
            fps: self.fps.or(base.fps),
            refresh: self.refresh.or(base.refresh),
            height: self.height.or(base.height),
            filter: self.filter.clone().or_else(|| base.filter.clone()),
            hdr: self.hdr.or(base.hdr),
            epp: self.epp.clone().or_else(|| base.epp.clone()),
            fan: self.fan.clone().or_else(|| base.fan.clone()),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Stop charging at this percentage.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub charge_limit: Option<u8>,
    /// Red, green, blue, and brightness in percent.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rgb: Option<[u8; 4]>,
    pub default: Profile,
    /// By the library's game id ("steam:620").
    pub games: BTreeMap<String, Profile>,
}

impl Settings {
    pub fn load(path: &Path) -> Settings {
        let Ok(text) = std::fs::read_to_string(path) else { return Settings::default() };
        toml::from_str(&text).unwrap_or_else(|e| {
            eprintln!("kalpa-hw: {}: {e}; using defaults", path.display());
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

    pub fn effective(&self, game: &str) -> Profile {
        self.games.get(game).map_or_else(|| self.default.clone(), |g| g.over(&self.default))
    }

    /// Where a change goes while `game` runs: its own profile if it has one.
    pub fn target(&mut self, game: &str) -> &mut Profile {
        if self.games.contains_key(game) { self.games.get_mut(game).unwrap() } else { &mut self.default }
    }
}
