//! Against copies of each device's sysfs, laid out as Linux 7.3.5's drivers do.

use crate::{
    device::Model,
    fan::{self, Point},
    hw::Hw,
    intents, power,
    profile::Settings,
};
use std::{
    fs,
    path::PathBuf,
    sync::atomic::{AtomicU32, Ordering},
};

struct Fake(PathBuf);

impl Fake {
    fn new() -> Fake {
        static N: AtomicU32 = AtomicU32::new(0);
        let d = std::env::temp_dir().join(format!("kalpa-hw-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
        fs::create_dir_all(&d).unwrap();
        Fake(d)
    }
    fn put(&self, rel: &str, v: &str) -> &Fake {
        let p = self.0.join("sys").join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, format!("{v}\n")).unwrap();
        self
    }
    fn get(&self, rel: &str) -> String {
        fs::read_to_string(self.0.join("sys").join(rel)).unwrap().trim().into()
    }
    fn hw(&self) -> Hw {
        Hw::new(&self.0, self.0.join("settings.toml"))
    }
    fn ppt(&self, driver: &str, ranges: [(u32, u32, u32); 3]) -> &Fake {
        for (a, (min, cur, max)) in ["ppt_pl1_spl", "ppt_pl2_sppt", "ppt_pl3_fppt"].iter().zip(ranges) {
            let d = format!("class/firmware-attributes/{driver}/attributes/{a}");
            self.put(&format!("{d}/min_value"), &min.to_string());
            self.put(&format!("{d}/max_value"), &max.to_string());
            self.put(&format!("{d}/current_value"), &cur.to_string());
        }
        self
    }
    fn limits(&self, driver: &str) -> [String; 3] {
        ["ppt_pl1_spl", "ppt_pl2_sppt", "ppt_pl3_fppt"]
            .map(|a| self.get(&format!("class/firmware-attributes/{driver}/attributes/{a}/current_value")))
    }
}

impl Drop for Fake {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// ROG Ally X (RC72LA) on battery: ranges from asus-armoury.h.
fn ally() -> Fake {
    let f = Fake::new();
    f.put("class/dmi/id/sys_vendor", "ASUSTeK COMPUTER INC.").put("class/dmi/id/board_name", "RC72LA");
    f.ppt("asus-armoury", [(7, 17, 25), (15, 24, 30), (15, 30, 35)]);
    f.put("class/hwmon/hwmon3/name", "asus_custom_fan_curve");
    for fan in 1..=2 {
        f.put(&format!("class/hwmon/hwmon3/pwm{fan}_enable"), "2");
        for i in 1..=8 {
            f.put(&format!("class/hwmon/hwmon3/pwm{fan}_auto_point{i}_temp"), "0");
            f.put(&format!("class/hwmon/hwmon3/pwm{fan}_auto_point{i}_pwm"), "0");
        }
    }
    f.put("class/power_supply/AC0/type", "Mains").put("class/power_supply/AC0/online", "0");
    f.put("class/power_supply/BAT0/type", "Battery").put("class/power_supply/BAT0/capacity", "81");
    f.put("class/power_supply/BAT0/power_now", "18500000").put("class/power_supply/BAT0/charge_control_end_threshold", "100");
    f.put("power/suspend_stats/success", "0");
    f
}

fn curve(percents: [u8; 8]) -> Vec<Point> {
    percents.iter().enumerate().map(|(i, &percent)| Point { temp: 30 + 9 * i as u8, percent }).collect()
}

#[test]
fn ally_power_limits_follow_the_slider() {
    let f = ally();
    let mut hw = f.hw();
    assert_eq!(hw.model, Model::RogAlly);
    assert_eq!(hw.capabilities(), ["tdp", "fan_curve", "charge_limit"]);
    hw.set_tdp(25).unwrap();
    assert_eq!(f.limits("asus-armoury"), ["25", "25", "25"]);
    // The boosts can't go below 15 W: they stop there.
    hw.set_tdp(9).unwrap();
    assert_eq!(f.limits("asus-armoury"), ["9", "15", "15"]);
    assert!(hw.set_tdp(26).is_err());
    assert!(hw.set_tdp(6).is_err());
    assert_eq!(power::get(&hw.sys, hw.model), Some(9));
}

#[test]
fn a_failed_change_is_undone() {
    let f = ally();
    // PL1 can't be written: raising writes it last, after both boosts.
    let pl1 = f.0.join("sys/class/firmware-attributes/asus-armoury/attributes/ppt_pl1_spl/current_value");
    fs::remove_file(&pl1).unwrap();
    fs::create_dir(&pl1).unwrap();
    assert!(f.hw().set_tdp(25).is_err());
    for (a, was) in [("ppt_pl2_sppt", "24"), ("ppt_pl3_fppt", "30")] {
        assert_eq!(f.get(&format!("class/firmware-attributes/asus-armoury/attributes/{a}/current_value")), was);
    }
    assert!(!f.0.join("settings.toml").exists());
}

#[test]
fn legion_needs_the_custom_profile() {
    let f = Fake::new();
    f.put("class/dmi/id/sys_vendor", "LENOVO").put("class/dmi/id/product_version", "Legion Go 8APU1");
    f.ppt("lenovo-wmi-other", [(5, 15, 30), (5, 20, 32), (5, 25, 35)]);
    // Without its profile driver, writes would fail with EBUSY.
    assert!(f.hw().set_tdp(20).is_err());
    f.put("class/platform-profile/platform-profile-0/name", "lenovo-wmi-gamezone");
    f.put("class/platform-profile/platform-profile-0/profile", "balanced");
    f.hw().set_tdp(20).unwrap();
    assert_eq!(f.get("class/platform-profile/platform-profile-0/profile"), "custom");
    assert_eq!(f.limits("lenovo-wmi-other"), ["20", "20", "20"]);
    assert_eq!(f.hw().capabilities(), ["tdp"]);
}

#[test]
fn deck_uses_microwatts_and_stops_at_15() {
    let f = Fake::new();
    f.put("class/dmi/id/sys_vendor", "Valve").put("class/dmi/id/product_name", "Galileo");
    f.put("class/hwmon/hwmon4/name", "amdgpu");
    for p in ["power1", "power2"] {
        f.put(&format!("class/hwmon/hwmon4/{p}_cap"), "15000000");
        f.put(&format!("class/hwmon/hwmon4/{p}_cap_min"), "0").put(&format!("class/hwmon/hwmon4/{p}_cap_max"), "29000000");
    }
    let mut hw = f.hw();
    assert_eq!(power::range(&hw.sys, hw.model), Some((3, 15)));
    hw.set_tdp(8).unwrap();
    assert_eq!(f.get("class/hwmon/hwmon4/power1_cap"), "8000000");
    assert_eq!(f.get("class/hwmon/hwmon4/power2_cap"), "8000000");
    assert!(hw.set_tdp(16).is_err());
}

#[test]
fn an_ordinary_pc_is_left_alone() {
    let f = Fake::new();
    f.put("class/dmi/id/sys_vendor", "ASUSTeK COMPUTER INC.").put("class/dmi/id/board_name", "ROG STRIX B650");
    f.ppt("asus-armoury", [(7, 17, 25), (15, 24, 30), (15, 30, 35)]);
    let mut hw = f.hw();
    assert_eq!(hw.model, Model::Other);
    assert!(hw.capabilities().is_empty());
    assert!(hw.set_tdp(20).is_err());
    assert_eq!(f.limits("asus-armoury"), ["17", "24", "30"]);
}

#[test]
fn fan_curves_reach_both_fans() {
    let f = ally();
    let mut hw = f.hw();
    hw.set_fan(curve([0, 10, 20, 30, 45, 60, 80, 100])).unwrap();
    for fan in 1..=2 {
        assert_eq!(f.get(&format!("class/hwmon/hwmon3/pwm{fan}_enable")), "1");
        assert_eq!(f.get(&format!("class/hwmon/hwmon3/pwm{fan}_auto_point8_temp")), "93");
        assert_eq!(f.get(&format!("class/hwmon/hwmon3/pwm{fan}_auto_point8_pwm")), "255");
        // 10% survives the driver's 100 * pwm / 255.
        let pwm: u32 = f.get(&format!("class/hwmon/hwmon3/pwm{fan}_auto_point2_pwm")).parse().unwrap();
        assert_eq!(100 * pwm / 255, 10);
    }
    hw.set_fan(Vec::new()).unwrap();
    assert_eq!(f.get("class/hwmon/hwmon3/pwm1_enable"), "2");
}

#[test]
fn unsafe_fan_curves_are_refused() {
    assert!(fan::check(&curve([0, 0, 0, 0, 0, 40, 60, 100])).is_ok());
    assert!(fan::check(&curve([0; 8])).is_err(), "never spins");
    assert!(fan::check(&curve([0, 0, 0, 0, 0, 0, 10, 100])).is_err(), "too slow at 84 °C");
    assert!(fan::check(&curve([50, 40, 40, 50, 60, 70, 80, 100])).is_err(), "falls");
    assert!(fan::check(&curve([0, 0, 0, 0, 0, 40, 60, 101])).is_err(), "over 100%");
    assert!(fan::check(&curve([0, 0, 0, 0, 0, 40, 60, 100])[..7]).is_err(), "7 points");
    let cool: Vec<Point> = (0..8).map(|i| Point { temp: 30 + i, percent: 50 }).collect();
    assert!(fan::check(&cool).is_err(), "holds 50% above its end");
}

#[test]
fn games_have_their_own_profiles() {
    let f = ally();
    let mut hw = f.hw();
    hw.set_tdp(15).unwrap();
    assert!(hw.own_profile(true).is_err(), "no game yet");
    assert!(hw.set_game("steam:620").is_empty());
    hw.own_profile(true).unwrap();
    hw.set_tdp(25).unwrap();
    hw.set_fps(60).unwrap();
    assert!(hw.set_game("").is_empty());
    assert_eq!(f.limits("asus-armoury")[0], "15");
    // Another game, and a restart: still there.
    let mut hw = f.hw();
    assert!(hw.set_game("steam:620").is_empty());
    assert_eq!(f.limits("asus-armoury")[0], "25");
    assert_eq!(hw.settings.effective("steam:620").fps, Some(60));
    assert_eq!(hw.settings.effective("steam:400").fps, None);
    hw.own_profile(false).unwrap();
    assert_eq!(f.limits("asus-armoury")[0], "15");
}

#[test]
fn settings_come_back_after_sleep_and_on_a_new_power_source() {
    let f = ally();
    f.put("class/power_supply/AC0/online", "1");
    f.ppt("asus-armoury", [(7, 17, 30), (15, 24, 43), (15, 30, 53)]);
    let mut hw = f.hw();
    hw.set_tdp(30).unwrap();
    assert!(hw.tick().is_empty());
    // Unplugged: the firmware's range shrinks and its limits reset.
    f.put("class/power_supply/AC0/online", "0");
    f.ppt("asus-armoury", [(7, 17, 25), (15, 24, 30), (15, 30, 35)]);
    assert!(hw.tick().is_empty());
    assert_eq!(f.limits("asus-armoury"), ["25", "25", "25"]);
    // The choice itself is kept for the charger.
    assert_eq!(hw.settings.default.tdp, Some(30));
    f.ppt("asus-armoury", [(7, 17, 25), (15, 24, 30), (15, 30, 35)]);
    f.put("power/suspend_stats/success", "1");
    assert!(hw.tick().is_empty());
    assert_eq!(f.limits("asus-armoury")[0], "25");
}

#[test]
fn charge_limit_and_readings() {
    let f = ally();
    // A controller's battery isn't the device's.
    f.put("class/power_supply/ABC/type", "Battery").put("class/power_supply/ABC/scope", "Device").put("class/power_supply/ABC/capacity", "3");
    f.put("class/hwmon/hwmon1/name", "amdgpu").put("class/hwmon/hwmon1/power1_average", "14200000").put("class/hwmon/hwmon1/temp1_input", "67000");
    let mut hw = f.hw();
    hw.set_charge_limit(80).unwrap();
    assert_eq!(f.get("class/power_supply/BAT0/charge_control_end_threshold"), "80");
    assert!(hw.set_charge_limit(20).is_err());
    let t = hw.telemetry();
    assert_eq!((t.battery_percent, t.battery_watts, t.apu_watts, t.apu_celsius), (Some(81), Some(18.5), Some(14.2), Some(67.0)));
    assert!(!t.on_ac);
}

#[test]
fn brightness_is_as_the_eye_sees_it() {
    let f = ally();
    let mut hw = f.hw();
    assert!(!hw.capabilities().contains(&"brightness"));
    assert!(hw.set_brightness(50).is_err());
    f.put("class/backlight/amdgpu_bl1/max_brightness", "65535").put("class/backlight/amdgpu_bl1/brightness", "65535");
    hw = f.hw();
    assert!(hw.capabilities().contains(&"brightness"));
    assert_eq!(hw.brightness(), Some(100));
    hw.set_brightness(50).unwrap();
    assert_eq!((f.get("class/backlight/amdgpu_bl1/brightness").as_str(), hw.brightness()), ("16384", Some(50)));
    hw.set_brightness(1).unwrap();
    assert_ne!(f.get("class/backlight/amdgpu_bl1/brightness"), "0");
    assert!(hw.set_brightness(0).is_err());
}

#[test]
fn a_game_keeps_its_own_picture() {
    let f = ally();
    let mut hw = f.hw();
    assert_eq!((hw.everything().refresh, hw.everything().height, hw.everything().filter.as_str()), (0, 0, "smooth"));
    hw.set_game("steam:620");
    hw.set_filter("pixel").unwrap();
    hw.own_profile(true).unwrap();
    hw.set_height(720).unwrap();
    hw.set_filter("sharp").unwrap();
    hw.set_refresh(60).unwrap();
    assert!(hw.set_height(100).is_err() && hw.set_filter("fsr").is_err() && hw.set_refresh(5).is_err());
    assert_eq!((hw.everything().refresh, hw.everything().height, hw.everything().filter.as_str()), (60, 720, "sharp"));
    assert!(hw.everything().hdr, "on unless the player says no");
    hw.set_hdr(false).unwrap();
    assert!(!hw.everything().hdr);
    hw.set_game("");
    assert_eq!((hw.everything().refresh, hw.everything().height, hw.everything().filter.as_str()), (0, 0, "pixel"));
    assert!(hw.everything().hdr, "that was this game's alone");
}

#[test]
fn time_left_only_on_battery() {
    let f = ally();
    f.put("class/power_supply/BAT0/energy_now", "37000000");
    assert_eq!(f.hw().telemetry().battery_minutes, Some(120), "37 Wh at 18.5 W");
    let all = serde_json::to_value(f.hw().everything()).unwrap();
    assert_eq!((&all["model"], &all["battery_minutes"], &all["own_profile"]), (&"rog-ally".into(), &120.into(), &false.into()));
}

#[test]
fn lights_use_the_drivers_colour_order() {
    let f = Fake::new();
    for d in ["go:rgb:joystick_rings", "someone:rgb:keyboard"] {
        f.put(&format!("class/leds/{d}/multi_index"), "green red blue").put(&format!("class/leds/{d}/multi_intensity"), "0 0 0");
        f.put(&format!("class/leds/{d}/max_brightness"), "100").put(&format!("class/leds/{d}/brightness"), "0");
    }
    f.hw().set_rgb([233, 196, 106, 50]).unwrap();
    assert_eq!(f.get("class/leds/go:rgb:joystick_rings/multi_intensity"), "196 233 106");
    assert_eq!(f.get("class/leds/go:rgb:joystick_rings/brightness"), "50");
    assert_eq!(f.get("class/leds/someone:rgb:keyboard/brightness"), "0");
}

#[test]
fn intents_check_their_parameters() {
    let f = ally();
    let mut hw = f.hw();
    intents::invoke(&mut hw, "hw.tdp.set", r#"{"watts":15}"#).unwrap();
    assert_eq!(f.limits("asus-armoury")[0], "15");
    assert!(intents::invoke(&mut hw, "hw.tdp.set", r#"{"watts":"15"}"#).is_err());
    assert!(intents::invoke(&mut hw, "hw.tdp.set", r#"{"watts":99}"#).is_err());
    assert!(intents::invoke(&mut hw, "hw.gpu.melt", "{}").is_err());
    intents::invoke(&mut hw, "hw.fan.curve", "{}").unwrap();
    // The spec is JSON and names exactly what invoke takes.
    let spec: serde_json::Value = serde_json::from_str(intents::SPEC).unwrap();
    let names: Vec<&str> = spec["intents"].as_array().unwrap().iter().map(|i| i["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["hw.tdp.set", "hw.fan.curve"]);
}

#[test]
fn a_broken_settings_file_is_kept_aside() {
    let f = ally();
    let p = f.0.join("settings.toml");
    fs::write(&p, "charge_limit = \"lots\"").unwrap();
    assert_eq!(Settings::load(&p), Settings::default());
    assert!(p.with_extension("toml.bad").exists());
}
