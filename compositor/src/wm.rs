//! Window management beyond focus: snap zones and spaces.
//!
//! Snap zones: halves, quarters and maximized. Super+arrows move a window
//! between them on a 2 × 2 grid (Left then Up gives the top-left quarter,
//! Up from nothing maximizes, Down from maximized restores, Down from
//! nothing minimizes). Dragging a window's pointer to a screen edge snaps it
//! to that half, to a corner snaps it to that quarter, to the top edge
//! maximizes; a preview shows where it will land.
//!
//! Spaces: four virtual desktops. Super+1…4 shows one, Super+Shift+1…4
//! sends the focused window there, Ctrl+Super+Left/Right steps through them.

use crate::{
    deco,
    state::{win_data, Kalpa},
    win,
};
use smithay::{
    desktop::Window,
    utils::{Logical, Point, Rectangle},
};
use std::time::Instant;

pub const SPACES: usize = 4;
const GAP: i32 = 8;
/// How close to a screen edge the pointer must be to snap.
const EDGE: f64 = 4.0;
/// How far from a corner still counts as the corner.
const CORNER: f64 = 64.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Zone {
    Left,
    Right,
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
    Maximized,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dir {
    Left,
    Right,
    Up,
    Down,
}

/// The content rectangle (below a title bar `tb` tall) of `zone` in `area`.
pub fn zone_in(area: Rectangle<i32, Logical>, tb: i32, zone: Zone) -> Rectangle<i32, Logical> {
    let half_w = (area.size.w - 3 * GAP) / 2;
    let half_h = (area.size.h - 3 * GAP) / 2;
    let left = area.loc.x + GAP;
    let right = area.loc.x + 2 * GAP + half_w;
    let top = area.loc.y + GAP;
    let bottom = area.loc.y + 2 * GAP + half_h;
    let full_h = area.size.h - 2 * GAP;
    // (x, y, w, h) of the whole frame, title bar included.
    let (x, y, w, h) = match zone {
        Zone::Maximized => (left, top, area.size.w - 2 * GAP, full_h),
        Zone::Left => (left, top, half_w, full_h),
        Zone::Right => (right, top, half_w, full_h),
        Zone::TopLeft => (left, top, half_w, half_h),
        Zone::TopRight => (right, top, half_w, half_h),
        Zone::BottomLeft => (left, bottom, half_w, half_h),
        Zone::BottomRight => (right, bottom, half_w, half_h),
    };
    Rectangle::new((x, y + tb).into(), (w, (h - tb).max(1)).into())
}

/// Where Super+`dir` takes a window snapped to `zone` (None: not snapped).
/// `Err(())` means minimize, `Ok(None)` restore.
pub fn next_zone(zone: Option<Zone>, dir: Dir) -> Result<Option<Zone>, ()> {
    use Zone::*;
    Ok(Some(match (zone, dir) {
        (None | Some(Maximized), Dir::Left) => Left,
        (None | Some(Maximized), Dir::Right) => Right,
        (None, Dir::Up) => Maximized,
        (None, Dir::Down) => return Err(()),
        (Some(Maximized), Dir::Up) => Maximized,
        (Some(Maximized), Dir::Down) => return Ok(None),

        (Some(Right), Dir::Left) | (Some(Left), Dir::Left) => Left,
        (Some(Left), Dir::Right) | (Some(Right), Dir::Right) => Right,
        (Some(Left), Dir::Up) => TopLeft,
        (Some(Right), Dir::Up) => TopRight,
        (Some(Left), Dir::Down) => BottomLeft,
        (Some(Right), Dir::Down) => BottomRight,

        (Some(TopLeft | TopRight), Dir::Left) => TopLeft,
        (Some(TopLeft | TopRight), Dir::Right) => TopRight,
        (Some(BottomLeft | BottomRight), Dir::Left) => BottomLeft,
        (Some(BottomLeft | BottomRight), Dir::Right) => BottomRight,
        (Some(TopLeft), Dir::Up) | (Some(TopRight), Dir::Up) => Maximized,
        (Some(TopLeft), Dir::Down) => Left,
        (Some(TopRight), Dir::Down) => Right,
        (Some(BottomLeft), Dir::Up) => Left,
        (Some(BottomRight), Dir::Up) => Right,
        (Some(z @ (BottomLeft | BottomRight)), Dir::Down) => z,
    }))
}

/// The zone a window dragged with the pointer at `pos` would snap to, on an
/// output at `out` whose usable area starts at `usable_top`.
pub fn drag_zone(out: Rectangle<i32, Logical>, usable_top: i32, pos: Point<f64, Logical>) -> Option<Zone> {
    let o = out.to_f64();
    let left = pos.x <= o.loc.x + EDGE;
    let right = pos.x >= o.loc.x + o.size.w - 1.0 - EDGE;
    let top_corner = pos.y <= o.loc.y + CORNER.max((usable_top as f64 - o.loc.y) + CORNER / 2.0);
    let bottom_corner = pos.y >= o.loc.y + o.size.h - CORNER;
    match (left, right) {
        (true, _) if top_corner => Some(Zone::TopLeft),
        (true, _) if bottom_corner => Some(Zone::BottomLeft),
        (true, _) => Some(Zone::Left),
        (_, true) if top_corner => Some(Zone::TopRight),
        (_, true) if bottom_corner => Some(Zone::BottomRight),
        (_, true) => Some(Zone::Right),
        _ if pos.y <= usable_top as f64 + EDGE => Some(Zone::Maximized),
        _ => None,
    }
}

impl Kalpa {
    /// The content rectangle for `zone` on the output `w` is on.
    pub fn zone_rect(&self, w: &Window, zone: Zone) -> Rectangle<i32, Logical> {
        zone_in(self.usable_area_for(w), deco::titlebar_height(w), zone)
    }

    pub fn snap_to(&mut self, w: &Window, zone: Zone) {
        if self.game.on {
            return;
        }
        let cur = self.current_rect(w);
        win_data(w, |d| {
            if d.restore.is_none() {
                d.restore = Some(cur);
            }
            d.zone = Some(zone);
        });
        let rect = self.zone_rect(w, zone);
        self.set_window_rect(w, rect, zone == Zone::Maximized);
    }

    /// Full screen on the window's output, or back to where it was. A window
    /// not shown yet goes full screen when it shows (`map_new_window`).
    pub fn set_fullscreen(&mut self, w: &Window, on: bool) {
        // In Game Mode everything stays full screen, whatever the app asks.
        if on == win_data(w, |d| d.fullscreen.is_some()) || (!on && self.game.on) {
            return;
        }
        if !self.space.elements().any(|e| e == w) {
            let geo = self.output().and_then(|o| self.space.output_geometry(&o));
            if let (true, Some(geo)) = (on, geo) {
                win_data(w, |d| d.fullscreen = Some((geo, None)));
                win::set_fullscreen(w, true, self.game_rect(w, geo));
            } else if !on {
                win_data(w, |d| d.fullscreen = None);
            }
            return;
        }
        if on {
            let output = self.space.outputs_for_element(w).into_iter().next().or_else(|| self.output());
            let Some(geo) = output.and_then(|o| self.space.output_geometry(&o)) else { return };
            let cur = self.current_rect(w);
            win_data(w, |d| d.fullscreen = Some((cur, d.zone)));
            win::set_fullscreen(w, true, self.game_rect(w, geo));
            self.space.map_element(w.clone(), geo.loc, true);
        } else {
            let Some((rect, zone)) = win_data(w, |d| {
                d.peek = None;
                d.fullscreen.take()
            }) else {
                return;
            };
            win::set_fullscreen(w, false, rect);
            match zone {
                Some(z) => self.snap_to(w, z),
                None => self.set_window_rect(w, rect, false),
            }
        }
        self.queue_redraw();
    }

    /// The title bar's third button: full screen on or off.
    pub fn toggle_fullscreen(&mut self, w: &Window) {
        let on = !crate::state::is_fullscreen(w);
        self.set_fullscreen(w, on);
    }

    /// Back to the size and place before it was snapped.
    pub fn unsnap(&mut self, w: &Window) {
        win_data(w, |d| d.zone = None);
        if let Some(r) = win_data(w, |d| d.restore.take()) {
            self.set_window_rect(w, r, false);
        }
    }

    /// Super+arrow on the focused window.
    pub fn snap_key(&mut self, w: &Window, dir: Dir) {
        let zone = win_data(w, |d| d.zone);
        match next_zone(zone, dir) {
            Ok(Some(z)) => self.snap_to(w, z),
            Ok(None) => self.unsnap(w),
            Err(()) => self.minimize(w),
        }
    }

    /// While a window is dragged: show where it would snap.
    pub fn update_snap_preview(&mut self, w: &Window, pos: Point<f64, Logical>) -> Option<Zone> {
        let out = self.output_at(pos);
        let zone = out.as_ref().and_then(|o| {
            let geo = self.space.output_geometry(o)?;
            let usable = self.usable_area_on(o);
            drag_zone(geo, usable.loc.y, pos)
        });
        let preview = zone.zip(out).map(|(z, o)| {
            let tb = deco::titlebar_height(w);
            let r = zone_in(self.usable_area_on(&o), tb, z);
            Rectangle::new((r.loc.x, r.loc.y - tb).into(), (r.size.w, r.size.h + tb).into())
        });
        if preview != self.snap_preview {
            self.snap_preview = preview;
            self.queue_redraw();
        }
        zone
    }

    // ------------------------------------------------------------- spaces

    pub fn switch_space(&mut self, n: usize) {
        if n == self.current_space || n >= SPACES || self.lock.is_locked() || self.game.on {
            return;
        }
        let showing: Vec<Window> = self.space.elements().filter(|w| !win::is_override_redirect(w)).cloned().collect();
        for w in showing {
            let loc = self.space.element_location(&w).unwrap_or_default();
            self.space.unmap_elem(&w);
            self.hidden.push((w, loc));
        }
        let (show, keep): (Vec<_>, Vec<_>) =
            std::mem::take(&mut self.hidden).into_iter().partition(|(w, _)| win_data(w, |d| d.space_index) == n);
        self.hidden = keep;
        for (w, loc) in show {
            win_data(&w, |d| d.opened = Some(Instant::now()));
            self.space.map_element(w, loc, false);
        }
        self.current_space = n;
        tracing::info!("space {}", n + 1);
        self.focus_top();
        self.refresh_foreign();
        self.queue_redraw();
    }

    pub fn step_space(&mut self, forward: bool) {
        let n = if forward { (self.current_space + 1).min(SPACES - 1) } else { self.current_space.saturating_sub(1) };
        self.switch_space(n);
    }

    pub fn move_to_space(&mut self, w: &Window, n: usize) {
        if n == self.current_space || n >= SPACES || self.game.on {
            return;
        }
        let loc = self.space.element_location(w).unwrap_or_default();
        self.space.unmap_elem(w);
        win_data(w, |d| d.space_index = n);
        self.hidden.push((w.clone(), loc));
        self.focus_top();
        self.refresh_foreign();
        self.queue_redraw();
    }

    /// Show the space a window is on (activating a window from the dock).
    pub fn show_space_of(&mut self, w: &Window) {
        let n = win_data(w, |d| d.space_index);
        if n != self.current_space && self.hidden.iter().any(|(h, _)| h == w) {
            self.switch_space(n);
        }
    }

    /// Every window the dock should know about, and whether each is minimized
    /// (windows on other spaces count as such).
    pub fn refresh_foreign(&mut self) {
        let focused = self.focused_window();
        let mut all: Vec<(Window, bool)> = self.space.elements().filter(|w| !win::is_override_redirect(w)).map(|w| (w.clone(), false)).collect();
        all.extend(self.minimized.iter().map(|w| (w.clone(), true)));
        all.extend(self.hidden.iter().map(|(w, _)| (w.clone(), true)));
        self.foreign.refresh(&all, focused.as_ref());
    }

    /// `touch $XDG_RUNTIME_DIR/kalpa-dump-windows`: within a second, one log line per window, for tests (Gate 4 checks apps draw
    /// at the output's real resolution): app id, title, whether it is X11,
    /// its size in logical pixels and its buffer's size in real ones.
    pub fn dump_windows(&self) {
        tracing::info!("windows: {} on space {}, scale {}", self.space.elements().count(), self.current_space + 1, self.scale);
        for w in self.space.elements() {
            let geo = w.geometry();
            let buffer = win::surface(w)
                .and_then(|s| {
                    smithay::backend::renderer::utils::with_renderer_surface_state(&s, |st| {
                        st.buffer_size().zip(st.surface_size())
                    })
                })
                .flatten();
            let (bw, bh, sw, sh) = buffer.map(|(b, s)| (b.w, b.h, s.w, s.h)).unwrap_or_default();
            let ratio = if sw > 0 { bw as f64 / sw as f64 } else { 0.0 };
            let loc = self.space.element_location(w).unwrap_or_default();
            tracing::info!(
                "window app_id={:?} title={:?} x11={} at={},{} size={}x{} surface={}x{} buffer={}x{} ratio={:.2} zone={:?} ssd={}",
                win::app_id(w),
                win::title(w),
                w.is_x11(),
                loc.x,
                loc.y,
                geo.size.w,
                geo.size.h,
                sw,
                sh,
                bw,
                bh,
                ratio,
                win_data(w, |d| d.zone),
                crate::deco::wants_ssd(w)
            );
        }
        for o in self.space.outputs() {
            let g = self.space.output_geometry(o).unwrap_or_default();
            tracing::info!("output {} at {},{} size {}x{} (logical)", o.name(), g.loc.x, g.loc.y, g.size.w, g.size.h);
        }
        tracing::info!("frames: {}", self.timing.summary());
    }

    /// Forget a window that is gone, wherever it was.
    pub fn forget_window(&mut self, w: &Window) {
        self.space.unmap_elem(w);
        self.unmapped.retain(|x| x != w);
        self.minimized.retain(|x| x != w);
        self.hidden.retain(|(x, _)| x != w);
        self.keep_library();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quarters_from_halves() {
        assert_eq!(next_zone(Some(Zone::Left), Dir::Up), Ok(Some(Zone::TopLeft)));
        assert_eq!(next_zone(Some(Zone::Right), Dir::Down), Ok(Some(Zone::BottomRight)));
        assert_eq!(next_zone(Some(Zone::TopLeft), Dir::Right), Ok(Some(Zone::TopRight)));
        assert_eq!(next_zone(Some(Zone::TopRight), Dir::Down), Ok(Some(Zone::Right)));
        assert_eq!(next_zone(None, Dir::Up), Ok(Some(Zone::Maximized)));
        assert_eq!(next_zone(Some(Zone::Maximized), Dir::Down), Ok(None));
        assert_eq!(next_zone(None, Dir::Down), Err(()));
    }

    #[test]
    fn zones_tile_the_area() {
        let area = Rectangle::new((0, 30).into(), (1000, 700).into());
        let tl = zone_in(area, 38, Zone::TopLeft);
        let br = zone_in(area, 38, Zone::BottomRight);
        // Frames (title bar included) don't overlap and keep the gaps.
        assert_eq!(tl.loc.x, GAP);
        assert!(tl.loc.x + tl.size.w + GAP <= br.loc.x);
        assert!(tl.loc.y + tl.size.h + GAP <= br.loc.y - 38);
        assert_eq!(br.loc.x + br.size.w, 1000 - GAP);
        assert_eq!(br.loc.y + br.size.h, 30 + 700 - GAP);
    }

    #[test]
    fn dragging_to_edges() {
        let out = Rectangle::new((0, 0).into(), (1440, 900).into());
        assert_eq!(drag_zone(out, 30, (0.0, 450.0).into()), Some(Zone::Left));
        assert_eq!(drag_zone(out, 30, (1439.0, 450.0).into()), Some(Zone::Right));
        assert_eq!(drag_zone(out, 30, (1.0, 10.0).into()), Some(Zone::TopLeft));
        assert_eq!(drag_zone(out, 30, (1439.0, 899.0).into()), Some(Zone::BottomRight));
        assert_eq!(drag_zone(out, 30, (700.0, 31.0).into()), Some(Zone::Maximized));
        assert_eq!(drag_zone(out, 30, (700.0, 450.0).into()), None);
    }
}
