//! Close and minimise animations.
//!
//! A window that closes or minimises is gone from the space at once, so
//! just before that it is drawn (with its title bar and shadow) into a
//! texture: its "ghost". The ghost then shrinks and fades where the window
//! was (close), or shrinks and slides towards the dock (minimise).
//!
//! `KALPA_ANIM_SPEED` scales every animation's speed (0.1 = ten times
//! slower), for looking at them closely.

use crate::{
    deco, render,
    state::Kalpa,
    win,
};
use smithay::{
    backend::{
        allocator::Fourcc,
        renderer::{
            damage::OutputDamageTracker,
            element::{
                texture::{TextureBuffer, TextureRenderElement},
                utils::RescaleRenderElement,
                Kind,
            },
            gles::GlesTexture,
            Bind, Offscreen,
        },
    },
    desktop::Window,
    utils::{Logical, Physical, Point, Rectangle, Size, Transform},
};
use std::{
    sync::OnceLock,
    time::{Duration, Instant},
};

/// How fast animations run (1 = as designed).
pub fn anim_speed() -> f64 {
    static SPEED: OnceLock<f64> = OnceLock::new();
    *SPEED.get_or_init(|| {
        std::env::var("KALPA_ANIM_SPEED").ok().and_then(|v| v.parse::<f64>().ok()).filter(|v| *v > 0.0).unwrap_or(1.0)
    })
}

/// Seconds of animation time since `since`.
pub fn anim_secs(now: Instant, since: Instant) -> f64 {
    now.saturating_duration_since(since).as_secs_f64() * anim_speed()
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum GhostKind {
    Close,
    Minimize,
}

const CLOSE_SECS: f64 = 0.2;
const MINIMIZE_SECS: f64 = 0.34;
/// Room around the window for its shadow, in logical pixels.
const MARGIN: i32 = 56;

pub struct Ghost {
    kind: GhostKind,
    /// What the texture covers, in global logical coordinates.
    area: Rectangle<i32, Logical>,
    buffer: TextureBuffer<GlesTexture>,
    px: Size<i32, Physical>,
    started: Instant,
    /// Minimise: where the window goes (global logical).
    target: Point<f64, Logical>,
}

pub type GhostElement = RescaleRenderElement<TextureRenderElement<GlesTexture>>;

fn ease_in(t: f64) -> f64 {
    t * t
}

fn ease_in_out(t: f64) -> f64 {
    if t < 0.5 {
        4.0 * t * t * t
    } else {
        1.0 - (-2.0 * t + 2.0).powi(3) / 2.0
    }
}

impl Ghost {
    fn secs(&self) -> f64 {
        match self.kind {
            GhostKind::Close => CLOSE_SECS,
            GhostKind::Minimize => MINIMIZE_SECS,
        }
    }

    pub fn done(&self, now: Instant) -> bool {
        anim_secs(now, self.started) >= self.secs()
    }

    pub fn area(&self) -> Rectangle<i32, Logical> {
        self.area
    }

    /// The ghost on an output at `out_loc` drawn at `scale`; None once it's over.
    pub fn element(&self, out_loc: Point<i32, Logical>, scale: f64, now: Instant) -> Option<GhostElement> {
        let t = anim_secs(now, self.started) / self.secs();
        if t >= 1.0 {
            return None;
        }
        let size = self.area.size.to_f64();
        let local = (self.area.loc - out_loc).to_f64();
        let (shrink, alpha, offset) = match self.kind {
            GhostKind::Close => {
                let e = ease_in(t);
                (1.0 - 0.07 * e, 1.0 - e, Point::<f64, Logical>::default())
            }
            GhostKind::Minimize => {
                let e = ease_in_out(t);
                let center = self.area.loc.to_f64() + Point::from((size.w / 2.0, size.h / 2.0));
                (1.0 - 0.86 * e, 1.0 - ease_in(t).powi(2), (self.target - center).upscale(e))
            }
        };
        let loc = local + offset;
        let src = Rectangle::<f64, Logical>::from_size((self.px.w as f64, self.px.h as f64).into());
        let el = TextureRenderElement::from_texture_buffer(
            loc.to_physical(scale),
            &self.buffer,
            Some(alpha as f32),
            Some(src),
            Some(self.area.size),
            Kind::Unspecified,
        );
        let center = (loc + Point::from((size.w / 2.0, size.h / 2.0))).to_physical(scale).to_i32_round();
        Some(RescaleRenderElement::from_element(el, center, shrink))
    }
}

impl Kalpa {
    /// Take a snapshot of `w` as it looks now, to animate it going away.
    /// Call before the window leaves the space.
    pub fn ghost(&mut self, w: &Window, kind: GhostKind) {
        // In Game Mode the next thing is there at once.
        if win::is_override_redirect(w) || self.game.on {
            return;
        }
        let Some(loc) = self.space.element_location(w) else { return };
        let Some(output) = self.space.outputs_for_element(w).into_iter().next() else { return };
        let Some(out_geo) = self.space.output_geometry(&output) else { return };
        let scale = output.current_scale().fractional_scale();
        let geo = w.geometry();
        let tb = if deco::is_ssd(w) { deco::TITLEBAR } else { 0 };
        let area = Rectangle::<i32, Logical>::new(
            (loc.x - MARGIN, loc.y - tb - MARGIN).into(),
            (geo.size.w + 2 * MARGIN, geo.size.h + tb + 2 * MARGIN).into(),
        );
        let px = area.size.to_physical_precise_round(scale);
        if px.w <= 0 || px.h <= 0 || px.w > 16384 || px.h > 16384 {
            return;
        }
        let focused = self.focused_window().as_ref() == Some(w);
        let Some(mut backend) = self.backend.take() else { return };
        let made = backend.parts().and_then(|(renderer, shaders, _)| {
            // Far in the future: past any opening animation.
            let later = Instant::now() + Duration::from_secs(3600);
            let (elems, _) = render::window_elements(renderer, shaders, self, w, area.loc, scale, focused, later, crate::colour::Target::Sdr);
            if elems.is_empty() {
                return None;
            }
            let mut tex: GlesTexture = Offscreen::<GlesTexture>::create_buffer(renderer, Fourcc::Abgr8888, (px.w, px.h).into()).ok()?;
            {
                let mut fb = renderer.bind(&mut tex).ok()?;
                let mut damage = OutputDamageTracker::new(px, scale, Transform::Normal);
                damage.render_output(renderer, &mut fb, 0, &elems, [0.0, 0.0, 0.0, 0.0]).ok()?;
            }
            Some(TextureBuffer::from_texture(renderer, tex, 1, Transform::Normal, None))
        });
        self.backend = Some(backend);
        let Some(buffer) = made else { return };
        // The dock: centred at the bottom of the window's screen.
        let target = Point::<f64, Logical>::from((
            out_geo.loc.x as f64 + out_geo.size.w as f64 / 2.0,
            out_geo.loc.y as f64 + out_geo.size.h as f64 - 40.0,
        ));
        self.ghosts.push(Ghost { kind, area, buffer, px, started: Instant::now(), target });
        self.queue_redraw();
    }
}
