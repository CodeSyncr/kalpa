//! "Dawn", the default wallpaper (CLAUDE.md §5.4): layered hills
//! (#DDAA86, #C07A57, #6F8C6B, #2F5D46) under a sun (#EBB07A) on #F4ECE1.
//! Drawn procedurally at any resolution, anti-aliased.

use crate::platform::Bgra;

type Rgb = (f32, f32, f32);

fn hex(c: u32) -> Rgb {
    (((c >> 16) & 0xff) as f32, ((c >> 8) & 0xff) as f32, (c & 0xff) as f32)
}

fn mix(a: Rgb, b: Rgb, t: f32) -> Rgb {
    (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t, a.2 + (b.2 - a.2) * t)
}

/// A hill's top edge: y (0..1 of height) at x (0..1 of width), as a sum of
/// gentle waves, matching the reference mockups.
struct Hill {
    color: Rgb,
    base: f32,
    waves: [(f32, f32, f32); 3], // amplitude, frequency (cycles per width), phase
}

impl Hill {
    fn edge(&self, x: f32) -> f32 {
        let mut y = self.base;
        for (a, f, p) in self.waves {
            y += a * (std::f32::consts::TAU * f * x + p).sin();
        }
        y
    }
}

const HILLS: [(u32, u32, f32, [(f32, f32, f32); 3]); 4] = [
    // By day, by night, height, waves.
    (0xDDAA86, 0x8E86AC, 0.565, [(0.035, 0.75, 1.9), (0.012, 1.9, 0.4), (0.006, 3.7, 2.2)]),
    (0xC07A57, 0x6B6796, 0.665, [(0.030, 0.85, 2.9), (0.010, 2.1, 1.1), (0.005, 4.3, 0.2)]),
    (0x6F8C6B, 0x4A6478, 0.775, [(0.024, 1.05, 0.2), (0.009, 2.4, 2.6), (0.004, 5.1, 1.3)]),
    (0x2F5D46, 0x23404F, 0.865, [(0.018, 1.2, 1.4), (0.008, 2.8, 0.3), (0.003, 5.9, 2.0)]),
];

/// The wallpaper's light (ADR-0041): 0 to 1 of night and of the warm light
/// around sunrise and sunset, and whether to paint the plain sun. Without
/// it, the sky is left for the characters.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sky {
    pub night: f32,
    pub dusk: f32,
    pub sun: bool,
}

impl Sky {
    /// Dawn as it always was.
    pub const PLAIN: Sky = Sky { night: 0.0, dusk: 0.0, sun: true };

    fn hills(&self) -> [Hill; 4] {
        HILLS.map(|(day, night, base, waves)| Hill { color: mix(hex(day), hex(night), self.night), base, waves })
    }
}

/// The top edge of hill `i` (0 is the furthest) at `x`, both 0..1.
pub fn hill(i: usize, x: f32) -> f32 {
    let (_, _, base, waves) = HILLS[i];
    Hill { color: (0.0, 0.0, 0.0), base, waves }.edge(x)
}

/// The hills over one pixel: their colour, premultiplied, and coverage.
fn hills_over(hills: &[Hill; 4], edge: impl Fn(usize) -> f32, yf: f32, hf: f32) -> (Rgb, f32) {
    let (mut c, mut a) = ((0.0, 0.0, 0.0), 0.0);
    for (i, hl) in hills.iter().enumerate() {
        let e = edge(i);
        let cov = (yf - e + 0.5).clamp(0.0, 1.0);
        if cov > 0.0 {
            // Each band darkens a touch towards its bottom for depth.
            let depth = ((yf - e) / (hf * 0.12)).clamp(0.0, 1.0) * 0.06;
            c = mix(c, mix(hl.color, (0.0, 0.0, 0.0), depth), cov);
            a += (1.0 - a) * cov;
        }
    }
    (c, a)
}

/// The hills alone over the rectangle (x0, y0, cw, ch) of a `w` by `h`
/// wallpaper, as premultiplied RGBA: what a character rises from behind.
pub fn hills_at(sky: Sky, w: u32, h: u32, (x0, y0, cw, ch): (i32, i32, u32, u32)) -> Vec<u8> {
    let (wf, hf) = (w as f32, h as f32);
    let hills = sky.hills();
    let mut out = vec![0u8; (cw * ch * 4) as usize];
    for x in 0..cw {
        let xf = (x0 + x as i32) as f32 + 0.5;
        let edges: [f32; 4] = std::array::from_fn(|i| hills[i].edge(xf / wf) * hf);
        for y in 0..ch {
            let (c, a) = hills_over(&hills, |i| edges[i], (y0 + y as i32) as f32 + 0.5, hf);
            let o = ((y * cw + x) * 4) as usize;
            out[o..o + 4].copy_from_slice(&[c.0 as u8, c.1 as u8, c.2 as u8, (a * 255.0) as u8]);
        }
    }
    out
}

pub fn paint(px: &mut [Bgra], w: u32, h: u32, sky: Sky) {
    let (wf, hf) = (w as f32, h as f32);
    let tone = |day: u32, dusk: u32, night: u32| mix(mix(hex(day), hex(dusk), sky.dusk), hex(night), sky.night * (1.0 - sky.dusk * 0.35));
    // Night stays light enough for the menu bar's dark text.
    let sky_top = tone(0xF6F0E7, 0xF3DDD2, 0xAEB4D6);
    let sky_low = tone(0xF4ECE1, 0xF7C9A2, 0xD9CFE0);
    let sun = hex(0xEBB07A);
    let sun_core = hex(0xEDB27E);
    let hills = sky.hills();
    // Sun: right of centre, partly behind the first hill.
    let (scx, scy, sr) = (0.745 * wf, 0.36 * hf, 0.088 * wf.min(hf * 1.6));

    let edges: Vec<Vec<f32>> = hills.iter().map(|hl| (0..w).map(|x| hl.edge((x as f32 + 0.5) / wf) * hf).collect()).collect();

    for y in 0..h {
        let yf = y as f32 + 0.5;
        let ground = mix(sky_top, sky_low, (yf / (hf * 0.6)).min(1.0));
        let row = &mut px[(y * w) as usize..((y + 1) * w) as usize];
        for (x, p) in row.iter_mut().enumerate() {
            let xf = x as f32 + 0.5;
            let mut c = ground;
            if sky.sun {
                // Sun disc with a soft edge and a faint warm glow around it.
                let d = ((xf - scx).powi(2) + (yf - scy).powi(2)).sqrt();
                let glow = (1.0 - ((d - sr) / (sr * 0.9)).clamp(0.0, 1.0)).powi(2) * 0.10;
                c = mix(c, sun, glow);
                let disc = (sr - d + 0.5).clamp(0.0, 1.0);
                let core = mix(sun_core, sun, (d / sr).clamp(0.0, 1.0));
                c = mix(c, core, disc);
            }
            let (hc, a) = hills_over(&hills, |i| edges[i][x], yf, hf);
            c = (hc.0 + c.0 * (1.0 - a), hc.1 + c.1 * (1.0 - a), hc.2 + c.2 * (1.0 - a));
            *p = Bgra { b: c.2 as u8, g: c.1 as u8, r: c.0 as u8, a: 255 };
        }
    }
    if sky.night > 0.3 {
        stars(px, w, h, (sky.night - 0.3) / 0.7);
    }
}

/// A few soft stars over the hills, always in the same places.
fn stars(px: &mut [Bgra], w: u32, h: u32, strength: f32) {
    let (wf, hf) = (w as f32, h as f32);
    let mut seed = 7u32;
    let mut next = || {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        (seed >> 16) as f32 / 65536.0
    };
    for _ in 0..46 {
        let (x, y, r) = (next() * wf, (0.06 + next() * 0.42) * hf, (0.7 + next() * 1.1) * hf / 900.0);
        let reach = r.ceil() as i32 + 1;
        for yy in (y as i32 - reach).max(0)..=(y as i32 + reach).min(h as i32 - 1) {
            for xx in (x as i32 - reach).max(0)..=(x as i32 + reach).min(w as i32 - 1) {
                let d = ((xx as f32 + 0.5 - x).powi(2) + (yy as f32 + 0.5 - y).powi(2)).sqrt();
                let a = (r - d + 0.5).clamp(0.0, 1.0) * 0.85 * strength;
                let p = &mut px[(yy as u32 * w + xx as u32) as usize];
                let f = |v: u8| (v as f32 + (255.0 - v as f32) * a) as u8;
                *p = Bgra { b: f(p.b), g: f(p.g), r: f(p.r), a: 255 };
            }
        }
    }
}
