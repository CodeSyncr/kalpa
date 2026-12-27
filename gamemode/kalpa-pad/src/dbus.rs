//! `in.kalpa.Controller1` on the system bus. Who may call it is the bus
//! policy's business (in.kalpa.Controller1.conf: the `power` group).

use crate::{engine::Mode, settings::Target, shared::Shared};
use std::sync::{Arc, Mutex, MutexGuard};
use zbus::{fdo, interface};

pub const NAME: &str = "in.kalpa.Controller1";
pub const PATH: &str = "/in/kalpa/Controller1";

pub struct Api(pub Arc<Mutex<Shared>>);

impl Api {
    fn it(&self) -> MutexGuard<'_, Shared> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
}

fn reply(r: Result<(), String>) -> fdo::Result<()> {
    r.map_err(fdo::Error::Failed)
}

#[interface(name = "in.kalpa.Controller1")]
impl Api {
    /// steam-deck, rog-ally, legion-go or other
    #[zbus(property(emits_changed_signal = "const"))]
    fn model(&self) -> String {
        self.it().model.name().into()
    }

    #[zbus(property(emits_changed_signal = "false"))]
    fn connected(&self) -> bool {
        self.it().connected
    }

    #[zbus(property(emits_changed_signal = "false"))]
    fn mode(&self) -> String {
        if self.it().mode == Mode::Game { "game" } else { "desktop" }.into()
    }

    /// The buttons this device has beyond an Xbox pad's, and what each does
    #[zbus(property(emits_changed_signal = "false"))]
    fn extra_buttons(&self) -> Vec<(String, String)> {
        let it = self.it();
        let active = it.active();
        it.extra_buttons().iter().map(|b| (b.name().into(), active.target(*b).name().into())).collect()
    }

    /// The buttons that do something other than usual
    #[zbus(property(emits_changed_signal = "false"))]
    fn changed_buttons(&self) -> Vec<(String, String)> {
        let usual = |b, t: Target| crate::settings::Active::default().target(b) == t;
        self.it().active().buttons.iter().filter(|(b, t)| !usual(**b, **t)).map(|(b, t)| (b.name().into(), t.name().into())).collect()
    }

    /// As SetGyro takes it
    #[zbus(property(emits_changed_signal = "false"))]
    fn gyro(&self) -> (String, String, f64, bool, bool) {
        let g = self.it().active().gyro;
        (g.mode.name().into(), g.hold.map_or("", |b| b.name()).into(), g.sensitivity.into(), g.invert_x, g.invert_y)
    }

    #[zbus(property(emits_changed_signal = "false"))]
    fn game(&self) -> String {
        self.it().game.clone()
    }

    #[zbus(property(emits_changed_signal = "false"))]
    fn own_profile(&self) -> bool {
        let it = self.it();
        it.settings.games.contains_key(&it.game)
    }

    /// All of the above that the Quick Access overlay shows, as JSON
    fn everything(&self) -> String {
        serde_json::to_string(&self.it().everything()).unwrap_or_default()
    }

    /// A screen of Kalpa's that the pad steers is open: every button does its
    /// usual job. It ends by itself after three seconds; say it again before.
    fn menu(&self, open: bool) {
        self.it().menu(open);
    }

    /// "game" or "desktop": kalpa-compositor calls this when it switches.
    fn set_mode(&self, mode: &str) -> fdo::Result<()> {
        reply(self.it().set_mode(mode))
    }

    fn set_game(&self, id: &str) -> fdo::Result<()> {
        reply(self.it().set_game(id))
    }

    fn use_own_profile(&self, on: bool) -> fdo::Result<()> {
        reply(self.it().own_profile(on))
    }

    /// `target`: a pad's button ("a", "l4", …), a key ("key-e", "mouse-left", …) or "none"
    fn set_button(&self, button: &str, target: &str) -> fdo::Result<()> {
        reply(self.it().set_button(button, target))
    }

    fn reset_buttons(&self) -> fdo::Result<()> {
        reply(self.it().reset_buttons())
    }

    /// `mode`: off, mouse or stick; `hold`: the button to hold for it, "" for always
    fn set_gyro(&self, mode: &str, hold: &str, sensitivity: f64, invert_x: bool, invert_y: bool) -> fdo::Result<()> {
        reply(self.it().set_gyro(mode, hold, sensitivity, invert_x, invert_y))
    }
}
