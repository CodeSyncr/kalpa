//! Wayland's events for the browser: windows being configured, frames, the
//! keyboard and pointer (to WebKit, the toolbar or a pop-up), the
//! clipboard, and the browser's keyboard shortcuts.

use super::engine::{Focus, Part, WpeEngine};
use super::{ffi, post, wake, Ev};
use kalpa_browser::browser::{Action, WinId};
use slint::platform::{Key, PointerEventButton, WindowEvent};
use slint::{LogicalPosition, SharedString};
use smithay_client_toolkit::{
    compositor::CompositorHandler,
    data_device_manager::{
        data_device::DataDeviceHandler,
        data_offer::{DataOfferHandler, DragOffer},
        data_source::DataSourceHandler,
        WritePipe,
    },
    delegate_registry,
    dispatch2::Dispatch2,
    output::{OutputHandler, OutputState},
    registry::{ProvidesRegistryState, RegistryState},
    registry_handlers,
    seat::{
        keyboard::{KeyEvent, KeyboardHandler, Keymap, Keysym, Modifiers, RawModifiers, RepeatInfo},
        pointer::{AxisScroll, PointerEvent, PointerEventKind, PointerHandler},
        Capability, SeatHandler, SeatState,
    },
    shell::xdg::window::{DecorationMode, Window, WindowConfigure, WindowHandler},
    shm::{Shm, ShmHandler},
};
use std::ffi::CString;
use std::io::Write;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use wayland_client::{
    protocol::{
        wl_buffer, wl_data_device::WlDataDevice, wl_data_device_manager::DndAction, wl_data_source::WlDataSource, wl_keyboard, wl_output,
        wl_pointer, wl_seat, wl_surface,
    },
    Connection, Proxy, QueueHandle,
};
use wayland_protocols::wp::fractional_scale::v1::client::wp_fractional_scale_v1;

/// User data for protocol objects whose events the browser ignores.
pub(crate) struct Ignore;

impl<I: Proxy> Dispatch2<I, WpeEngine> for Ignore {
    fn event(&self, _: &mut WpeEngine, _: &I, _: I::Event, _: &Connection, _: &QueueHandle<WpeEngine>) {}
}

/// A window's fractional scale.
pub(crate) struct Fractional(pub WinId);

impl Dispatch2<wp_fractional_scale_v1::WpFractionalScaleV1, WpeEngine> for Fractional {
    fn event(
        &self,
        state: &mut WpeEngine,
        _: &wp_fractional_scale_v1::WpFractionalScaleV1,
        event: wp_fractional_scale_v1::Event,
        _: &Connection,
        _: &QueueHandle<WpeEngine>,
    ) {
        if let wp_fractional_scale_v1::Event::PreferredScale { scale } = event {
            state.set_scale(self.0, scale as f64 / 120.0);
        }
    }
}

/// A DMA-BUF page frame on the compositor's side.
pub(crate) struct DmabufBuffer {
    pub tab: u64,
    pub buffer: usize,
}

impl Dispatch2<wl_buffer::WlBuffer, WpeEngine> for DmabufBuffer {
    fn event(&self, state: &mut WpeEngine, _: &wl_buffer::WlBuffer, event: wl_buffer::Event, _: &Connection, _: &QueueHandle<WpeEngine>) {
        if let wl_buffer::Event::Release = event {
            state.buffer_released(self.tab, self.buffer);
        }
    }
}

impl CompositorHandler for WpeEngine {
    fn scale_factor_changed(&mut self, _: &Connection, _: &QueueHandle<Self>, surface: &wl_surface::WlSurface, factor: i32) {
        // Only used when the compositor has no fractional scaling.
        if let Some((i, Part::Bar)) = self.surface_part(surface) {
            if self.wins[i].fractional.is_none() {
                let id = self.wins[i].id;
                self.set_scale(id, factor.max(1) as f64);
            }
        }
    }
    fn transform_changed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: wl_output::Transform) {}
    fn frame(&mut self, _: &Connection, _: &QueueHandle<Self>, surface: &wl_surface::WlSurface, _: u32) {
        match self.surface_part(surface) {
            Some((i, Part::Bar)) => self.main_frame_done(i),
            Some((i, Part::Web)) => self.web_frame_done(i),
            Some((i, Part::Pop)) => self.pop_frame_done(i),
            None => {}
        }
        wake();
    }
    fn surface_enter(&mut self, _: &Connection, _: &QueueHandle<Self>, surface: &wl_surface::WlSurface, output: &wl_output::WlOutput) {
        let Some((i, Part::Bar)) = self.surface_part(surface) else { return };
        let Some(info) = self.output_state.info(output) else { return };
        self.wins[i].output = info.id;
        self.tell_output(i);
    }
    fn surface_leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: &wl_output::WlOutput) {}
}

impl OutputHandler for WpeEngine {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.output_state
    }
    fn new_output(&mut self, _: &Connection, _: &QueueHandle<Self>, output: wl_output::WlOutput) {
        self.screen_changed(&output);
    }
    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, output: wl_output::WlOutput) {
        self.screen_changed(&output);
    }
    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, output: wl_output::WlOutput) {
        if let Some(info) = self.output_state.info(&output) {
            unsafe { ffi::kalpa_screen_removed(info.id) };
        }
    }
}

impl WindowHandler for WpeEngine {
    fn request_close(&mut self, _: &Connection, _: &QueueHandle<Self>, window: &Window) {
        if let Some(w) = self.wins.iter().find(|w| &w.window == window) {
            post(Ev::CloseWindow(w.id));
        }
    }

    fn configure(&mut self, _: &Connection, _: &QueueHandle<Self>, window: &Window, cfg: WindowConfigure, _: u32) {
        let Some(i) = self.wins.iter().position(|w| &w.window == window) else { return };
        let w = &mut self.wins[i];
        let (dw, dh) = if w.configured { w.size } else { super::engine::DEFAULT_SIZE };
        let width = cfg.new_size.0.map_or(dw, |v| v.get());
        let height = cfg.new_size.1.map_or(dh, |v| v.get());
        w.size = (width.max(320), height.max(240));
        w.configured = true;
        w.maximized = cfg.is_maximized();
        let active = cfg.is_activated();
        if active != w.activated {
            w.activated = active;
            w.bar.dispatch_event(WindowEvent::WindowActiveChanged(active));
        }
        if let Some(ui) = w.ui.upgrade() {
            // Kept in full screen too, so the third button can leave it.
            ui.set_window_buttons(cfg.decoration_mode == DecorationMode::Client);
            ui.set_window_active(active);
        }
        if !active {
            // A menu doesn't outlive the window losing focus.
            if self.menu_open(i) {
                self.hide_popup(i);
            }
        }
        self.fullscreen_changed(i, cfg.is_fullscreen());
        self.layout_win(i);
        let w = &self.wins[i];
        if w.focus == Focus::Page {
            if let Some(v) = w.active {
                unsafe { ffi::kalpa_web_focus(v.web, active as i32) };
            }
        }
        wake();
    }
}

impl SeatHandler for WpeEngine {
    fn seat_state(&mut self) -> &mut SeatState {
        &mut self.seat_state
    }
    fn new_seat(&mut self, _: &Connection, qh: &QueueHandle<Self>, seat: wl_seat::WlSeat) {
        if self.data_device.is_none() {
            if let Some(m) = &self.data_manager {
                self.data_device = Some(m.get_data_device(qh, &seat));
            }
        }
        self.seat = Some(seat);
    }
    fn new_capability(&mut self, _: &Connection, qh: &QueueHandle<Self>, seat: wl_seat::WlSeat, cap: Capability) {
        if self.seat.is_none() {
            self.seat = Some(seat.clone());
        }
        if self.data_device.is_none() {
            if let Some(m) = &self.data_manager {
                self.data_device = Some(m.get_data_device(qh, &seat));
            }
        }
        if cap == Capability::Keyboard && self.keyboard.is_none() {
            self.keyboard = self.seat_state.get_keyboard(qh, &seat, None).ok();
        }
        if cap == Capability::Pointer && self.pointer.is_none() {
            if let Ok(p) = self.seat_state.get_pointer(qh, &seat) {
                self.cursor_device = self.cursor_shape.as_ref().map(|m| m.get_shape_device(&p, qh));
                self.pointer = Some(p);
            }
        }
        self.tell_devices();
    }
    fn remove_capability(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat, cap: Capability) {
        if cap == Capability::Keyboard {
            self.stop_repeat();
            if let Some(k) = self.keyboard.take() {
                k.release();
            }
        }
        if cap == Capability::Pointer {
            if let Some(d) = self.cursor_device.take() {
                d.destroy();
            }
            if let Some(p) = self.pointer.take() {
                p.release();
            }
        }
        self.tell_devices();
    }
    fn remove_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}
}

// ------------------------------------------------------------------ keyboard

impl WpeEngine {
    /// Pages may ask whether there is a mouse and a keyboard.
    fn tell_devices(&self) {
        unsafe { ffi::kalpa_input_devices(self.pointer.is_some() as i32, self.keyboard.is_some() as i32) };
    }

    fn kb_index(&self) -> Option<usize> {
        self.kb_win.and_then(|w| self.win_index(w))
    }

    fn web_modifiers(&self) -> u32 {
        let m = &self.modifiers;
        let mut out = 0;
        if m.ctrl {
            out |= ffi::MOD_CONTROL;
        }
        if m.shift {
            out |= ffi::MOD_SHIFT;
        }
        if m.alt {
            out |= ffi::MOD_ALT;
        }
        if m.logo {
            out |= ffi::MOD_META;
        }
        if m.caps_lock {
            out |= ffi::MOD_CAPS_LOCK;
        }
        out | self.buttons
    }

    /// The browser's keyboard shortcuts; true if the key was one.
    fn shortcut(&mut self, e: &KeyEvent) -> bool {
        let Some(i) = self.kb_index() else { return false };
        let win = self.wins[i].id;
        let m = self.modifiers;
        let k = e.keysym;
        let ctrl = m.ctrl && !m.alt && !m.logo;
        let shift = m.shift;
        let letter = |c: char| k.raw() == c as u32 || k.raw() == c.to_ascii_uppercase() as u32;
        let a = if ctrl && !shift && (letter('l') || letter('k')) || (m.alt && !m.ctrl && letter('d')) || k == Keysym::F6 {
            Action::FocusAddress
        } else if ctrl && !shift && letter('t') {
            Action::NewTab
        } else if ctrl && shift && letter('t') {
            Action::ReopenClosedTab
        } else if ctrl && !shift && letter('n') {
            Action::NewWindow
        } else if ctrl && shift && letter('n') {
            Action::NewPrivateWindow
        } else if (ctrl && !shift && letter('w')) || (ctrl && k == Keysym::F4) {
            Action::CloseTab
        } else if ctrl && shift && letter('w') {
            Action::CloseWindow
        } else if ctrl && shift && letter('q') {
            Action::Quit
        } else if (ctrl && shift && letter('r')) || (shift && k == Keysym::F5) || (ctrl && k == Keysym::F5) {
            Action::ForceReload
        } else if (ctrl && !shift && letter('r')) || k == Keysym::F5 {
            Action::Reload
        } else if m.alt && !m.ctrl && k == Keysym::Left {
            Action::Back
        } else if m.alt && !m.ctrl && k == Keysym::Right {
            Action::Forward
        } else if m.alt && !m.ctrl && k == Keysym::Home {
            Action::Home
        } else if ctrl && matches!(k, Keysym::equal | Keysym::plus | Keysym::KP_Add) {
            Action::ZoomIn
        } else if ctrl && matches!(k, Keysym::minus | Keysym::underscore | Keysym::KP_Subtract) {
            Action::ZoomOut
        } else if ctrl && matches!(k, Keysym::_0 | Keysym::KP_0) {
            Action::ZoomReset
        } else if ctrl && !shift && letter('f') {
            Action::Find
        } else if (ctrl && !shift && letter('g')) || (!shift && !ctrl && k == Keysym::F3) {
            Action::FindNext
        } else if (ctrl && shift && letter('g')) || (shift && k == Keysym::F3) {
            Action::FindPrevious
        } else if ctrl && shift && letter('b') {
            Action::ToggleBookmarksBar
        } else if ctrl && !shift && letter('d') {
            Action::BookmarkPage
        } else if ctrl && !shift && letter('h') {
            Action::ShowHistory
        } else if ctrl && shift && letter('o') {
            Action::ShowBookmarks
        } else if ctrl && !shift && letter('j') {
            Action::ShowDownloads
        } else if ctrl && (k == Keysym::Tab || k == Keysym::ISO_Left_Tab || k == Keysym::Page_Down || k == Keysym::Page_Up) {
            if shift || k == Keysym::Page_Up || k == Keysym::ISO_Left_Tab {
                Action::PreviousTab
            } else {
                Action::NextTab
            }
        } else if ctrl && (Keysym::_1.raw()..=Keysym::_9.raw()).contains(&k.raw()) {
            Action::Tab((k.raw() - Keysym::_1.raw()) as usize)
        } else if k == Keysym::F11 {
            self.toggle_fullscreen(win);
            return true;
        } else {
            return false;
        };
        if self.menu_open(i) {
            self.hide_popup(i);
        }
        post(Ev::Action(win, a));
        true
    }

    fn key(&mut self, e: KeyEvent, pressed: bool, repeat: bool) {
        let Some(i) = self.kb_index() else { return };
        if self.menu_open(i) {
            if pressed {
                if let Some(k) = nav_key(e.keysym) {
                    self.menu_key(i, k);
                }
            }
            return;
        }
        // A question over the page has the keys meant for the page.
        if self.ask_open(i) && self.wins[i].focus == Focus::Page {
            let Some(text) = key_text(&e) else { return };
            let ev = if !pressed {
                WindowEvent::KeyReleased { text }
            } else if repeat {
                WindowEvent::KeyPressRepeated { text }
            } else {
                WindowEvent::KeyPressed { text }
            };
            self.ask_key(i, ev);
            return;
        }
        match self.wins[i].focus {
            Focus::Page => {
                if let Some(v) = self.wins[i].active {
                    let mods = self.web_modifiers();
                    unsafe { ffi::kalpa_web_key(v.web, pressed as i32, e.time, e.raw_code + 8, e.keysym.raw(), mods) };
                }
            }
            Focus::Toolbar => {
                let Some(text) = key_text(&e) else { return };
                let ev = if !pressed {
                    WindowEvent::KeyReleased { text }
                } else if repeat {
                    WindowEvent::KeyPressRepeated { text }
                } else {
                    WindowEvent::KeyPressed { text }
                };
                self.wins[i].bar.dispatch_event(ev);
            }
        }
    }

    fn start_repeat(&mut self, e: KeyEvent) {
        self.stop_repeat();
        let RepeatInfo::Repeat { delay, .. } = self.repeat else { return };
        if is_modifier(e.keysym) {
            return;
        }
        self.repeat_key = Some(e);
        self.repeat_timer = unsafe { ffi::kalpa_loop_timeout(delay.max(1), super::on_repeat, std::ptr::null_mut()) };
    }

    pub fn stop_repeat(&mut self) {
        self.repeat_key = None;
        if self.repeat_timer != 0 {
            unsafe { ffi::kalpa_loop_cancel(self.repeat_timer) };
            self.repeat_timer = 0;
        }
    }

    pub fn repeat_fired(&mut self) {
        let (Some(e), RepeatInfo::Repeat { rate, .. }) = (self.repeat_key.clone(), self.repeat) else { return };
        self.key(e, true, true);
        self.repeat_timer = unsafe { ffi::kalpa_loop_timeout((1000 / rate.get()).max(1), super::on_repeat, std::ptr::null_mut()) };
    }
}

fn nav_key(k: Keysym) -> Option<Key> {
    Some(match k {
        Keysym::Down | Keysym::KP_Down | Keysym::Tab => Key::DownArrow,
        Keysym::Up | Keysym::KP_Up | Keysym::ISO_Left_Tab => Key::UpArrow,
        Keysym::Return | Keysym::KP_Enter | Keysym::space => Key::Return,
        Keysym::Escape => Key::Escape,
        _ => return None,
    })
}

fn is_modifier(k: Keysym) -> bool {
    matches!(
        k,
        Keysym::Shift_L
            | Keysym::Shift_R
            | Keysym::Control_L
            | Keysym::Control_R
            | Keysym::Alt_L
            | Keysym::Alt_R
            | Keysym::Super_L
            | Keysym::Super_R
            | Keysym::Meta_L
            | Keysym::Meta_R
            | Keysym::Caps_Lock
            | Keysym::ISO_Level3_Shift
    )
}

fn key_text(event: &KeyEvent) -> Option<SharedString> {
    let k = match event.keysym {
        Keysym::BackSpace => Key::Backspace,
        Keysym::Tab | Keysym::ISO_Left_Tab => Key::Tab,
        Keysym::Return | Keysym::KP_Enter => Key::Return,
        Keysym::Escape => Key::Escape,
        Keysym::Delete | Keysym::KP_Delete => Key::Delete,
        Keysym::Left | Keysym::KP_Left => Key::LeftArrow,
        Keysym::Right | Keysym::KP_Right => Key::RightArrow,
        Keysym::Up | Keysym::KP_Up => Key::UpArrow,
        Keysym::Down | Keysym::KP_Down => Key::DownArrow,
        Keysym::Home | Keysym::KP_Home => Key::Home,
        Keysym::End | Keysym::KP_End => Key::End,
        Keysym::Page_Up => Key::PageUp,
        Keysym::Page_Down => Key::PageDown,
        Keysym::Shift_L => Key::Shift,
        Keysym::Shift_R => Key::ShiftR,
        Keysym::Control_L => Key::Control,
        Keysym::Control_R => Key::ControlR,
        Keysym::Alt_L => Key::Alt,
        Keysym::Alt_R | Keysym::ISO_Level3_Shift => Key::AltGr,
        Keysym::Super_L => Key::Meta,
        Keysym::Super_R => Key::MetaR,
        _ => {
            // Ctrl+A/C/V/X/Z in the address field: Slint wants the letter.
            if let Some(c) = char::from_u32(event.keysym.raw()).filter(|c| c.is_ascii_graphic()) {
                if event.utf8.as_deref().is_none_or(|t| t.chars().any(|c| c.is_control())) {
                    return Some(c.to_ascii_lowercase().to_string().into());
                }
            }
            let t = event.utf8.clone()?;
            if t.is_empty() || t.chars().any(|c| c.is_control()) {
                return None;
            }
            return Some(t.into());
        }
    };
    Some(k.into())
}

impl KeyboardHandler for WpeEngine {
    fn enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        surface: &wl_surface::WlSurface,
        serial: u32,
        _: &[u32],
        _: &[Keysym],
    ) {
        self.input_serial = serial;
        if let Some((i, _)) = self.surface_part(surface) {
            self.kb_win = Some(self.wins[i].id);
        }
    }
    fn leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: &wl_surface::WlSurface, _: u32) {
        self.stop_repeat();
    }
    fn press_key(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, serial: u32, event: KeyEvent) {
        self.input_serial = serial;
        if self.shortcut(&event) {
            self.stop_repeat();
            wake();
            return;
        }
        self.key(event.clone(), true, false);
        self.start_repeat(event);
        wake();
    }
    fn repeat_key(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: u32, event: KeyEvent) {
        self.key(event, true, true);
        wake();
    }
    fn release_key(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: u32, event: KeyEvent) {
        if self.repeat_key.as_ref().is_some_and(|k| k.raw_code == event.raw_code) {
            self.stop_repeat();
        }
        self.key(event, false, false);
        wake();
    }
    fn update_modifiers(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: u32,
        modifiers: Modifiers,
        raw: RawModifiers,
        layout: u32,
    ) {
        self.modifiers = modifiers;
        unsafe { ffi::kalpa_keymap_update_mask(raw.depressed, raw.latched, raw.locked, layout) };
    }
    fn update_repeat_info(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, info: RepeatInfo) {
        self.repeat = info;
    }
    fn update_keymap(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, keymap: Keymap<'_>) {
        // WebKit reads the keymap from an fd, as it would from the compositor.
        let text = keymap.as_string();
        let Ok(name) = CString::new("kalpa-browser-keymap") else { return };
        let fd = unsafe { libc::memfd_create(name.as_ptr(), libc::MFD_CLOEXEC) };
        if fd < 0 {
            return;
        }
        let fd = unsafe { OwnedFd::from_raw_fd(fd) };
        let mut bytes = text.into_bytes();
        bytes.push(0);
        let file = std::fs::File::from(fd);
        if (&file).write_all(&bytes).is_ok() {
            unsafe { ffi::kalpa_keymap_update(file.as_raw_fd(), bytes.len() as u32) };
        }
    }
}

// ------------------------------------------------------------------ pointer

fn web_button(b: u32) -> Option<(u32, u32)> {
    // (WPE button, its modifier bit)
    match b {
        0x110 => Some((1, ffi::MOD_BUTTON1)),
        0x112 => Some((2, ffi::MOD_BUTTON1 << 1)),
        0x111 => Some((3, ffi::MOD_BUTTON1 << 2)),
        _ => None,
    }
}

fn slint_button(b: u32) -> PointerEventButton {
    match b {
        0x110 => PointerEventButton::Left,
        0x111 => PointerEventButton::Right,
        0x112 => PointerEventButton::Middle,
        _ => PointerEventButton::Other,
    }
}

impl WpeEngine {
    fn web_pointer(&mut self, i: usize, e: &PointerEvent) {
        let win = self.wins[i].id;
        let Some(v) = self.wins[i].active else { return };
        // While the page asks something, it gets no input; a click on it
        // gives the keyboard back to the question.
        if self.ask_open(i) {
            match e.kind {
                PointerEventKind::Leave { .. } => {}
                PointerEventKind::Press { .. } => {
                    self.wins[i].focus = Focus::Page;
                    return;
                }
                _ => return,
            }
        }
        let (x, y) = e.position;
        let mods = self.web_modifiers();
        match e.kind {
            PointerEventKind::Enter { .. } => {
                let c = self.wins[i].page_cursor.clone();
                self.set_cursor(&c);
                unsafe { ffi::kalpa_web_pointer(v.web, ffi::POINTER_ENTER, 0, x, y, 0, mods) };
            }
            PointerEventKind::Leave { .. } => unsafe { ffi::kalpa_web_pointer(v.web, ffi::POINTER_LEAVE, 0, x, y, 0, mods) },
            PointerEventKind::Motion { time } => unsafe { ffi::kalpa_web_pointer(v.web, ffi::POINTER_MOVE, time, x, y, 0, mods) },
            PointerEventKind::Press { time, button, .. } => {
                if self.wins[i].focus != Focus::Page {
                    self.focus_page_of(i);
                }
                match button {
                    // The side buttons go back and forward.
                    0x113 => post(Ev::Action(win, Action::Back)),
                    0x114 => post(Ev::Action(win, Action::Forward)),
                    _ => {
                        if let Some((b, bit)) = web_button(button) {
                            unsafe { ffi::kalpa_web_pointer(v.web, ffi::POINTER_DOWN, time, x, y, b, mods) };
                            self.buttons |= bit;
                        }
                    }
                }
            }
            PointerEventKind::Release { time, button, .. } => {
                if let Some((b, bit)) = web_button(button) {
                    self.buttons &= !bit;
                    unsafe { ffi::kalpa_web_pointer(v.web, ffi::POINTER_UP, time, x, y, b, mods & !bit) };
                }
            }
            PointerEventKind::Axis { time, horizontal, vertical, .. } => {
                if mods & ffi::MOD_CONTROL != 0 && vertical.absolute != 0.0 {
                    post(Ev::Action(win, if vertical.absolute < 0.0 { Action::ZoomIn } else { Action::ZoomOut }));
                    return;
                }
                let steps = |a: &AxisScroll| if a.value120 != 0 { -(a.value120 as f64) / 120.0 } else { -(a.discrete as f64) };
                let (sx, sy) = (steps(&horizontal), steps(&vertical));
                if sx != 0.0 || sy != 0.0 {
                    unsafe { ffi::kalpa_web_scroll(v.web, time, sx, sy, 0, 0, x, y, mods) };
                } else {
                    let stop = horizontal.stop || vertical.stop;
                    unsafe { ffi::kalpa_web_scroll(v.web, time, -horizontal.absolute, -vertical.absolute, 1, stop as i32, x, y, mods) };
                }
            }
        }
    }

    fn slint_pointer(window: &slint::platform::software_renderer::MinimalSoftwareWindow, e: &PointerEvent) {
        let (x, y) = e.position;
        let position = LogicalPosition::new(x as f32, y as f32);
        let ev = match e.kind {
            PointerEventKind::Enter { .. } | PointerEventKind::Motion { .. } => WindowEvent::PointerMoved { position },
            PointerEventKind::Leave { .. } => WindowEvent::PointerExited,
            PointerEventKind::Press { button, .. } => WindowEvent::PointerPressed { position, button: slint_button(button) },
            PointerEventKind::Release { button, .. } => WindowEvent::PointerReleased { position, button: slint_button(button) },
            PointerEventKind::Axis { horizontal, vertical, .. } => {
                WindowEvent::PointerScrolled { position, delta_x: -horizontal.absolute as f32, delta_y: -vertical.absolute as f32 }
            }
        };
        window.dispatch_event(ev);
    }

    fn bar_pointer(&mut self, i: usize, e: &PointerEvent) {
        let win = self.wins[i].id;
        // A title-bar press that moves far enough becomes a window move.
        if let (PointerEventKind::Motion { .. }, Some((dw, serial, (sx, sy)))) = (&e.kind, self.drag) {
            let (x, y) = e.position;
            if dw == win && ((x - sx).powi(2) + (y - sy).powi(2)) > 16.0 {
                self.drag = None;
                if let Some(seat) = &self.seat {
                    self.wins[i].window.move_(seat, serial);
                }
                self.release_bar_pointer(i);
                return;
            }
        }
        if matches!(e.kind, PointerEventKind::Release { .. }) {
            self.drag = None;
        }
        if matches!(e.kind, PointerEventKind::Enter { .. } | PointerEventKind::Motion { .. }) {
            let text = self.over_address(i, e.position);
            self.set_cursor(if text { "text" } else { "default" });
        }
        Self::slint_pointer(&self.wins[i].bar, e);
        if matches!(e.kind, PointerEventKind::Press { .. }) {
            self.toolbar_pressed(i);
        }
    }
}

impl PointerHandler for WpeEngine {
    fn pointer_frame(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_pointer::WlPointer, events: &[PointerEvent]) {
        for e in events {
            let Some((i, part)) = self.surface_part(&e.surface) else { continue };
            let win = self.wins[i].id;
            self.pointer_pos = e.position;
            match e.kind {
                PointerEventKind::Enter { serial } => {
                    self.pointer_serial = serial;
                    self.pointer_on = Some((win, part));
                    if part == Part::Pop {
                        self.set_cursor("default");
                    }
                }
                PointerEventKind::Leave { .. } => {
                    if self.pointer_on == Some((win, part)) {
                        self.pointer_on = None;
                    }
                }
                PointerEventKind::Press { serial, .. } => {
                    self.input_serial = serial;
                    self.press_serial = serial;
                    self.kb_win = Some(win);
                    // A press outside an open menu closes it, and is used up.
                    if part != Part::Pop && self.menu_open(i) {
                        self.hide_popup(i);
                        continue;
                    }
                }
                _ => {}
            }
            match part {
                Part::Web => self.web_pointer(i, e),
                Part::Bar => self.bar_pointer(i, e),
                Part::Pop => {
                    if matches!(e.kind, PointerEventKind::Press { .. }) && self.ask_open(i) {
                        self.wins[i].focus = Focus::Page;
                    }
                    if let Some(p) = &self.wins[i].popup {
                        Self::slint_pointer(&p.slint, e);
                    }
                }
            }
        }
        wake();
    }
}

// ------------------------------------------------------------------ clipboard

impl DataDeviceHandler for WpeEngine {
    fn enter(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataDevice, _: f64, _: f64, _: &wl_surface::WlSurface) {}
    fn leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataDevice) {}
    fn motion(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataDevice, _: f64, _: f64) {}
    fn selection(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataDevice) {
        self.read_selection();
    }
    fn drop_performed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataDevice) {}
}

impl DataOfferHandler for WpeEngine {
    fn source_actions(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &mut DragOffer, _: DndAction) {}
    fn selected_action(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &mut DragOffer, _: DndAction) {}
}

impl DataSourceHandler for WpeEngine {
    fn accept_mime(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataSource, _: Option<String>) {}
    fn send_request(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataSource, _: String, mut fd: WritePipe) {
        let text = super::CLIPBOARD.with(|c| c.borrow().clone()).unwrap_or_default();
        let _ = fd.write_all(text.as_bytes());
    }
    fn cancelled(&mut self, _: &Connection, _: &QueueHandle<Self>, source: &WlDataSource) {
        if self.clip_source.as_ref().is_some_and(|s| s.inner() == source) {
            self.clip_source = None;
        }
        source.destroy();
    }
    fn dnd_dropped(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataSource) {}
    fn dnd_finished(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataSource) {}
    fn action(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataSource, _: DndAction) {}
}

impl ShmHandler for WpeEngine {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}

delegate_registry!(WpeEngine);

impl ProvidesRegistryState for WpeEngine {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry
    }
    registry_handlers![OutputState, SeatState];
}

smithay_client_toolkit::delegate_dispatch2!(WpeEngine);
