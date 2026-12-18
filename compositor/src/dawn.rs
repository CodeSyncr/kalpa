//! "First light", the boot animation (ADR-0024): under Kalpa's logo, a thin
//! line along which a soft glow travels from left to right, like light along
//! the horizon before sunrise. When the desktop is ready the whole line
//! lights up and fades with the logo.
//!
//! Drawn on the CPU by both kalpa-splash (early boot, straight to the
//! display) and the compositor's boot screen, from this one file, and timed
//! on CLOCK_MONOTONIC, which both share: when one hands over to the other the
//! glow is in the same place.

/// One sweep of the glow, in seconds.
pub const PERIOD: f64 = 1.9;

/// Seconds on CLOCK_MONOTONIC (since boot, not counting suspend).
pub fn now() -> f64 {
    use smithay::reexports::rustix::time::{clock_gettime, ClockId};
    let t = clock_gettime(ClockId::Monotonic);
    t.tv_sec as f64 + t.tv_nsec as f64 * 1e-9
}

/// Where the logo goes on a `screen`-sized display: centred with integer
/// division, in device pixels, as systemd-stub and fbcon place it.
pub fn logo_at(screen: (i32, i32), logo: (i32, i32)) -> (i32, i32) {
    ((screen.0 - logo.0) / 2, (screen.1 - logo.1) / 2)
}

/// The line under the logo: x, y, width, height in device pixels.
pub fn track(screen: (i32, i32), logo: (i32, i32)) -> (i32, i32, i32, i32) {
    let (_, ly) = logo_at(screen, logo);
    let w = (logo.0 * 2 / 3).max(48);
    let h = (logo.1 / 25).max(2);
    ((screen.0 - w) / 2, ly + logo.1 + logo.1 / 2, w, h)
}

/// How lit the line is at `u` (0 at its left end, 1 at its right) at time
/// `t`: a dim line with a glow passing along it, and `fill` (0 to 1) lighting
/// all of it.
pub fn light(u: f64, t: f64, fill: f64) -> f64 {
    let p = (t / PERIOD).rem_euclid(1.0);
    // Slow at the ends, quick through the middle; the glow starts and ends
    // just off the line, so each sweep enters and leaves softly.
    let e = p * p * (3.0 - 2.0 * p);
    let centre = -0.3 + 1.6 * e;
    let d = (u - centre) / 0.17;
    let glow = (-d * d).exp();
    let v = 0.16 + 0.78 * glow;
    v + (1.0 - v) * fill.clamp(0.0, 1.0)
}

/// Draws the line into `buf`, `w`×`h` pixels of little-endian ARGB8888
/// (B, G, R, A), premultiplied, in `ink`. Its ends are round; `stride` is in
/// bytes.
pub fn draw(buf: &mut [u8], w: usize, h: usize, stride: usize, ink: [f32; 3], t: f64, fill: f64) {
    let r = h as f64 / 2.0;
    for x in 0..w {
        let u = (x as f64 + 0.5) / w as f64;
        let l = light(u, t, fill);
        for y in 0..h {
            // Coverage of a pill shape: distance from the centre line,
            // with the ends rounded by the radius.
            let cx = (x as f64 + 0.5).clamp(r, w as f64 - r);
            let dx = x as f64 + 0.5 - cx;
            let dy = y as f64 + 0.5 - r;
            let dist = (dx * dx + dy * dy).sqrt();
            let cover = (r - dist + 0.5).clamp(0.0, 1.0);
            let a = (l * cover).clamp(0.0, 1.0) as f32;
            let i = y * stride + x * 4;
            if let Some(px) = buf.get_mut(i..i + 4) {
                px[0] = (ink[2] * a * 255.0) as u8;
                px[1] = (ink[1] * a * 255.0) as u8;
                px[2] = (ink[0] * a * 255.0) as u8;
                px[3] = (a * 255.0) as u8;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_glow_travels_left_to_right() {
        // Early in a sweep the left end is brighter than the right; late in
        // it, the other way round.
        let early = PERIOD * 0.3;
        let late = PERIOD * 0.7;
        assert!(light(0.1, early, 0.0) > light(0.9, early, 0.0));
        assert!(light(0.9, late, 0.0) > light(0.1, late, 0.0));
    }

    #[test]
    fn fill_lights_the_whole_line() {
        for u in [0.0, 0.3, 0.7, 1.0] {
            assert!((light(u, 0.4, 1.0) - 1.0).abs() < 1e-9);
        }
    }

    #[test]
    fn the_line_sits_under_the_logo() {
        let (lx, ly) = logo_at((1920, 1200), (192, 76));
        let (x, y, w, h) = track((1920, 1200), (192, 76));
        assert!(y > ly + 76, "below the logo");
        assert!(x > lx && x + w < lx + 192, "narrower than the logo");
        assert_eq!(x * 2 + w, 1920 - (1920 - w) % 2, "centred");
        assert!(h >= 2);
    }

    #[test]
    fn ends_are_round() {
        let (w, h) = (64, 4);
        let mut buf = vec![0u8; w * h * 4];
        draw(&mut buf, w, h, w * 4, [1.0, 1.0, 1.0], 0.0, 1.0);
        let a = |x: usize, y: usize| buf[(y * w + x) * 4 + 3];
        assert!(a(0, 0) < a(w / 2, 0), "a corner is less covered than the edge's middle");
        assert_eq!(a(w / 2, 1), 255);
    }
}
