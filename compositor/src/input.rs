//! Input: key bindings, pointer motion and buttons (title bars, buttons,
//! resize edges, click to focus, Super+drag to move), scrolling, touchpad
//! gestures, pointer locks and confinement (games, remote desktops).
//!
//! Generic over the input backend: libinput on a real session, winit when
//! nested (`--nested`).
//!
//! While the session is locked only the lock screen gets input, and the only
//! binding that works is switching VTs.

use crate::{
    config::{lower, Action, Mods},
    deco::Hit,
    grabs::{MoveGrab, ResizeGrab},
    state::{win_data, Kalpa},
    wm::Dir,
};
use smithay::{
    backend::input::{
        AbsolutePositionEvent, Axis, AxisSource, ButtonState, Event, GestureBeginEvent, GestureEndEvent,
        GesturePinchUpdateEvent as _, GestureSwipeUpdateEvent as _, InputBackend, InputEvent, KeyState, KeyboardKeyEvent,
        PointerAxisEvent, PointerButtonEvent, PointerMotionEvent,
    },
    desktop::{layer_map_for_output, Window, WindowSurfaceType},
    input::{
        keyboard::FilterResult,
        pointer::{
            AxisFrame, ButtonEvent, CursorImageStatus, Focus, GestureHoldBeginEvent, GestureHoldEndEvent,
            GesturePinchBeginEvent, GesturePinchEndEvent, GesturePinchUpdateEvent, GestureSwipeBeginEvent,
            GestureSwipeEndEvent, GestureSwipeUpdateEvent, GrabStartData, MotionEvent, RelativeMotionEvent,
        },
    },
    reexports::{
        input::{self as libinput, DeviceCapability},
        wayland_server::protocol::wl_surface::WlSurface,
    },
    utils::{Logical, Point, Rectangle, SERIAL_COUNTER},
    wayland::{
        keyboard_shortcuts_inhibit::KeyboardShortcutsInhibitorSeat,
        pointer_constraints::{with_pointer_constraint, PointerConstraint},
        shell::wlr_layer::{KeyboardInteractivity, Layer as WlrLayer},
    },
};
use std::time::{Duration, Instant};

/// Layer-shell namespaces of Kalpa's popups, closed by a press outside them.
const POPUPS: [&str; 3] = ["kalpa-launcher", "kalpa-control", crate::game::QUICK];

const BTN_LEFT: u32 = 0x110;
/// Escape's xkb keycode (evdev 1, plus 8).
const KEY_ESC: u32 = 9;

/// What a key press turned into.
enum KeyOutcome {
    Action(Action),
    /// Super+Escape while an app holds the shortcuts.
    ReleaseShortcuts,
}

/// Tap to click, natural scrolling on touchpads, no typing-time touches.
pub fn configure_libinput_device(device: &mut libinput::Device) {
    if device.has_capability(DeviceCapability::Pointer) {
        let _ = device.config_tap_set_enabled(true);
        let _ = device.config_tap_set_drag_enabled(true);
        let _ = device.config_scroll_set_natural_scroll_enabled(device.config_tap_finger_count() > 0);
        let _ = device.config_dwt_set_enabled(true);
        let _ = device.config_accel_set_profile(libinput::AccelProfile::Adaptive);
    }
}

impl Kalpa {
    pub fn process_input<B: InputBackend>(&mut self, event: InputEvent<B>) {
        if !matches!(event, InputEvent::DeviceAdded { .. } | InputEvent::DeviceRemoved { .. }) {
            self.idle_notifier.notify_activity(&self.seat);
        }
        match event {
            InputEvent::Keyboard { event } => self.on_key::<B>(event.key_code().raw(), event.state(), Event::time_msec(&event)),
            InputEvent::PointerMotion { event } => {
                self.on_relative_motion(event.delta(), event.delta_unaccel(), event.time(), event.time_msec())
            }
            InputEvent::PointerMotionAbsolute { event } => {
                let Some(area) = self.outputs_bbox() else { return };
                let pos = event.position_transformed(area.size) + area.loc.to_f64();
                self.on_absolute_motion(pos, event.time_msec());
            }
            InputEvent::PointerButton { event } => self.on_button(event.button_code(), event.state(), event.time_msec()),
            InputEvent::PointerAxis { event } => {
                let source = event.source();
                let h = event.amount(Axis::Horizontal).unwrap_or_else(|| event.amount_v120(Axis::Horizontal).unwrap_or(0.0) * 15.0 / 120.0);
                let v = event.amount(Axis::Vertical).unwrap_or_else(|| event.amount_v120(Axis::Vertical).unwrap_or(0.0) * 15.0 / 120.0);
                let mut frame = AxisFrame::new(event.time_msec()).source(source);
                if h != 0.0 {
                    frame = frame.value(Axis::Horizontal, h);
                    if let Some(d) = event.amount_v120(Axis::Horizontal) {
                        frame = frame.v120(Axis::Horizontal, d as i32);
                    }
                }
                if v != 0.0 {
                    frame = frame.value(Axis::Vertical, v);
                    if let Some(d) = event.amount_v120(Axis::Vertical) {
                        frame = frame.v120(Axis::Vertical, d as i32);
                    }
                }
                if source == AxisSource::Finger {
                    if event.amount(Axis::Horizontal) == Some(0.0) {
                        frame = frame.stop(Axis::Horizontal);
                    }
                    if event.amount(Axis::Vertical) == Some(0.0) {
                        frame = frame.stop(Axis::Vertical);
                    }
                }
                let ptr = self.pointer.clone();
                ptr.axis(self, frame);
                ptr.frame(self);
            }
            // Touchpad gestures go to the app under the pointer (pinch to zoom in a browser).
            InputEvent::GestureSwipeBegin { event } => {
                let e = GestureSwipeBeginEvent { serial: SERIAL_COUNTER.next_serial(), time: event.time_msec(), fingers: event.fingers() };
                let ptr = self.pointer.clone();
                ptr.gesture_swipe_begin(self, &e);
            }
            InputEvent::GestureSwipeUpdate { event } => {
                let e = GestureSwipeUpdateEvent { time: event.time_msec(), delta: event.delta() };
                let ptr = self.pointer.clone();
                ptr.gesture_swipe_update(self, &e);
            }
            InputEvent::GestureSwipeEnd { event } => {
                let e = GestureSwipeEndEvent { serial: SERIAL_COUNTER.next_serial(), time: event.time_msec(), cancelled: event.cancelled() };
                let ptr = self.pointer.clone();
                ptr.gesture_swipe_end(self, &e);
            }
            InputEvent::GesturePinchBegin { event } => {
                let e = GesturePinchBeginEvent { serial: SERIAL_COUNTER.next_serial(), time: event.time_msec(), fingers: event.fingers() };
                let ptr = self.pointer.clone();
                ptr.gesture_pinch_begin(self, &e);
            }
            InputEvent::GesturePinchUpdate { event } => {
                let e = GesturePinchUpdateEvent {
                    time: event.time_msec(),
                    delta: event.delta(),
                    scale: event.scale(),
                    rotation: event.rotation(),
                };
                let ptr = self.pointer.clone();
                ptr.gesture_pinch_update(self, &e);
            }
            InputEvent::GesturePinchEnd { event } => {
                let e = GesturePinchEndEvent { serial: SERIAL_COUNTER.next_serial(), time: event.time_msec(), cancelled: event.cancelled() };
                let ptr = self.pointer.clone();
                ptr.gesture_pinch_end(self, &e);
            }
            InputEvent::GestureHoldBegin { event } => {
                let e = GestureHoldBeginEvent { serial: SERIAL_COUNTER.next_serial(), time: event.time_msec(), fingers: event.fingers() };
                let ptr = self.pointer.clone();
                ptr.gesture_hold_begin(self, &e);
            }
            InputEvent::GestureHoldEnd { event } => {
                let e = GestureHoldEndEvent { serial: SERIAL_COUNTER.next_serial(), time: event.time_msec(), cancelled: event.cancelled() };
                let ptr = self.pointer.clone();
                ptr.gesture_hold_end(self, &e);
            }
            _ => {}
        }
    }

    /// All outputs together (absolute devices, like a VM's tablet, span them).
    fn outputs_bbox(&self) -> Option<Rectangle<i32, Logical>> {
        self.space.outputs().filter_map(|o| self.space.output_geometry(o)).reduce(|a, b| a.merge(b))
    }

    /// Keep the pointer on a screen: on the one it was on when it leaves them all.
    fn clamp_to_outputs(&self, pos: Point<f64, Logical>) -> Point<f64, Logical> {
        if self.space.output_under(pos).next().is_some() {
            return pos;
        }
        let Some(geo) = self.output_at(self.pointer.current_location()).and_then(|o| self.space.output_geometry(&o)) else {
            return pos;
        };
        Point::from((
            pos.x.clamp(geo.loc.x as f64, (geo.loc.x + geo.size.w - 1) as f64),
            pos.y.clamp(geo.loc.y as f64, (geo.loc.y + geo.size.h - 1) as f64),
        ))
    }

    fn on_relative_motion(&mut self, delta: Point<f64, Logical>, unaccel: Point<f64, Logical>, utime: u64, time: u32) {
        let ptr = self.pointer.clone();
        let old = ptr.current_location();
        let under = self.surface_under(old);

        // A locked pointer stays put; a confined one stays in its region.
        let mut locked = false;
        let mut confined = None;
        if let Some((surface, origin)) = &under {
            with_pointer_constraint(surface, &ptr, |c| {
                let Some(c) = c.filter(|c| c.is_active()) else { return };
                if !c.region().is_none_or(|r| r.contains((old - *origin).to_i32_round())) {
                    return;
                }
                match &*c {
                    PointerConstraint::Locked(_) => locked = true,
                    PointerConstraint::Confined(cf) => confined = Some((surface.clone(), cf.region().cloned())),
                }
            });
        }
        ptr.relative_motion(self, under.clone(), &RelativeMotionEvent { delta, delta_unaccel: unaccel, utime });
        if locked {
            ptr.frame(self);
            return;
        }

        let pos = self.clamp_to_outputs(old + delta);
        self.update_peek(pos);
        let new_under = self.surface_under(pos);
        if let Some((surface, region)) = confined {
            // Its origin anew: that of a scaled game moves with the pointer.
            let left = match &new_under {
                Some((s, origin)) if *s == surface => region.is_some_and(|r| !r.contains((pos - *origin).to_i32_round())),
                _ => true,
            };
            if left {
                ptr.frame(self);
                return;
            }
        }
        self.reset_cursor_on_focus_change(&new_under);
        ptr.motion(self, new_under.clone(), &MotionEvent { location: pos, serial: SERIAL_COUNTER.next_serial(), time });
        ptr.frame(self);
        self.activate_constraint_at(&new_under, pos);
        self.after_pointer_move(pos);
    }

    fn on_absolute_motion(&mut self, pos: Point<f64, Logical>, time: u32) {
        self.update_peek(pos);
        let under = self.surface_under(pos);
        self.reset_cursor_on_focus_change(&under);
        let ptr = self.pointer.clone();
        ptr.motion(self, under.clone(), &MotionEvent { location: pos, serial: SERIAL_COUNTER.next_serial(), time });
        ptr.frame(self);
        self.activate_constraint_at(&under, pos);
        self.after_pointer_move(pos);
    }

    /// The pointer came into a surface that asked for a lock or confinement there.
    fn activate_constraint_at(&self, under: &Option<(WlSurface, Point<f64, Logical>)>, pos: Point<f64, Logical>) {
        let Some((surface, origin)) = under else { return };
        let focused = self.seat.get_keyboard().and_then(|k| k.current_focus()).is_some_and(|f| f.is(surface));
        if !focused {
            return;
        }
        with_pointer_constraint(surface, &self.pointer, |c| {
            if let Some(c) = c.filter(|c| !c.is_active()) {
                if c.region().is_none_or(|r| r.contains((pos - *origin).to_i32_round())) {
                    c.activate();
                }
            }
        });
    }

    pub fn pointer_warp(&mut self, pos: Point<f64, Logical>) {
        let serial = SERIAL_COUNTER.next_serial();
        let under = self.surface_under(pos);
        let ptr = self.pointer.clone();
        ptr.motion(self, under, &MotionEvent { location: pos, serial, time: 0 });
        ptr.frame(self);
    }

    /// What is under a pointer that stays still can change too: a window
    /// opens, closes or moves there. Tell the clients, or a click without
    /// moving first goes to the wrong one, or to none.
    pub fn refresh_pointer_focus(&mut self) {
        let ptr = self.pointer.clone();
        if ptr.is_grabbed() {
            return;
        }
        let pos = ptr.current_location();
        let under = self.surface_under(pos);
        if ptr.current_focus().as_ref() == under.as_ref().map(|(s, _)| s) {
            return;
        }
        self.reset_cursor_on_focus_change(&under);
        ptr.motion(self, under, &MotionEvent { location: pos, serial: SERIAL_COUNTER.next_serial(), time: 0 });
        ptr.frame(self);
    }

    /// Back to the arrow when the pointer moves onto another surface (or a
    /// title bar): a client that never sets a cursor, like the shell, would
    /// otherwise show the last client's. One that does set it on enter.
    fn reset_cursor_on_focus_change(&mut self, under: &Option<(WlSurface, Point<f64, Logical>)>) {
        let new = under.as_ref().map(|(s, _)| s);
        if self.pointer.current_focus().as_ref() != new {
            self.cursor_status = CursorImageStatus::default_named();
        }
    }

    /// A full-screen window's title bar comes down while the pointer is at
    /// the top edge of its screen, and goes away once it leaves the bar.
    fn update_peek(&mut self, pos: Point<f64, Logical>) {
        if self.pointer.is_grabbed() {
            return;
        }
        let top = self.output_at(pos).and_then(|o| {
            let g = self.space.output_geometry(&o)?;
            Some((crate::state::fullscreen_on(&self.space, &o)?, pos.y - g.loc.y as f64))
        });
        let mut changed = false;
        for w in self.space.elements() {
            let was = win_data(w, |d| d.peek.is_some());
            let want = match &top {
                Some((fw, dy)) if fw == w && !self.game.on && crate::deco::wants_ssd(w) => {
                    if was {
                        *dy <= (crate::deco::TITLEBAR + 8) as f64
                    } else {
                        *dy < 2.0
                    }
                }
                _ => false,
            };
            if want != was {
                changed = true;
                win_data(w, |d| d.peek = want.then(Instant::now));
            }
        }
        if changed {
            self.queue_redraw();
        }
    }

    /// Title-bar button hover, then a redraw for the cursor.
    fn after_pointer_move(&mut self, pos: Point<f64, Logical>) {
        let hit = if self.pointer.is_grabbed() { None } else { self.decoration_under(pos) };
        let hovered = match &hit {
            Some((w, Hit::Button(b))) => Some((w.clone(), *b)),
            _ => None,
        };
        for w in self.space.elements() {
            let want = match &hovered {
                Some((hw, b)) if hw == w => *b,
                _ => 0,
            };
            win_data(w, |d| d.hover = want);
        }
        self.queue_redraw();
    }

    /// Is the focused app holding the keyboard shortcuts (a VM, a remote desktop)?
    fn shortcuts_inhibited(&self) -> bool {
        let Some(s) = self.seat.get_keyboard().and_then(|k| k.current_focus()).and_then(|f| f.surface()) else { return false };
        self.seat.keyboard_shortcuts_inhibitor_for_surface(&s).is_some_and(|i| i.is_active())
    }

    fn on_key<B: InputBackend>(&mut self, code: u32, key_state: KeyState, time: u32) {
        let serial = SERIAL_COUNTER.next_serial();
        let Some(kb) = self.seat.get_keyboard() else { return };
        let locked = self.lock.is_locked();
        let inhibited = !locked && self.shortcuts_inhibited();
        let outcome = kb.input::<Option<KeyOutcome>, _>(self, code.into(), key_state, serial, time, |state, mods, handle| {
            if key_state == KeyState::Released {
                if let Some(i) = state.suppressed_keys.iter().position(|k| *k == code) {
                    state.suppressed_keys.remove(i);
                    return FilterResult::Intercept(None);
                }
                return FilterResult::Forward;
            }
            let m = Mods::from_state(mods);
            // Super+Escape takes the shortcuts back from an app holding them.
            if inhibited && m.logo && code == KEY_ESC {
                state.suppressed_keys.push(code);
                return FilterResult::Intercept(Some(KeyOutcome::ReleaseShortcuts));
            }
            let mut syms = handle.raw_syms();
            syms.push(handle.modified_sym());
            // Last match wins: the user's bindings come after the stock ones.
            for b in state.binds.iter().rev() {
                if b.mods == m && syms.iter().any(|s| lower(*s) == b.key) {
                    // Locked: only switching VTs. Inhibited: VTs too, nothing else.
                    if (locked || inhibited) && !matches!(b.action, Action::Vt(_)) {
                        continue;
                    }
                    state.suppressed_keys.push(code);
                    return FilterResult::Intercept(Some(KeyOutcome::Action(b.action.clone())));
                }
            }
            FilterResult::Forward
        });
        match outcome {
            Some(Some(KeyOutcome::ReleaseShortcuts)) => self.release_shortcuts(),
            Some(Some(KeyOutcome::Action(action))) => self.run_action(action),
            _ => {}
        }
    }

    fn release_shortcuts(&mut self) {
        let Some(s) = self.seat.get_keyboard().and_then(|k| k.current_focus()).and_then(|f| f.surface()) else { return };
        if let Some(i) = self.seat.keyboard_shortcuts_inhibitor_for_surface(&s) {
            tracing::info!("keyboard shortcuts back from the focused app");
            i.inactivate();
        }
    }

    pub fn run_action(&mut self, action: Action) {
        let focused = self.focused_window();
        let on_focused = |state: &mut Kalpa, f: &dyn Fn(&mut Kalpa, &Window)| {
            if let Some(w) = &focused {
                f(state, w)
            }
        };
        match action {
            Action::Spawn(cmd) => self.spawn(&cmd),
            Action::Terminal => {
                let t = self.config.terminal.clone();
                self.spawn(&t)
            }
            Action::Launcher => self.toggle_launcher(),
            Action::Close => on_focused(self, &|s, w| s.close(w)),
            Action::Minimize => on_focused(self, &|s, w| s.minimize(w)),
            Action::Maximize => on_focused(self, &|s, w| s.toggle_maximize(w)),
            Action::Fullscreen => on_focused(self, &|s, w| s.toggle_fullscreen(w)),
            Action::SnapLeft => on_focused(self, &|s, w| s.snap_key(w, Dir::Left)),
            Action::SnapRight => on_focused(self, &|s, w| s.snap_key(w, Dir::Right)),
            Action::SnapUp => on_focused(self, &|s, w| s.snap_key(w, Dir::Up)),
            Action::SnapDown => on_focused(self, &|s, w| s.snap_key(w, Dir::Down)),
            Action::Space(n) => self.switch_space(n),
            Action::MoveToSpace(n) => on_focused(self, &|s, w| s.move_to_space(w, n)),
            Action::SpacePrev => self.step_space(false),
            Action::SpaceNext => self.step_space(true),
            Action::FrameTiming => {
                self.timing.overlay = !self.timing.overlay;
                tracing::info!("frame timing overlay {}", if self.timing.overlay { "on" } else { "off" });
                self.queue_redraw();
            }
            Action::GameMode => self.set_game_mode(!self.game.on),
            Action::Library => self.toggle_library(),
            Action::Quick => self.toggle_quick(),
            Action::Cycle => {
                // Bring the bottom-most window to the front.
                let bottom = self.space.elements().find(|w| !crate::win::is_override_redirect(w)).cloned();
                if let Some(w) = bottom {
                    self.focus_window(&w, SERIAL_COUNTER.next_serial());
                }
            }
            Action::Quit => {
                tracing::info!("quit requested");
                self.signal.stop();
            }
            Action::Vt(vt) => self.change_vt(vt),
        }
    }

    /// Super+Space (or Option+Space): open the launcher, or close it if it is open.
    pub fn toggle_launcher(&mut self) {
        if !self.close_layers("kalpa-launcher") {
            let l = self.config.launcher.clone();
            self.spawn(&l);
        }
    }

    /// Ask the layer surfaces with this namespace to close. False if there are none.
    pub fn close_layers(&self, namespace: &str) -> bool {
        let mut any = false;
        for o in self.space.outputs() {
            for l in layer_map_for_output(o).layers().filter(|l| l.namespace() == namespace) {
                l.layer_surface().send_close();
                any = true;
            }
        }
        any
    }

    /// A press outside a popup (Kalpa Bar, the control centre) closes it.
    fn close_popups_unless_at(&mut self, pos: Point<f64, Logical>) {
        let mut outside = Vec::new();
        for o in self.space.outputs() {
            let map = layer_map_for_output(o);
            let origin = self.space.output_geometry(o).map(|g| g.loc.to_f64()).unwrap_or_default();
            outside.extend(
                map.layers()
                    .filter(|l| POPUPS.contains(&l.namespace()))
                    .filter(|l| {
                        !map.layer_geometry(l)
                            .is_some_and(|g| l.surface_under(pos - origin - g.loc.to_f64(), WindowSurfaceType::ALL).is_some())
                    })
                    .cloned(),
            );
        }
        for l in outside {
            l.layer_surface().send_close();
        }
    }

    fn on_button(&mut self, button: u32, state: ButtonState, time: u32) {
        let serial = SERIAL_COUNTER.next_serial();
        let pos = self.pointer.current_location();
        let ptr = self.pointer.clone();
        let event = ButtonEvent { button, state, serial, time };
        if state == ButtonState::Pressed && !ptr.is_grabbed() && !self.lock.is_locked() {
            self.close_popups_unless_at(pos);
            let logo = self.seat.get_keyboard().map(|k| k.modifier_state().logo).unwrap_or(false);
            if let Some((w, hit)) = self.decoration_under(pos) {
                self.focus_window(&w, serial);
                match hit {
                    Hit::Button(b) => {
                        match b {
                            1 => self.minimize(&w),
                            2 => self.toggle_fullscreen(&w),
                            _ => self.close(&w),
                        }
                        return;
                    }
                    Hit::Titlebar if button == BTN_LEFT => {
                        let double = matches!(&self.last_titlebar_click, Some((t, lw)) if lw == &w && t.elapsed() < Duration::from_millis(400));
                        let full = crate::state::is_fullscreen(&w);
                        if double {
                            // A double click maximizes; in full screen it leaves it.
                            self.last_titlebar_click = None;
                            if full {
                                self.toggle_fullscreen(&w);
                            } else {
                                self.toggle_maximize(&w);
                            }
                            return;
                        }
                        self.last_titlebar_click = Some((Instant::now(), w.clone()));
                        if !full {
                            self.start_move(&w, button, pos, serial);
                        }
                    }
                    Hit::Edge(edges) if button == BTN_LEFT => self.start_resize(&w, edges, button, pos, serial),
                    _ => {}
                }
                ptr.button(self, &event);
                ptr.frame(self);
                return;
            }
            if let Some(w) = self.window_at(pos) {
                // X11 menus and tooltips take clicks without taking focus.
                if !crate::win::is_override_redirect(&w) {
                    self.focus_window(&w, serial);
                    if logo && button == BTN_LEFT {
                        self.start_move(&w, button, pos, serial);
                    }
                }
            } else if let Some(surface) = self.on_demand_layer_at(pos) {
                if let Some(kb) = self.seat.get_keyboard() {
                    kb.set_focus(self, Some(surface.into()), serial);
                }
            }
        }
        ptr.button(self, &event);
        ptr.frame(self);
    }

    fn start_move(&mut self, w: &Window, button: u32, pos: Point<f64, Logical>, serial: smithay::utils::Serial) {
        let Some(initial) = self.space.element_location(w) else { return };
        let grab = MoveGrab::new(GrabStartData { focus: None, button, location: pos }, w.clone(), initial);
        let ptr = self.pointer.clone();
        ptr.set_grab(self, grab, serial, Focus::Clear);
    }

    pub fn start_resize(&mut self, w: &Window, edges: crate::grabs::ResizeEdge, button: u32, pos: Point<f64, Logical>, serial: smithay::utils::Serial) {
        let Some(loc) = self.space.element_location(w) else { return };
        let rect = Rectangle::new(loc, w.geometry().size);
        let grab = ResizeGrab::start(GrabStartData { focus: None, button, location: pos }, w.clone(), edges, rect);
        let ptr = self.pointer.clone();
        ptr.set_grab(self, grab, serial, Focus::Clear);
    }

    /// The topmost window whose content is under `pos`.
    pub fn window_at(&self, pos: Point<f64, Logical>) -> Option<Window> {
        let o = self.output_at(pos)?;
        let local = pos - self.space.output_geometry(&o)?.loc.to_f64();
        let map = layer_map_for_output(&o);
        if map.layer_under(WlrLayer::Overlay, local).is_some() || map.layer_under(WlrLayer::Top, local).is_some() {
            return None;
        }
        drop(map);
        // A game that fills the screen from a smaller window is under all of it.
        if let Some(w) = crate::state::fullscreen_on(&self.space, &o).filter(|w| self.scaling(w).is_some()) {
            return Some(w);
        }
        self.space.element_under(pos).map(|(w, _)| w.clone())
    }

    fn on_demand_layer_at(&self, pos: Point<f64, Logical>) -> Option<WlSurface> {
        let o = self.output_at(pos)?;
        let local = pos - self.space.output_geometry(&o)?.loc.to_f64();
        let map = layer_map_for_output(&o);
        for layer in [WlrLayer::Overlay, WlrLayer::Top, WlrLayer::Bottom, WlrLayer::Background] {
            if let Some(l) = map.layer_under(layer, local) {
                if l.cached_state().keyboard_interactivity != KeyboardInteractivity::None {
                    return Some(l.wl_surface().clone());
                }
                return None;
            }
        }
        None
    }
}
