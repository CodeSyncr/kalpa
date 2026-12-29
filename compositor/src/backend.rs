//! The DRM/KMS backend: a logind seat (libseat), the GPU through GBM + EGL +
//! GLES, libinput, one DRM output per connected connector, and the frame loop
//! (render on change, at most one frame queued per output, continue while
//! something animates).
//!
//! Each queued frame carries the apps' presentation feedback; its vblank
//! tells them (and the frame-timing log) when it reached the screen.
//! Screens come and go (hotplug), and the machine may sleep: a watchdog
//! notices a resume, or a vblank that never came, and redraws everything.

use crate::{
    config::Config,
    cursor::Cursor,
    deco::Shaders,
    colour::Target,
    hdr::{Metadata, Switch},
    render::{self, OutElem},
    state::Kalpa,
};
use smithay::{
    backend::{
        allocator::{
            gbm::{GbmAllocator, GbmBufferFlags, GbmDevice},
            Fourcc,
        },
        drm::{
            compositor::{FrameFlags, PrimaryPlaneElement},
            exporter::gbm::GbmFramebufferExporter,
            output::{DrmOutput, DrmOutputManager, DrmOutputRenderElements},
            DrmDevice, DrmDeviceFd, DrmEvent, DrmEventMetadata, DrmEventTime, DrmNode, VrrSupport,
        },
        egl::{EGLContext, EGLDisplay},
        libinput::{LibinputInputBackend, LibinputSessionInterface},
        renderer::{
            element::{default_primary_scanout_output_compare, RenderElementStates},
            gles::GlesRenderer,
            utils::Buffer,
            ImportDma, ImportMemWl,
        },
        session::{libseat::LibSeatSession, Event as SessionEvent, Session},
        udev::{all_gpus, primary_gpu, UdevBackend, UdevEvent},
    },
    desktop::utils::{
        surface_presentation_feedback_flags_from_states, surface_primary_scanout_output,
        update_surface_primary_scanout_output, OutputPresentationFeedback,
    },
    output::{Mode as WlMode, Output, PhysicalProperties, Scale as OutputScale, Subpixel},
    reexports::{
        calloop::{
            timer::{TimeoutAction, Timer},
            EventLoop, RegistrationToken,
        },
        drm::{
            control::{connector, crtc, Device as ControlDevice, Mode as DrmMode, ModeFlags, ModeTypeFlags},
            Device as _, DriverCapability,
        },
        input::Libinput,
        rustix::fs::OFlags,
        wayland_protocols::wp::presentation_time::server::wp_presentation_feedback,
        wayland_server::{backend::GlobalId, Display},
    },
    backend::input::InputEvent,
    utils::{DeviceFd, Transform},
    wayland::presentation::Refresh,
};
use std::{
    path::Path,
    time::{Duration, Instant},
};

type Allocator = GbmAllocator<DrmDeviceFd>;
type Exporter = GbmFramebufferExporter<DrmDeviceFd>;
/// What rides along with a queued frame: the apps waiting to hear when it showed.
type FrameData = Option<OutputPresentationFeedback>;
pub type Outputs = DrmOutputManager<Allocator, Exporter, FrameData, DrmDeviceFd>;

pub struct Surface {
    pub crtc: crtc::Handle,
    pub connector: connector::Handle,
    pub output: Output,
    pub drm_output: DrmOutput<Allocator, Exporter, FrameData, DrmDeviceFd>,
    pub global: GlobalId,
    pub mode: DrmMode,
    /// A frame is queued and its vblank hasn't come yet (since when).
    pub pending: bool,
    pub queued_at: Option<Instant>,
    /// Something changed while a frame was pending: render on the vblank.
    pub again: bool,
    /// Buffers the queued frame was drawn from, whose apps wait for us.
    pub held: Vec<Buffer>,
    /// The queued frame didn't wait for the vblank.
    pub tore: bool,
    pub hdr: Switch,
    /// The colour format to go back to after HDR
    pub usual_format: Fourcc,
}

pub struct Gpu {
    pub node: DrmNode,
    pub outputs: Outputs,
    pub renderer: GlesRenderer,
    pub shaders: Shaders,
    pub cursor: Cursor,
    pub surfaces: Vec<Surface>,
    pub _token: RegistrationToken,
}

pub struct Udev {
    /// The logind seat and libinput; None when nested in another session.
    pub session: Option<LibSeatSession>,
    pub libinput: Option<Libinput>,
    pub gpu: Option<Gpu>,
    /// In a window of another session (`--nested`) instead of on the GPU.
    pub nested: Option<crate::nested::Nested>,
    pub idle_queued: bool,
    /// CLOCK_BOOTTIME − CLOCK_MONOTONIC: it grows only while the machine sleeps.
    pub slept: Duration,
    /// The kernel's count of suspends: it also counts one that stops no
    /// clock (s2idle with pm_test, as Gate 4 does in QEMU).
    pub suspends: u32,
}

impl Udev {
    /// The renderer, with the shaders and cursor that go with it.
    pub fn parts(&mut self) -> Option<(&mut GlesRenderer, &Shaders, &Cursor)> {
        if let Some(g) = self.gpu.as_mut() {
            return Some((&mut g.renderer, &g.shaders, &g.cursor));
        }
        self.nested.as_mut().map(|n| n.parts())
    }
}

pub fn run(config: Config) -> Result<(), Box<dyn std::error::Error>> {
    let mut event_loop: EventLoop<'static, Kalpa> = EventLoop::try_new()?;
    let display: Display<Kalpa> = Display::new()?;
    let (session, notifier) = LibSeatSession::new().map_err(|e| format!("no seat session (run from a logind session): {e}"))?;
    let seat = session.seat();
    let mut state = Kalpa::new(display, event_loop.handle(), event_loop.get_signal(), config);

    let mut libinput = Libinput::new_with_udev::<LibinputSessionInterface<LibSeatSession>>(session.clone().into());
    libinput.udev_assign_seat(&seat).map_err(|_| "libinput: can't assign the seat")?;
    event_loop
        .handle()
        .insert_source(LibinputInputBackend::new(libinput.clone()), |mut event, _, state| {
            if let InputEvent::DeviceAdded { device } = &mut event {
                crate::input::configure_libinput_device(device);
            }
            state.process_input(event)
        })?;

    event_loop.handle().insert_source(notifier, |event, _, state| match event {
        SessionEvent::PauseSession => {
            tracing::info!("session paused");
            if let Some(b) = state.backend.as_mut() {
                if let Some(l) = b.libinput.as_mut() {
                    l.suspend();
                }
                if let Some(g) = b.gpu.as_mut() {
                    g.outputs.pause();
                }
            }
        }
        SessionEvent::ActivateSession => {
            tracing::info!("session active");
            if let Some(b) = state.backend.as_mut() {
                if let Some(Err(e)) = b.libinput.as_mut().map(|l| l.resume()) {
                    tracing::warn!("libinput resume: {e:?}");
                }
                if let Some(g) = b.gpu.as_mut() {
                    if let Err(e) = g.outputs.activate(false) {
                        tracing::warn!("drm activate: {e}");
                    }
                    for s in &mut g.surfaces {
                        s.pending = false;
                        // Another program had the screen.
                        s.hdr.stale = true;
                    }
                }
            }
            state.queue_redraw();
        }
    })?;

    let gpu_path = primary_gpu(&seat)?
        .or_else(|| all_gpus(&seat).ok().and_then(|v| v.into_iter().next()))
        .ok_or("no GPU found")?;
    tracing::info!("GPU: {}", gpu_path.display());
    state.backend = Some(Udev { session: Some(session), libinput: Some(libinput), gpu: None, nested: None, idle_queued: false, slept: slept(), suspends: suspends() });
    state.add_gpu(&gpu_path)?;

    let udev = UdevBackend::new(&seat)?;
    event_loop.handle().insert_source(udev, |event, _, state| {
        if let UdevEvent::Changed { .. } = event {
            state.scan_connectors();
        }
    })?;

    // Once a second: did the machine sleep, or did a vblank go missing?
    event_loop.handle().insert_source(Timer::from_duration(Duration::from_secs(1)), |_, _, state| {
        state.watchdog();
        TimeoutAction::ToDuration(Duration::from_secs(1))
    })?;

    std::env::set_var("WAYLAND_DISPLAY", &state.socket);
    std::env::set_var("XDG_CURRENT_DESKTOP", "Kalpa");
    std::env::set_var("XDG_SESSION_TYPE", "wayland");
    // X11 apps: Xwayland starts now and is ready in a moment; DISPLAY is set
    // for everything started from here on.
    state.start_xwayland();
    state.start_game_socket();
    for cmd in state.config.autostart.clone() {
        state.spawn(&cmd);
    }
    state.game.tells_pad = true;
    if state.config.game_mode {
        state.set_game_mode(true);
    } else {
        // The last session may have left it a gamepad.
        state.tell_pad(false);
    }

    event_loop.run(None, &mut state, |state| {
        state.space.refresh();
        state.popups.cleanup();
        state.refresh_pointer_focus();
        let _ = state.dh.flush_clients();
    })?;
    Ok(())
}

impl Kalpa {
    fn add_gpu(&mut self, path: &Path) -> Result<(), Box<dyn std::error::Error>> {
        let backend = self.backend.as_mut().ok_or("no backend")?;
        let session = backend.session.as_mut().ok_or("no seat session")?;
        let fd = session.open(path, OFlags::RDWR | OFlags::CLOEXEC | OFlags::NOCTTY | OFlags::NONBLOCK)?;
        let fd = DrmDeviceFd::new(DeviceFd::from(fd));
        let node = DrmNode::from_file(&fd)?;
        // Keep what the screen shows (the kernel's boot logo) until the
        // first frame replaces it, rather than turning it off in between: the
        // logo stays put from power-on to the desktop (ADR-0019). Every
        // connected screen gets an output below, so none is left showing the
        // console.
        let (drm, notifier) = DrmDevice::new(fd.clone(), false)?;
        let gbm = GbmDevice::new(fd.clone())?;
        let egl = unsafe { EGLDisplay::new(gbm.clone())? };
        let context = EGLContext::new(&egl)?;
        let mut renderer = unsafe { GlesRenderer::new(context)? };
        tracing::info!("renderer ready (EGL on GBM, {node})");

        self.shm_state.update_formats(renderer.shm_formats());
        self.start_explicit_sync(&fd);
        // Offered only where it works, but a test may say otherwise.
        let can_tear = drm.is_atomic() && drm.get_driver_capability(DriverCapability::AtomicASyncPageFlip).is_ok_and(|v| v == 1);
        tracing::info!("tearing: {}", if can_tear { "yes" } else { "the driver can't" });
        if self.config.tearing && (can_tear || std::env::var_os("KALPA_TEST_TEARING").is_some()) {
            crate::tearing::init(&self.dh);
        }
        let dmabuf_formats = renderer.dmabuf_formats();
        let _dmabuf_global = self.dmabuf_state.create_global::<Kalpa>(&self.dh, dmabuf_formats);

        let render_formats = renderer.egl_context().dmabuf_render_formats().clone();
        let allocator = GbmAllocator::new(gbm.clone(), GbmBufferFlags::RENDERING | GbmBufferFlags::SCANOUT);
        let exporter = GbmFramebufferExporter::new(gbm.clone(), Some(node));
        let outputs = DrmOutputManager::new(
            drm,
            allocator,
            exporter,
            Some(gbm),
            [Fourcc::Argb8888, Fourcc::Abgr8888, Fourcc::Xrgb8888, Fourcc::Xbgr8888],
            render_formats,
        );
        let token = self.lh.insert_source(notifier, move |event, meta, state| match event {
            DrmEvent::VBlank(crtc) => state.frame_done(crtc, meta),
            DrmEvent::Error(e) => tracing::warn!("drm: {e}"),
        })?;
        let shaders = Shaders::compile(&mut renderer)?;
        let cursor = Cursor::new(self.scale);
        let backend = self.backend.as_mut().unwrap();
        backend.gpu = Some(Gpu { node, outputs, renderer, shaders, cursor, surfaces: Vec::new(), _token: token });
        self.scan_connectors();
        Ok(())
    }

    /// Set up newly connected connectors and drop disconnected ones.
    pub fn scan_connectors(&mut self) {
        let Some(mut backend) = self.backend.take() else { return };
        if let Some(gpu) = backend.gpu.as_mut() {
            self.scan_gpu(gpu);
        }
        self.backend = Some(backend);
        self.queue_redraw();
    }

    fn scan_gpu(&mut self, gpu: &mut Gpu) {
        let dev = gpu.outputs.device();
        let Ok(res) = dev.resource_handles() else { return };
        let mut connected = Vec::new();
        for &h in res.connectors() {
            if let Ok(info) = dev.get_connector(h, false) {
                if info.state() == connector::State::Connected && !info.modes().is_empty() {
                    connected.push(info);
                }
            }
        }
        // Gone.
        let gone: Vec<usize> = gpu
            .surfaces
            .iter()
            .enumerate()
            .filter(|(_, s)| !connected.iter().any(|c| c.handle() == s.connector))
            .map(|(i, _)| i)
            .collect();
        for i in gone.into_iter().rev() {
            let s = gpu.surfaces.remove(i);
            tracing::info!("output {} disconnected", s.output.name());
            self.space.unmap_output(&s.output);
            self.dh.remove_global::<Kalpa>(s.global);
            self.lock_surfaces.retain(|(o, _)| o != &s.output);
            self.timing.forget(&s.output.name());
            self.pacing.forget(&s.output.name());
            let name = s.output.name();
            gpu.shaders.colour.forget(&name);
            self.colour.screens.remove(&name);
            if self.colour.shown.as_ref() == Some(&name) {
                self.colour.shown = None;
            }
        }
        // Still there, maybe with a new preferred mode (a VM window resized,
        // a monitor's settings changed): switch to it.
        for info in &connected {
            let Some(s) = gpu.surfaces.iter_mut().find(|s| s.connector == info.handle()) else { continue };
            let usual = preferred_mode(info, self.config.mode_size());
            let mode = self.game_mode_for(info, usual);
            if mode == s.mode {
                continue;
            }
            if let Err(e) = s.drm_output.use_mode::<_, OutElem>(mode, &mut gpu.renderer, &DrmOutputRenderElements::default()) {
                tracing::warn!("output {}: mode {}x{}: {e}", s.output.name(), mode.size().0, mode.size().1);
                continue;
            }
            s.mode = mode;
            let scale = self.choose_scale(&mode, info.size());
            let wl_mode = WlMode::from(mode);
            s.output.set_preferred(WlMode::from(usual));
            s.output.change_current_state(Some(wl_mode), None, Some(OutputScale::Fractional(scale)), None);
            smithay::desktop::layer_map_for_output(&s.output).arrange();
            if gpu.cursor.scale != scale {
                gpu.cursor = Cursor::new(scale);
            }
            self.scale = scale;
            tracing::info!("output {}: now {}x{}@{} scale {scale}", s.output.name(), mode.size().0, mode.size().1, mode.vrefresh());
        }
        let scale_before = self.scale;
        // New.
        for info in connected {
            if gpu.surfaces.iter().any(|s| s.connector == info.handle()) {
                continue;
            }
            let dev = gpu.outputs.device();
            let used: Vec<crtc::Handle> = gpu.surfaces.iter().map(|s| s.crtc).collect();
            let crtc = info
                .encoders()
                .iter()
                .filter_map(|e| dev.get_encoder(*e).ok())
                .flat_map(|e| res.filter_crtcs(e.possible_crtcs()))
                .find(|c| !used.contains(c));
            let Some(crtc) = crtc else {
                tracing::warn!("no free CRTC for a connector");
                continue;
            };
            let mode = self.game_mode_for(&info, preferred_mode(&info, self.config.mode_size()));
            let name = format!("{}-{}", info.interface().as_str(), info.interface_id());
            let (pw, ph) = info.size().unwrap_or((0, 0));
            let scale = self.choose_scale(&mode, info.size());
            if gpu.cursor.scale != scale {
                gpu.cursor = Cursor::new(scale);
            }
            self.scale = scale;
            let output = Output::new(
                name.clone(),
                PhysicalProperties {
                    size: (pw as i32, ph as i32).into(),
                    subpixel: Subpixel::Unknown,
                    make: "Kalpa".into(),
                    model: name.clone(),
                },
            );
            let global = output.create_global::<Kalpa>(&self.dh);
            let wl_mode = WlMode::from(mode);
            let x = self.space.outputs().map(|o| self.space.output_geometry(o).map(|g| g.size.w).unwrap_or(0)).sum::<i32>();
            output.set_preferred(wl_mode);
            output.change_current_state(
                Some(wl_mode),
                Some(Transform::Normal),
                Some(OutputScale::Fractional(scale)),
                Some((x, 0).into()),
            );
            self.space.map_output(&output, (x, 0));
            let drm_output = match gpu.outputs.initialize_output::<_, OutElem>(
                crtc,
                mode,
                &[info.handle()],
                &output,
                None,
                &mut gpu.renderer,
                &DrmOutputRenderElements::default(),
            ) {
                Ok(o) => o,
                Err(e) => {
                    tracing::warn!("output {name}: {e}");
                    self.space.unmap_output(&output);
                    self.dh.remove_global::<Kalpa>(global);
                    continue;
                }
            };
            tracing::info!("output {name}: {}x{}@{} scale {scale} ({pw}x{ph} mm)", mode.size().0, mode.size().1, mode.vrefresh());
            let (hdr, screen) = Switch::new(gpu.outputs.device(), info.handle());
            if let Some(s) = screen {
                tracing::info!("output {name}: HDR10, up to {} cd/m²", s.max);
                self.colour.screens.insert(name.clone(), s);
            }
            let usual_format = drm_output.format();
            gpu.surfaces.push(Surface {
                hdr,
                usual_format,
                crtc,
                connector: info.handle(),
                output,
                drm_output,
                global,
                mode,
                pending: false,
                queued_at: None,
                again: false,
                held: Vec::new(),
                tore: false,
            });
        }
        // Lay the outputs out left to right again (one may have gone from the middle).
        let mut x = 0;
        for s in &gpu.surfaces {
            let w = self.space.output_geometry(&s.output).map(|g| g.size.w).unwrap_or(0);
            if self.space.output_geometry(&s.output).is_some_and(|g| g.loc.x != x) {
                s.output.change_current_state(None, None, None, Some((x, 0).into()));
                self.space.map_output(&s.output, (x, 0));
            }
            x += w;
        }
        self.colour_changed();
        self.rehome_windows();
        if self.scale != scale_before {
            self.xwayland_scale_changed();
        }
        // Pointer starts in the middle of the first output.
        let first = self.space.outputs().next().and_then(|o| self.space.output_geometry(o));
        if let Some(g) = first {
            if !g.to_f64().contains(self.pointer.current_location()) || self.pointer.current_location() == (0.0, 0.0).into() {
                let c = g.loc.to_f64() + g.size.to_f64().downscale(2.0).to_point();
                self.pointer_warp(c);
            }
        }
    }

    /// The configured scale, or one from the screen's pixel density: 2 for
    /// Retina-class panels, 1.5 and 1.25 in between, 1 for ordinary monitors
    /// and screens that report no (or a bogus) size.
    /// The mode for what is in front: in Game Mode the refresh rate may be
    /// another than `usual`'s, the size never.
    fn game_mode_for(&mut self, info: &connector::Info, usual: DrmMode) -> DrmMode {
        let rate = |m: &DrmMode| WlMode::from(*m).refresh;
        let same: Vec<DrmMode> =
            info.modes().iter().filter(|m| m.size() == usual.size() && !m.flags().contains(ModeFlags::INTERLACE)).copied().collect();
        let mut rates: Vec<i32> = same.iter().map(rate).chain([rate(&usual)]).collect();
        rates.sort_unstable();
        rates.dedup();
        let to = self.wanted_rate(&rates, rate(&usual));
        self.game.rates = rates;
        if to == rate(&usual) {
            return usual;
        }
        same.into_iter().find(|m| rate(m) == to).unwrap_or(usual)
    }

    fn choose_scale(&self, mode: &DrmMode, mm: Option<(u32, u32)>) -> f64 {
        if self.config.scale > 0.0 {
            return self.config.scale;
        }
        let Some((w_mm, _)) = mm.filter(|(w, h)| *w >= 100 && *h >= 60) else { return 1.0 };
        let dpi = mode.size().0 as f64 / (w_mm as f64 / 25.4);
        match dpi {
            d if d >= 192.0 => 2.0,
            d if d >= 160.0 => 1.5,
            d if d >= 128.0 => 1.25,
            _ => 1.0,
        }
    }

    /// Something on screen may have changed: render soon.
    pub fn queue_redraw(&mut self) {
        let Some(b) = self.backend.as_mut() else { return };
        if b.idle_queued {
            return;
        }
        b.idle_queued = true;
        self.lh.insert_idle(|state| {
            if let Some(b) = state.backend.as_mut() {
                b.idle_queued = false;
            }
            // A window that has just opened isn't on any screen until this, and
            // one that then stays still would not show.
            state.space.refresh();
            state.render_all();
        });
    }

    fn render_all(&mut self) {
        if self.backend.as_ref().is_some_and(|b| b.nested.is_some()) {
            self.render_nested();
            return;
        }
        let crtcs: Vec<crtc::Handle> = self
            .backend
            .as_ref()
            .and_then(|b| b.gpu.as_ref())
            .map(|g| g.surfaces.iter().map(|s| s.crtc).collect())
            .unwrap_or_default();
        for c in crtcs {
            self.render(c);
        }
    }

    pub(crate) fn render(&mut self, crtc: crtc::Handle) {
        let now = Instant::now();
        self.ghosts.retain(|g| !g.done(now));
        let Some(mut backend) = self.backend.take() else { return };
        if backend.session.as_ref().is_some_and(|s| !s.is_active()) {
            self.backend = Some(backend);
            return;
        }
        let mut animating = false;
        let mut output = None;
        let mut shown = false;
        let mut damaged = false;
        let mut paced = false;
        if let Some(gpu) = backend.gpu.as_mut() {
            if let Some(surface) = gpu.surfaces.iter_mut().find(|s| s.crtc == crtc) {
                if surface.pending {
                    surface.again = true;
                } else {
                    let started = Instant::now();
                    // Variable refresh while a full-screen window (a game, a
                    // video) is on top, where the screen can do it without a modeset.
                    let vrr = crate::state::fullscreen_on(&self.space, &surface.output).is_some();
                    let conn = surface.connector;
                    surface.drm_output.with_compositor(|c| {
                        if c.vrr_enabled() != vrr && matches!(c.vrr_supported(conn), Ok(VrrSupport::Supported)) {
                            if let Err(e) = c.use_vrr(vrr) {
                                tracing::warn!("vrr: {e}");
                            }
                        }
                    });
                    self.switch_hdr(surface, &gpu.outputs, &gpu.renderer);
                    let target = if surface.hdr.shown.is_some() { Target::Hdr } else { Target::Sdr };
                    let (elements, anim) = render::output_elements(&mut gpu.renderer, &gpu.shaders, &gpu.cursor, self, &surface.output, target);
                    if target == Target::Sdr {
                        gpu.shaders.colour.forget(&surface.output.name());
                    }
                    animating = anim;
                    match surface.drm_output.render_frame(&mut gpu.renderer, &elements, render::CLEAR, FrameFlags::DEFAULT) {
                        Ok(res) => {
                            // Without in-fences (virtio-gpu, software rendering) KMS would
                            // scan out a half-drawn frame: wait for the GPU to finish first.
                            if res.needs_sync() {
                                if let PrimaryPlaneElement::Swapchain(ref element) = res.primary_element {
                                    let _ = element.sync.wait();
                                }
                            }
                            let states = gpu.shaders.colour.with_layer(&surface.output.name(), res.states.clone());
                            self.update_primary_outputs(&surface.output, &states);
                            if !res.is_empty {
                                damaged = true;
                                let feedback = self.take_presentation_feedback(&surface.output, &states);
                                let tear = self.may_tear(&surface.output);
                                surface.drm_output.with_compositor(|c| c.surface().allow_tearing(tear));
                                match surface.drm_output.queue_frame(Some(feedback)) {
                                    Ok(()) => {
                                        surface.pending = true;
                                        surface.queued_at = Some(Instant::now());
                                        surface.held = self.explicit_buffers(&surface.output);
                                        surface.tore = surface.drm_output.with_compositor(|c| c.surface().tore());
                                        paced = !surface.tore;
                                        self.timing.queued(&surface.output.name(), started.elapsed(), animating);
                                    }
                                    Err(e) => tracing::warn!("queue frame: {e}"),
                                }
                            }
                            shown = true;
                        }
                        Err(e) => tracing::warn!("render: {e}"),
                    }
                    if animating {
                        surface.again = true;
                    }
                    output = Some(surface.output.clone());
                }
            }
        }
        self.backend = Some(backend);
        if let Some(o) = output {
            if shown && !matches!(self.lock, crate::lock::Lock::Unlocked) {
                self.lock_shown_on(&o.name());
            }
            self.send_frames(&o, paced);
            if damaged {
                self.screencopy_frame_shown(&o);
            }
        }
        if animating {
            self.queue_redraw_later();
        }
    }

    /// Put the screen in or out of HDR for what is in front. The mode and the
    /// first frame in it are separate steps, so that one may show for a
    /// refresh without the other.
    fn switch_hdr(&mut self, s: &mut Surface, outputs: &Outputs, renderer: &GlesRenderer) {
        let name = s.output.name();
        let to = self.hdr_wanted(&s.output).and_then(|game| Some(Metadata::new(&game, self.colour.screens.get(&name)?)));
        if to == s.hdr.shown && !s.hdr.stale {
            return;
        }
        let was = s.hdr.shown.is_some();
        let format = |code: Fourcc| {
            let modifiers: Vec<_> = renderer.egl_context().dmabuf_render_formats().iter().filter(|f| f.code == code).map(|f| f.modifier).collect();
            if modifiers.is_empty() {
                return Err(format!("the GPU can't draw {code}"));
            }
            s.drm_output.with_compositor(|c| c.set_format(outputs.allocator().clone(), code, modifiers)).map_err(|e| e.to_string())
        };
        let deeper = match (was, to.is_some()) {
            // Ten bits first: without them HDR isn't worth having.
            (false, true) => [Fourcc::Xrgb2101010, Fourcc::Xbgr2101010].into_iter().map(&format).find(Result::is_ok).unwrap_or_else(|| Err("no 10-bit format works on this screen".into())),
            _ => Ok(()),
        };
        let done = deeper.and_then(|()| s.hdr.set(outputs.device(), s.connector, to).map_err(|e| e.to_string()));
        if let Err(e) = done {
            tracing::warn!("output {name}: HDR {}: {e}", if to.is_some() { "on" } else { "off" });
            // Not again for this screen: it would blink at every frame.
            self.colour.screens.remove(&name);
            if s.hdr.set(outputs.device(), s.connector, None).is_err() {
                s.hdr.shown = None;
                s.hdr.stale = false;
            }
        }
        let is = s.hdr.shown.is_some();
        if !is && s.drm_output.format() != s.usual_format {
            if let Err(e) = format(s.usual_format) {
                tracing::warn!("output {name}: back to {}: {e}", s.usual_format);
            }
        }
        if was != is {
            tracing::info!("output {name}: HDR {}", if is { "on" } else { "off" });
            self.colour.shown = is.then_some(name);
            // Every pixel means something else now, though nothing drew.
            s.drm_output.reset_buffers();
        }
        self.colour_changed();
    }

    /// Which output each surface is mostly on (frame callbacks come from it).
    pub(crate) fn update_primary_outputs(&self, output: &Output, states: &RenderElementStates) {
        let update = |s: &smithay::reexports::wayland_server::protocol::wl_surface::WlSurface, d: &smithay::wayland::compositor::SurfaceData| {
            update_surface_primary_scanout_output(s, output, d, states, default_primary_scanout_output_compare);
        };
        for w in self.space.elements() {
            w.with_surfaces(update);
        }
        for l in smithay::desktop::layer_map_for_output(output).layers() {
            l.with_surfaces(update);
        }
        for (_, l) in self.lock_surfaces.iter().filter(|(o, _)| o == output) {
            smithay::wayland::compositor::with_surface_tree_downward(
                l.wl_surface(),
                (),
                |_, _, _| smithay::wayland::compositor::TraversalAction::DoChildren(()),
                |s, d, _| update(s, d),
                |_, _, _| true,
            );
        }
    }

    /// The presentation-time callbacks of everything drawn in this frame.
    pub(crate) fn take_presentation_feedback(&self, output: &Output, states: &RenderElementStates) -> OutputPresentationFeedback {
        let mut fb = OutputPresentationFeedback::new(output);
        let flags = |s: &_, _: &_| surface_presentation_feedback_flags_from_states(s, states);
        for w in self.space.elements() {
            if self.space.outputs_for_element(w).contains(output) {
                w.take_presentation_feedback(&mut fb, surface_primary_scanout_output, flags);
            }
        }
        for l in smithay::desktop::layer_map_for_output(output).layers() {
            l.take_presentation_feedback(&mut fb, surface_primary_scanout_output, flags);
        }
        fb
    }

    /// Windows left off every screen (theirs was unplugged) come back onto the first.
    fn rehome_windows(&mut self) {
        let Some(first) = self.output() else { return };
        let area = self.usable_area_on(&first);
        let lost: Vec<_> = self
            .space
            .elements()
            .filter(|w| !crate::win::is_override_redirect(w))
            .filter(|w| self.space.outputs_for_element(w).is_empty())
            .cloned()
            .collect();
        for (i, w) in lost.iter().enumerate() {
            let tb = crate::deco::titlebar_height(w);
            let loc = area.loc + smithay::utils::Point::from((40 + 28 * i as i32, tb + 40 + 28 * i as i32));
            tracing::info!("moving {:?} onto {}", crate::win::title(w), first.name());
            if crate::state::win_data(w, |d| d.zone).is_some() {
                let z = crate::state::win_data(w, |d| d.zone).unwrap();
                self.place(w, loc, false);
                self.snap_to(w, z);
            } else {
                self.place(w, loc, false);
            }
        }
        // Hidden windows (other spaces) keep their place relative to nothing: clamp them too.
        let bbox = self.space.outputs().filter_map(|o| self.space.output_geometry(o)).reduce(|a, b| a.merge(b));
        if let Some(b) = bbox {
            for (_, loc) in &mut self.hidden {
                if !b.contains(*loc) {
                    *loc = area.loc + smithay::utils::Point::from((40, 80));
                }
            }
        }
    }

    /// Once a second. After a suspend, or when a vblank never came (a GPU
    /// reset, a screen that went away mid-frame), the frame loop would wait
    /// forever: start it again and redraw everything.
    fn watchdog(&mut self) {
        // Tests ask for the window list by creating this file (see wm.rs).
        if let Some(dir) = std::env::var_os("XDG_RUNTIME_DIR") {
            let ask = Path::new(&dir).join("kalpa-dump-windows");
            if std::fs::remove_file(&ask).is_ok() {
                self.dump_windows();
            }
        }
        // The Shortcuts app saved: take its bindings now, no restart.
        let m = crate::config::Shortcuts::modified();
        if m != self.shortcuts_mtime {
            self.shortcuts_mtime = m;
            self.binds = self.config.binds();
            tracing::info!("shortcuts: reloaded ({} bindings)", self.binds.len());
        }
        let Some(b) = self.backend.as_mut() else { return };
        let (now, count) = (slept(), suspends());
        let resumed = now.saturating_sub(b.slept) > Duration::from_millis(500) || count != b.suspends;
        b.slept = now;
        b.suspends = count;
        if b.session.as_ref().is_some_and(|s| !s.is_active()) {
            return;
        }
        let mut stuck = Vec::new();
        if let Some(g) = b.gpu.as_mut() {
            for s in &mut g.surfaces {
                let late = s.pending && s.queued_at.is_some_and(|t| t.elapsed() > Duration::from_secs(1));
                if resumed || late {
                    stuck.push(s.output.name());
                    s.pending = false;
                    s.queued_at = None;
                    s.drm_output.with_compositor(|c| {
                        if let Err(e) = c.reset_state() {
                            tracing::warn!("resetting {}: {e}", s.output.name());
                        }
                    });
                    s.drm_output.reset_buffers();
                }
            }
        }
        if resumed {
            tracing::info!("resumed from sleep: redrawing");
            self.scan_connectors();
        } else if !stuck.is_empty() {
            tracing::warn!("no vblank for a second on {}: redrawing", stuck.join(", "));
        }
        if resumed || !stuck.is_empty() {
            self.queue_redraw();
        }
    }

    /// While animating with nothing queued (no damage), poll again next frame.
    pub(crate) fn queue_redraw_later(&mut self) {
        let pending = self
            .backend
            .as_ref()
            .and_then(|b| b.gpu.as_ref())
            .map(|g| g.surfaces.iter().any(|s| s.pending))
            .unwrap_or(false);
        if !pending {
            let _ = self.lh.insert_source(
                smithay::reexports::calloop::timer::Timer::from_duration(Duration::from_millis(16)),
                |_, _, state| {
                    state.queue_redraw();
                    smithay::reexports::calloop::timer::TimeoutAction::Drop
                },
            );
        }
    }

    fn frame_done(&mut self, crtc: crtc::Handle, meta: &mut Option<DrmEventMetadata>) {
        let mut again = false;
        let mut presented = None;
        let mut tore = false;
        if let Some(gpu) = self.backend.as_mut().and_then(|b| b.gpu.as_mut()) {
            if let Some(s) = gpu.surfaces.iter_mut().find(|s| s.crtc == crtc) {
                let feedback = match s.drm_output.frame_submitted() {
                    Ok(data) => data.flatten(),
                    Err(e) => {
                        tracing::warn!("frame submitted: {e}");
                        None
                    }
                };
                s.pending = false;
                s.queued_at = None;
                again = std::mem::take(&mut s.again);
                tore = std::mem::take(&mut s.tore);
                s.held.clear();
                let refresh = s.output.current_mode().map(|m| Duration::from_secs_f64(1000.0 / m.refresh as f64)).unwrap_or_default();
                presented = Some((s.output.clone(), feedback, refresh));
            }
        }
        if let Some((output, feedback, refresh)) = presented {
            // The kernel's flip time if it gave a monotonic one, else now.
            let hw = meta.as_ref().and_then(|m| match m.time {
                DrmEventTime::Monotonic(t) if !t.is_zero() => Some(t),
                _ => None,
            });
            let seq = meta.as_ref().map(|m| m.sequence as u64).unwrap_or(0);
            let (at, mut flags) = match hw {
                Some(t) => (
                    t,
                    wp_presentation_feedback::Kind::Vsync
                        | wp_presentation_feedback::Kind::HwClock
                        | wp_presentation_feedback::Kind::HwCompletion,
                ),
                None => (Duration::from(self.clock.now()), wp_presentation_feedback::Kind::Vsync),
            };
            if tore {
                flags.remove(wp_presentation_feedback::Kind::Vsync);
            }
            if let Some(mut fb) = feedback {
                let r = if refresh.is_zero() { Refresh::Unknown } else { Refresh::Fixed(refresh) };
                fb.presented::<_, smithay::utils::Monotonic>(at, r, seq, flags);
            }
            self.timing.presented(&output.name(), at, refresh);
            if self.timing.overlay {
                self.queue_redraw();
            }
        }
        if again {
            self.render(crtc);
        }
    }

    /// Tell the apps on `output` to draw their next frame. `paced`: one is on
    /// its way and will wait for the screen.
    pub(crate) fn send_frames(&mut self, output: &Output, paced: bool) {
        let time = self.clock.now();
        let throttle = Some(Duration::from_secs(1));
        let limited = crate::state::fullscreen_on(&self.space, output).filter(|w| self.hold_frame(w, output));
        for w in self.space.elements().filter(|w| Some(*w) != limited.as_ref()) {
            w.send_frame(output, time, throttle, surface_primary_scanout_output);
        }
        let map = smithay::desktop::layer_map_for_output(output);
        for l in map.layers() {
            l.send_frame(output, time, throttle, surface_primary_scanout_output);
        }
        drop(map);
        for (_, l) in self.lock_surfaces.iter().filter(|(o, _)| o == output) {
            smithay::desktop::utils::send_frames_surface_tree(l.wl_surface(), output, time, throttle, |_, _| Some(output.clone()));
        }
        if let smithay::input::pointer::CursorImageStatus::Surface(s) = &self.cursor_status {
            smithay::desktop::utils::send_frames_surface_tree(s, output, time, throttle, |_, _| Some(output.clone()));
        }
        self.clear_barriers(output, paced, limited.as_ref());
    }

    pub fn import_dmabuf(&mut self, dmabuf: &smithay::backend::allocator::dmabuf::Dmabuf) -> bool {
        self.backend
            .as_mut()
            .and_then(|b| b.parts())
            .map(|(r, _, _)| r.import_dmabuf(dmabuf, None).is_ok())
            .unwrap_or(false)
    }

    pub fn change_vt(&mut self, vt: i32) {
        if let Some(s) = self.backend.as_mut().and_then(|b| b.session.as_mut()) {
            if let Err(e) = s.change_vt(vt) {
                tracing::warn!("change vt {vt}: {e}");
            }
        }
    }
}

/// How long the machine has slept since boot (CLOCK_BOOTTIME − CLOCK_MONOTONIC).
fn slept() -> Duration {
    use smithay::reexports::rustix::time::{clock_gettime, ClockId};
    let ts = |c| {
        let t = clock_gettime(c);
        Duration::new(t.tv_sec as u64, t.tv_nsec as u32)
    };
    ts(ClockId::Boottime).saturating_sub(ts(ClockId::Monotonic))
}

/// How many times the machine has suspended and resumed since boot. A GPU
/// may lose its buffers on the way (QEMU's virtio-gpu does: the screen stays
/// black until they are made again), so the watchdog redraws on a change.
pub(crate) fn suspends() -> u32 {
    std::fs::read_to_string("/sys/power/suspend_stats/success").ok().and_then(|s| s.trim().parse().ok()).unwrap_or(0)
}

/// The mode `want` names (fastest refresh first), else the connector's preferred one.
fn preferred_mode(info: &connector::Info, want: Option<(u16, u16)>) -> DrmMode {
    if let Some(size) = want {
        if let Some(m) = info.modes().iter().filter(|m| m.size() == size).max_by_key(|m| m.vrefresh()) {
            return *m;
        }
        tracing::warn!("no {}x{} mode on this screen; using its preferred one", size.0, size.1);
    }
    *info.modes().iter().find(|m| m.mode_type().contains(ModeTypeFlags::PREFERRED)).unwrap_or(&info.modes()[0])
}
