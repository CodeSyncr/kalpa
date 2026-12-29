//! When an app's next frame may come, and when its last one is done with
//! (ADR-0051):
//!
//! - fifo-v1: an app that shows every frame in turn (Vulkan's FIFO) marks each
//!   with a barrier, and the next one waits until the barrier is cleared. We
//!   clear it once the frame is on its way to the screen: one per refresh, or
//!   as often as the frame limit says.
//! - linux-drm-syncobj-v1, explicit sync: the app names a point in time when a
//!   buffer is drawn, and one when we are done with it. NVIDIA's driver has
//!   no other way to say so.

use crate::state::Kalpa;
use smithay::{
    backend::{
        drm::DrmDeviceFd,
        renderer::utils::{Buffer, RendererSurfaceStateUserData},
    },
    delegate_drm_syncobj, delegate_fifo,
    desktop::{
        layer_map_for_output,
        utils::{surface_primary_scanout_output, with_surfaces_surface_tree},
        Window,
    },
    input::pointer::CursorImageStatus,
    output::Output,
    reexports::{
        calloop::timer::{TimeoutAction, Timer},
        wayland_server::{protocol::wl_surface::WlSurface, DisplayHandle, Resource},
    },
    wayland::{
        compositor::{add_blocker, with_states, CompositorHandler, SurfaceData},
        drm_syncobj::{supports_syncobj_eventfd, DrmSyncobjCachedState, DrmSyncobjHandler, DrmSyncobjState},
        fifo::{FifoBarrierCachedState, FifoManagerState},
    },
};
use std::{collections::HashMap, time::Duration};

pub struct Pacing {
    _fifo: FifoManagerState,
    syncobj: Option<DrmSyncobjState>,
    /// Per output: when barriers were last cleared.
    cleared: HashMap<String, Duration>,
    /// A timer is set to look again.
    waiting: bool,
}

impl Pacing {
    pub fn new(dh: &DisplayHandle) -> Self {
        Pacing { _fifo: FifoManagerState::new::<Kalpa>(dh), syncobj: None, cleared: HashMap::new(), waiting: false }
    }

    pub fn forget(&mut self, output: &str) {
        self.cleared.remove(output);
    }
}

/// May barriers be cleared at `now`? The time to count the next turn from, or
/// how long until they may. A frame
/// that waits for the screen paces them by itself. Without one (the app is
/// covered, or committed a frame like its last; or the flip didn't wait) the
/// clock does, or the app would run as fast as it can.
fn turn(paced: bool, last: Option<Duration>, now: Duration, refresh: Duration) -> Result<Duration, Duration> {
    match last {
        Some(last) if !paced && now < last + refresh => Err(last + refresh - now),
        // Keep to the schedule: a timer is always a little late.
        Some(last) if !paced && now < last + refresh * 2 => Ok(last + refresh),
        _ => Ok(now),
    }
}

/// Whether the app waits for this surface's barrier.
pub fn has_barrier(states: &SurfaceData) -> bool {
    states.cached_state.get::<FifoBarrierCachedState>().current().barrier.is_some()
}

impl DrmSyncobjHandler for Kalpa {
    fn drm_syncobj_state(&mut self) -> Option<&mut DrmSyncobjState> {
        self.pacing.syncobj.as_mut()
    }
}

delegate_fifo!(Kalpa);
delegate_drm_syncobj!(Kalpa);

/// Hold a commit back until its buffer is drawn, so that a slow frame delays
/// its app and not the whole screen.
pub fn wait_for_acquire(state: &mut Kalpa, _: &DisplayHandle, surface: &WlSurface) {
    let point = with_states(surface, |s| s.cached_state.get::<DrmSyncobjCachedState>().pending().acquire_point.clone());
    let (Some(point), Some(client)) = (point, surface.client()) else { return };
    let (blocker, source) = match point.generate_blocker() {
        Ok(b) => b,
        Err(e) => {
            tracing::warn!("explicit sync: can't wait for a frame: {e}");
            return;
        }
    };
    let added = state.lh.insert_source(source, move |_, _, state| {
        let dh = state.dh.clone();
        state.client_compositor_state(&client).blocker_cleared(state, &dh);
        Ok(())
    });
    match added {
        Ok(_) => add_blocker(surface, blocker),
        Err(e) => tracing::warn!("explicit sync: can't wait for a frame: {e}"),
    }
}

impl Kalpa {
    /// Offer explicit sync if the GPU's driver can do it.
    pub(crate) fn start_explicit_sync(&mut self, fd: &DrmDeviceFd) {
        let can = supports_syncobj_eventfd(fd);
        if can {
            self.pacing.syncobj = Some(DrmSyncobjState::new::<Kalpa>(&self.dh, fd.clone()));
        }
        tracing::info!("explicit sync: {}", if can { "yes" } else { "the driver can't" });
    }

    /// Every surface that may be on `output`.
    fn surfaces_on(&self, output: &Output, mut f: impl FnMut(&WlSurface, &SurfaceData)) {
        let mut here = |s: &WlSurface, d: &SurfaceData| {
            if surface_primary_scanout_output(s, d).is_none_or(|o| o == *output) {
                f(s, d);
            }
        };
        for w in self.space.elements() {
            w.with_surfaces(&mut here);
        }
        for l in layer_map_for_output(output).layers() {
            l.with_surfaces(&mut here);
        }
        for (_, l) in self.lock_surfaces.iter().filter(|(o, _)| o == output) {
            with_surfaces_surface_tree(l.wl_surface(), &mut here);
        }
        if let CursorImageStatus::Surface(s) = &self.cursor_status {
            with_surfaces_surface_tree(s, &mut here);
        }
    }

    /// The explicitly synced buffers a frame on `output` was drawn from. Their
    /// apps may draw into them as soon as we let go, so keep these until the
    /// frame is on screen: until then the GPU may still be reading them.
    pub(crate) fn explicit_buffers(&self, output: &Output) -> Vec<Buffer> {
        let mut held = Vec::new();
        self.surfaces_on(output, |_, d| {
            if let Some(state) = d.data_map.get::<RendererSurfaceStateUserData>() {
                held.extend(state.lock().unwrap().buffer().filter(|b| b.is_explicit()).cloned());
            }
        });
        held
    }

    /// Let the apps on `output` go on to their next frame, all but `limited`,
    /// which must wait for its frame limit. `paced`: a new frame is on its way
    /// and will wait for the screen.
    pub(crate) fn clear_barriers(&mut self, output: &Output, paced: bool, limited: Option<&Window>) {
        let mut skip = Vec::new();
        if let Some(w) = limited {
            w.with_surfaces(|s, _| skip.push(s.clone()));
        }
        let mut ready = Vec::new();
        self.surfaces_on(output, |s, d| {
            if has_barrier(d) && !skip.contains(s) {
                ready.push(s.clone());
            }
        });
        // Out of sight: they go on too, or a game that counts its frames
        // while minimised would hang.
        for w in self.hidden.iter().map(|(w, _)| w).chain(&self.minimized) {
            w.with_surfaces(|s, d| {
                if has_barrier(d) && !ready.contains(s) {
                    ready.push(s.clone());
                }
            });
        }
        if ready.is_empty() {
            return;
        }
        let now = Duration::from(self.clock.now());
        let refresh = output.current_mode().filter(|m| m.refresh > 0).map(|m| Duration::from_secs_f64(1000.0 / m.refresh as f64));
        let name = output.name();
        let from = match turn(paced, self.pacing.cleared.get(&name).copied(), now, refresh.unwrap_or(Duration::from_millis(16))) {
            Ok(from) => from,
            Err(wait) => {
                if !self.pacing.waiting {
                    let look_again = |_, _: &mut (), state: &mut Kalpa| {
                        state.pacing.waiting = false;
                        state.queue_redraw();
                        TimeoutAction::Drop
                    };
                    self.pacing.waiting = self.lh.insert_source(Timer::from_duration(wait), look_again).is_ok();
                }
                return;
            }
        };
        self.pacing.cleared.insert(name, from);
        let mut clients = Vec::new();
        for s in ready {
            let barrier = with_states(&s, |d| d.cached_state.get::<FifoBarrierCachedState>().current().barrier.take());
            if let Some(b) = barrier {
                b.signal();
                clients.extend(s.client().filter(|c| !clients.contains(c)));
            }
        }
        let dh = self.dh.clone();
        for c in clients {
            self.client_compositor_state(&c).blocker_cleared(self, &dh);
        }
        // Those frames asked for a redraw, maybe from within one: the loop
        // would sleep before it gets to that.
        self.signal.wakeup();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const R: Duration = Duration::from_micros(16_667);

    #[test]
    fn a_frame_that_waits_for_the_screen_sets_the_pace() {
        assert!(turn(true, None, R, R).is_ok());
        assert!(turn(true, Some(R), R + R / 4, R).is_ok());
    }

    #[test]
    fn without_one_the_clock_does() {
        assert!(turn(false, None, R, R).is_ok());
        let wait = turn(false, Some(R), R + R / 4, R).unwrap_err();
        assert_eq!(wait, R - R / 4);
        assert!(turn(false, Some(R), R + R / 4 + wait, R).is_ok());
    }

    #[test]
    fn a_late_timer_doesnt_slow_the_pace() {
        let late = R / 5;
        assert_eq!(turn(false, Some(R), R * 2 + late, R), Ok(R * 2));
        // After a pause, start from now rather than race to catch up.
        assert_eq!(turn(false, Some(R), R * 9, R), Ok(R * 9));
    }
}
