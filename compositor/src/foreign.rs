//! zwlr_foreign_toplevel_manager_v1: tells the shell which windows exist,
//! their titles and app ids, which one is active, and lets the dock activate,
//! minimize or close them. Wayland and X11 windows alike: entries are keyed
//! by the window, and each handle carries its entry's id.

use crate::{state::Kalpa, win};
use smithay::{
    desktop::Window,
    reexports::{
        wayland_protocols_wlr::foreign_toplevel::v1::server::{
            zwlr_foreign_toplevel_handle_v1::{self, ZwlrForeignToplevelHandleV1},
            zwlr_foreign_toplevel_manager_v1::{self, ZwlrForeignToplevelManagerV1},
        },
        wayland_server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource},
    },
};

struct Entry {
    id: u64,
    window: Window,
    title: String,
    app_id: String,
    activated: bool,
    minimized: bool,
    maximized: bool,
    handles: Vec<ZwlrForeignToplevelHandleV1>,
}

pub struct ForeignToplevels {
    dh: DisplayHandle,
    managers: Vec<ZwlrForeignToplevelManagerV1>,
    entries: Vec<Entry>,
    next_id: u64,
}

impl ForeignToplevels {
    pub fn new(dh: &DisplayHandle) -> Self {
        dh.create_global::<Kalpa, ZwlrForeignToplevelManagerV1, ()>(3, ());
        ForeignToplevels { dh: dh.clone(), managers: Vec::new(), entries: Vec::new(), next_id: 1 }
    }

    fn new_handle(dh: &DisplayHandle, mgr: &ZwlrForeignToplevelManagerV1, e: &Entry) -> Option<ZwlrForeignToplevelHandleV1> {
        let client = dh.get_client(mgr.id()).ok()?;
        let h = client
            .create_resource::<ZwlrForeignToplevelHandleV1, u64, Kalpa>(dh, mgr.version(), e.id)
            .ok()?;
        mgr.toplevel(&h);
        send_all(&h, e);
        Some(h)
    }

    /// The window a handle stands for.
    fn window(&self, id: u64) -> Option<Window> {
        self.entries.iter().find(|e| e.id == id).map(|e| e.window.clone())
    }

    /// Bring every client's view up to date with `windows` (each with whether
    /// it counts as minimized).
    pub fn refresh(&mut self, windows: &[(Window, bool)], focused: Option<&Window>) {
        let mut seen = Vec::new();
        for (w, is_min) in windows {
            let is_min = *is_min;
            let title = win::title(w);
            let app_id = win::app_id(w);
            let activated = focused == Some(w);
            let maximized = crate::state::win_data(w, |d| d.zone == Some(crate::wm::Zone::Maximized));
            seen.push(w.clone());
            if let Some(e) = self.entries.iter_mut().find(|e| &e.window == w) {
                let changed = e.title != title || e.app_id != app_id || e.activated != activated || e.minimized != is_min || e.maximized != maximized;
                if changed {
                    e.title = title;
                    e.app_id = app_id;
                    e.activated = activated;
                    e.minimized = is_min;
                    e.maximized = maximized;
                    for h in &e.handles {
                        send_all(h, e);
                    }
                }
            } else {
                let id = self.next_id;
                self.next_id += 1;
                let mut e = Entry { id, window: w.clone(), title, app_id, activated, minimized: is_min, maximized, handles: Vec::new() };
                for m in &self.managers {
                    if let Some(h) = Self::new_handle(&self.dh, m, &e) {
                        e.handles.push(h);
                    }
                }
                self.entries.push(e);
            }
        }
        self.entries.retain(|e| {
            let keep = seen.contains(&e.window);
            if !keep {
                for h in &e.handles {
                    h.closed();
                }
            }
            keep
        });
    }
}

fn send_all(h: &ZwlrForeignToplevelHandleV1, e: &Entry) {
    h.title(e.title.clone());
    h.app_id(e.app_id.clone());
    let mut states: Vec<u8> = Vec::new();
    let mut push = |s: zwlr_foreign_toplevel_handle_v1::State| states.extend_from_slice(&(s as u32).to_ne_bytes());
    if e.activated {
        push(zwlr_foreign_toplevel_handle_v1::State::Activated);
    }
    if e.minimized {
        push(zwlr_foreign_toplevel_handle_v1::State::Minimized);
    }
    if e.maximized {
        push(zwlr_foreign_toplevel_handle_v1::State::Maximized);
    }
    h.state(states);
    h.done();
}

impl GlobalDispatch<ZwlrForeignToplevelManagerV1, ()> for Kalpa {
    fn bind(
        state: &mut Kalpa,
        dh: &DisplayHandle,
        _client: &Client,
        resource: New<ZwlrForeignToplevelManagerV1>,
        _data: &(),
        init: &mut DataInit<'_, Kalpa>,
    ) {
        let mgr = init.init(resource, ());
        let f = &mut state.foreign;
        for e in &mut f.entries {
            let snapshot = Entry {
                id: e.id,
                window: e.window.clone(),
                title: e.title.clone(),
                app_id: e.app_id.clone(),
                activated: e.activated,
                minimized: e.minimized,
                maximized: e.maximized,
                handles: Vec::new(),
            };
            if let Some(h) = ForeignToplevels::new_handle(dh, &mgr, &snapshot) {
                e.handles.push(h);
            }
        }
        f.managers.push(mgr);
    }
}

impl Dispatch<ZwlrForeignToplevelManagerV1, ()> for Kalpa {
    fn request(
        state: &mut Kalpa,
        _client: &Client,
        resource: &ZwlrForeignToplevelManagerV1,
        request: zwlr_foreign_toplevel_manager_v1::Request,
        _data: &(),
        _dh: &DisplayHandle,
        _init: &mut DataInit<'_, Kalpa>,
    ) {
        if let zwlr_foreign_toplevel_manager_v1::Request::Stop = request {
            resource.finished();
            state.foreign.managers.retain(|m| m != resource);
        }
    }

    fn destroyed(state: &mut Kalpa, _client: smithay::reexports::wayland_server::backend::ClientId, resource: &ZwlrForeignToplevelManagerV1, _data: &()) {
        state.foreign.managers.retain(|m| m != resource);
    }
}

impl Dispatch<ZwlrForeignToplevelHandleV1, u64> for Kalpa {
    fn request(
        state: &mut Kalpa,
        _client: &Client,
        resource: &ZwlrForeignToplevelHandleV1,
        request: zwlr_foreign_toplevel_handle_v1::Request,
        id: &u64,
        _dh: &DisplayHandle,
        _init: &mut DataInit<'_, Kalpa>,
    ) {
        use zwlr_foreign_toplevel_handle_v1::Request;
        if let Request::Destroy = request {
            for e in &mut state.foreign.entries {
                e.handles.retain(|h| h != resource);
            }
            return;
        }
        let Some(w) = state.foreign.window(*id) else { return };
        let maximized = crate::state::win_data(&w, |d| d.zone == Some(crate::wm::Zone::Maximized));
        match request {
            Request::Activate { .. } | Request::UnsetMinimized => {
                state.show_space_of(&w);
                state.activate(&w);
            }
            Request::SetMinimized => state.minimize(&w),
            Request::Close => state.close(&w),
            Request::SetMaximized if !maximized => state.toggle_maximize(&w),
            Request::UnsetMaximized if maximized => state.toggle_maximize(&w),
            _ => {}
        }
    }

    fn destroyed(state: &mut Kalpa, _client: smithay::reexports::wayland_server::backend::ClientId, resource: &ZwlrForeignToplevelHandleV1, _data: &u64) {
        for e in &mut state.foreign.entries {
            e.handles.retain(|h| h != resource);
        }
    }
}
