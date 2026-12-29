//! Wayland protocol handlers: compositor, shm, dmabuf, xdg-shell (+ server-side
//! decorations), layer-shell, seat, clipboard, outputs, fractional scale,
//! viewporter, xdg-activation.

use crate::{
    focus::KeyFocus,
    grabs::{MoveGrab, ResizeGrab},
    state::{ClientState, Kalpa},
    win,
};
use smithay::{
    backend::{allocator::dmabuf::Dmabuf, renderer::utils::on_commit_buffer_handler},
    delegate_compositor, delegate_data_control, delegate_data_device, delegate_dmabuf, delegate_fractional_scale,
    delegate_layer_shell, delegate_output, delegate_primary_selection, delegate_seat, delegate_shm, delegate_viewporter,
    delegate_xdg_activation, delegate_xdg_decoration, delegate_xdg_shell,
    desktop::{
        find_popup_root_surface, get_popup_toplevel_coords, layer_map_for_output, LayerSurface, PopupKind, Window,
        WindowSurfaceType,
    },
    input::{
        pointer::{CursorImageStatus, Focus},
        Seat, SeatHandler, SeatState,
    },
    output::Output,
    reexports::{
        wayland_protocols::xdg::{
            decoration::zv1::server::zxdg_toplevel_decoration_v1::Mode as DecorationMode, shell::server::xdg_toplevel,
        },
        wayland_server::{
            protocol::{wl_buffer::WlBuffer, wl_output::WlOutput, wl_seat::WlSeat, wl_surface::WlSurface},
            Client, Resource,
        },
    },
    utils::{Rectangle, Serial, SERIAL_COUNTER},
    wayland::{
        buffer::BufferHandler,
        compositor::{
            add_pre_commit_hook, get_children, get_parent, is_sync_subsurface, with_states, BufferAssignment, CompositorClientState, CompositorHandler, CompositorState,
            SubsurfaceCachedState, SurfaceAttributes,
        },
        dmabuf::{DmabufGlobal, DmabufHandler, DmabufState, ImportNotifier},
        fractional_scale::{with_fractional_scale, FractionalScaleHandler},
        output::OutputHandler,
        selection::{
            data_device::{set_data_device_focus, ClientDndGrabHandler, DataDeviceHandler, DataDeviceState, ServerDndGrabHandler},
            primary_selection::{set_primary_focus, PrimarySelectionHandler, PrimarySelectionState},
            wlr_data_control::{DataControlHandler, DataControlState},
            SelectionHandler, SelectionSource, SelectionTarget,
        },
        shell::{
            wlr_layer::{KeyboardInteractivity, Layer, LayerSurface as WlrLayerSurface, LayerSurfaceData, WlrLayerShellHandler, WlrLayerShellState},
            xdg::{
                decoration::XdgDecorationHandler, PopupSurface, PositionerState, ToplevelSurface, XdgShellHandler, XdgShellState,
            },
        },
        shm::{ShmHandler, ShmState},
        xdg_activation::{XdgActivationHandler, XdgActivationState, XdgActivationToken, XdgActivationTokenData},
    },
    xwayland::XWaylandClientData,
};
use std::{os::fd::OwnedFd, time::Instant};

// ------------------------------------------------------------- compositor

impl CompositorHandler for Kalpa {
    fn compositor_state(&mut self) -> &mut CompositorState {
        &mut self.compositor_state
    }

    fn client_compositor_state<'a>(&self, client: &'a Client) -> &'a CompositorClientState {
        if let Some(d) = client.get_data::<XWaylandClientData>() {
            return &d.compositor_state;
        }
        &client.get_data::<ClientState>().unwrap().compositor_state
    }

    fn new_surface(&mut self, surface: &WlSurface) {
        add_pre_commit_hook::<Self, _>(surface, crate::pacing::wait_for_acquire);
    }

    fn commit(&mut self, surface: &WlSurface) {
        // A frame, not only a change of state: Game Mode counts them.
        let drew = self.game.on
            && with_states(surface, |s| {
                matches!(s.cached_state.get::<SurfaceAttributes>().current().buffer, Some(BufferAssignment::NewBuffer(_)))
            });
        on_commit_buffer_handler::<Self>(surface);
        // wl_subsurface.set_position takes effect when the parent's state is
        // applied (the protocol). Smithay keeps the position with the child's
        // own state, which a desynchronized child applies only on its own
        // commit, so a moved pop-up stayed put until it next drew.
        for child in get_children(surface) {
            with_states(&child, |s| {
                let mut c = s.cached_state.get::<SubsurfaceCachedState>();
                let at = c.pending().location;
                c.current().location = at;
            });
        }
        if !is_sync_subsurface(surface) {
            let mut root = surface.clone();
            while let Some(p) = get_parent(&root) {
                root = p;
            }
            if let Some(w) = self.space.elements().find(|w| win::has(w, &root)) {
                w.on_commit();
                if drew && self.front_app().as_ref() == Some(w) {
                    self.game.meter.frame(surface.id().protocol_id(), Instant::now());
                }
            }
        }

        // A new toplevel: configure it, and show it once it has a buffer.
        if let Some(i) = self.unmapped.iter().position(|w| w.toplevel().map(|t| t.wl_surface() == surface).unwrap_or(false)) {
            let w = self.unmapped[i].clone();
            w.on_commit();
            let toplevel = w.toplevel().unwrap().clone();
            if !toplevel.is_initial_configure_sent() {
                toplevel.send_configure();
            } else if has_buffer(surface) {
                self.unmapped.remove(i);
                self.map_new_window(w);
            }
        }

        self.popups.commit(surface);
        if let Some(PopupKind::Xdg(p)) = self.popups.find_popup(surface) {
            if !p.is_initial_configure_sent() {
                let _ = p.send_configure();
            }
        }

        // Layer surfaces: arrange, configure, and focus the launcher.
        let outputs: Vec<Output> = self.space.outputs().cloned().collect();
        for o in outputs {
            let mut map = layer_map_for_output(&o);
            if let Some(layer) = map.layer_for_surface(surface, WindowSurfaceType::TOPLEVEL).cloned() {
                let sent = with_states(surface, |s| s.data_map.get::<LayerSurfaceData>().unwrap().lock().unwrap().initial_configure_sent);
                map.arrange();
                if !sent {
                    layer.layer_surface().send_configure();
                }
                drop(map);
                if layer.cached_state().keyboard_interactivity == KeyboardInteractivity::Exclusive && has_buffer(surface) {
                    if let Some(kb) = self.seat.get_keyboard() {
                        if !kb.current_focus().is_some_and(|f| f.is(surface)) && !self.lock.is_locked() {
                            kb.set_focus(self, Some(surface.clone().into()), SERIAL_COUNTER.next_serial());
                        }
                    }
                }
                break;
            }
        }

        crate::grabs::handle_commit(self, surface);
        self.queue_redraw();
    }
}

fn has_buffer(surface: &WlSurface) -> bool {
    smithay::backend::renderer::utils::with_renderer_surface_state(surface, |s| s.buffer().is_some()).unwrap_or(false)
}

impl BufferHandler for Kalpa {
    fn buffer_destroyed(&mut self, _buffer: &WlBuffer) {}
}

impl ShmHandler for Kalpa {
    fn shm_state(&self) -> &ShmState {
        &self.shm_state
    }
}

impl DmabufHandler for Kalpa {
    fn dmabuf_state(&mut self) -> &mut DmabufState {
        &mut self.dmabuf_state
    }

    fn dmabuf_imported(&mut self, _global: &DmabufGlobal, dmabuf: Dmabuf, notifier: ImportNotifier) {
        if self.import_dmabuf(&dmabuf) {
            let _ = notifier.successful::<Kalpa>();
        } else {
            notifier.failed();
        }
    }
}

delegate_compositor!(Kalpa);
delegate_shm!(Kalpa);
delegate_dmabuf!(Kalpa);

// ------------------------------------------------------------- xdg-shell

impl XdgShellHandler for Kalpa {
    fn xdg_shell_state(&mut self) -> &mut XdgShellState {
        &mut self.xdg_shell_state
    }

    fn new_toplevel(&mut self, surface: ToplevelSurface) {
        // No title bar from us until the client binds xdg-decoration (then
        // server-side, see new_decoration): a client that doesn't, such as
        // GTK, draws its own, and ours would be a second one.
        self.unmapped.push(Window::new_wayland_window(surface));
    }

    fn new_popup(&mut self, surface: PopupSurface, _positioner: PositionerState) {
        self.unconstrain_popup(&surface);
        let _ = self.popups.track_popup(PopupKind::Xdg(surface));
    }

    fn reposition_request(&mut self, surface: PopupSurface, positioner: PositionerState, token: u32) {
        surface.with_pending_state(|s| {
            s.geometry = positioner.get_geometry();
            s.positioner = positioner;
        });
        self.unconstrain_popup(&surface);
        surface.send_repositioned(token);
    }

    fn move_request(&mut self, surface: ToplevelSurface, seat: WlSeat, serial: Serial) {
        let Some(seat) = Seat::<Kalpa>::from_resource(&seat) else { return };
        let Some(start) = check_grab(&seat, surface.wl_surface(), serial) else { return };
        let Some(w) = self.window_for_surface(surface.wl_surface()) else { return };
        let Some(initial) = self.space.element_location(&w) else { return };
        let ptr = seat.get_pointer().unwrap();
        ptr.set_grab(self, MoveGrab::new(start, w, initial), serial, Focus::Clear);
    }

    fn resize_request(&mut self, surface: ToplevelSurface, seat: WlSeat, serial: Serial, edges: xdg_toplevel::ResizeEdge) {
        let Some(seat) = Seat::<Kalpa>::from_resource(&seat) else { return };
        let Some(start) = check_grab(&seat, surface.wl_surface(), serial) else { return };
        let Some(w) = self.window_for_surface(surface.wl_surface()) else { return };
        let Some(loc) = self.space.element_location(&w) else { return };
        let rect = Rectangle::new(loc, w.geometry().size);
        win::set_resizing(&w, true);
        let ptr = seat.get_pointer().unwrap();
        ptr.set_grab(self, ResizeGrab::start(start, w, edges.into(), rect), serial, Focus::Clear);
    }

    fn grab(&mut self, _surface: PopupSurface, _seat: WlSeat, _serial: Serial) {
        // Popup grabs (menus closing on outside clicks) come with the shell work in Phase 4.
    }

    fn fullscreen_request(&mut self, surface: ToplevelSurface, _output: Option<smithay::reexports::wayland_server::protocol::wl_output::WlOutput>) {
        if let Some(w) = self.window_for_surface(surface.wl_surface()) {
            self.set_fullscreen(&w, true);
        }
    }

    fn unfullscreen_request(&mut self, surface: ToplevelSurface) {
        if let Some(w) = self.window_for_surface(surface.wl_surface()) {
            self.set_fullscreen(&w, false);
        }
    }

    fn maximize_request(&mut self, surface: ToplevelSurface) {
        if let Some(w) = self.window_for_surface(surface.wl_surface()) {
            if crate::state::win_data(&w, |d| d.zone) != Some(crate::wm::Zone::Maximized) {
                self.toggle_maximize(&w);
            }
        }
    }

    fn unmaximize_request(&mut self, surface: ToplevelSurface) {
        if let Some(w) = self.window_for_surface(surface.wl_surface()) {
            if crate::state::win_data(&w, |d| d.zone).is_some() {
                self.unsnap(&w);
            }
        }
    }

    fn minimize_request(&mut self, surface: ToplevelSurface) {
        if let Some(w) = self.window_for_surface(surface.wl_surface()) {
            self.minimize(&w);
        }
    }

    fn toplevel_destroyed(&mut self, surface: ToplevelSurface) {
        let s = surface.wl_surface();
        let found = self.space.elements().chain(self.unmapped.iter()).chain(self.minimized.iter())
            .chain(self.hidden.iter().map(|(w, _)| w)).find(|w| win::has(w, s)).cloned();
        if let Some(w) = found {
            self.ghost(&w, crate::ghost::GhostKind::Close);
            self.forget_window(&w);
        }
        self.focus_top();
        self.queue_redraw();
    }

    fn title_changed(&mut self, _surface: ToplevelSurface) {
        self.refresh_foreign();
        self.queue_redraw();
    }

    fn app_id_changed(&mut self, _surface: ToplevelSurface) {
        self.refresh_foreign();
    }
}

fn check_grab(seat: &Seat<Kalpa>, surface: &WlSurface, serial: Serial) -> Option<smithay::input::pointer::GrabStartData<Kalpa>> {
    let ptr = seat.get_pointer()?;
    if !ptr.has_grab(serial) {
        return None;
    }
    let start = ptr.grab_start_data()?;
    let (focus, _) = start.focus.as_ref()?;
    if !focus.id().same_client_as(&surface.id()) {
        return None;
    }
    Some(start)
}

impl Kalpa {
    fn unconstrain_popup(&self, popup: &PopupSurface) {
        let Ok(root) = find_popup_root_surface(&PopupKind::Xdg(popup.clone())) else { return };
        let Some(w) = self.window_for_surface(&root) else { return };
        let Some(o) = self.output_of(&w) else { return };
        let Some(ogeo) = self.space.output_geometry(&o) else { return };
        let Some(wgeo) = self.space.element_geometry(&w) else { return };
        let mut target = ogeo;
        target.loc -= get_popup_toplevel_coords(&PopupKind::Xdg(popup.clone()));
        target.loc -= wgeo.loc;
        popup.with_pending_state(|s| s.geometry = s.positioner.get_unconstrained_geometry(target));
    }
}

delegate_xdg_shell!(Kalpa);

impl XdgDecorationHandler for Kalpa {
    fn new_decoration(&mut self, toplevel: ToplevelSurface) {
        toplevel.with_pending_state(|s| s.decoration_mode = Some(DecorationMode::ServerSide));
        if toplevel.is_initial_configure_sent() {
            toplevel.send_pending_configure();
        }
    }

    fn request_mode(&mut self, toplevel: ToplevelSurface, mode: DecorationMode) {
        toplevel.with_pending_state(|s| s.decoration_mode = Some(mode));
        if toplevel.is_initial_configure_sent() {
            toplevel.send_pending_configure();
        }
    }

    fn unset_mode(&mut self, toplevel: ToplevelSurface) {
        toplevel.with_pending_state(|s| s.decoration_mode = Some(DecorationMode::ServerSide));
        if toplevel.is_initial_configure_sent() {
            toplevel.send_pending_configure();
        }
    }
}

delegate_xdg_decoration!(Kalpa);

// ------------------------------------------------------------- layer-shell

impl WlrLayerShellHandler for Kalpa {
    fn shell_state(&mut self) -> &mut WlrLayerShellState {
        &mut self.layer_shell_state
    }

    fn new_layer_surface(&mut self, surface: WlrLayerSurface, output: Option<WlOutput>, _layer: Layer, namespace: String) {
        let Some(output) = output.as_ref().and_then(Output::from_resource).or_else(|| self.output_at(self.pointer.current_location())) else { return };
        tracing::info!("layer surface: {namespace}");
        let mut map = layer_map_for_output(&output);
        if let Err(e) = map.map_layer(&LayerSurface::new(surface, namespace)) {
            tracing::warn!("map layer: {e}");
        }
    }

    fn layer_destroyed(&mut self, surface: WlrLayerSurface) {
        let mut refocus = false;
        let outputs: Vec<Output> = self.space.outputs().cloned().collect();
        for o in outputs {
            let mut map = layer_map_for_output(&o);
            let found = map.layers().find(|l| l.layer_surface() == &surface).cloned();
            if let Some(l) = found {
                refocus = self.seat.get_keyboard().and_then(|k| k.current_focus()).is_some_and(|f| f.is(l.wl_surface()));
                map.unmap_layer(&l);
            }
        }
        if refocus {
            self.focus_top();
        }
        self.queue_redraw();
    }
}

delegate_layer_shell!(Kalpa);

// ------------------------------------------------------------- seat & clipboard

impl SeatHandler for Kalpa {
    type KeyboardFocus = KeyFocus;
    type PointerFocus = WlSurface;
    type TouchFocus = WlSurface;

    fn seat_state(&mut self) -> &mut SeatState<Kalpa> {
        &mut self.seat_state
    }

    fn cursor_image(&mut self, _seat: &Seat<Self>, image: CursorImageStatus) {
        self.cursor_status = image;
        self.queue_redraw();
    }

    fn focus_changed(&mut self, seat: &Seat<Self>, focused: Option<&KeyFocus>) {
        let client = focused.and_then(|f| f.surface()).and_then(|s| self.dh.get_client(s.id()).ok());
        set_data_device_focus(&self.dh, seat, client.clone());
        set_primary_focus(&self.dh, seat, client);
        self.game_changed();
    }
}

delegate_seat!(Kalpa);

impl SelectionHandler for Kalpa {
    type SelectionUserData = ();

    /// A Wayland client copied: offer it to X11 clients too.
    fn new_selection(&mut self, ty: SelectionTarget, source: Option<SelectionSource>, _seat: Seat<Self>) {
        if let Some(xwm) = self.xwm.as_mut() {
            if let Err(e) = xwm.new_selection(ty, source.map(|s| s.mime_types())) {
                tracing::warn!("passing the selection to X11: {e}");
            }
        }
    }

    /// A Wayland client pastes what an X11 client copied.
    fn send_selection(&mut self, ty: SelectionTarget, mime_type: String, fd: OwnedFd, _seat: Seat<Self>, _user_data: &()) {
        if let Some(xwm) = self.xwm.as_mut() {
            if let Err(e) = xwm.send_selection(ty, mime_type, fd, self.lh.clone()) {
                tracing::warn!("reading the X11 selection: {e}");
            }
        }
    }
}

impl DataDeviceHandler for Kalpa {
    fn data_device_state(&self) -> &DataDeviceState {
        &self.data_device_state
    }
}

impl ClientDndGrabHandler for Kalpa {}
impl ServerDndGrabHandler for Kalpa {}

impl PrimarySelectionHandler for Kalpa {
    fn primary_selection_state(&self) -> &PrimarySelectionState {
        &self.primary_selection_state
    }
}

impl DataControlHandler for Kalpa {
    fn data_control_state(&self) -> &DataControlState {
        &self.data_control_state
    }
}

delegate_data_device!(Kalpa);
delegate_primary_selection!(Kalpa);
delegate_data_control!(Kalpa);

// ------------------------------------------------------------- outputs & scale

impl OutputHandler for Kalpa {}
delegate_output!(Kalpa);

impl FractionalScaleHandler for Kalpa {
    fn new_fractional_scale(&mut self, surface: WlSurface) {
        let scale = self.scale;
        with_states(&surface, |states| with_fractional_scale(states, |fs| fs.set_preferred_scale(scale)));
    }
}

delegate_fractional_scale!(Kalpa);
delegate_viewporter!(Kalpa);

// ------------------------------------------------------------- activation

impl XdgActivationHandler for Kalpa {
    fn activation_state(&mut self) -> &mut XdgActivationState {
        &mut self.activation_state
    }

    fn request_activation(&mut self, _token: XdgActivationToken, data: XdgActivationTokenData, surface: WlSurface) {
        if data.timestamp.elapsed().as_secs() < 10 {
            if let Some(w) = self.window_for_surface(&surface) {
                self.activate(&w);
            }
        }
    }
}

delegate_xdg_activation!(Kalpa);
