//! Session lock (ext-session-lock-v1). A lock client covers every output
//! with its surfaces; until it unlocks, nothing else is drawn or gets input.
//! The client is told the session is locked only after every output has
//! shown a locked frame, so nothing private is on screen when it returns. If
//! the lock client dies without unlocking, the session stays locked: black
//! screens, no input to apps. A crashing lock screen must never unlock.

use crate::{focus::KeyFocus, state::Kalpa};
use smithay::{
    delegate_session_lock,
    output::Output,
    reexports::wayland_server::protocol::wl_output::WlOutput,
    utils::SERIAL_COUNTER,
    wayland::session_lock::{LockSurface, SessionLockHandler, SessionLockManagerState, SessionLocker},
};

#[derive(Default)]
pub enum Lock {
    #[default]
    Unlocked,
    /// Asked to lock; waiting for every output to show a locked frame.
    Pending { locker: SessionLocker, shown: Vec<String> },
    Locked,
}

impl Lock {
    pub fn is_locked(&self) -> bool {
        !matches!(self, Lock::Unlocked)
    }
}

impl SessionLockHandler for Kalpa {
    fn lock_state(&mut self) -> &mut SessionLockManagerState {
        &mut self.lock_state
    }

    fn lock(&mut self, locker: SessionLocker) {
        tracing::info!("locking the session");
        self.lock = Lock::Pending { locker, shown: Vec::new() };
        if let Some(kb) = self.seat.get_keyboard() {
            kb.set_focus(self, None, SERIAL_COUNTER.next_serial());
        }
        if self.space.outputs().next().is_none() {
            self.lock_shown_on("");
        }
        self.queue_redraw();
    }

    fn unlock(&mut self) {
        tracing::info!("session unlocked");
        self.lock = Lock::Unlocked;
        self.lock_surfaces.clear();
        self.focus_top();
        self.queue_redraw();
    }

    fn new_surface(&mut self, surface: LockSurface, output: WlOutput) {
        let Some(output) = Output::from_resource(&output) else { return };
        let size = self.space.output_geometry(&output).map(|g| g.size).unwrap_or_default();
        surface.with_pending_state(|s| s.size = Some((size.w.max(1) as u32, size.h.max(1) as u32).into()));
        surface.send_configure();
        let first = self.lock_surfaces.is_empty();
        let wl = surface.wl_surface().clone();
        self.lock_surfaces.push((output, surface));
        if first {
            if let Some(kb) = self.seat.get_keyboard() {
                kb.set_focus(self, Some(KeyFocus::Surface(wl)), SERIAL_COUNTER.next_serial());
            }
        }
        self.queue_redraw();
    }
}

delegate_session_lock!(Kalpa);

impl Kalpa {
    pub fn lock_surface(&self, output: &Output) -> Option<&LockSurface> {
        self.lock_surfaces.iter().find(|(o, s)| o == output && s.alive()).map(|(_, s)| s)
    }

    /// `output` has shown a locked frame. Once all have, confirm the lock.
    pub fn lock_shown_on(&mut self, output: &str) {
        let names: Vec<String> = self.space.outputs().map(|o| o.name()).collect();
        let done = match &mut self.lock {
            Lock::Pending { shown, .. } => {
                if !output.is_empty() && !shown.iter().any(|s| s == output) {
                    shown.push(output.to_string());
                }
                names.iter().all(|n| shown.contains(n))
            }
            _ => false,
        };
        if done {
            if let Lock::Pending { locker, .. } = std::mem::replace(&mut self.lock, Lock::Locked) {
                locker.lock();
                tracing::info!("session locked");
            }
        }
    }
}
