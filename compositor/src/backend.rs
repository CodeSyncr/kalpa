//! The DRM/KMS backend: a logind seat (libseat), the GPU through GBM + EGL +
//! GLES, libinput, one DRM output per connected connector, and the frame loop
//! (render on change, at most one frame queued per output, continue while
//! something animates).

use crate::{
    config::Config,
    cursor::Cursor,
    deco::Shaders,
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
            DrmDevice, DrmDeviceFd, DrmEvent, DrmNode,
        },
        egl::{EGLContext, EGLDisplay},
        libinput::{LibinputInputBackend, LibinputSessionInterface},
        renderer::{gles::GlesRenderer, ImportDma, ImportMemWl},
        session::{libseat::LibSeatSession, Event as SessionEvent, Session},
        udev::{all_gpus, primary_gpu, UdevBackend, UdevEvent},
    },
    output::{Mode as WlMode, Output, PhysicalProperties, Scale as OutputScale, Subpixel},
    reexports::{
        calloop::{EventLoop, RegistrationToken},
        drm::control::{connector, crtc, Device as ControlDevice, Mode as DrmMode, ModeTypeFlags},
        input::Libinput,
        rustix::fs::OFlags,
        wayland_server::{backend::GlobalId, Display},
    },
    utils::{DeviceFd, Transform},
};
use std::{path::Path, time::Duration};

type Allocator = GbmAllocator<DrmDeviceFd>;
type Exporter = GbmFramebufferExporter<DrmDeviceFd>;
pub type Outputs = DrmOutputManager<Allocator, Exporter, (), DrmDeviceFd>;

pub struct Surface {
    pub crtc: crtc::Handle,
    pub connector: connector::Handle,
    pub output: Output,
    pub drm_output: DrmOutput<Allocator, Exporter, (), DrmDeviceFd>,
    pub global: GlobalId,
    pub mode: DrmMode,
    /// A frame is queued and its vblank hasn't come yet.
    pub pending: bool,
    /// Something changed while a frame was pending: render on the vblank.
    pub again: bool,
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
    pub session: LibSeatSession,
    pub libinput: Libinput,
    pub gpu: Option<Gpu>,
    pub idle_queued: bool,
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
        .insert_source(LibinputInputBackend::new(libinput.clone()), |event, _, state| state.process_input(event))?;

    event_loop.handle().insert_source(notifier, |event, _, state| match event {
        SessionEvent::PauseSession => {
            tracing::info!("session paused");
            if let Some(b) = state.backend.as_mut() {
                b.libinput.suspend();
                if let Some(g) = b.gpu.as_mut() {
                    g.outputs.pause();
                }
            }
        }
        SessionEvent::ActivateSession => {
            tracing::info!("session active");
            if let Some(b) = state.backend.as_mut() {
                if let Err(e) = b.libinput.resume() {
                    tracing::warn!("libinput resume: {e:?}");
                }
                if let Some(g) = b.gpu.as_mut() {
                    if let Err(e) = g.outputs.activate(false) {
                        tracing::warn!("drm activate: {e}");
                    }
                    for s in &mut g.surfaces {
                        s.pending = false;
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
    state.backend = Some(Udev { session, libinput, gpu: None, idle_queued: false });
    state.add_gpu(&gpu_path)?;

    let udev = UdevBackend::new(&seat)?;
    event_loop.handle().insert_source(udev, |event, _, state| {
        if let UdevEvent::Changed { .. } = event {
            state.scan_connectors();
        }
    })?;

    std::env::set_var("WAYLAND_DISPLAY", &state.socket);
    std::env::set_var("XDG_CURRENT_DESKTOP", "Kalpa");
    std::env::set_var("XDG_SESSION_TYPE", "wayland");
    for cmd in state.config.autostart.clone() {
        state.spawn(&cmd);
    }

    event_loop.run(None, &mut state, |state| {
        state.space.refresh();
        state.popups.cleanup();
        let _ = state.dh.flush_clients();
    })?;
    Ok(())
}

impl Kalpa {
    fn add_gpu(&mut self, path: &Path) -> Result<(), Box<dyn std::error::Error>> {
        let backend = self.backend.as_mut().ok_or("no backend")?;
        let fd = backend.session.open(path, OFlags::RDWR | OFlags::CLOEXEC | OFlags::NOCTTY | OFlags::NONBLOCK)?;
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
        let token = self.lh.insert_source(notifier, move |event, _meta, state| match event {
            DrmEvent::VBlank(crtc) => state.frame_done(crtc),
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
        }
        // Still there, maybe with a new preferred mode (a VM window resized,
        // a monitor's settings changed): switch to it.
        for info in &connected {
            let Some(s) = gpu.surfaces.iter_mut().find(|s| s.connector == info.handle()) else { continue };
            let mode = preferred_mode(info, self.config.mode_size());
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
            s.output.set_preferred(wl_mode);
            s.output.change_current_state(Some(wl_mode), None, Some(OutputScale::Fractional(scale)), None);
            smithay::desktop::layer_map_for_output(&s.output).arrange();
            if gpu.cursor.scale != scale {
                gpu.cursor = Cursor::new(scale);
            }
            self.scale = scale;
            tracing::info!("output {}: now {}x{}@{} scale {scale}", s.output.name(), mode.size().0, mode.size().1, mode.vrefresh());
        }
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
            let mode = preferred_mode(&info, self.config.mode_size());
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
            gpu.surfaces.push(Surface { crtc, connector: info.handle(), output, drm_output, global, mode, pending: false, again: false });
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
            state.render_all();
        });
    }

    fn render_all(&mut self) {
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

    fn render(&mut self, crtc: crtc::Handle) {
        let Some(mut backend) = self.backend.take() else { return };
        if !backend.session.is_active() {
            self.backend = Some(backend);
            return;
        }
        let mut animating = false;
        let mut output = None;
        if let Some(gpu) = backend.gpu.as_mut() {
            if let Some(surface) = gpu.surfaces.iter_mut().find(|s| s.crtc == crtc) {
                if surface.pending {
                    surface.again = true;
                } else {
                    let (elements, anim) = render::output_elements(&mut gpu.renderer, &gpu.shaders, &gpu.cursor, self, &surface.output);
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
                            if !res.is_empty {
                                match surface.drm_output.queue_frame(()) {
                                    Ok(()) => surface.pending = true,
                                    Err(e) => tracing::warn!("queue frame: {e}"),
                                }
                            }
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
            self.send_frames(&o);
        }
        if animating {
            self.queue_redraw_later();
        }
    }

    /// While animating with nothing queued (no damage), poll again next frame.
    fn queue_redraw_later(&mut self) {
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

    fn frame_done(&mut self, crtc: crtc::Handle) {
        let mut again = false;
        if let Some(gpu) = self.backend.as_mut().and_then(|b| b.gpu.as_mut()) {
            if let Some(s) = gpu.surfaces.iter_mut().find(|s| s.crtc == crtc) {
                if let Err(e) = s.drm_output.frame_submitted() {
                    tracing::warn!("frame submitted: {e}");
                }
                s.pending = false;
                again = std::mem::take(&mut s.again);
            }
        }
        if again {
            self.render(crtc);
        }
    }

    fn send_frames(&mut self, output: &Output) {
        let time = self.clock.now();
        let throttle = Some(Duration::from_secs(1));
        for w in self.space.elements() {
            w.send_frame(output, time, throttle, |_, _| Some(output.clone()));
        }
        let map = smithay::desktop::layer_map_for_output(output);
        for l in map.layers() {
            l.send_frame(output, time, throttle, |_, _| Some(output.clone()));
        }
        drop(map);
        if let smithay::input::pointer::CursorImageStatus::Surface(s) = &self.cursor_status {
            smithay::desktop::utils::send_frames_surface_tree(s, output, time, throttle, |_, _| Some(output.clone()));
        }
    }

    pub fn import_dmabuf(&mut self, dmabuf: &smithay::backend::allocator::dmabuf::Dmabuf) -> bool {
        self.backend
            .as_mut()
            .and_then(|b| b.gpu.as_mut())
            .map(|g| g.renderer.import_dmabuf(dmabuf, None).is_ok())
            .unwrap_or(false)
    }

    pub fn change_vt(&mut self, vt: i32) {
        if let Some(b) = self.backend.as_mut() {
            if let Err(e) = b.session.change_vt(vt) {
                tracing::warn!("change vt {vt}: {e}");
            }
        }
    }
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
