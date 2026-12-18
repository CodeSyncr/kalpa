//! Xwayland: X11 apps on Kalpa.
//!
//! The compositor starts Xwayland when `/usr/bin/Xwayland` exists, runs the
//! X11 window manager (Smithay's `X11Wm`) and maps X11 windows into the same
//! space as Wayland ones, with Kalpa's title bars.
//!
//! Scaling: X11 apps don't know about scale factors, so Xwayland gets a
//! client scale equal to the output scale. It then sees the screen at its
//! real resolution and X11 apps draw every pixel themselves: sharp at 150%,
//! not blurred by stretching. To keep them the right size, the X resources
//! (`Xft.dpi`, read by xterm and other Xft apps) and XSETTINGS (`Xft/DPI`,
//! read by GTK and Qt) carry 96 × the scale.

use crate::{
    focus::KeyFocus,
    grabs::{MoveGrab, ResizeEdge, ResizeGrab},
    state::{win_data, Kalpa},
};
use smithay::{
    delegate_xwayland_shell,
    desktop::Window,
    input::pointer::{Focus, GrabStartData},
    utils::{Logical, Rectangle, SERIAL_COUNTER},
    wayland::{
        selection::{
            data_device::{clear_data_device_selection, request_data_device_client_selection, set_data_device_selection},
            primary_selection::{clear_primary_selection, request_primary_client_selection, set_primary_selection},
            SelectionTarget,
        },
        xwayland_shell::{XWaylandShellHandler, XWaylandShellState},
    },
    xwayland::{
        xwm::{Reorder, ResizeEdge as XResizeEdge, XwmId},
        X11Surface, X11Wm, XWayland, XWaylandClientData, XWaylandEvent, XwmHandler,
    },
};
use std::{os::fd::OwnedFd, path::Path, process::Stdio};
use x11rb::{connection::Connection, protocol::xproto::{AtomEnum, PropMode}, wrapper::ConnectionExt as _};

pub const XWAYLAND: &str = "/usr/bin/Xwayland";

impl Kalpa {
    /// Start Xwayland. DISPLAY is set at once (the display number is known
    /// before the server is ready), so apps started from now on find it.
    pub fn start_xwayland(&mut self) {
        if !Path::new(XWAYLAND).exists() {
            tracing::info!("no Xwayland installed: X11 apps won't run");
            return;
        }
        let spawned = XWayland::spawn(
            &self.dh,
            None,
            std::iter::empty::<(String, String)>(),
            true,
            Stdio::null(),
            Stdio::inherit(),
            |_| (),
        );
        let (xwayland, client) = match spawned {
            Ok(x) => x,
            Err(e) => {
                tracing::warn!("Xwayland: {e}");
                return;
            }
        };
        if let Some(data) = client.get_data::<XWaylandClientData>() {
            data.compositor_state.set_client_scale(self.scale);
        }
        let display = xwayland.display_number();
        std::env::set_var("DISPLAY", format!(":{display}"));
        self.xdisplay = Some(display);
        let inserted = self.lh.insert_source(xwayland, move |event, _, state| match event {
            XWaylandEvent::Ready { x11_socket, display_number } => {
                match X11Wm::start_wm(state.lh.clone(), x11_socket, client.clone()) {
                    Ok(wm) => {
                        state.xwm = Some(wm);
                        tracing::info!("Xwayland ready on DISPLAY=:{display_number} (client scale {})", state.scale);
                        state.xwayland_settings();
                    }
                    Err(e) => tracing::warn!("X11 window manager: {e}"),
                }
            }
            XWaylandEvent::Error => {
                tracing::warn!("Xwayland exited during startup");
                state.xdisplay = None;
                std::env::remove_var("DISPLAY");
            }
        });
        if let Err(e) = inserted {
            tracing::warn!("Xwayland event source: {e}");
        }
    }

    /// DPI, font rendering and the default cursor for X11 apps.
    pub fn xwayland_settings(&mut self) {
        let scale = self.scale;
        let dpi = (96.0 * scale).round() as i32;
        if let Some(wm) = self.xwm.as_mut() {
            let ints = [
                ("Xft/DPI", dpi * 1024),
                ("Xft/Antialias", 1),
                ("Xft/Hinting", 1),
                ("Gtk/CursorThemeSize", (24.0 * scale).round() as i32),
            ];
            let strings = [("Xft/HintStyle", "hintslight"), ("Xft/RGBA", "none")];
            let settings = ints
                .into_iter()
                .map(|(k, v)| (k.to_string(), v.into()))
                .chain(strings.into_iter().map(|(k, v)| (k.to_string(), v.to_string().into())));
            if let Err(e) = wm.set_xsettings(settings) {
                tracing::warn!("XSETTINGS: {e}");
            }
            // The arrow for X11 windows that set no cursor of their own (else X's "X").
            let (pixels, n) = crate::cursor::arrow_pixels(scale);
            let hot = crate::cursor::hotspot(scale);
            if let Err(e) = wm.set_cursor(&pixels, (n as u16, n as u16).into(), (hot.0 as u16, hot.1 as u16).into()) {
                tracing::warn!("X11 cursor: {e}");
            }
        }
        // Xlib apps read their resources from the root window's RESOURCE_MANAGER.
        let Some(display) = self.xdisplay else { return };
        let resources = format!(
            "Xft.dpi:\t{dpi}\nXft.antialias:\t1\nXft.hinting:\t1\nXft.hintstyle:\thintslight\nXft.rgba:\tnone\nXcursor.size:\t{}\n",
            (24.0 * scale).round() as i32
        );
        std::thread::spawn(move || {
            let set = || -> Result<(), Box<dyn std::error::Error>> {
                let (conn, screen) = x11rb::connect(Some(&format!(":{display}")))?;
                let root = conn.setup().roots[screen].root;
                conn.change_property8(PropMode::REPLACE, root, AtomEnum::RESOURCE_MANAGER, AtomEnum::STRING, resources.as_bytes())?;
                conn.flush()?;
                Ok(())
            };
            if let Err(e) = set() {
                tracing::warn!("X resources: {e}");
            }
        });
    }

    /// Xwayland's scale follows the output's.
    pub fn xwayland_scale_changed(&mut self) {
        if self.xwm.is_none() {
            return;
        }
        // The client is reachable through any of its surfaces; set the scale on it.
        for w in self.space.elements().chain(self.minimized.iter()) {
            if let Some(s) = w.x11_surface().and_then(|x| x.wl_surface()) {
                if let Ok(client) = self.dh.get_client(smithay::reexports::wayland_server::Resource::id(&s)) {
                    if let Some(data) = client.get_data::<XWaylandClientData>() {
                        data.compositor_state.set_client_scale(self.scale);
                    }
                }
                break;
            }
        }
        self.xwayland_settings();
    }

    fn x11_window(&self, surface: &X11Surface) -> Option<Window> {
        self.space
            .elements()
            .chain(self.minimized.iter())
            .chain(self.hidden.iter().map(|(w, _)| w))
            .find(|w| w.x11_surface() == Some(surface))
            .cloned()
    }

    fn forget_x11(&mut self, surface: &X11Surface) {
        let was_focused = self
            .seat
            .get_keyboard()
            .and_then(|k| k.current_focus())
            .is_some_and(|f| matches!(&f, KeyFocus::X11(x) if x == surface));
        let found = self
            .space
            .elements()
            .chain(self.unmapped.iter())
            .chain(self.minimized.iter())
            .chain(self.hidden.iter().map(|(w, _)| w))
            .find(|w| w.x11_surface() == Some(surface))
            .cloned();
        if let Some(w) = found {
            self.ghost(&w, crate::ghost::GhostKind::Close);
            self.forget_window(&w);
        }
        if was_focused {
            self.focus_top();
        }
        self.refresh_foreign();
        self.queue_redraw();
    }
}

impl XwmHandler for Kalpa {
    fn xwm_state(&mut self, _xwm: XwmId) -> &mut X11Wm {
        self.xwm.as_mut().expect("X11 window manager")
    }

    fn new_window(&mut self, _xwm: XwmId, _window: X11Surface) {}
    fn new_override_redirect_window(&mut self, _xwm: XwmId, _window: X11Surface) {}

    fn map_window_request(&mut self, _xwm: XwmId, surface: X11Surface) {
        if let Err(e) = surface.set_mapped(true) {
            tracing::warn!("X11 map: {e}");
            return;
        }
        let w = Window::new_x11_window(surface);
        self.map_new_window(w);
    }

    fn mapped_override_redirect_window(&mut self, _xwm: XwmId, surface: X11Surface) {
        let loc = surface.geometry().loc;
        let w = Window::new_x11_window(surface);
        self.space.map_element(w, loc, true);
        self.queue_redraw();
    }

    fn unmapped_window(&mut self, _xwm: XwmId, surface: X11Surface) {
        self.forget_x11(&surface);
        if !surface.is_override_redirect() {
            let _ = surface.set_mapped(false);
        }
    }

    fn destroyed_window(&mut self, _xwm: XwmId, surface: X11Surface) {
        self.forget_x11(&surface);
    }

    fn configure_request(
        &mut self,
        _xwm: XwmId,
        surface: X11Surface,
        _x: Option<i32>,
        _y: Option<i32>,
        w: Option<u32>,
        h: Option<u32>,
        _reorder: Option<Reorder>,
    ) {
        // Sizes are granted; positions are the compositor's (it places windows).
        let mut geo = surface.geometry();
        if let Some(w) = self.x11_window(&surface) {
            if let Some(loc) = self.space.element_location(&w) {
                geo.loc = loc;
            }
        }
        if let Some(w) = w {
            geo.size.w = w as i32;
        }
        if let Some(h) = h {
            geo.size.h = h as i32;
        }
        let _ = surface.configure(geo);
    }

    fn configure_notify(&mut self, _xwm: XwmId, surface: X11Surface, geometry: Rectangle<i32, Logical>, _above: Option<u32>) {
        // Menus and tooltips place themselves.
        if !surface.is_override_redirect() {
            return;
        }
        let found = self.space.elements().find(|w| w.x11_surface() == Some(&surface)).cloned();
        if let Some(w) = found {
            self.space.map_element(w, geometry.loc, false);
            self.queue_redraw();
        }
    }

    fn resize_request(&mut self, _xwm: XwmId, surface: X11Surface, button: u32, edge: XResizeEdge) {
        let Some(w) = self.x11_window(&surface) else { return };
        let edges = match edge {
            XResizeEdge::Top => ResizeEdge::TOP,
            XResizeEdge::Bottom => ResizeEdge::BOTTOM,
            XResizeEdge::Left => ResizeEdge::LEFT,
            XResizeEdge::Right => ResizeEdge::RIGHT,
            XResizeEdge::TopLeft => ResizeEdge::TOP_LEFT,
            XResizeEdge::TopRight => ResizeEdge::TOP_RIGHT,
            XResizeEdge::BottomLeft => ResizeEdge::BOTTOM_LEFT,
            XResizeEdge::BottomRight => ResizeEdge::BOTTOM_RIGHT,
        };
        let Some(loc) = self.space.element_location(&w) else { return };
        let rect = Rectangle::new(loc, w.geometry().size);
        let pos = self.pointer.current_location();
        let grab = ResizeGrab::start(GrabStartData { focus: None, button, location: pos }, w, edges, rect);
        let ptr = self.pointer.clone();
        ptr.set_grab(self, grab, SERIAL_COUNTER.next_serial(), Focus::Clear);
    }

    fn move_request(&mut self, _xwm: XwmId, surface: X11Surface, button: u32) {
        let Some(w) = self.x11_window(&surface) else { return };
        let Some(initial) = self.space.element_location(&w) else { return };
        let pos = self.pointer.current_location();
        let grab = MoveGrab::new(GrabStartData { focus: None, button, location: pos }, w, initial);
        let ptr = self.pointer.clone();
        ptr.set_grab(self, grab, SERIAL_COUNTER.next_serial(), Focus::Clear);
    }

    fn maximize_request(&mut self, _xwm: XwmId, surface: X11Surface) {
        if let Some(w) = self.x11_window(&surface) {
            if win_data(&w, |d| d.restore.is_none()) {
                self.toggle_maximize(&w);
            }
        }
    }

    fn unmaximize_request(&mut self, _xwm: XwmId, surface: X11Surface) {
        if let Some(w) = self.x11_window(&surface) {
            if win_data(&w, |d| d.restore.is_some()) {
                self.toggle_maximize(&w);
            }
        }
    }

    fn fullscreen_request(&mut self, _xwm: XwmId, surface: X11Surface) {
        if let Some(w) = self.x11_window(&surface) {
            self.set_fullscreen(&w, true);
        }
    }

    fn unfullscreen_request(&mut self, _xwm: XwmId, surface: X11Surface) {
        if let Some(w) = self.x11_window(&surface) {
            self.set_fullscreen(&w, false);
        }
    }

    fn minimize_request(&mut self, _xwm: XwmId, surface: X11Surface) {
        let found = self.space.elements().find(|w| w.x11_surface() == Some(&surface)).cloned();
        if let Some(w) = found {
            self.minimize(&w);
        }
    }

    fn unminimize_request(&mut self, _xwm: XwmId, surface: X11Surface) {
        if let Some(w) = self.x11_window(&surface) {
            self.activate(&w);
        }
    }

    fn property_notify(&mut self, _xwm: XwmId, _surface: X11Surface, _property: smithay::xwayland::xwm::WmWindowProperty) {
        // Title or class changed: the title bar and the dock follow.
        self.refresh_foreign();
        self.queue_redraw();
    }

    // Clipboard between X11 and Wayland apps: only the focused X11 app may read it.
    fn allow_selection_access(&mut self, _xwm: XwmId, _selection: SelectionTarget) -> bool {
        self.seat
            .get_keyboard()
            .and_then(|k| k.current_focus())
            .is_some_and(|f| matches!(f, KeyFocus::X11(_)))
    }

    fn send_selection(&mut self, _xwm: XwmId, selection: SelectionTarget, mime_type: String, fd: OwnedFd) {
        let r = match selection {
            SelectionTarget::Clipboard => request_data_device_client_selection(&self.seat, mime_type, fd).map_err(|e| e.to_string()),
            SelectionTarget::Primary => request_primary_client_selection(&self.seat, mime_type, fd).map_err(|e| e.to_string()),
        };
        if let Err(e) = r {
            tracing::warn!("X11 reading the selection: {e}");
        }
    }

    fn new_selection(&mut self, _xwm: XwmId, selection: SelectionTarget, mime_types: Vec<String>) {
        match selection {
            SelectionTarget::Clipboard => set_data_device_selection(&self.dh, &self.seat, mime_types, ()),
            SelectionTarget::Primary => set_primary_selection(&self.dh, &self.seat, mime_types, ()),
        }
    }

    fn cleared_selection(&mut self, _xwm: XwmId, selection: SelectionTarget) {
        match selection {
            SelectionTarget::Clipboard => clear_data_device_selection(&self.dh, &self.seat),
            SelectionTarget::Primary => clear_primary_selection(&self.dh, &self.seat),
        }
    }

    fn disconnected(&mut self, _xwm: XwmId) {
        tracing::warn!("lost the connection to Xwayland");
        self.xwm = None;
    }
}

impl XWaylandShellHandler for Kalpa {
    fn xwayland_shell_state(&mut self) -> &mut XWaylandShellState {
        &mut self.xwayland_shell_state
    }
}

delegate_xwayland_shell!(Kalpa);
