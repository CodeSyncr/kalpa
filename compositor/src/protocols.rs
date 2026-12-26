//! The rest of the protocols in CLAUDE.md §5.3 and what apps expect of a
//! modern compositor: presentation-time, idle-inhibit and idle-notify,
//! text-input and input-method (IMEs), cursor-shape, pointer constraints and
//! relative pointer (games, remote desktops), keyboard-shortcuts-inhibit,
//! single-pixel buffers, xdg-foreign (portal dialogs), content-type,
//! alpha-modifier, pointer gestures and the system bell. Session lock is in
//! lock.rs, screencopy in screencopy.rs.

use crate::state::Kalpa;
use smithay::{
    delegate_alpha_modifier, delegate_content_type, delegate_cursor_shape, delegate_idle_inhibit, delegate_idle_notify,
    delegate_input_method_manager, delegate_keyboard_shortcuts_inhibit, delegate_pointer_constraints,
    delegate_pointer_gestures, delegate_presentation, delegate_relative_pointer, delegate_single_pixel_buffer,
    delegate_text_input_manager, delegate_xdg_foreign, delegate_xdg_system_bell,
    desktop::{PopupKind, PopupManager},
    input::pointer::PointerHandle,
    reexports::wayland_server::protocol::wl_surface::WlSurface,
    utils::{Logical, Point, Rectangle},
    wayland::{
        idle_inhibit::IdleInhibitHandler,
        idle_notify::{IdleNotifierHandler, IdleNotifierState},
        input_method::{InputMethodHandler, PopupSurface as ImePopup},
        keyboard_shortcuts_inhibit::{KeyboardShortcutsInhibitHandler, KeyboardShortcutsInhibitState, KeyboardShortcutsInhibitor},
        pointer_constraints::{with_pointer_constraint, PointerConstraintsHandler},
        seat::WaylandFocus,
        xdg_foreign::{XdgForeignHandler, XdgForeignState},
        xdg_system_bell::XdgSystemBellHandler,
    },
};

// ------------------------------------------------------------- idle

impl IdleNotifierHandler for Kalpa {
    fn idle_notifier_state(&mut self) -> &mut IdleNotifierState<Self> {
        &mut self.idle_notifier
    }
}

impl IdleInhibitHandler for Kalpa {
    fn inhibit(&mut self, surface: WlSurface) {
        self.idle_inhibitors.push(surface);
        self.idle_notifier.set_is_inhibited(true);
    }

    fn uninhibit(&mut self, surface: WlSurface) {
        self.idle_inhibitors.retain(|s| s != &surface);
        let any = self.idle_inhibitors.iter().any(smithay::reexports::wayland_server::Resource::is_alive);
        self.idle_notifier.set_is_inhibited(any);
    }
}

delegate_idle_notify!(Kalpa);
delegate_idle_inhibit!(Kalpa);

// ------------------------------------------------------------- text input & IMEs

impl InputMethodHandler for Kalpa {
    fn new_popup(&mut self, surface: ImePopup) {
        if let Err(e) = self.popups.track_popup(PopupKind::from(surface)) {
            tracing::warn!("input method popup: {e}");
        }
    }

    fn popup_repositioned(&mut self, _surface: ImePopup) {
        self.queue_redraw();
    }

    fn dismiss_popup(&mut self, surface: ImePopup) {
        if let Some(parent) = surface.get_parent().map(|p| p.surface.clone()) {
            let _ = PopupManager::dismiss_popup(&parent, &PopupKind::from(surface));
        }
        self.queue_redraw();
    }

    /// Where the text field's window is, so the candidate list lands next to the cursor.
    fn parent_geometry(&self, parent: &WlSurface) -> Rectangle<i32, Logical> {
        self.space
            .elements()
            .find_map(|w| (w.wl_surface().as_deref() == Some(parent)).then(|| w.geometry()))
            .unwrap_or_default()
    }
}

delegate_text_input_manager!(Kalpa);
delegate_input_method_manager!(Kalpa);

// ------------------------------------------------------------- pointer

impl PointerConstraintsHandler for Kalpa {
    fn new_constraint(&mut self, surface: &WlSurface, pointer: &PointerHandle<Self>) {
        // Activate at once if the pointer is already over the surface.
        if pointer.current_focus().as_ref() == Some(surface) {
            with_pointer_constraint(surface, pointer, |c| {
                if let Some(c) = c {
                    c.activate();
                }
            });
        }
    }

    fn cursor_position_hint(&mut self, surface: &WlSurface, pointer: &PointerHandle<Self>, location: Point<f64, Logical>) {
        // A locked pointer reappears where the app says (a game's crosshair).
        let active = with_pointer_constraint(surface, pointer, |c| c.is_some_and(|c| c.is_active()));
        if !active {
            return;
        }
        let origin = self
            .space
            .elements()
            .find_map(|w| {
                (w.wl_surface().as_deref() == Some(surface))
                    .then(|| self.space.element_location(w).map(|l| self.from_window(w, (l - w.geometry().loc).to_f64() + location)))
                    .flatten()
            });
        if let Some(at) = origin {
            self.pointer.set_location(at);
        }
    }
}

delegate_pointer_constraints!(Kalpa);
delegate_relative_pointer!(Kalpa);
delegate_pointer_gestures!(Kalpa);
delegate_cursor_shape!(Kalpa);

impl smithay::wayland::tablet_manager::TabletSeatHandler for Kalpa {}

impl KeyboardShortcutsInhibitHandler for Kalpa {
    fn keyboard_shortcuts_inhibit_state(&mut self) -> &mut KeyboardShortcutsInhibitState {
        &mut self.shortcuts_inhibit_state
    }

    fn new_inhibitor(&mut self, inhibitor: KeyboardShortcutsInhibitor) {
        // Remote desktops and VMs get every key while focused. Super+Escape
        // still takes the keys back (see input.rs).
        inhibitor.activate();
    }
}

delegate_keyboard_shortcuts_inhibit!(Kalpa);

// ------------------------------------------------------------- small ones

impl XdgForeignHandler for Kalpa {
    fn xdg_foreign_state(&mut self) -> &mut XdgForeignState {
        &mut self.xdg_foreign_state
    }
}

impl XdgSystemBellHandler for Kalpa {
    fn ring(&mut self, _surface: Option<WlSurface>) {
        // Sounds come with the shell's notification work (Phase 5).
        tracing::debug!("system bell");
    }
}

delegate_xdg_foreign!(Kalpa);
delegate_xdg_system_bell!(Kalpa);
delegate_presentation!(Kalpa);
delegate_single_pixel_buffer!(Kalpa);
delegate_content_type!(Kalpa);
delegate_alpha_modifier!(Kalpa);
