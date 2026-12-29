//! wp-tearing-control-v1: a game that has vsync off may ask for its frames at
//! once, in the middle of a refresh. That costs a visible tear and saves up to
//! a refresh of delay. We do it for a full-screen window in front, where the
//! GPU's driver can (ADR-0051).

use crate::{
    lock::Lock,
    state::{fullscreen_on, Kalpa},
};
use smithay::{
    output::Output,
    reexports::{
        wayland_protocols::wp::tearing_control::v1::server::{
            wp_tearing_control_manager_v1::{self, WpTearingControlManagerV1},
            wp_tearing_control_v1::{self, PresentationHint, WpTearingControlV1},
        },
        wayland_server::{
            protocol::wl_surface::WlSurface, Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource, WEnum, Weak,
        },
    },
    wayland::compositor::{with_states, Cacheable},
};
use std::cell::Cell;

/// What a surface asked for; it takes effect with its next commit.
#[derive(Default, Clone, Copy)]
struct Hint {
    tear: bool,
}

impl Cacheable for Hint {
    fn commit(&mut self, _dh: &DisplayHandle) -> Self {
        *self
    }

    fn merge_into(self, into: &mut Self, _dh: &DisplayHandle) {
        *into = self;
    }
}

/// Whether the surface has its one tearing-control object.
#[derive(Default)]
struct Taken(Cell<bool>);

/// Offer it. Only where it does something: with it, Vulkan promises games
/// an "immediate" mode.
pub fn init(dh: &DisplayHandle) {
    dh.create_global::<Kalpa, WpTearingControlManagerV1, ()>(1, ());
}

fn set(surface: &WlSurface, tear: bool) {
    with_states(surface, |s| s.cached_state.get::<Hint>().pending().tear = tear);
}

impl GlobalDispatch<WpTearingControlManagerV1, ()> for Kalpa {
    fn bind(_: &mut Self, _: &DisplayHandle, _: &Client, new: New<WpTearingControlManagerV1>, _: &(), init: &mut DataInit<'_, Self>) {
        init.init(new, ());
    }
}

impl Dispatch<WpTearingControlManagerV1, ()> for Kalpa {
    fn request(
        _: &mut Self,
        _: &Client,
        manager: &WpTearingControlManagerV1,
        request: wp_tearing_control_manager_v1::Request,
        _: &(),
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        if let wp_tearing_control_manager_v1::Request::GetTearingControl { id, surface } = request {
            let taken = with_states(&surface, |s| s.data_map.get_or_insert(Taken::default).0.replace(true));
            if taken {
                manager.post_error(
                    wp_tearing_control_manager_v1::Error::TearingControlExists,
                    "the surface already has a tearing control object",
                );
                return;
            }
            init.init(id, surface.downgrade());
        }
    }
}

impl Dispatch<WpTearingControlV1, Weak<WlSurface>> for Kalpa {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &WpTearingControlV1,
        request: wp_tearing_control_v1::Request,
        surface: &Weak<WlSurface>,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        // Without its surface the object does nothing.
        let Ok(surface) = surface.upgrade() else { return };
        match request {
            wp_tearing_control_v1::Request::SetPresentationHint { hint } => {
                set(&surface, matches!(hint, WEnum::Value(PresentationHint::Async)))
            }
            wp_tearing_control_v1::Request::Destroy => {
                set(&surface, false);
                with_states(&surface, |s| s.data_map.get_or_insert(Taken::default).0.set(false));
            }
            _ => {}
        }
    }
}

impl Kalpa {
    /// Whether the next frame on `output` may tear.
    pub(crate) fn may_tear(&self, output: &Output) -> bool {
        if !self.config.tearing || !matches!(self.lock, Lock::Unlocked) {
            return false;
        }
        let Some(w) = fullscreen_on(&self.space, output) else { return false };
        let mut tear = false;
        w.with_surfaces(|_, s| tear |= s.cached_state.get::<Hint>().current().tear);
        tear
    }
}
