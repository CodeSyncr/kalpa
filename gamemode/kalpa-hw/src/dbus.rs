//! `in.kalpa.Hardware1` on the system bus. Who may call the methods is the
//! bus policy's business (in.kalpa.Hardware1.conf: the `power` group).

use crate::{fan::Point, hw::Hw, intents, power};
use std::sync::{Arc, Mutex, MutexGuard};
use zbus::{fdo, interface};

pub const NAME: &str = "in.kalpa.Hardware1";
pub const PATH: &str = "/in/kalpa/Hardware1";

pub struct Api(pub Arc<Mutex<Hw>>);

impl Api {
    fn hw(&self) -> MutexGuard<'_, Hw> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
}

fn reply(r: Result<(), String>) -> fdo::Result<()> {
    r.map_err(fdo::Error::Failed)
}

/// What was set but failed to apply.
fn all(errors: Vec<String>) -> fdo::Result<()> {
    if errors.is_empty() { Ok(()) } else { Err(fdo::Error::Failed(errors.join("; "))) }
}

#[interface(name = "in.kalpa.Hardware1")]
impl Api {
    /// steam-deck, rog-ally, legion-go or other
    #[zbus(property(emits_changed_signal = "const"))]
    fn model(&self) -> String {
        self.hw().model.name().into()
    }

    /// Of tdp, fan_curve, charge_limit, epp, rgb, brightness: what this device can do.
    #[zbus(property(emits_changed_signal = "false"))]
    fn capabilities(&self) -> Vec<String> {
        self.hw().capabilities().into_iter().map(String::from).collect()
    }

    /// The power limit in watts; 0 if there is none.
    #[zbus(property(emits_changed_signal = "false"))]
    fn tdp(&self) -> u32 {
        let hw = self.hw();
        power::get(&hw.sys, hw.model).unwrap_or(0)
    }

    /// (lowest, highest) watts. Changes with the charger.
    #[zbus(property(emits_changed_signal = "false"))]
    fn tdp_range(&self) -> (u32, u32) {
        let hw = self.hw();
        power::range(&hw.sys, hw.model).unwrap_or((0, 0))
    }

    /// Frames per second for the running game; 0 is no limit.
    #[zbus(property(emits_changed_signal = "false"))]
    fn fps_limit(&self) -> u32 {
        let hw = self.hw();
        hw.settings.effective(&hw.game).fps.unwrap_or(0)
    }

    #[zbus(property(emits_changed_signal = "false"))]
    fn game(&self) -> String {
        self.hw().game.clone()
    }

    /// Whether the running game has a profile of its own.
    #[zbus(property(emits_changed_signal = "false"))]
    fn own_profile(&self) -> bool {
        let hw = self.hw();
        hw.settings.games.contains_key(&hw.game)
    }

    fn set_tdp_limit(&self, watts: u32) -> fdo::Result<()> {
        reply(self.hw().set_tdp(watts))
    }

    /// Remember a frame limit. The caller tells the compositor.
    fn set_frame_limit(&self, fps: u32) -> fdo::Result<()> {
        reply(self.hw().set_fps(fps))
    }

    /// Remember a refresh rate; 0 suits the frame limit. As above.
    fn set_refresh_rate(&self, hz: u32) -> fdo::Result<()> {
        reply(self.hw().set_refresh(hz))
    }

    /// Remember how many lines the game draws; 0 is the screen's. As above.
    fn set_resolution(&self, lines: u32) -> fdo::Result<()> {
        reply(self.hw().set_height(lines))
    }

    /// Remember how a smaller picture fills the screen: smooth, sharp, pixel. As above.
    fn set_upscaling(&self, filter: &str) -> fdo::Result<()> {
        reply(self.hw().set_filter(filter))
    }

    /// Remember whether games may use HDR. As above.
    fn set_hdr(&self, on: bool) -> fdo::Result<()> {
        reply(self.hw().set_hdr(on))
    }

    /// 8 points of (°C, percent); none gives the fans back to the firmware.
    fn set_fan_curve(&self, points: Vec<(u8, u8)>) -> fdo::Result<()> {
        reply(self.hw().set_fan(points.into_iter().map(|(temp, percent)| Point { temp, percent }).collect()))
    }

    fn set_charge_limit(&self, percent: u8) -> fdo::Result<()> {
        reply(self.hw().set_charge_limit(percent))
    }

    fn set_energy_preference(&self, epp: &str) -> fdo::Result<()> {
        reply(self.hw().set_epp(epp))
    }

    fn set_lights(&self, red: u8, green: u8, blue: u8, percent: u8) -> fdo::Result<()> {
        reply(self.hw().set_rgb([red, green, blue, percent]))
    }

    fn set_game(&self, id: &str) -> fdo::Result<()> {
        all(self.hw().set_game(id))
    }

    fn use_own_profile(&self, on: bool) -> fdo::Result<()> {
        reply(self.hw().own_profile(on))
    }

    /// The built-in screen, 1 to 100%
    fn set_brightness(&self, percent: u8) -> fdo::Result<()> {
        reply(self.hw().set_brightness(percent))
    }

    /// All of the above and the readings, as JSON: for the Quick Access overlay.
    fn everything(&self) -> String {
        serde_json::to_string(&self.hw().everything()).unwrap_or_default()
    }

    /// Battery, power, temperature and fan, as JSON.
    fn telemetry(&self) -> String {
        serde_json::to_string(&self.hw().telemetry()).unwrap_or_default()
    }

    /// An intent (CLAUDE.md §6.3) and its parameters as JSON.
    fn invoke_intent(&self, name: &str, params: &str) -> fdo::Result<()> {
        reply(intents::invoke(&mut self.hw(), name, params))
    }
}
