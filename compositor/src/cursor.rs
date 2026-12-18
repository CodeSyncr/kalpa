//! The default pointer: a dark arrow with a light outline and a soft shadow,
//! drawn from a polygon at the output scale (no cursor theme needed).

use smithay::{
    backend::{allocator::Fourcc, renderer::element::memory::MemoryRenderBuffer},
    utils::{Logical, Point, Transform},
};

/// Arrow outline in logical pixels, tip at (0, 0).
const ARROW: &[(f64, f64)] = &[(0.0, 0.0), (0.0, 17.0), (4.2, 13.2), (7.2, 20.0), (10.0, 18.8), (7.0, 12.2), (12.4, 12.2)];
const SIZE: f64 = 24.0;
/// Where the tip sits inside the image.
const PAD: f64 = 2.0;

pub struct Cursor {
    pub scale: f64,
    pub buffer: MemoryRenderBuffer,
}

impl Cursor {
    pub fn new(scale: f64) -> Cursor {
        let (px, n) = arrow_pixels(scale);
        let buffer = MemoryRenderBuffer::from_slice(&px, Fourcc::Argb8888, (n as i32, n as i32), 1, Transform::Normal, None);
        Cursor { scale, buffer }
    }

    /// The image's offset from the pointer position (the tip is the hotspot).
    pub fn hotspot(&self) -> Point<f64, Logical> {
        Point::from((PAD, PAD))
    }
}

/// The hotspot in pixels at `scale`.
pub fn hotspot(scale: f64) -> (u32, u32) {
    let h = (PAD * scale).round() as u32;
    (h, h)
}

/// The arrow at `scale`: premultiplied ARGB32 (B, G, R, A bytes), `n` × `n`.
/// X11's ARGB32 cursors use the same layout.
pub fn arrow_pixels(scale: f64) -> (Vec<u8>, usize) {
    {
        let n = (SIZE * scale).ceil() as usize;
        let mut px = vec![0u8; n * n * 4];
        let pts: Vec<(f64, f64)> = ARROW.iter().map(|(x, y)| ((x + PAD) * scale, (y + PAD) * scale)).collect();
        let outline = 1.25 * scale;
        for y in 0..n {
            for x in 0..n {
                let p = (x as f64 + 0.5, y as f64 + 0.5);
                let d = sd_polygon(p, &pts);
                // Shadow: the shape offset down by 1px, blurred over 2.5px.
                let ds = sd_polygon((p.0, p.1 - 1.2 * scale), &pts);
                let shadow = 0.28 * (1.0 - smoothstep(-0.5 * scale, 2.6 * scale, ds));
                // Outline band then the dark fill, both anti-aliased.
                let shape = (0.5 - d).clamp(0.0, 1.0);
                let fill = (0.5 - (d + outline)).clamp(0.0, 1.0);
                // Premultiplied: light outline (#FAFAF7) under dark fill (#1C1B19).
                let (lo, dk) = ((250.0, 250.0, 247.0), (28.0, 27.0, 25.0));
                let a_out = shape;
                let mut r = lo.0 * a_out * (1.0 - fill) + dk.0 * fill;
                let mut g = lo.1 * a_out * (1.0 - fill) + dk.1 * fill;
                let mut b = lo.2 * a_out * (1.0 - fill) + dk.2 * fill;
                let mut a = a_out.max(fill);
                // Shadow under everything.
                let sa = shadow * (1.0 - a);
                r += 0.0 * sa;
                g += 0.0 * sa;
                b += 0.0 * sa;
                a += sa;
                let i = (y * n + x) * 4;
                px[i] = b.min(255.0) as u8;
                px[i + 1] = g.min(255.0) as u8;
                px[i + 2] = r.min(255.0) as u8;
                px[i + 3] = (a * 255.0).min(255.0) as u8;
            }
        }
        (px, n)
    }
}

fn smoothstep(e0: f64, e1: f64, x: f64) -> f64 {
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Signed distance to a simple polygon (negative inside).
fn sd_polygon(p: (f64, f64), v: &[(f64, f64)]) -> f64 {
    let mut d = (p.0 - v[0].0).powi(2) + (p.1 - v[0].1).powi(2);
    let mut s = 1.0;
    let n = v.len();
    let mut j = n - 1;
    for i in 0..n {
        let e = (v[j].0 - v[i].0, v[j].1 - v[i].1);
        let w = (p.0 - v[i].0, p.1 - v[i].1);
        let t = ((w.0 * e.0 + w.1 * e.1) / (e.0 * e.0 + e.1 * e.1)).clamp(0.0, 1.0);
        let b = (w.0 - e.0 * t, w.1 - e.1 * t);
        d = d.min(b.0 * b.0 + b.1 * b.1);
        let c = (p.1 >= v[i].1, p.1 < v[j].1, e.0 * w.1 > e.1 * w.0);
        if (c.0 && c.1 && c.2) || (!c.0 && !c.1 && !c.2) {
            s = -s;
        }
        j = i;
    }
    s * d.sqrt()
}
