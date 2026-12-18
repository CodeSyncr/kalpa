//! One way to talk to a window, whether it is a Wayland toplevel (xdg-shell)
//! or an X11 window through Xwayland: its surface, title, app id, size
//! limits, and the requests we send it (size, maximized, activated, close).

use smithay::{
    desktop::Window,
    reexports::{
        wayland_protocols::xdg::shell::server::xdg_toplevel,
        wayland_server::protocol::wl_surface::WlSurface,
    },
    utils::{Logical, Point, Rectangle, Size},
    wayland::{
        compositor::with_states,
        shell::xdg::{SurfaceCachedState, XdgToplevelSurfaceData},
    },
};

/// The window's main surface. An X11 window has one once Xwayland has
/// associated it (shortly after it maps).
pub fn surface(w: &Window) -> Option<WlSurface> {
    if let Some(t) = w.toplevel() {
        return Some(t.wl_surface().clone());
    }
    w.x11_surface().and_then(|x| x.wl_surface())
}

/// Is `s` this window's main surface?
pub fn has(w: &Window, s: &WlSurface) -> bool {
    surface(w).as_ref() == Some(s)
}

/// X11 menus, tooltips and drag icons: placed by the client, never decorated or focused.
pub fn is_override_redirect(w: &Window) -> bool {
    w.x11_surface().is_some_and(|x| x.is_override_redirect())
}

pub fn title(w: &Window) -> String {
    if let Some(x) = w.x11_surface() {
        return x.title();
    }
    let Some(t) = w.toplevel() else { return String::new() };
    with_states(t.wl_surface(), |s| {
        s.data_map
            .get::<XdgToplevelSurfaceData>()
            .and_then(|d| d.lock().ok().and_then(|d| d.title.clone()))
            .unwrap_or_default()
    })
}

pub fn app_id(w: &Window) -> String {
    if let Some(x) = w.x11_surface() {
        // WM_CLASS's class part, as desktop files' StartupWMClass name it.
        return x.class();
    }
    let Some(t) = w.toplevel() else { return String::new() };
    with_states(t.wl_surface(), |s| {
        s.data_map
            .get::<XdgToplevelSurfaceData>()
            .and_then(|d| d.lock().ok().and_then(|d| d.app_id.clone()))
            .unwrap_or_default()
    })
}

/// Minimum and maximum size; 0 means no limit.
pub fn size_limits(w: &Window) -> (Size<i32, Logical>, Size<i32, Logical>) {
    if let Some(x) = w.x11_surface() {
        return (x.min_size().unwrap_or_default(), x.max_size().unwrap_or_default());
    }
    let Some(t) = w.toplevel() else { return Default::default() };
    with_states(t.wl_surface(), |states| {
        let mut guard = states.cached_state.get::<SurfaceCachedState>();
        let d = guard.current();
        (d.min_size, d.max_size)
    })
}

/// Ask the window to take `size` (and, for X11, tell it where it is: X11
/// clients place their menus from it). `maximized` updates the state too.
pub fn configure(w: &Window, loc: Point<i32, Logical>, size: Size<i32, Logical>, maximized: Option<bool>) {
    if let Some(t) = w.toplevel() {
        t.with_pending_state(|s| {
            s.size = Some(size);
            match maximized {
                Some(true) => {
                    s.states.set(xdg_toplevel::State::Maximized);
                }
                Some(false) => {
                    s.states.unset(xdg_toplevel::State::Maximized);
                }
                None => {}
            }
        });
        t.send_pending_configure();
    } else if let Some(x) = w.x11_surface() {
        if let Some(m) = maximized {
            let _ = x.set_maximized(m);
        }
        let _ = x.configure(Rectangle::new(loc, size));
    }
}

/// Enter or leave full screen, at `rect`.
pub fn set_fullscreen(w: &Window, on: bool, rect: Rectangle<i32, Logical>) {
    if let Some(t) = w.toplevel() {
        t.with_pending_state(|s| {
            if on {
                s.states.set(xdg_toplevel::State::Fullscreen);
            } else {
                s.states.unset(xdg_toplevel::State::Fullscreen);
            }
            s.size = Some(rect.size);
        });
        if t.is_initial_configure_sent() {
            t.send_pending_configure();
        }
    } else if let Some(x) = w.x11_surface() {
        let _ = x.set_fullscreen(on);
        let _ = x.configure(rect);
    }
}

/// Tell an X11 window where it now is (it moved without resizing).
pub fn moved(w: &Window, loc: Point<i32, Logical>) {
    if let Some(x) = w.x11_surface() {
        if !x.is_override_redirect() {
            let _ = x.configure(Rectangle::new(loc, x.geometry().size));
        }
    }
}

/// Send the active/inactive state (the title bar and focus ring follow it).
pub fn set_activated(w: &Window, active: bool) {
    w.set_activated(active);
    if let Some(t) = w.toplevel() {
        t.send_pending_configure();
    }
}

/// Ask the window to close (the app may ask to save first).
pub fn close(w: &Window) {
    if let Some(t) = w.toplevel() {
        t.send_close();
    } else if let Some(x) = w.x11_surface() {
        let _ = x.close();
    }
}

/// Tell a Wayland toplevel it is being resized interactively (or not).
pub fn set_resizing(w: &Window, on: bool) {
    if let Some(t) = w.toplevel() {
        t.with_pending_state(|s| {
            if on {
                s.states.set(xdg_toplevel::State::Resizing);
            } else {
                s.states.unset(xdg_toplevel::State::Resizing);
            }
        });
        t.send_pending_configure();
    }
}
