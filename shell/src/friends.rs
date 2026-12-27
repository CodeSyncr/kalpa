//! Where Kalpa's characters are and what the sky looks like, by the time of
//! day (ADR-0041). Pure sums, shared with tools/shell-preview.

use crate::wallpaper::{self, Sky};

/// Kalpa's surface, in logical pixels.
pub const KALPA: (u32, u32) = (200, 214);

const SUNRISE: f32 = 6.0;
const SUNSET: f32 = 18.5;

fn smooth(a: f32, b: f32, v: f32) -> f32 {
    let t = ((v - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

pub fn is_night(hour: f32) -> bool {
    !(SUNRISE..SUNSET).contains(&hour)
}

/// The last hour and a half before sunset: Surya yawns.
pub fn is_tired(hour: f32) -> bool {
    (SUNSET - 1.5..SUNSET).contains(&hour)
}

/// The wallpaper's colours at `hour` (0..24). In steps, so the wallpaper is
/// only painted again when it would look different.
pub fn sky(hour: f32) -> Sky {
    let step = |v: f32| (v * 12.0).round() / 12.0;
    let night = 1.0 - smooth(5.0, 6.75, hour) * (1.0 - smooth(18.0, 19.75, hour));
    let glow = |c: f32| 1.0 - smooth(0.0, 1.4, (hour - c).abs());
    Sky { night: step(night), dusk: step(glow(SUNRISE + 0.4).max(glow(SUNSET - 0.2))), sun: false }
}

/// The side of the sky character's square surface on a screen `w` wide.
pub fn sky_side(w: f32) -> f32 {
    (w * 0.15).clamp(170.0, 300.0).round()
}

/// The top left of that surface: an arc from the hills on the left to the
/// hills in the middle, clear of the widgets.
pub fn sky_at(hour: f32, w: f32, h: f32) -> (i32, i32) {
    let side = sky_side(w);
    let t = if is_night(hour) {
        ((hour - SUNSET).rem_euclid(24.0)) / (24.0 - SUNSET + SUNRISE)
    } else {
        (hour - SUNRISE) / (SUNSET - SUNRISE)
    };
    let cx = w * (0.13 + 0.46 * t);
    let hidden = wallpaper::hill(0, cx / w) * h + side * 0.42;
    let cy = hidden + (h * 0.23 - hidden) * (std::f32::consts::PI * t).sin().max(0.0).powf(0.6);
    ((cx - side / 2.0).round().max(0.0) as i32, (cy - side / 2.0).round().max(0.0) as i32)
}

/// The top left of Kalpa's surface, with the feet (`feet` down from its top)
/// on the third hill.
pub fn kalpa_at(w: f32, h: f32, feet: f32) -> (i32, i32) {
    let cx = 0.17;
    let ground = wallpaper::hill(2, cx) * h + 5.0;
    ((cx * w - KALPA.0 as f32 / 2.0).round() as i32, (ground - feet).round() as i32)
}

pub fn greeting(hour: f32) -> &'static str {
    match hour {
        h if h < 5.0 => "Up late?",
        h if h < 12.0 => "Good morning!",
        h if h < 17.0 => "Namaste!",
        h if h < 21.0 => "Good evening!",
        _ => "Sleepy time",
    }
}

/// Which way to look, -1 to 1 each way, from `at` towards the pointer.
pub fn look(at: (f32, f32), pointer: (f32, f32)) -> (f32, f32) {
    let f = |d: f32| (d / 260.0).clamp(-1.0, 1.0);
    (f(pointer.0 - at.0), f(pointer.1 - at.1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stays_on_the_screen_and_clear_of_the_widgets() {
        for (w, h) in [(1280.0, 720.0), (1440.0, 900.0), (2560.0, 1440.0)] {
            for m in 0..(24 * 12) {
                let (x, y) = sky_at(m as f32 / 12.0, w, h);
                let side = sky_side(w);
                assert!(x >= 0 && x as f32 + side <= w - 372.0, "{w} at {m}: x {x}");
                assert!(y >= 0 && y as f32 + side <= h, "{w} at {m}: y {y}");
            }
        }
    }

    #[test]
    fn day_and_night() {
        assert!(is_night(0.0) && is_night(23.0) && !is_night(12.0));
        assert_eq!(sky(12.0).night, 0.0);
        assert_eq!(sky(0.0).night, 1.0);
    }
}
