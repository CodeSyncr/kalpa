//! `kalpa-compositor --nested`: Kalpa in a window of another Wayland or X11
//! session (winit), for working on the compositor without a spare machine or
//! a free VT. The same state, protocols, rendering, effects and input as on
//! hardware, with one output the size of the window. No seat, no DRM, no
//! hotplug; frames go out as the window asks for them.

use crate::{
    colour::Target,
    config::Config,
    cursor::Cursor,
    deco::Shaders,
    render,
    state::Kalpa,
};
use smithay::{
    backend::{
        renderer::{damage::OutputDamageTracker, gles::GlesRenderer, ImportDma, ImportMemWl},
        winit::{self, WinitEvent, WinitGraphicsBackend},
    },
    output::{Mode, Output, PhysicalProperties, Scale as OutputScale, Subpixel},
    reexports::{
        calloop::EventLoop,
        wayland_protocols::wp::presentation_time::server::wp_presentation_feedback,
        wayland_server::Display,
    },
    utils::Transform,
    wayland::presentation::Refresh,
};
use std::time::{Duration, Instant};

/// Refresh the output claims, in mHz: the host decides when frames go out.
const REFRESH: i32 = 60_000;

pub struct Nested {
    backend: WinitGraphicsBackend<GlesRenderer>,
    output: Output,
    shaders: Shaders,
    cursor: Cursor,
    damage: OutputDamageTracker,
}

impl Nested {
    pub fn parts(&mut self) -> (&mut GlesRenderer, &Shaders, &Cursor) {
        (self.backend.renderer(), &self.shaders, &self.cursor)
    }
}

pub fn run(config: Config) -> Result<(), Box<dyn std::error::Error>> {
    let mut event_loop: EventLoop<'static, Kalpa> = EventLoop::try_new()?;
    let display: Display<Kalpa> = Display::new()?;
    let mut state = Kalpa::new(display, event_loop.handle(), event_loop.get_signal(), config);

    let (mut backend, winit) = winit::init::<GlesRenderer>().map_err(|e| format!("nested window: {e}"))?;
    backend.window().set_title("Kalpa (nested)");
    let size = backend.window_size();
    let scale = if state.config.scale > 0.0 { state.config.scale } else { backend.scale_factor().max(1.0) };
    state.scale = scale;

    let renderer = backend.renderer();
    state.shm_state.update_formats(renderer.shm_formats());
    let formats = renderer.dmabuf_formats();
    let _dmabuf = state.dmabuf_state.create_global::<Kalpa>(&state.dh, formats);
    let shaders = Shaders::compile(renderer)?;

    let output = Output::new(
        "nested".into(),
        PhysicalProperties { size: (0, 0).into(), subpixel: Subpixel::Unknown, make: "Kalpa".into(), model: "nested".into() },
    );
    let _global = output.create_global::<Kalpa>(&state.dh);
    let mode = Mode { size, refresh: REFRESH };
    output.set_preferred(mode);
    // The window's EGL surface is upside down from KMS's buffers.
    output.change_current_state(Some(mode), Some(Transform::Flipped180), Some(OutputScale::Fractional(scale)), Some((0, 0).into()));
    state.space.map_output(&output, (0, 0));
    // Pretend this is an HDR screen: its window then holds the PQ picture
    // such a screen would be sent, for tests to measure.
    if std::env::var_os("KALPA_TEST_HDR").is_some() {
        state.colour.screens.insert(output.name(), crate::colour::Screen::PRETEND);
    }
    let damage = OutputDamageTracker::from_output(&output);
    tracing::info!("nested: {}x{} scale {scale}", size.w, size.h);
    state.backend = Some(crate::backend::Udev {
        session: None,
        libinput: None,
        gpu: None,
        nested: Some(Nested { backend, output: output.clone(), shaders, cursor: Cursor::new(scale), damage }),
        idle_queued: false,
        slept: Duration::ZERO,
        suspends: crate::backend::suspends(),
    });
    let g = state.space.output_geometry(&output).unwrap_or_default();
    state.pointer_warp(g.loc.to_f64() + g.size.to_f64().downscale(2.0).to_point());

    event_loop.handle().insert_source(winit, move |event, _, state| match event {
        WinitEvent::Resized { size, .. } => {
            let mode = Mode { size, refresh: REFRESH };
            output.set_preferred(mode);
            output.change_current_state(Some(mode), None, None, None);
            smithay::desktop::layer_map_for_output(&output).arrange();
            state.queue_redraw();
        }
        WinitEvent::Input(event) => state.process_input(event),
        WinitEvent::Redraw => state.queue_redraw(),
        WinitEvent::CloseRequested => state.signal.stop(),
        WinitEvent::Focus(_) => {}
    })?;

    std::env::set_var("WAYLAND_DISPLAY", &state.socket);
    std::env::set_var("XDG_CURRENT_DESKTOP", "Kalpa");
    std::env::set_var("XDG_SESSION_TYPE", "wayland");
    // The host's X server must not be the one our X11 apps find.
    std::env::remove_var("DISPLAY");
    state.start_xwayland();
    state.start_game_socket();
    for cmd in state.config.autostart.clone() {
        state.spawn(&cmd);
    }
    // A window on a development machine isn't the handheld, but a test may say so.
    state.game.tells_pad = std::env::var_os("KALPA_HANDHELD").is_some();
    if state.config.game_mode {
        state.set_game_mode(true);
    }
    state.queue_redraw();

    event_loop.run(None, &mut state, |state| {
        state.space.refresh();
        state.popups.cleanup();
        let _ = state.dh.flush_clients();
    })?;
    Ok(())
}

impl Kalpa {
    /// Draw the nested window's frame and hand it to the host.
    pub(crate) fn render_nested(&mut self) {
        let now = Instant::now();
        self.ghosts.retain(|g| !g.done(now));
        let Some(mut backend) = self.backend.take() else { return };
        let Some(n) = backend.nested.as_mut() else {
            self.backend = Some(backend);
            return;
        };
        let output = n.output.clone();
        let started = Instant::now();
        let mut age = n.backend.buffer_age().unwrap_or(0);
        let mut animating = false;
        let mut drawn = None;
        let target = if self.hdr_wanted(&output).is_some() { Target::Hdr } else { Target::Sdr };
        let shown = (target == Target::Hdr).then(|| output.name());
        if self.colour.shown != shown {
            n.shaders.colour.forget(&output.name());
            self.colour.shown = shown;
            self.colour_changed();
            // Every pixel means something else now, though nothing drew.
            age = 0;
        }
        match n.backend.bind() {
            Ok((renderer, mut fb)) => {
                let (elements, anim) = render::output_elements(renderer, &n.shaders, &n.cursor, self, &output, target);
                animating = anim;
                match n.damage.render_output(renderer, &mut fb, age, &elements, render::CLEAR) {
                    Ok(res) => drawn = Some((res.damage.cloned(), n.shaders.colour.with_layer(&output.name(), res.states))),
                    Err(e) => tracing::warn!("nested render: {e}"),
                }
            }
            Err(e) => tracing::warn!("nested bind: {e}"),
        }
        let mut damaged = false;
        if let Some((damage, states)) = &drawn {
            if let Some(d) = damage {
                damaged = !d.is_empty();
                if let Err(e) = n.backend.submit(Some(d)) {
                    tracing::warn!("nested submit: {e}");
                }
            }
            self.update_primary_outputs(&output, states);
        }
        self.backend = Some(backend);
        if let Some((_, states)) = drawn {
            if damaged {
                let at = Duration::from(self.clock.now());
                let refresh = Duration::from_secs_f64(1000.0 / REFRESH as f64);
                let mut fb = self.take_presentation_feedback(&output, &states);
                fb.presented::<_, smithay::utils::Monotonic>(at, Refresh::Fixed(refresh), 0, wp_presentation_feedback::Kind::empty());
                self.timing.queued(&output.name(), started.elapsed(), animating);
                self.timing.presented(&output.name(), at, refresh);
                self.screencopy_frame_shown(&output);
            }
            // The host shows frames when it likes: nothing here waits for a screen.
            self.send_frames(&output, false);
        }
        if animating {
            self.queue_redraw_later();
        }
    }
}
