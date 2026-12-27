//! What the D-Bus side and the device side both hold.

use crate::{
    client::Everything,
    engine::Mode,
    find::Model,
    pad::Button,
    settings::{Active, Gyro, GyroAs, Settings, Target},
};
use std::{
    path::PathBuf,
    time::{Duration, Instant},
};

/// `Menu` holds this long.
const MENU: Duration = Duration::from_secs(3);

pub struct Shared {
    pub model: Model,
    pub mode: Mode,
    pub game: String,
    pub settings: Settings,
    pub path: PathBuf,
    /// The built-in pad is there and in our hands.
    pub connected: bool,
    /// One of Kalpa's screens is over the game until then.
    pub menu: Option<Instant>,
}

impl Shared {
    /// The player's settings for what is in front
    pub fn active(&self) -> Active {
        self.settings.active(&self.game)
    }

    /// The settings in force. The library and the overlay are steered with the
    /// pad: a player who made A something else must still get around in them.
    pub fn in_force(&self) -> Active {
        let library = self.mode == Mode::Game && self.game.is_empty();
        if library || self.menu.is_some_and(|t| Instant::now() < t) { Active { menu: true, ..Active::default() } } else { self.active() }
    }

    pub fn menu(&mut self, open: bool) {
        self.menu = open.then(|| Instant::now() + MENU);
    }

    pub fn everything(&self) -> Everything {
        let active = self.active();
        Everything {
            model: self.model.name(),
            connected: self.connected,
            own_profile: self.settings.games.contains_key(&self.game),
            game: self.game.clone(),
            extra: self.extra_buttons(),
            // The declaration has an Xbox pad's first, then the back's.
            buttons: Button::ALL.iter().filter(|b| b.remappable() && (**b < Button::L4 || self.extra_buttons().contains(b))).map(|b| (*b, active.target(*b))).collect(),
            gyro: active.gyro,
        }
    }

    /// The remappable buttons this device has beyond an Xbox pad's.
    pub fn extra_buttons(&self) -> &'static [Button] {
        use Button::*;
        match self.model {
            Model::SteamDeck => &[L4, R4, L5, R5, LPad, RPad],
            Model::RogAlly => &[L4, R4],
            Model::LegionGo => &[L4, R4, L5, R5, R6],
            Model::Other => &[],
        }
    }

    /// Change the settings and save them; what isn't saved isn't kept.
    fn change(&mut self, f: impl FnOnce(&mut Settings, &str)) -> Result<(), String> {
        let mut new = self.settings.clone();
        f(&mut new, &self.game);
        new.save(&self.path)?;
        self.settings = new;
        Ok(())
    }

    pub fn set_mode(&mut self, mode: &str) -> Result<(), String> {
        self.mode = match mode {
            "game" => Mode::Game,
            "desktop" => Mode::Desktop,
            _ => return Err(format!("the mode is game or desktop, not {mode:?}")),
        };
        Ok(())
    }

    /// "" is no game.
    pub fn set_game(&mut self, id: &str) -> Result<(), String> {
        if id.len() > 256 || id.chars().any(char::is_control) {
            return Err("not a game id".into());
        }
        self.game = id.into();
        Ok(())
    }

    pub fn own_profile(&mut self, on: bool) -> Result<(), String> {
        if self.game.is_empty() {
            return Err("no game is running".into());
        }
        self.change(|s, game| {
            if on {
                s.games.entry(game.into()).or_default();
            } else {
                s.games.remove(game);
            }
        })
    }

    pub fn set_button(&mut self, button: &str, target: &str) -> Result<(), String> {
        let b = Button::parse(button).filter(|b| b.remappable()).ok_or_else(|| format!("{button:?} can't be changed"))?;
        // Kept even if it is the usual: a game's profile may undo the default's.
        let t = Target::parse(target)?;
        self.change(|s, game| {
            s.target(game).buttons.insert(b, t);
        })
    }

    pub fn reset_buttons(&mut self) -> Result<(), String> {
        self.change(|s, game| s.target(game).buttons.clear())
    }

    /// `hold` is a button, or "" for always.
    pub fn set_gyro(&mut self, mode: &str, hold: &str, sensitivity: f64, invert_x: bool, invert_y: bool) -> Result<(), String> {
        let mode = GyroAs::parse(mode)?;
        let hold = match hold {
            "" => None,
            h => Some(Button::parse(h).filter(|b| !matches!(b, Button::Guide | Button::Home | Button::Quick)).ok_or_else(|| format!("no button {h:?}"))?),
        };
        if !(0.1..=10.0).contains(&sensitivity) {
            return Err(format!("the sensitivity is 0.1 to 10, not {sensitivity}"));
        }
        let gyro = Gyro { mode, hold, sensitivity: sensitivity as f32, invert_x, invert_y };
        self.change(|s, game| s.target(game).gyro = Some(gyro))
    }
}
