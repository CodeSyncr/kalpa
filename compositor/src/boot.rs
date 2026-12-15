//! The boot screen (ADR-0019): Kalpa's logo on black, the same pixels at the
//! same place as the firmware splash and the kernel's logo before it, so the
//! logo stays put from power-on. It stays until the shell's wallpaper, menu
//! bar and dock have drawn, then fades into the desktop.

use crate::render::OutElem;
use smithay::{
    backend::{
        allocator::Fourcc,
        renderer::{
            element::{
                memory::{MemoryRenderBuffer, MemoryRenderBufferRenderElement},
                solid::SolidColorRenderElement,
                Id, Kind,
            },
            gles::GlesRenderer,
            utils::{with_renderer_surface_state, CommitCounter},
        },
    },
    desktop::layer_map_for_output,
    output::Output,
    utils::{Point, Rectangle, Size, Transform},
};
use std::{
    cell::Cell,
    time::{Duration, Instant},
};

/// Made by tools/brand/bootlogo.swift: "KA8\0", width, height, coverage.
static LOGO: &[u8] = include_bytes!("../assets/boot-logo.a8");
/// Kalpa Dawn's paper colour, as in the splash.
const INK: [f32; 3] = [244.0 / 255.0, 236.0 / 255.0, 225.0 / 255.0];
/// The shell's surfaces that make the desktop look finished.
const SHELL: [&str; 3] = ["kalpa-wallpaper", "kalpa-menubar", "kalpa-dock"];
/// Let the shell's first frames settle before fading.
const SETTLE: Duration = Duration::from_millis(150);
/// Fade anyway if the shell never shows.
const GIVE_UP: Duration = Duration::from_secs(12);
const LOGO_FADE: f64 = 0.25;
const FADE: f64 = 0.7;

pub struct BootScreen {
    logo: MemoryRenderBuffer,
    logo_size: (i32, i32),
    black: Id,
    started: Instant,
    shell_up: Cell<Option<Instant>>,
}

impl BootScreen {
    pub fn new() -> Option<BootScreen> {
        let (w, h) = match LOGO {
            [b'K', b'A', b'8', 0, rest @ ..] if rest.len() >= 8 => (
                u32::from_le_bytes(rest[0..4].try_into().ok()?) as usize,
                u32::from_le_bytes(rest[4..8].try_into().ok()?) as usize,
            ),
            _ => return None,
        };
        let cover = LOGO.get(12..12 + w * h)?;
        // Premultiplied ARGB8888, little-endian: B, G, R, A.
        let mut px = Vec::with_capacity(w * h * 4);
        for &a in cover {
            let f = a as f32 / 255.0;
            px.extend_from_slice(&[(INK[2] * f * 255.0) as u8, (INK[1] * f * 255.0) as u8, (INK[0] * f * 255.0) as u8, a]);
        }
        let logo = MemoryRenderBuffer::from_slice(&px, Fourcc::Argb8888, (w as i32, h as i32), 1, Transform::Normal, None);
        Some(BootScreen { logo, logo_size: (w as i32, h as i32), black: Id::new(), started: Instant::now(), shell_up: Cell::new(None) })
    }

    /// Opacity of the black and of the logo at `now`; None once the desktop shows.
    fn alphas(&self, output: &Output, now: Instant) -> Option<(f32, f32)> {
        let up = match self.shell_up.get() {
            Some(t) => t,
            None => {
                let map = layer_map_for_output(output);
                let drawn = SHELL.iter().all(|ns| {
                    map.layers().any(|l| {
                        l.namespace() == *ns && with_renderer_surface_state(l.wl_surface(), |s| s.buffer().is_some()).unwrap_or(false)
                    })
                });
                if !drawn && now.duration_since(self.started) < GIVE_UP {
                    return Some((1.0, 1.0));
                }
                if !drawn {
                    tracing::warn!("the shell did not show within {GIVE_UP:?}; leaving the boot screen");
                }
                let t = now + if drawn { SETTLE } else { Duration::ZERO };
                self.shell_up.set(Some(t));
                t
            }
        };
        if now < up {
            return Some((1.0, 1.0));
        }
        let t = now.duration_since(up).as_secs_f64();
        if t >= FADE {
            return None;
        }
        let ease_out = |x: f64| 1.0 - (1.0 - x.clamp(0.0, 1.0)).powi(3);
        let logo = 1.0 - ease_out(t / LOGO_FADE);
        let black = 1.0 - ease_out((t - 0.1) / (FADE - 0.1));
        Some((black as f32, logo as f32))
    }

    /// The boot screen's elements, front first; none once it is over. Locks
    /// the output's layer map: call it while nothing else holds that lock.
    pub fn elements(&self, renderer: &mut GlesRenderer, output: &Output, scale: f64, now: Instant) -> Vec<OutElem> {
        let Some((black, logo)) = self.alphas(output, now) else { return Vec::new() };
        let Some(mode) = output.current_mode() else { return Vec::new() };
        let mut out = Vec::new();
        // Centred in device pixels with integer division, as systemd-stub and
        // fbcon do, so all three land on the same pixels.
        let (w, h) = self.logo_size;
        let at = Point::from((((mode.size.w - w) / 2) as f64, ((mode.size.h - h) / 2) as f64));
        let size = Size::from(((w as f64 / scale).round() as i32, (h as f64 / scale).round() as i32));
        if logo > 0.0 {
            if let Ok(e) = MemoryRenderBufferRenderElement::from_buffer(renderer, at, &self.logo, Some(logo), None, Some(size), Kind::Unspecified) {
                out.push(OutElem::Memory(e));
            }
        }
        let commit = CommitCounter::from((black * 1000.0) as usize);
        out.push(OutElem::Solid(SolidColorRenderElement::new(
            self.black.clone(),
            Rectangle::from_size(mode.size),
            commit,
            [0.0, 0.0, 0.0, black],
            Kind::Unspecified,
        )));
        out
    }
}
