//! The power limit (TDP). Each limit is really three: sustained, slow and
//! fast (short boosts). We hold the boosts as close to the sustained limit
//! as the firmware allows, so the number on the slider is what the device draws.
//!
//! - ROG Ally: firmware-attributes `asus-armoury`. The allowed range depends
//!   on whether the charger is in, so it is read every time.
//! - Legion Go: firmware-attributes `lenovo-wmi-other`. Writes fail with
//!   EBUSY unless the platform profile is `custom`.
//! - Steam Deck: amdgpu's hwmon caps, in microwatts (power1 slow, power2 fast).

use crate::{
    device::Model,
    sysfs::{Sysfs, read, read_num, write},
};
use std::path::PathBuf;

const PPT: [&str; 3] = ["ppt_pl1_spl", "ppt_pl2_sppt", "ppt_pl3_fppt"];
/// The Deck's cooling is made for 15 W; amdgpu may report a higher cap.
const DECK_WATTS: (u32, u32) = (3, 15);

struct Limit {
    file: PathBuf,
    /// Units per watt.
    unit: i64,
    min: u32,
    max: u32,
}

impl Limit {
    fn get(&self) -> Option<u32> {
        read_num(&self.file).map(|v| (v / self.unit) as u32)
    }
    fn set(&self, watts: u32) -> Result<(), String> {
        write(&self.file, watts as i64 * self.unit)
    }
}

/// Sustained first, then the boosts.
fn limits(sys: &Sysfs, model: Model) -> Vec<Limit> {
    let driver = match model {
        Model::RogAlly => "asus-armoury",
        Model::LegionGo => "lenovo-wmi-other",
        Model::SteamDeck => {
            let Some(hw) = sys.hwmon("amdgpu") else { return Vec::new() };
            return ["power1", "power2"]
                .iter()
                .map(|p| {
                    let watts = |s: &str| read_num(&hw.join(format!("{p}_{s}"))).map(|v| (v / 1_000_000) as u32).filter(|w| *w > 0);
                    Limit {
                        file: hw.join(format!("{p}_cap")),
                        unit: 1_000_000,
                        min: watts("cap_min").unwrap_or(0).max(DECK_WATTS.0),
                        max: watts("cap_max").unwrap_or(DECK_WATTS.1).min(DECK_WATTS.1),
                    }
                })
                .filter(|l| l.file.exists())
                .collect();
        }
        Model::Other => return Vec::new(),
    };
    // Older kernels number the Lenovo one ("lenovo-wmi-other-0").
    let Some(dir) = sys
        .list("sys/class/firmware-attributes")
        .into_iter()
        .find(|d| d.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with(driver)))
    else {
        return Vec::new();
    };
    PPT.iter()
        .filter_map(|a| {
            let a = dir.join("attributes").join(a);
            Some(Limit {
                min: read_num(&a.join("min_value"))? as u32,
                max: read_num(&a.join("max_value"))? as u32,
                file: a.join("current_value"),
                unit: 1,
            })
        })
        .collect()
}

/// The sustained limit's range in watts, now.
pub fn range(sys: &Sysfs, model: Model) -> Option<(u32, u32)> {
    limits(sys, model).first().map(|l| (l.min, l.max))
}

pub fn get(sys: &Sysfs, model: Model) -> Option<u32> {
    limits(sys, model).first()?.get()
}

pub fn set(sys: &Sysfs, model: Model, watts: u32) -> Result<(), String> {
    let limits = limits(sys, model);
    let first = limits.first().ok_or("this device has no power limit we can set")?;
    if watts < first.min || watts > first.max {
        return Err(format!("{watts} W is outside {} to {} W", first.min, first.max));
    }
    if model == Model::LegionGo {
        custom_profile(sys)?;
    }
    let old: Vec<Option<u32>> = limits.iter().map(Limit::get).collect();
    // Raise the boosts before the sustained limit and lower them after it,
    // so sustained never exceeds a boost.
    let raising = old[0].is_none_or(|o| watts > o);
    let mut order: Vec<usize> = (0..limits.len()).collect();
    if raising {
        order.reverse();
    }
    for (n, &i) in order.iter().enumerate() {
        let l = &limits[i];
        if let Err(e) = l.set(watts.clamp(l.min, l.max)) {
            // Half a change is worse than none: put back what was written.
            for &j in order[..n].iter().rev() {
                if let Some(o) = old[j] {
                    let _ = limits[j].set(o);
                }
            }
            return Err(e);
        }
    }
    Ok(())
}

/// The Legion Go's firmware takes our limits only in its `custom` profile.
fn custom_profile(sys: &Sysfs) -> Result<(), String> {
    let dir = sys
        .list("sys/class/platform-profile")
        .into_iter()
        .find(|d| read(&d.join("name")).as_deref() == Some("lenovo-wmi-gamezone"))
        .ok_or("the Legion's platform profile driver isn't loaded")?;
    let p = dir.join("profile");
    if read(&p).as_deref() == Some("custom") { Ok(()) } else { write(&p, "custom") }
}
