//! Input: key bindings, pointer motion and buttons (title bars, buttons,
//! resize edges, click to focus, Super+drag to move), scrolling.

use crate::{
    config::{lower, Action, Mods},
    deco::Hit,
    grabs::{MoveGrab, ResizeGrab},
    state::{win_data, Kalpa},
};
use smithay::{
    backend::{
        input::{
            AbsolutePositionEvent, Axis, AxisSource, ButtonState, Event, InputEvent, KeyState, KeyboardKeyEvent,
            PointerAxisEvent, PointerButtonEvent, PointerMotionEvent,
        },
        libinput::LibinputInputBackend,
    },
    desktop::{layer_map_for_output, Window, WindowSurfaceType},
    input::{
        keyboard::FilterResult,
        pointer::{AxisFrame, ButtonEvent, CursorImageStatus, Focus, GrabStartData, MotionEvent, RelativeMotionEvent},
    },
    reexports::input::{self as libinput, DeviceCapability},
    utils::{Logical, Point, Rectangle, SERIAL_COUNTER},
    wayland::shell::wlr_layer::{KeyboardInteractivity, Layer as WlrLayer},
};
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use std::time::{Duration, Instant};

/// Layer-shell namespaces of Kalpa's popups, closed by a press outside them.
const POPUPS: [&str; 2] = ["kalpa-launcher", "kalpa-control"];

const BTN_LEFT: u32 = 0x110;

impl Kalpa {
    pub fn process_input(&mut self, event: InputEvent<LibinputInputBackend>) {
        match event {
            InputEvent::DeviceAdded { mut device } => {
                if device.has_capability(DeviceCapability::Pointer) {
                    let _ = device.config_tap_set_enabled(true);
                    let _ = device.config_tap_set_drag_enabled(true);
                    let _ = device.config_scroll_set_natural_scroll_enabled(device.config_tap_finger_count() > 0);
                    let _ = device.config_dwt_set_enabled(true);
                    let _ = device.config_accel_set_profile(libinput::AccelProfile::Adaptive);
                }
            }
            InputEvent::Keyboard { event } => self.on_key(event),
            InputEvent::PointerMotion { event } => {
                let mut pos = self.pointer.current_location() + event.delta();
                pos = self.clamp_to_outputs(pos);
                let serial = SERIAL_COUNTER.next_serial();
                let under = self.surface_under(pos);
                self.reset_cursor_on_focus_change(&under);
                let ptr = self.pointer.clone();
                ptr.motion(self, under.clone(), &MotionEvent { location: pos, serial, time: event.time_msec() });
                ptr.relative_motion(
                    self,
                    under,
                    &RelativeMotionEvent { delta: event.delta(), delta_unaccel: event.delta_unaccel(), utime: event.time() },
                );
                ptr.frame(self);
                self.after_pointer_move(pos);
            }
            InputEvent::PointerMotionAbsolute { event } => {
                let Some(o) = self.output() else { return };
                let Some(geo) = self.space.output_geometry(&o) else { return };
                let pos = event.position_transformed(geo.size) + geo.loc.to_f64();
                let serial = SERIAL_COUNTER.next_serial();
                let under = self.surface_under(pos);
                self.reset_cursor_on_focus_change(&under);
                let ptr = self.pointer.clone();
                ptr.motion(self, under, &MotionEvent { location: pos, serial, time: event.time_msec() });
                ptr.frame(self);
                self.after_pointer_move(pos);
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
            _ => {}
        }
    }

    fn clamp_to_outputs(&self, pos: Point<f64, Logical>) -> Point<f64, Logical> {
        let Some(geo) = self.output().and_then(|o| self.space.output_geometry(&o)) else { return pos };
        Point::from((
            pos.x.clamp(geo.loc.x as f64, (geo.loc.x + geo.size.w - 1) as f64),
            pos.y.clamp(geo.loc.y as f64, (geo.loc.y + geo.size.h - 1) as f64),
        ))
    }

    pub fn pointer_warp(&mut self, pos: Point<f64, Logical>) {
        let serial = SERIAL_COUNTER.next_serial();
        let under = self.surface_under(pos);
        let ptr = self.pointer.clone();
        ptr.motion(self, under, &MotionEvent { location: pos, serial, time: 0 });
        ptr.frame(self);
    }

    /// Title-bar button hover, then a redraw for the cursor.
    /// Back to the arrow when the pointer moves onto another surface (or a
    /// title bar): a client that never sets a cursor, like the shell, would
    /// otherwise show the last client's. One that does set it on enter.
    fn reset_cursor_on_focus_change(&mut self, under: &Option<(WlSurface, Point<f64, Logical>)>) {
        let new = under.as_ref().map(|(s, _)| s);
        if self.pointer.current_focus().as_ref() != new {
            self.cursor_status = CursorImageStatus::default_named();
        }
    }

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

    fn on_key(&mut self, event: <LibinputInputBackend as smithay::backend::input::InputBackend>::KeyboardKeyEvent) {
        let serial = SERIAL_COUNTER.next_serial();
        let time = Event::time_msec(&event);
        let code = event.key_code();
        let key_state = event.state();
        let Some(kb) = self.seat.get_keyboard() else { return };
        let action = kb.input::<Option<Action>, _>(self, code, key_state, serial, time, |state, mods, handle| {
            let raw = code.raw();
            if key_state == KeyState::Released {
                if let Some(i) = state.suppressed_keys.iter().position(|k| *k == raw) {
                    state.suppressed_keys.remove(i);
                    return FilterResult::Intercept(None);
                }
                return FilterResult::Forward;
            }
            let m = Mods::from_state(mods);
            let mut syms = handle.raw_syms();
            syms.push(handle.modified_sym());
            for b in &state.binds {
                if b.mods == m && syms.iter().any(|s| lower(*s) == b.key) {
                    state.suppressed_keys.push(raw);
                    return FilterResult::Intercept(Some(b.action.clone()));
                }
            }
            FilterResult::Forward
        });
        if let Some(Some(action)) = action {
            self.run_action(action);
        }
    }

    pub fn run_action(&mut self, action: Action) {
        let focused = self.focused_window();
        match action {
            Action::Spawn(cmd) => self.spawn(&cmd),
            Action::Terminal => {
                let t = self.config.terminal.clone();
                self.spawn(&t)
            }
            Action::Launcher => self.toggle_launcher(),
            Action::Close => {
                if let Some(w) = focused {
                    self.close(&w)
                }
            }
            Action::Minimize => {
                if let Some(w) = focused {
                    self.minimize(&w)
                }
            }
            Action::Maximize => {
                if let Some(w) = focused {
                    self.toggle_maximize(&w)
                }
            }
            Action::SnapLeft => {
                if let Some(w) = focused {
                    self.snap(&w, false)
                }
            }
            Action::SnapRight => {
                if let Some(w) = focused {
                    self.snap(&w, true)
                }
            }
            Action::Cycle => {
                // Bring the bottom-most window to the front.
                let bottom = self.space.elements().next().cloned();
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
        if let Some(o) = self.output() {
            let open = layer_map_for_output(&o).layers().find(|l| l.namespace() == "kalpa-launcher").cloned();
            if let Some(l) = open {
                l.layer_surface().send_close();
                return;
            }
        }
        let l = self.config.launcher.clone();
        self.spawn(&l);
    }

    /// A press outside a popup (Kalpa Bar, the control centre) closes it.
    fn close_popups_unless_at(&mut self, pos: Point<f64, Logical>) {
        let Some(o) = self.output() else { return };
        let map = layer_map_for_output(&o);
        let origin = self.space.output_geometry(&o).map(|g| g.loc.to_f64()).unwrap_or_default();
        let outside: Vec<_> = map
            .layers()
            .filter(|l| POPUPS.contains(&l.namespace()))
            .filter(|l| {
                !map.layer_geometry(l)
                    .is_some_and(|g| l.surface_under(pos - origin - g.loc.to_f64(), WindowSurfaceType::ALL).is_some())
            })
            .cloned()
            .collect();
        drop(map);
        for l in outside {
            l.layer_surface().send_close();
        }
    }

    fn on_button(&mut self, button: u32, state: ButtonState, time: u32) {
        let serial = SERIAL_COUNTER.next_serial();
        let pos = self.pointer.current_location();
        let ptr = self.pointer.clone();
        let event = ButtonEvent { button, state, serial, time };
        if state == ButtonState::Pressed && !ptr.is_grabbed() {
            self.close_popups_unless_at(pos);
            let logo = self.seat.get_keyboard().map(|k| k.modifier_state().logo).unwrap_or(false);
            if let Some((w, hit)) = self.decoration_under(pos) {
                self.focus_window(&w, serial);
                match hit {
                    Hit::Button(b) => {
                        match b {
                            1 => self.minimize(&w),
                            2 => self.toggle_maximize(&w),
                            _ => self.close(&w),
                        }
                        return;
                    }
                    Hit::Titlebar if button == BTN_LEFT => {
                        let double = matches!(&self.last_titlebar_click, Some((t, lw)) if lw == &w && t.elapsed() < Duration::from_millis(400));
                        if double {
                            self.last_titlebar_click = None;
                            self.toggle_maximize(&w);
                            return;
                        }
                        self.last_titlebar_click = Some((Instant::now(), w.clone()));
                        self.start_move(&w, button, pos, serial);
                    }
                    Hit::Edge(edges) if button == BTN_LEFT => self.start_resize(&w, edges, button, pos, serial),
                    _ => {}
                }
                ptr.button(self, &event);
                ptr.frame(self);
                return;
            }
            if let Some(w) = self.window_at(pos) {
                self.focus_window(&w, serial);
                if logo && button == BTN_LEFT {
                    self.start_move(&w, button, pos, serial);
                }
            } else if let Some(surface) = self.on_demand_layer_at(pos) {
                if let Some(kb) = self.seat.get_keyboard() {
                    kb.set_focus(self, Some(surface), serial);
                }
            }
        }
        ptr.button(self, &event);
        ptr.frame(self);
    }

    fn start_move(&mut self, w: &Window, button: u32, pos: Point<f64, Logical>, serial: smithay::utils::Serial) {
        let Some(initial) = self.space.element_location(w) else { return };
        let grab = MoveGrab { start_data: GrabStartData { focus: None, button, location: pos }, window: w.clone(), initial_location: initial };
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
        let o = self.output()?;
        let map = layer_map_for_output(&o);
        if map.layer_under(WlrLayer::Overlay, pos).is_some() || map.layer_under(WlrLayer::Top, pos).is_some() {
            return None;
        }
        drop(map);
        self.space.element_under(pos).map(|(w, _)| w.clone())
    }

    fn on_demand_layer_at(&self, pos: Point<f64, Logical>) -> Option<WlSurface> {
        let o = self.output()?;
        let map = layer_map_for_output(&o);
        for layer in [WlrLayer::Overlay, WlrLayer::Top, WlrLayer::Bottom, WlrLayer::Background] {
            if let Some(l) = map.layer_under(layer, pos) {
                if l.cached_state().keyboard_interactivity != KeyboardInteractivity::None {
                    return Some(l.wl_surface().clone());
                }
                return None;
            }
        }
        None
    }
}
