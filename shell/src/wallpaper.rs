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

pub fn paint(px: &mut [Bgra], w: u32, h: u32) {
    let (wf, hf) = (w as f32, h as f32);
    let sky_top = hex(0xF6F0E7);
    let sky_low = hex(0xF4ECE1);
    let sun = hex(0xEBB07A);
    let sun_core = hex(0xEDB27E);
    let hills = [
        Hill { color: hex(0xDDAA86), base: 0.565, waves: [(0.035, 0.75, 1.9), (0.012, 1.9, 0.4), (0.006, 3.7, 2.2)] },
        Hill { color: hex(0xC07A57), base: 0.665, waves: [(0.030, 0.85, 2.9), (0.010, 2.1, 1.1), (0.005, 4.3, 0.2)] },
        Hill { color: hex(0x6F8C6B), base: 0.775, waves: [(0.024, 1.05, 0.2), (0.009, 2.4, 2.6), (0.004, 5.1, 1.3)] },
        Hill { color: hex(0x2F5D46), base: 0.865, waves: [(0.018, 1.2, 1.4), (0.008, 2.8, 0.3), (0.003, 5.9, 2.0)] },
    ];
    // Sun: right of centre, partly behind the first hill.
    let (scx, scy, sr) = (0.745 * wf, 0.36 * hf, 0.088 * wf.min(hf * 1.6));

    let edges: Vec<Vec<f32>> = hills.iter().map(|hl| (0..w).map(|x| hl.edge((x as f32 + 0.5) / wf) * hf).collect()).collect();

    for y in 0..h {
        let yf = y as f32 + 0.5;
        let sky = mix(sky_top, sky_low, (yf / (hf * 0.6)).min(1.0));
        let row = &mut px[(y * w) as usize..((y + 1) * w) as usize];
        for (x, p) in row.iter_mut().enumerate() {
            let xf = x as f32 + 0.5;
            let mut c = sky;
            // Sun disc with a soft edge and a faint warm glow around it.
            let d = ((xf - scx).powi(2) + (yf - scy).powi(2)).sqrt();
            let glow = (1.0 - ((d - sr) / (sr * 0.9)).clamp(0.0, 1.0)).powi(2) * 0.10;
            c = mix(c, sun, glow);
            let disc = (sr - d + 0.5).clamp(0.0, 1.0);
            let core = mix(sun_core, sun, (d / sr).clamp(0.0, 1.0));
            c = mix(c, core, disc);
            for (i, hl) in hills.iter().enumerate() {
                let e = edges[i][x];
                let cov = (yf - e + 0.5).clamp(0.0, 1.0);
                if cov > 0.0 {
                    // Each band darkens a touch towards its bottom for depth.
                    let depth = ((yf - e) / (hf * 0.12)).clamp(0.0, 1.0) * 0.06;
                    let col = mix(hl.color, (0.0, 0.0, 0.0), depth);
                    c = mix(c, col, cov);
                }
            }
            *p = Bgra { b: c.2 as u8, g: c.1 as u8, r: c.0 as u8, a: 255 };
        }
    }
}
