//! The boot screen (ADR-0019): Kalpa's logo on black, the same pixels at the
//! same place as the firmware splash and the kernel's logo before it, so the
//! logo stays put from power-on. Under it "first light" (dawn.rs, ADR-0024)
//! carries on from kalpa-splash. When the shell's wallpaper, menu bar and dock
//! have drawn, the line lights up fully, then logo and line fade into the
//! desktop.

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
/// The line lighting up fully once the desktop is ready, before the fade.
const FILL: f64 = 0.35;
const LOGO_FADE: f64 = 0.25;
const FADE: f64 = 0.7;

pub struct BootScreen {
    logo: MemoryRenderBuffer,
    logo_size: (i32, i32),
    /// First light's line, redrawn every frame; made for the first output's size.
    track: std::cell::RefCell<Option<(MemoryRenderBuffer, (i32, i32, i32, i32))>>,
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
        Some(BootScreen {
            logo,
            logo_size: (w as i32, h as i32),
            track: std::cell::RefCell::new(None),
            black: Id::new(),
            started: Instant::now(),
            shell_up: Cell::new(None),
        })
    }

    /// Opacity of the black and of the logo, and how lit the line is, at
    /// `now`; None once the desktop shows, or `app`: Game Mode has something to.
    fn alphas(&self, output: &Output, app: bool, now: Instant) -> Option<(f32, f32, f64)> {
        let up = match self.shell_up.get() {
            Some(t) => t,
            None => {
                let map = layer_map_for_output(output);
                let drawn = app || SHELL.iter().all(|ns| {
                    map.layers().any(|l| {
                        l.namespace() == *ns && with_renderer_surface_state(l.wl_surface(), |s| s.buffer().is_some()).unwrap_or(false)
                    })
                });
                if !drawn && now.duration_since(self.started) < GIVE_UP {
                    return Some((1.0, 1.0, 0.0));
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
            return Some((1.0, 1.0, 0.0));
        }
        let ease_out = |x: f64| 1.0 - (1.0 - x.clamp(0.0, 1.0)).powi(3);
        let t = now.duration_since(up).as_secs_f64();
        if t < FILL {
            return Some((1.0, 1.0, ease_out(t / FILL)));
        }
        let t = t - FILL;
        if t >= FADE {
            return None;
        }
        let logo = 1.0 - ease_out(t / LOGO_FADE);
        let black = 1.0 - ease_out((t - 0.1) / (FADE - 0.1));
        Some((black as f32, logo as f32, 1.0))
    }

    /// Whether it has left the screen for good.
    pub fn over(&self, now: Instant) -> bool {
        self.shell_up.get().is_some_and(|up| now >= up + Duration::from_secs_f64(FILL + FADE))
    }

    /// The boot screen's elements, front first; none once it is over. Locks
    /// the output's layer map: call it while nothing else holds that lock.
    pub fn elements(&self, renderer: &mut GlesRenderer, output: &Output, app: bool, scale: f64, now: Instant) -> Vec<OutElem> {
        let Some((black, logo, fill)) = self.alphas(output, app, now) else { return Vec::new() };
        let Some(mode) = output.current_mode() else { return Vec::new() };
        let mut out = Vec::new();
        // Centred in device pixels with integer division, as systemd-stub and
        // fbcon do, so all three land on the same pixels.
        let (w, h) = self.logo_size;
        let at = Point::from((((mode.size.w - w) / 2) as f64, ((mode.size.h - h) / 2) as f64));
        let size = Size::from(((w as f64 / scale).round() as i32, (h as f64 / scale).round() as i32));
        if logo > 0.0 {
            if let Ok(e) = MemoryRenderBufferRenderElement::from_buffer(renderer, at, &self.logo, Some(logo), Some(Rectangle::from_size(Size::from((w as f64, h as f64)))), Some(size), Kind::Unspecified) {
                out.push(OutElem::Memory(e));
            }
            if let Some(e) = self.track_element(renderer, (mode.size.w, mode.size.h), scale, logo, fill) {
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

    /// First light's line under the logo, drawn for this frame.
    fn track_element(&self, renderer: &mut GlesRenderer, screen: (i32, i32), scale: f64, alpha: f32, fill: f64) -> Option<MemoryRenderBufferRenderElement<GlesRenderer>> {
        let rect = crate::dawn::track(screen, self.logo_size);
        let mut slot = self.track.borrow_mut();
        if slot.as_ref().is_none_or(|(_, r)| *r != rect) {
            let buf = MemoryRenderBuffer::new(Fourcc::Argb8888, (rect.2, rect.3), 1, Transform::Normal, None);
            *slot = Some((buf, rect));
        }
        let (buf, (x, y, w, h)) = slot.as_mut()?;
        let (w, h) = (*w, *h);
        let t = crate::dawn::now();
        let _ = buf.render().draw(|px| {
            px.fill(0);
            crate::dawn::draw(px, w as usize, h as usize, w as usize * 4, INK, t, fill);
            Ok::<_, std::convert::Infallible>(vec![Rectangle::from_size((w, h).into())])
        });
        let size = Size::from(((w as f64 / scale).round() as i32, (h as f64 / scale).round() as i32));
        let at = Point::from((*x as f64, *y as f64));
        MemoryRenderBufferRenderElement::from_buffer(renderer, at, buf, Some(alpha), Some(Rectangle::from_size(Size::from((w as f64, h as f64)))), Some(size), Kind::Unspecified).ok()
    }
}
