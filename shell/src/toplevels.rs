//! Client side of zwlr_foreign_toplevel_manager_v1: the list of open windows
//! (title, app id, active, minimized) for the dock and the menu bar.

use crate::platform::AppState;
use smithay_client_toolkit::dispatch2::Dispatch2;
use std::sync::Arc;
use wayland_client::{
    backend::ObjectData,
    globals::GlobalList,
    protocol::wl_seat::WlSeat,
    Connection, Proxy, QueueHandle,
};
use wayland_protocols_wlr::foreign_toplevel::v1::client::{
    zwlr_foreign_toplevel_handle_v1::{self, ZwlrForeignToplevelHandleV1},
    zwlr_foreign_toplevel_manager_v1::{self, ZwlrForeignToplevelManagerV1},
};

#[derive(Clone, Debug, Default)]
pub struct Toplevel {
    pub title: String,
    pub app_id: String,
    pub activated: bool,
    pub minimized: bool,
}

#[derive(Default)]
pub struct Toplevels {
    _manager: Option<ZwlrForeignToplevelManagerV1>,
    items: Vec<(ZwlrForeignToplevelHandleV1, Toplevel, Toplevel)>, // handle, current, pending
    changed: bool,
}

impl Toplevels {
    pub fn bind(globals: &GlobalList, qh: &QueueHandle<AppState>) -> Toplevels {
        let manager = globals.bind::<ZwlrForeignToplevelManagerV1, _, _>(qh, 1..=3, ManagerData).ok();
        Toplevels { _manager: manager, items: Vec::new(), changed: false }
    }

    pub fn list(&self) -> Vec<Toplevel> {
        self.items.iter().map(|(_, t, _)| t.clone()).collect()
    }

    pub fn take_changed(&mut self) -> bool {
        std::mem::take(&mut self.changed)
    }

    pub fn activate(&self, index: usize, seat: &WlSeat) {
        if let Some((h, _, _)) = self.items.get(index) {
            h.activate(seat);
        }
    }
}

pub struct ManagerData;
pub struct HandleData;

impl Dispatch2<ZwlrForeignToplevelManagerV1, AppState> for ManagerData {
    fn event(
        &self,
        state: &mut AppState,
        _: &ZwlrForeignToplevelManagerV1,
        event: zwlr_foreign_toplevel_manager_v1::Event,
        _: &Connection,
        _: &QueueHandle<AppState>,
    ) {
        if let zwlr_foreign_toplevel_manager_v1::Event::Toplevel { toplevel } = event {
            state.toplevels.items.push((toplevel, Toplevel::default(), Toplevel::default()));
        }
    }

    fn event_created_child(opcode: u16, qh: &QueueHandle<AppState>) -> Arc<dyn ObjectData> {
        match opcode {
            zwlr_foreign_toplevel_manager_v1::EVT_TOPLEVEL_OPCODE => qh.make_data::<ZwlrForeignToplevelHandleV1, HandleData>(HandleData),
            _ => panic!("unexpected child object for zwlr_foreign_toplevel_manager_v1 event {opcode}"),
        }
    }
}

impl Dispatch2<ZwlrForeignToplevelHandleV1, AppState> for HandleData {
    fn event(
        &self,
        state: &mut AppState,
        handle: &ZwlrForeignToplevelHandleV1,
        event: zwlr_foreign_toplevel_handle_v1::Event,
        _: &Connection,
        _: &QueueHandle<AppState>,
    ) {
        use zwlr_foreign_toplevel_handle_v1::Event;
        let t = &mut state.toplevels;
        let Some(i) = t.items.iter().position(|(h, _, _)| h.id() == handle.id()) else { return };
        match event {
            Event::Title { title } => t.items[i].2.title = title,
            Event::AppId { app_id } => t.items[i].2.app_id = app_id,
            Event::State { state: s } => {
                let vals: Vec<u32> = s.chunks_exact(4).map(|c| u32::from_ne_bytes([c[0], c[1], c[2], c[3]])).collect();
                let p = &mut t.items[i].2;
                p.activated = vals.contains(&(zwlr_foreign_toplevel_handle_v1::State::Activated as u32));
                p.minimized = vals.contains(&(zwlr_foreign_toplevel_handle_v1::State::Minimized as u32));
            }
            Event::Done => {
                t.items[i].1 = t.items[i].2.clone();
                t.changed = true;
            }
            Event::Closed => {
                let (h, _, _) = t.items.remove(i);
                h.destroy();
                t.changed = true;
            }
            _ => {}
        }
    }
}
