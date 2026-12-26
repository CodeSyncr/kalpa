//! The device and the player's settings together: change one, apply it, keep it.

use crate::{
    device::Model,
    fan::{self, Point},
    power,
    profile::{Profile, Settings},
    sysfs::{Sysfs, read, read_num, write},
};
use serde::Serialize;
use std::path::{Path, PathBuf};

pub struct Hw {
    pub sys: Sysfs,
    pub model: Model,
    pub settings: Settings,
    pub game: String,
    file: PathBuf,
    /// Charger in, and how many times the machine has slept: a change in
    /// either means the firmware may have reset what we set.
    seen: (bool, i64),
}

/// What the Quick Access overlay shows. Absent readings are null.
#[derive(Debug, Default, PartialEq, Serialize)]
pub struct Telemetry {
    pub on_ac: bool,
    pub battery_percent: Option<i64>,
    /// Out of the battery (or into it, while charging)
    pub battery_watts: Option<f64>,
    pub apu_watts: Option<f64>,
    pub apu_celsius: Option<f64>,
    pub fan_rpm: Option<i64>,
    /// Until the battery is empty, at the rate of this moment
    pub battery_minutes: Option<i64>,
}

/// Everything the overlay shows, in one go.
#[derive(Debug, Serialize)]
pub struct Everything {
    pub model: &'static str,
    pub capabilities: Vec<&'static str>,
    pub tdp: Option<u32>,
    pub tdp_range: Option<(u32, u32)>,
    pub brightness: Option<u8>,
    pub fps: u32,
    pub refresh: u32,
    pub height: u32,
    pub filter: String,
    pub hdr: bool,
    pub game: String,
    pub own_profile: bool,
    #[serde(flatten)]
    pub now: Telemetry,
}

impl Hw {
    pub fn new(root: impl Into<PathBuf>, file: impl Into<PathBuf>) -> Hw {
        let sys = Sysfs::new(root);
        let file = file.into();
        let mut hw = Hw { model: Model::detect(&sys), sys, settings: Settings::load(&file), game: String::new(), file, seen: (false, 0) };
        hw.seen = hw.now();
        hw
    }

    pub fn capabilities(&self) -> Vec<&'static str> {
        let has = [
            ("tdp", power::range(&self.sys, self.model).is_some()),
            ("fan_curve", fan::supported(&self.sys, self.model)),
            ("charge_limit", self.charge_file().is_some()),
            ("epp", !self.epp_files().is_empty()),
            ("rgb", !self.leds().is_empty()),
            ("brightness", self.backlight().is_some()),
        ];
        has.into_iter().filter(|(_, h)| *h).map(|(n, _)| n).collect()
    }

    /// Put every chosen setting in place. One that fails doesn't stop the rest.
    pub fn apply(&self) -> Vec<String> {
        let p = self.settings.effective(&self.game);
        let mut errors = Vec::new();
        let mut run = |r: Result<(), String>| {
            if let Err(e) = r {
                errors.push(e)
            }
        };
        if let Some(e) = &p.epp {
            run(self.write_epp(e));
        }
        // Fans before power: on the Ally, handing a fan back to the firmware
        // rewrites its thermal policy, and that resets the power limits.
        if fan::supported(&self.sys, self.model) {
            run(fan::set(&self.sys, self.model, p.fan.as_deref().filter(|c| !c.is_empty())));
        }
        if let (Some(w), Some((min, max))) = (p.tdp, power::range(&self.sys, self.model)) {
            // Chosen on the charger, maybe: on battery the range is smaller.
            run(power::set(&self.sys, self.model, w.clamp(min, max)));
        }
        if let Some(l) = self.settings.charge_limit {
            run(self.write_charge_limit(l));
        }
        if let Some(c) = self.settings.rgb {
            run(self.write_rgb(c));
        }
        errors
    }

    /// Once a second: apply again after a sleep or a change of power source.
    pub fn tick(&mut self) -> Vec<String> {
        let now = self.now();
        if now == self.seen {
            return Vec::new();
        }
        self.seen = now;
        self.apply()
    }

    fn now(&self) -> (bool, i64) {
        (self.on_ac(), read_num(&self.sys.path("sys/power/suspend_stats/success")).unwrap_or(0))
    }

    fn save(&self) -> Result<(), String> {
        self.settings.save(&self.file)
    }

    fn change(&mut self, f: impl FnOnce(&mut Profile)) -> Result<(), String> {
        let game = self.game.clone();
        f(self.settings.target(&game));
        self.save()
    }

    pub fn set_tdp(&mut self, watts: u32) -> Result<(), String> {
        power::set(&self.sys, self.model, watts)?;
        self.change(|p| p.tdp = Some(watts))
    }

    pub fn set_fps(&mut self, fps: u32) -> Result<(), String> {
        if fps != 0 && !(10..=500).contains(&fps) {
            return Err(format!("a frame limit is 10 to 500, or 0 for none, not {fps}"));
        }
        self.change(|p| p.fps = Some(fps))
    }

    pub fn set_refresh(&mut self, hz: u32) -> Result<(), String> {
        if hz != 0 && !(24..=1000).contains(&hz) {
            return Err(format!("a refresh rate is 24 to 1000 Hz, or 0 to suit the frame limit, not {hz}"));
        }
        self.change(|p| p.refresh = Some(hz))
    }

    pub fn set_height(&mut self, lines: u32) -> Result<(), String> {
        if lines != 0 && !(200..=8640).contains(&lines) {
            return Err(format!("a resolution is 200 to 8640 lines, or 0 for the screen's, not {lines}"));
        }
        self.change(|p| p.height = Some(lines))
    }

    pub fn set_filter(&mut self, filter: &str) -> Result<(), String> {
        if !["smooth", "sharp", "pixel"].contains(&filter) {
            return Err(format!("upscaling is smooth, sharp or pixel, not {filter:?}"));
        }
        self.change(|p| p.filter = Some(filter.to_string()))
    }

    pub fn set_hdr(&mut self, on: bool) -> Result<(), String> {
        self.change(|p| p.hdr = Some(on))
    }

    /// An empty curve gives the fans back to the firmware.
    pub fn set_fan(&mut self, curve: Vec<Point>) -> Result<(), String> {
        fan::set(&self.sys, self.model, Some(curve.as_slice()).filter(|c| !c.is_empty()))?;
        self.change(|p| p.fan = Some(curve))?;
        // Changing the fans may have reset the power limit (see apply).
        match (self.settings.effective(&self.game).tdp, power::range(&self.sys, self.model)) {
            (Some(w), Some((min, max))) => power::set(&self.sys, self.model, w.clamp(min, max)),
            _ => Ok(()),
        }
    }

    pub fn set_epp(&mut self, epp: &str) -> Result<(), String> {
        self.write_epp(epp)?;
        self.change(|p| p.epp = Some(epp.to_string()))
    }

    pub fn set_charge_limit(&mut self, percent: u8) -> Result<(), String> {
        self.write_charge_limit(percent)?;
        self.settings.charge_limit = Some(percent);
        self.save()
    }

    pub fn set_rgb(&mut self, c: [u8; 4]) -> Result<(), String> {
        self.write_rgb(c)?;
        self.settings.rgb = Some(c);
        self.save()
    }

    /// The game now in front ("" for none): its profile takes over.
    pub fn set_game(&mut self, id: &str) -> Vec<String> {
        self.game = id.to_string();
        self.apply()
    }

    /// Give the running game a profile of its own (starting as things are
    /// now), or drop it and go back to the default.
    pub fn own_profile(&mut self, on: bool) -> Result<(), String> {
        if self.game.is_empty() {
            return Err("no game is running".into());
        }
        if on {
            let now = self.settings.effective(&self.game);
            self.settings.games.entry(self.game.clone()).or_insert(now);
            self.save()
        } else {
            self.settings.games.remove(&self.game);
            self.save()?;
            self.apply().into_iter().next().map_or(Ok(()), Err)
        }
    }

    // ------------------------------------------------------------ devices

    fn supplies(&self, kind: &str) -> Vec<PathBuf> {
        let mut v = self.sys.list("sys/class/power_supply");
        v.retain(|d| {
            // Controllers have batteries too: those say scope "Device".
            read(&d.join("type")).as_deref() == Some(kind) && read(&d.join("scope")).as_deref() != Some("Device")
        });
        v
    }

    pub fn on_ac(&self) -> bool {
        ["Mains", "USB"].iter().flat_map(|k| self.supplies(k)).any(|d| read_num(&d.join("online")).is_some_and(|v| v > 0))
    }

    fn charge_file(&self) -> Option<PathBuf> {
        self.supplies("Battery").into_iter().map(|d| d.join("charge_control_end_threshold")).find(|f| f.exists())
    }

    fn write_charge_limit(&self, percent: u8) -> Result<(), String> {
        if !(50..=100).contains(&percent) {
            return Err(format!("a charge limit is 50 to 100%, not {percent}%"));
        }
        write(&self.charge_file().ok_or("this device has no charge limit we can set")?, percent)
    }

    fn epp_files(&self) -> Vec<PathBuf> {
        let mut v: Vec<PathBuf> =
            self.sys.list("sys/devices/system/cpu/cpufreq").into_iter().map(|d| d.join("energy_performance_preference")).collect();
        v.retain(|f| f.exists());
        v
    }

    fn write_epp(&self, epp: &str) -> Result<(), String> {
        const KNOWN: [&str; 5] = ["default", "performance", "balance_performance", "balance_power", "power"];
        if !KNOWN.contains(&epp) {
            return Err(format!("energy preference {epp:?} is not one of {}", KNOWN.join(", ")));
        }
        let files = self.epp_files();
        if files.is_empty() {
            return Err("this CPU has no energy preference".into());
        }
        files.iter().try_for_each(|f| write(f, epp))
    }

    /// The rings around the sticks: never another keyboard or mouse's lights.
    fn leds(&self) -> Vec<PathBuf> {
        let mut v = self.sys.list("sys/class/leds");
        v.retain(|d| d.to_string_lossy().ends_with("rgb:joystick_rings") && d.join("multi_intensity").exists());
        v
    }

    fn write_rgb(&self, [r, g, b, percent]: [u8; 4]) -> Result<(), String> {
        let leds = self.leds();
        if leds.is_empty() {
            return Err("this device has no lights we can set".into());
        }
        for d in leds {
            // The driver says which order its colours are in.
            let order = read(&d.join("multi_index")).unwrap_or_default();
            let v: Vec<String> = order
                .split_whitespace()
                .map(|c| match c {
                    "red" => r,
                    "green" => g,
                    "blue" => b,
                    _ => 0,
                })
                .map(|v| v.to_string())
                .collect();
            write(&d.join("multi_intensity"), v.join(" "))?;
            let max = read_num(&d.join("max_brightness")).unwrap_or(255);
            write(&d.join("brightness"), max * percent.min(100) as i64 / 100)?;
        }
        Ok(())
    }

    /// The built-in screen's light: its folder, and the most it takes.
    fn backlight(&self) -> Option<(PathBuf, i64)> {
        self.sys.list("sys/class/backlight").into_iter().find_map(|d| {
            let max = read_num(&d.join("max_brightness")).filter(|m| *m > 0)?;
            Some((d, max))
        })
    }

    /// Percent, as the eye sees it: half looks half as bright, which is a
    /// quarter of the light.
    pub fn brightness(&self) -> Option<u8> {
        let (dir, max) = self.backlight()?;
        let raw = read_num(&dir.join("brightness"))?.clamp(0, max);
        Some(((raw as f64 / max as f64).sqrt() * 100.0).round() as u8)
    }

    /// Not kept here: systemd puts the last brightness back at boot.
    pub fn set_brightness(&self, percent: u8) -> Result<(), String> {
        if !(1..=100).contains(&percent) {
            return Err(format!("the brightness is 1 to 100%, not {percent}%"));
        }
        let (dir, max) = self.backlight().ok_or("this device has no screen we can dim")?;
        let raw = max as f64 * (percent as f64 / 100.0).powi(2);
        // Never 0: on some screens that is off.
        write(&dir.join("brightness"), (raw.round() as i64).max(1))
    }

    pub fn everything(&self) -> Everything {
        let p = self.settings.effective(&self.game);
        Everything {
            model: self.model.name(),
            capabilities: self.capabilities(),
            tdp: power::get(&self.sys, self.model),
            tdp_range: power::range(&self.sys, self.model),
            brightness: self.brightness(),
            fps: p.fps.unwrap_or(0),
            refresh: p.refresh.unwrap_or(0),
            height: p.height.unwrap_or(0),
            filter: p.filter.unwrap_or_else(|| "smooth".into()),
            hdr: p.hdr.unwrap_or(true),
            game: self.game.clone(),
            own_profile: self.settings.games.contains_key(&self.game),
            now: self.telemetry(),
        }
    }

    pub fn telemetry(&self) -> Telemetry {
        let battery = self.supplies("Battery").into_iter().next();
        let bat = |f: &str| battery.as_deref().and_then(|d: &Path| read_num(&d.join(f)));
        let gpu = self.sys.hwmon("amdgpu");
        let apu = |f: &str| gpu.as_deref().and_then(|d: &Path| read_num(&d.join(f)));
        let on_ac = self.on_ac();
        // Energy over power, or charge over current: whichever pair it has.
        let hours = |left: &str, rate: &str| Some(bat(left)? as f64 / bat(rate).map(|r| r.abs()).filter(|r| *r > 0)? as f64);
        Telemetry {
            on_ac,
            battery_minutes: hours("energy_now", "power_now")
                .or_else(|| hours("charge_now", "current_now"))
                .filter(|h| !on_ac && *h < 48.0)
                .map(|h| (h * 60.0) as i64),
            battery_percent: bat("capacity"),
            battery_watts: bat("power_now")
                .map(|v| v as f64 / 1e6)
                .or_else(|| Some(bat("current_now")? as f64 * bat("voltage_now")? as f64 / 1e12))
                .map(f64::abs),
            apu_watts: apu("power1_average").or_else(|| apu("power1_input")).map(|v| v as f64 / 1e6),
            apu_celsius: apu("temp1_input").map(|v| v as f64 / 1e3),
            fan_rpm: self.sys.list("sys/class/hwmon").iter().find_map(|d| read_num(&d.join("fan1_input"))),
        }
    }
}
