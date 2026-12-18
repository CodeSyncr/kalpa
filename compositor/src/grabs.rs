//! Pointer grabs: moving a window (title bar drag, Super+drag, xdg or X11
//! move request) and resizing one (frame edges, xdg or X11 resize request).
//! Wayland and X11 windows alike, through `win`.
//!
//! Dropping a dragged window at a screen edge snaps it there (see wm.rs).

use crate::{state::Kalpa, win, wm::Zone};
use smithay::{
    desktop::Window,
    input::pointer::{
        AxisFrame, ButtonEvent, GestureHoldBeginEvent, GestureHoldEndEvent, GesturePinchBeginEvent,
        GesturePinchEndEvent, GesturePinchUpdateEvent, GestureSwipeBeginEvent, GestureSwipeEndEvent,
        GestureSwipeUpdateEvent, GrabStartData, MotionEvent, PointerGrab, PointerInnerHandle,
        RelativeMotionEvent,
    },
    reexports::{wayland_protocols::xdg::shell::server::xdg_toplevel, wayland_server::protocol::wl_surface::WlSurface},
    utils::{Logical, Point, Rectangle, Size},
    wayland::compositor,
};
use std::cell::RefCell;

const BTN_LEFT: u32 = 0x110;

/// Forwarding for the grab events we don't change.
macro_rules! forward_rest {
    () => {
        fn relative_motion(
            &mut self,
            data: &mut Kalpa,
            handle: &mut PointerInnerHandle<'_, Kalpa>,
            focus: Option<(WlSurface, Point<f64, Logical>)>,
            event: &RelativeMotionEvent,
        ) {
            handle.relative_motion(data, focus, event);
        }
        fn axis(&mut self, data: &mut Kalpa, handle: &mut PointerInnerHandle<'_, Kalpa>, details: AxisFrame) {
            handle.axis(data, details)
        }
        fn frame(&mut self, data: &mut Kalpa, handle: &mut PointerInnerHandle<'_, Kalpa>) {
            handle.frame(data);
        }
        fn gesture_swipe_begin(&mut self, d: &mut Kalpa, h: &mut PointerInnerHandle<'_, Kalpa>, e: &GestureSwipeBeginEvent) {
            h.gesture_swipe_begin(d, e)
        }
        fn gesture_swipe_update(&mut self, d: &mut Kalpa, h: &mut PointerInnerHandle<'_, Kalpa>, e: &GestureSwipeUpdateEvent) {
            h.gesture_swipe_update(d, e)
        }
        fn gesture_swipe_end(&mut self, d: &mut Kalpa, h: &mut PointerInnerHandle<'_, Kalpa>, e: &GestureSwipeEndEvent) {
            h.gesture_swipe_end(d, e)
        }
        fn gesture_pinch_begin(&mut self, d: &mut Kalpa, h: &mut PointerInnerHandle<'_, Kalpa>, e: &GesturePinchBeginEvent) {
            h.gesture_pinch_begin(d, e)
        }
        fn gesture_pinch_update(&mut self, d: &mut Kalpa, h: &mut PointerInnerHandle<'_, Kalpa>, e: &GesturePinchUpdateEvent) {
            h.gesture_pinch_update(d, e)
        }
        fn gesture_pinch_end(&mut self, d: &mut Kalpa, h: &mut PointerInnerHandle<'_, Kalpa>, e: &GesturePinchEndEvent) {
            h.gesture_pinch_end(d, e)
        }
        fn gesture_hold_begin(&mut self, d: &mut Kalpa, h: &mut PointerInnerHandle<'_, Kalpa>, e: &GestureHoldBeginEvent) {
            h.gesture_hold_begin(d, e)
        }
        fn gesture_hold_end(&mut self, d: &mut Kalpa, h: &mut PointerInnerHandle<'_, Kalpa>, e: &GestureHoldEndEvent) {
            h.gesture_hold_end(d, e)
        }
        fn start_data(&self) -> &GrabStartData<Kalpa> {
            &self.start_data
        }
        fn unset(&mut self, _data: &mut Kalpa) {}
    };
}

pub struct MoveGrab {
    pub start_data: GrabStartData<Kalpa>,
    pub window: Window,
    pub initial_location: Point<i32, Logical>,
    /// Where it snaps if dropped now.
    pub zone: Option<Zone>,
}

impl MoveGrab {
    pub fn new(start_data: GrabStartData<Kalpa>, window: Window, initial_location: Point<i32, Logical>) -> Self {
        MoveGrab { start_data, window, initial_location, zone: None }
    }
}

impl PointerGrab<Kalpa> for MoveGrab {
    fn motion(
        &mut self,
        data: &mut Kalpa,
        handle: &mut PointerInnerHandle<'_, Kalpa>,
        _focus: Option<(WlSurface, Point<f64, Logical>)>,
        event: &MotionEvent,
    ) {
        handle.motion(data, None, event);
        let delta = event.location - self.start_data.location;
        let mut loc: Point<i32, Logical> = (self.initial_location.to_f64() + delta).to_i32_round();
        // Keep the title bar reachable: never above the menu bar.
        let top = data.usable_area().loc.y + crate::deco::titlebar_height(&self.window);
        loc.y = loc.y.max(top);
        // Dragging a maximized or snapped window restores its size.
        if crate::state::win_data(&self.window, |d| d.zone.is_some()) && (delta.x.abs() > 8.0 || delta.y.abs() > 8.0) {
            data.unmaximize_under_pointer(&self.window, event.location);
            self.initial_location = data.space.element_location(&self.window).unwrap_or(loc);
            self.start_data.location = event.location;
            return;
        }
        data.place(&self.window, loc, true);
        self.zone = data.update_snap_preview(&self.window, event.location);
        data.queue_redraw();
    }

    fn button(&mut self, data: &mut Kalpa, handle: &mut PointerInnerHandle<'_, Kalpa>, event: &ButtonEvent) {
        handle.button(data, event);
        if !handle.current_pressed().contains(&BTN_LEFT) {
            handle.unset_grab(self, data, event.serial, event.time, true);
            if data.snap_preview.take().is_some() {
                data.queue_redraw();
            }
            if let Some(z) = self.zone.take() {
                data.snap_to(&self.window, z);
            }
        }
    }

    forward_rest!();
}

bitflags::bitflags! {
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
    pub struct ResizeEdge: u32 {
        const TOP          = 0b0001;
        const BOTTOM       = 0b0010;
        const LEFT         = 0b0100;
        const RIGHT        = 0b1000;
        const TOP_LEFT     = Self::TOP.bits() | Self::LEFT.bits();
        const BOTTOM_LEFT  = Self::BOTTOM.bits() | Self::LEFT.bits();
        const TOP_RIGHT    = Self::TOP.bits() | Self::RIGHT.bits();
        const BOTTOM_RIGHT = Self::BOTTOM.bits() | Self::RIGHT.bits();
    }
}

impl From<xdg_toplevel::ResizeEdge> for ResizeEdge {
    fn from(x: xdg_toplevel::ResizeEdge) -> Self {
        Self::from_bits(x as u32).unwrap_or(ResizeEdge::BOTTOM_RIGHT)
    }
}

pub struct ResizeGrab {
    pub start_data: GrabStartData<Kalpa>,
    window: Window,
    edges: ResizeEdge,
    initial_rect: Rectangle<i32, Logical>,
    last_size: Size<i32, Logical>,
}

impl ResizeGrab {
    pub fn start(start_data: GrabStartData<Kalpa>, window: Window, edges: ResizeEdge, initial_rect: Rectangle<i32, Logical>) -> Self {
        if let Some(t) = window.toplevel() {
            ResizeState::with(t.wl_surface(), |s| *s = ResizeState::Resizing { edges, initial_rect });
        }
        // Resizing by hand ends a snap; the window keeps its snapped size to start from.
        crate::state::win_data(&window, |d| {
            d.zone = None;
            d.restore = None;
        });
        win::set_resizing(&window, true);
        ResizeGrab { start_data, window, edges, initial_rect, last_size: initial_rect.size }
    }

    /// Where the window's top-left goes for `size`, keeping the far edges put.
    fn origin_for(&self, size: Size<i32, Logical>) -> Point<i32, Logical> {
        let mut loc = self.initial_rect.loc;
        if self.edges.intersects(ResizeEdge::LEFT) {
            loc.x += self.initial_rect.size.w - size.w;
        }
        if self.edges.intersects(ResizeEdge::TOP) {
            loc.y += self.initial_rect.size.h - size.h;
        }
        loc
    }
}

impl PointerGrab<Kalpa> for ResizeGrab {
    fn motion(
        &mut self,
        data: &mut Kalpa,
        handle: &mut PointerInnerHandle<'_, Kalpa>,
        _focus: Option<(WlSurface, Point<f64, Logical>)>,
        event: &MotionEvent,
    ) {
        handle.motion(data, None, event);
        let mut delta = event.location - self.start_data.location;
        let mut w = self.initial_rect.size.w;
        let mut h = self.initial_rect.size.h;
        if self.edges.intersects(ResizeEdge::LEFT | ResizeEdge::RIGHT) {
            if self.edges.intersects(ResizeEdge::LEFT) {
                delta.x = -delta.x;
            }
            w = (self.initial_rect.size.w as f64 + delta.x) as i32;
        }
        if self.edges.intersects(ResizeEdge::TOP | ResizeEdge::BOTTOM) {
            if self.edges.intersects(ResizeEdge::TOP) {
                delta.y = -delta.y;
            }
            h = (self.initial_rect.size.h as f64 + delta.y) as i32;
        }
        let (min, max) = win::size_limits(&self.window);
        let max_w = if max.w == 0 { i32::MAX } else { max.w };
        let max_h = if max.h == 0 { i32::MAX } else { max.h };
        self.last_size = Size::from((w.max(min.w.max(160)).min(max_w), h.max(min.h.max(80)).min(max_h)));
        let origin = self.origin_for(self.last_size);
        win::configure(&self.window, origin, self.last_size, None);
        if self.window.is_x11() {
            // X11 windows take the new geometry at once: place them now.
            data.place(&self.window, origin, false);
        }
    }

    fn button(&mut self, data: &mut Kalpa, handle: &mut PointerInnerHandle<'_, Kalpa>, event: &ButtonEvent) {
        handle.button(data, event);
        if !handle.current_pressed().contains(&BTN_LEFT) {
            handle.unset_grab(self, data, event.serial, event.time, true);
            win::set_resizing(&self.window, false);
            let Some(xdg) = self.window.toplevel() else { return };
            ResizeState::with(xdg.wl_surface(), |s| {
                *s = ResizeState::WaitingForLastCommit { edges: self.edges, initial_rect: self.initial_rect }
            });
        }
    }

    forward_rest!();
}

#[derive(Debug, Clone, Copy, Default)]
enum ResizeState {
    #[default]
    Idle,
    Resizing { edges: ResizeEdge, initial_rect: Rectangle<i32, Logical> },
    WaitingForLastCommit { edges: ResizeEdge, initial_rect: Rectangle<i32, Logical> },
}

impl ResizeState {
    fn with<T>(surface: &WlSurface, cb: impl FnOnce(&mut Self) -> T) -> T {
        compositor::with_states(surface, |states| {
            states.data_map.insert_if_missing(RefCell::<Self>::default);
            let s = states.data_map.get::<RefCell<Self>>().unwrap();
            cb(&mut s.borrow_mut())
        })
    }

    fn commit(&mut self) -> Option<(ResizeEdge, Rectangle<i32, Logical>)> {
        match *self {
            Self::Resizing { edges, initial_rect } => Some((edges, initial_rect)),
            Self::WaitingForLastCommit { edges, initial_rect } => {
                *self = Self::Idle;
                Some((edges, initial_rect))
            }
            Self::Idle => None,
        }
    }
}

/// On commit: a window resized by its top or left edge moves so the opposite
/// edge stays put.
pub fn handle_commit(state: &mut Kalpa, surface: &WlSurface) {
    let Some(window) = state.space.elements().find(|w| w.toplevel().is_some_and(|t| t.wl_surface() == surface)).cloned() else {
        return;
    };
    let Some(mut loc) = state.space.element_location(&window) else { return };
    let geo = window.geometry();
    let moved = ResizeState::with(surface, |s| {
        s.commit().and_then(|(edges, initial)| {
            edges.intersects(ResizeEdge::TOP_LEFT).then(|| {
                if edges.intersects(ResizeEdge::LEFT) {
                    loc.x = initial.loc.x + (initial.size.w - geo.size.w);
                }
                if edges.intersects(ResizeEdge::TOP) {
                    loc.y = initial.loc.y + (initial.size.h - geo.size.h);
                }
            })
        })
    });
    if moved.is_some() {
        state.space.map_element(window, loc, false);
    }
}
