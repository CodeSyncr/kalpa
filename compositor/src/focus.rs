//! Keyboard focus: a Wayland surface (a window, layer surface or lock
//! surface), or an X11 window, which also needs the X input focus set.

use smithay::{
    backend::input::KeyState,
    input::{
        keyboard::{KeyboardTarget, KeysymHandle, ModifiersState},
        Seat, SeatHandler,
    },
    reexports::wayland_server::{backend::ObjectId, protocol::wl_surface::WlSurface, Resource},
    utils::{IsAlive, Serial},
    wayland::seat::WaylandFocus,
    xwayland::X11Surface,
};
use std::borrow::Cow;

#[derive(Debug, Clone, PartialEq)]
pub enum KeyFocus {
    Surface(WlSurface),
    X11(X11Surface),
}

impl KeyFocus {
    /// The Wayland surface that receives the keys.
    pub fn surface(&self) -> Option<WlSurface> {
        match self {
            KeyFocus::Surface(s) => Some(s.clone()),
            KeyFocus::X11(x) => x.wl_surface(),
        }
    }

    pub fn is(&self, s: &WlSurface) -> bool {
        self.surface().as_ref() == Some(s)
    }
}

impl From<WlSurface> for KeyFocus {
    fn from(s: WlSurface) -> Self {
        KeyFocus::Surface(s)
    }
}

impl IsAlive for KeyFocus {
    fn alive(&self) -> bool {
        match self {
            KeyFocus::Surface(s) => s.alive(),
            KeyFocus::X11(x) => x.alive(),
        }
    }
}

impl WaylandFocus for KeyFocus {
    fn wl_surface(&self) -> Option<Cow<'_, WlSurface>> {
        match self {
            KeyFocus::Surface(s) => Some(Cow::Borrowed(s)),
            KeyFocus::X11(x) => x.wl_surface().map(Cow::Owned),
        }
    }

    fn same_client_as(&self, object_id: &ObjectId) -> bool {
        match self {
            KeyFocus::Surface(s) => s.id().same_client_as(object_id),
            KeyFocus::X11(x) => x.wl_surface().is_some_and(|s| s.id().same_client_as(object_id)),
        }
    }
}

impl<D: SeatHandler + 'static> KeyboardTarget<D> for KeyFocus {
    fn enter(&self, seat: &Seat<D>, data: &mut D, keys: Vec<KeysymHandle<'_>>, serial: Serial) {
        match self {
            KeyFocus::Surface(s) => KeyboardTarget::enter(s, seat, data, keys, serial),
            KeyFocus::X11(x) => KeyboardTarget::enter(x, seat, data, keys, serial),
        }
    }

    fn leave(&self, seat: &Seat<D>, data: &mut D, serial: Serial) {
        match self {
            KeyFocus::Surface(s) => KeyboardTarget::leave(s, seat, data, serial),
            KeyFocus::X11(x) => KeyboardTarget::leave(x, seat, data, serial),
        }
    }

    fn key(&self, seat: &Seat<D>, data: &mut D, key: KeysymHandle<'_>, state: KeyState, serial: Serial, time: u32) {
        match self {
            KeyFocus::Surface(s) => KeyboardTarget::key(s, seat, data, key, state, serial, time),
            KeyFocus::X11(x) => KeyboardTarget::key(x, seat, data, key, state, serial, time),
        }
    }

    fn modifiers(&self, seat: &Seat<D>, data: &mut D, modifiers: ModifiersState, serial: Serial) {
        match self {
            KeyFocus::Surface(s) => KeyboardTarget::modifiers(s, seat, data, modifiers, serial),
            KeyFocus::X11(x) => KeyboardTarget::modifiers(x, seat, data, modifiers, serial),
        }
    }
}
