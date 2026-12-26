//! Fan curves. Mainline Linux takes one on the ROG Ally only
//! (`asus_custom_fan_curve`: 8 points per fan, pwm 0 to 255). The Legion Go's
//! driver takes a fixed speed, not a curve, and the Steam Deck's fan driver
//! isn't in mainline: both stay on the firmware's own control.

use crate::{
    device::Model,
    sysfs::{Sysfs, read_num, write},
};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

const POINTS: usize = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Point {
    /// °C
    pub temp: u8,
    /// Fan speed, 0 to 100
    pub percent: u8,
}

/// A curve may be quiet, but it can't cook the device: at least 40% from
/// 80 °C, 70% from 90 °C, and 70% at its end, which holds above it.
pub fn check(curve: &[Point]) -> Result<(), String> {
    if curve.len() != POINTS {
        return Err(format!("a fan curve has {POINTS} points, not {}", curve.len()));
    }
    for w in curve.windows(2) {
        if w[1].temp <= w[0].temp || w[1].percent < w[0].percent {
            return Err("a fan curve must rise: each point hotter, and no slower, than the last".into());
        }
    }
    for t in 0..=110u8 {
        let floor = match t {
            0..80 => 0,
            80..90 => 40,
            _ => 70,
        };
        if speed_at(curve, t) < floor {
            return Err(format!("the fan must run at {floor}% or more at {t} °C"));
        }
    }
    if curve[POINTS - 1].temp > 110 || curve[POINTS - 1].percent > 100 {
        return Err("a fan curve ends by 110 °C, at 100% or less".into());
    }
    Ok(())
}

/// The speed at `t`, on straight lines between the points.
fn speed_at(curve: &[Point], t: u8) -> u8 {
    let Some(i) = curve.iter().position(|p| p.temp >= t) else { return curve[curve.len() - 1].percent };
    let b = curve[i];
    if i == 0 {
        return b.percent;
    }
    let a = curve[i - 1];
    let f = (t - a.temp) as f32 / (b.temp - a.temp) as f32;
    (a.percent as f32 + f * (b.percent as f32 - a.percent as f32)).round() as u8
}

fn device(sys: &Sysfs, model: Model) -> Option<PathBuf> {
    (model == Model::RogAlly).then(|| sys.hwmon("asus_custom_fan_curve")).flatten()
}

pub fn supported(sys: &Sysfs, model: Model) -> bool {
    device(sys, model).is_some()
}

/// Set the curve on every fan, or (None) give them back to the firmware.
pub fn set(sys: &Sysfs, model: Model, curve: Option<&[Point]>) -> Result<(), String> {
    let dir = device(sys, model).ok_or("this device has no fan curve we can set")?;
    if let Some(c) = curve {
        check(c)?;
    }
    for fan in 1..=3 {
        let enable = dir.join(format!("pwm{fan}_enable"));
        if !enable.exists() {
            continue;
        }
        let Some(c) = curve else {
            // 2: automatic. Skip it if it is already: the driver rewrites the
            // thermal policy, which resets the power limits.
            if read_num(&enable) != Some(2) {
                write(&enable, 2)?;
            }
            continue;
        };
        for (i, p) in c.iter().enumerate() {
            write(&dir.join(format!("pwm{fan}_auto_point{}_temp", i + 1)), p.temp)?;
            // Rounded up: the driver turns it back into a percentage, rounding down.
            write(&dir.join(format!("pwm{fan}_auto_point{}_pwm", i + 1)), (p.percent as u32 * 255).div_ceil(100))?;
        }
        // The driver sends the curve to the firmware only now.
        write(&enable, 1)?;
    }
    Ok(())
}
