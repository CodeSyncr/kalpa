//! A Slint platform whose windows are wlr-layer-shell surfaces.
//!
//! Each Slint component created after `App::new()` gets a
//! `MinimalSoftwareWindow`; `App::add_slint_layer` puts the most recent one on
//! a layer surface. Slint renders with its software renderer straight into
//! shared-memory buffers (premultiplied ARGB8888). Pointer and keyboard
//! events from the seat go to the window under them / with focus. Surfaces
//! drawn by plain Rust code (the wallpaper) use `add_paint_layer`.

use slint::platform::{
    software_renderer::{MinimalSoftwareWindow, PremultipliedRgbaColor, RepaintBufferType, TargetPixel},
    Key, Platform, PointerEventButton, WindowAdapter, WindowEvent,
};
use slint::{LogicalPosition, PhysicalSize, PlatformError, SharedString};
use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState, FrameCallbackData, Region},
    delegate_registry,
    output::{OutputHandler, OutputState},
    reexports::{
        calloop::{EventLoop, LoopHandle},
        calloop_wayland_source::WaylandSource,
    },
    registry::{ProvidesRegistryState, RegistryState},
    registry_handlers,
    seat::{
        keyboard::{KeyEvent, KeyboardHandler, Keysym, Modifiers, RawModifiers},
        pointer::{PointerEvent, PointerEventKind, PointerHandler},
        Capability, SeatHandler, SeatState,
    },
    shell::{
        wlr_layer::{Anchor, KeyboardInteractivity, Layer, LayerShell, LayerShellHandler, LayerSurface, LayerSurfaceConfigure},
        WaylandSurface,
    },
    shm::{slot::SlotPool, Shm, ShmHandler},
};
use std::{
    cell::{Cell, RefCell},
    error::Error,
    rc::Rc,
    time::{Duration, Instant},
};
use smithay_client_toolkit::dispatch2::Dispatch2;
use wayland_protocols::ext::background_effect::v1::client::{
    ext_background_effect_manager_v1::{self, ExtBackgroundEffectManagerV1},
    ext_background_effect_surface_v1::{self, ExtBackgroundEffectSurfaceV1},
};
use wayland_client::{
    globals::registry_queue_init,
    protocol::{wl_keyboard, wl_output, wl_pointer, wl_seat, wl_shm, wl_surface},
    Connection, QueueHandle,
};

/// One pixel of a Wayland ARGB8888 buffer (little-endian: B, G, R, A),
/// premultiplied.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Bgra {
    pub b: u8,
    pub g: u8,
    pub r: u8,
    pub a: u8,
}

impl TargetPixel for Bgra {
    fn blend(&mut self, c: PremultipliedRgbaColor) {
        let ia = (255 - c.alpha) as u16;
        self.r = (self.r as u16 * ia / 255) as u8 + c.red;
        self.g = (self.g as u16 * ia / 255) as u8 + c.green;
        self.b = (self.b as u16 * ia / 255) as u8 + c.blue;
        self.a = (self.a as u16 + c.alpha as u16 - (self.a as u16 * c.alpha as u16) / 255) as u8;
    }
    fn from_rgb(r: u8, g: u8, b: u8) -> Self {
        Bgra { b, g, r, a: 255 }
    }
    fn background() -> Self {
        Bgra::default()
    }
}

struct KalpaPlatform {
    created: Rc<RefCell<Vec<Rc<MinimalSoftwareWindow>>>>,
    start: Instant,
}

impl Platform for KalpaPlatform {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
        let w = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
        self.created.borrow_mut().push(w.clone());
        Ok(w)
    }
    fn duration_since_start(&self) -> Duration {
        self.start.elapsed()
    }
}

/// Where and how a layer surface sits.
pub struct LayerSpec {
    pub layer: Layer,
    pub anchor: Anchor,
    /// Requested size; 0 on an axis means "as wide/tall as the anchors allow".
    pub size: (u32, u32),
    pub exclusive_zone: i32,
    /// top, right, bottom, left
    pub margin: (i32, i32, i32, i32),
    pub keyboard: KeyboardInteractivity,
    pub namespace: &'static str,
    /// Where the surface takes pointer input (x, y, w, h); None for all of it.
    pub input: Option<(i32, i32, i32, i32)>,
    /// The parts that are glass, for the surface's size: the compositor
    /// blurs what is behind them (ext-background-effect-v1).
    pub glass: Option<GlassFn>,
}

/// The glass rectangles (x, y, w, h) of a surface of the given size.
pub type GlassFn = Box<dyn Fn((u32, u32)) -> Vec<(i32, i32, i32, i32)>>;

/// What a layer surface asks of the compositor that can change from frame to
/// frame: where it takes the pointer (None for all of it; an empty rectangle
/// for none) and the room it keeps at its edge. The dock's grow as it
/// magnifies and shrink as it hides.
#[derive(Clone, Debug, PartialEq)]
pub struct Shape {
    pub input: Option<(i32, i32, i32, i32)>,
    pub exclusive_zone: i32,
}

pub type ShapeFn = Box<dyn Fn((u32, u32)) -> Shape>;

pub type Painter = Box<dyn FnMut(&mut [Bgra], u32, u32)>;

enum Content {
    Slint(Rc<MinimalSoftwareWindow>),
    Paint { painter: Painter, drawn: (u32, u32) },
}

struct Surface {
    layer: LayerSurface,
    namespace: &'static str,
    content: Content,
    requested: (u32, u32),
    size: (u32, u32),
    scale: i32,
    configured: bool,
    frame_pending: bool,
    glass: Option<GlassFn>,
    effect: Option<ExtBackgroundEffectSurfaceV1>,
    /// The glass rectangles last sent.
    glass_sent: Vec<(i32, i32, i32, i32)>,
    shape: Option<ShapeFn>,
    shape_sent: Option<Shape>,
    margin: (i32, i32, i32, i32),
}

/// What the shell learns about open windows (zwlr_foreign_toplevel).
pub type ToplevelCallback = Box<dyn FnMut(&mut AppState, &[crate::toplevels::Toplevel])>;

/// Told where the pointer is on the surface in a namespace (that surface's
/// own coordinates), and None when it leaves. For surfaces that look at it.
pub type PointerCallback = Box<dyn FnMut(&'static str, Option<(f32, f32)>)>;

/// Work for the event loop, queued from Slint callbacks (which cannot reach
/// the Wayland state themselves).
pub type Action = Box<dyn FnOnce(&mut AppState)>;

#[derive(Clone, Default)]
pub struct Actions(Rc<RefCell<Vec<Action>>>);

impl Actions {
    pub fn push(&self, f: impl FnOnce(&mut AppState) + 'static) {
        self.0.borrow_mut().push(Box::new(f));
    }
}

pub struct AppState {
    registry: RegistryState,
    seat_state: SeatState,
    output_state: OutputState,
    shm: Shm,
    compositor: CompositorState,
    layer_shell: LayerShell,
    pool: SlotPool,
    qh: QueueHandle<AppState>,
    surfaces: Vec<Surface>,
    keyboard: Option<wl_keyboard::WlKeyboard>,
    pointer: Option<wl_pointer::WlPointer>,
    kb_focus: Option<wl_surface::WlSurface>,
    pub seat: Option<wl_seat::WlSeat>,
    pub toplevels: crate::toplevels::Toplevels,
    effects: Option<ExtBackgroundEffectManagerV1>,
    on_pointer: Option<PointerCallback>,
    on_toplevels: Option<ToplevelCallback>,
    actions: Actions,
    quit: Rc<Cell<bool>>,
    loop_handle: LoopHandle<'static, AppState>,
}

pub struct App {
    event_loop: EventLoop<'static, AppState>,
    pub state: AppState,
    created: Rc<RefCell<Vec<Rc<MinimalSoftwareWindow>>>>,
}

impl App {
    pub fn new() -> Result<App, Box<dyn Error>> {
        let created = Rc::new(RefCell::new(Vec::new()));
        slint::platform::set_platform(Box::new(KalpaPlatform { created: created.clone(), start: Instant::now() }))
            .map_err(|e| format!("slint platform: {e:?}"))?;
        let conn = Connection::connect_to_env().map_err(|e| format!("Wayland: {e} (is WAYLAND_DISPLAY set?)"))?;
        let (globals, queue) = registry_queue_init::<AppState>(&conn)?;
        let qh = queue.handle();
        let event_loop: EventLoop<'static, AppState> = EventLoop::try_new()?;
        WaylandSource::new(conn.clone(), queue)
            .insert(event_loop.handle())
            .map_err(|e| format!("wayland source: {e:?}"))?;
        let compositor = CompositorState::bind(&globals, &qh)?;
        let layer_shell = LayerShell::bind(&globals, &qh).map_err(|e| format!("the compositor has no layer-shell: {e}"))?;
        let shm = Shm::bind(&globals, &qh)?;
        let pool = SlotPool::new(4 * 1024 * 1024, &shm)?;
        let toplevels = crate::toplevels::Toplevels::bind(&globals, &qh);
        let effects = globals.bind::<ExtBackgroundEffectManagerV1, _, _>(&qh, 1..=1, GlassData).ok();
        let state = AppState {
            registry: RegistryState::new(&globals),
            seat_state: SeatState::new(&globals, &qh),
            output_state: OutputState::new(&globals, &qh),
            shm,
            compositor,
            layer_shell,
            pool,
            qh,
            surfaces: Vec::new(),
            keyboard: None,
            pointer: None,
            kb_focus: None,
            seat: None,
            toplevels,
            effects,
            on_pointer: None,
            on_toplevels: None,
            actions: Actions::default(),
            quit: Rc::new(Cell::new(false)),
            loop_handle: event_loop.handle(),
        };
        Ok(App { event_loop, state, created })
    }

    /// Put the most recently created Slint component on a layer surface.
    pub fn add_slint_layer(&mut self, spec: LayerSpec) {
        let w = self.created.borrow_mut().pop().expect("create the Slint component before add_slint_layer");
        self.state.add_layer(spec, Content::Slint(w));
    }

    /// A layer surface drawn by `painter(pixels, width, height)` whenever its size changes.
    pub fn add_paint_layer(&mut self, spec: LayerSpec, painter: Painter) {
        self.state.add_layer(spec, Content::Paint { painter, drawn: (0, 0) });
    }

    pub fn on_toplevels(&mut self, cb: ToplevelCallback) {
        self.state.on_toplevels = Some(cb);
    }

    /// A queue for work that needs the Wayland state (see `Actions`).
    pub fn actions(&self) -> Actions {
        self.state.actions.clone()
    }

    /// Set to true to leave `run`.
    pub fn quit_flag(&self) -> Rc<Cell<bool>> {
        self.state.quit.clone()
    }

    pub fn loop_handle(&self) -> LoopHandle<'static, AppState> {
        self.state.loop_handle.clone()
    }

    pub fn run(mut self) -> Result<(), Box<dyn Error>> {
        loop {
            slint::platform::update_timers_and_animations();
            self.state.draw_all();
            if self.state.quit.get() || (self.state.surfaces.is_empty() && self.state.layers_were_added()) {
                break;
            }
            let mut timeout = slint::platform::duration_until_next_timer_update();
            if self.state.animating() {
                let frame = Duration::from_millis(16);
                timeout = Some(timeout.map_or(frame, |t| t.min(frame)));
            }
            self.event_loop.dispatch(timeout, &mut self.state)?;
            if self.state.toplevels.take_changed() {
                if let Some(mut cb) = self.state.on_toplevels.take() {
                    let list = self.state.toplevels.list();
                    cb(&mut self.state, &list);
                    self.state.on_toplevels = Some(cb);
                }
            }
            loop {
                let pending: Vec<Action> = std::mem::take(&mut *self.state.actions.0.borrow_mut());
                if pending.is_empty() {
                    break;
                }
                for f in pending {
                    f(&mut self.state);
                }
            }
        }
        Ok(())
    }
}

impl AppState {
    fn add_layer(&mut self, spec: LayerSpec, content: Content) {
        let surface = self.compositor.create_surface(&self.qh);
        let layer = self.layer_shell.create_layer_surface(&self.qh, surface, spec.layer, Some(spec.namespace), None);
        layer.set_anchor(spec.anchor);
        layer.set_size(spec.size.0, spec.size.1);
        layer.set_exclusive_zone(spec.exclusive_zone);
        layer.set_margin(spec.margin.0, spec.margin.1, spec.margin.2, spec.margin.3);
        layer.set_keyboard_interactivity(spec.keyboard);
        self.set_input(&layer, spec.input);
        layer.commit();
        self.surfaces.push(Surface {
            layer,
            namespace: spec.namespace,
            content,
            requested: spec.size,
            size: spec.size,
            scale: 1,
            configured: false,
            frame_pending: false,
            glass: spec.glass,
            effect: None,
            glass_sent: Vec::new(),
            shape: None,
            shape_sent: None,
            margin: spec.margin,
        });
    }

    fn set_input(&self, layer: &LayerSurface, input: Option<(i32, i32, i32, i32)>) {
        match input {
            Some((x, y, w, h)) => {
                if let Ok(region) = Region::new(&self.compositor) {
                    region.add(x, y, w, h);
                    layer.wl_surface().set_input_region(Some(region.wl_region()));
                }
            }
            None => layer.wl_surface().set_input_region(None),
        }
    }

    /// Ask for a new size for the layer surface in `namespace`.
    pub fn resize_layer(&mut self, namespace: &str, size: (u32, u32), input: Option<(i32, i32, i32, i32)>) {
        let Some(i) = self.surfaces.iter().position(|s| s.namespace == namespace) else { return };
        if self.surfaces[i].requested == size {
            return;
        }
        self.surfaces[i].requested = size;
        let layer = self.surfaces[i].layer.clone();
        layer.set_size(size.0, size.1);
        if self.surfaces[i].shape.is_some() {
            // Sent again for the new size.
            self.surfaces[i].shape_sent = None;
        } else {
            self.set_input(&layer, input);
        }
        layer.commit();
    }

    pub fn on_pointer(&mut self, cb: PointerCallback) {
        self.on_pointer = Some(cb);
    }

    /// Put the surface in `namespace` at new margins (top, right, bottom, left).
    pub fn move_layer(&mut self, namespace: &str, margin: (i32, i32, i32, i32)) {
        let Some(s) = self.surfaces.iter_mut().find(|s| s.namespace == namespace) else { return };
        if s.margin != margin {
            s.margin = margin;
            s.layer.set_margin(margin.0, margin.1, margin.2, margin.3);
            s.layer.commit();
        }
    }

    /// The size and scale of the surface in `namespace`, once it has one.
    pub fn layer_size(&self, namespace: &str) -> Option<((u32, u32), i32)> {
        self.surfaces.iter().find(|s| s.namespace == namespace && s.configured).map(|s| (s.size, s.scale))
    }

    /// Have the painter of the surface in `namespace` paint it again.
    pub fn repaint(&mut self, namespace: &str) {
        for s in self.surfaces.iter_mut().filter(|s| s.namespace == namespace) {
            if let Content::Paint { drawn, .. } = &mut s.content {
                *drawn = (0, 0);
            }
        }
    }

    /// Where the surface in `namespace` takes the pointer, and the room it
    /// keeps, follow `f` from now on; checked before every frame.
    pub fn set_shape(&mut self, namespace: &str, f: ShapeFn) {
        if let Some(s) = self.surfaces.iter_mut().find(|s| s.namespace == namespace) {
            s.shape = Some(f);
            s.shape_sent = None;
        }
    }

    /// Sends surface `i`'s shape if it changed; true if it did.
    fn update_shape(&mut self, i: usize) -> bool {
        let s = &self.surfaces[i];
        let Some(f) = &s.shape else { return false };
        let shape = f(s.size);
        if s.shape_sent.as_ref() == Some(&shape) {
            return false;
        }
        let layer = s.layer.clone();
        self.set_input(&layer, shape.input);
        if s.shape_sent.as_ref().map(|o| o.exclusive_zone) != Some(shape.exclusive_zone) {
            layer.set_exclusive_zone(shape.exclusive_zone);
        }
        self.surfaces[i].shape_sent = Some(shape);
        true
    }

    pub fn toplevel_list(&self) -> Vec<crate::toplevels::Toplevel> {
        self.toplevels.list()
    }

    fn layers_were_added(&self) -> bool {
        // Surfaces only disappear when the compositor closes them.
        true
    }

    fn animating(&self) -> bool {
        self.surfaces.iter().any(|s| match &s.content {
            Content::Slint(w) => w.has_active_animations(),
            _ => false,
        })
    }

    fn draw_all(&mut self) {
        // Glass and shape follow what is drawn: they go with the next commit,
        // so a surface whose glass or shape changed draws again.
        for i in 0..self.surfaces.len() {
            if !self.surfaces[i].configured {
                continue;
            }
            let changed = self.update_glass(i) | self.update_shape(i);
            if changed {
                match &self.surfaces[i].content {
                    Content::Slint(w) => w.request_redraw(),
                    Content::Paint { .. } => self.surfaces[i].layer.commit(),
                }
            }
        }
        let qh = self.qh.clone();
        for s in self.surfaces.iter_mut() {
            if !s.configured || s.frame_pending {
                continue;
            }
            let (w, h) = (s.size.0 * s.scale as u32, s.size.1 * s.scale as u32);
            if w == 0 || h == 0 {
                continue;
            }
            let pool = &mut self.pool;
            let mut draw = |paint: &mut dyn FnMut(&mut [Bgra])| -> bool {
                let Ok((buffer, canvas)) = pool.create_buffer(w as i32, h as i32, (w * 4) as i32, wl_shm::Format::Argb8888) else {
                    return false;
                };
                canvas.fill(0);
                // Safety: Bgra is four u8s with alignment 1.
                let px = unsafe { std::slice::from_raw_parts_mut(canvas.as_mut_ptr() as *mut Bgra, canvas.len() / 4) };
                paint(px);
                let surf = s.layer.wl_surface();
                surf.set_buffer_scale(s.scale);
                surf.damage_buffer(0, 0, w as i32, h as i32);
                surf.frame(&qh, FrameCallbackData(surf.clone()));
                let _ = buffer.attach_to(surf);
                s.layer.commit();
                true
            };
            let drew = match &mut s.content {
                Content::Slint(win) => {
                    let mut drew = false;
                    win.draw_if_needed(|r| {
                        drew = draw(&mut |px| {
                            r.render(px, w as usize);
                        });
                    });
                    drew
                }
                Content::Paint { painter, drawn } => {
                    if *drawn != (w, h) {
                        let ok = draw(&mut |px| painter(px, w, h));
                        if ok {
                            *drawn = (w, h);
                        }
                        ok
                    } else {
                        false
                    }
                }
            };
            if drew {
                s.frame_pending = true;
            }
        }
    }

    /// Tell the compositor which parts of surface `i` are glass, for its
    /// current size (sent with the next commit).
    fn update_glass(&mut self, i: usize) -> bool {
        let Some(mgr) = self.effects.clone() else { return false };
        let s = &mut self.surfaces[i];
        let Some(f) = &s.glass else { return false };
        let rects = f(s.size);
        if rects == s.glass_sent {
            return false;
        }
        let surface = s.layer.wl_surface().clone();
        let effect = s.effect.get_or_insert_with(|| mgr.get_background_effect(&surface, &self.qh, GlassData));
        if let Ok(region) = Region::new(&self.compositor) {
            for &(x, y, w, h) in &rects {
                region.add(x, y, w, h);
            }
            effect.set_blur_region(Some(region.wl_region()));
        }
        s.glass_sent = rects;
        true
    }

    /// The glass of the layer surface in `namespace` changed shape.
    pub fn refresh_glass(&mut self, namespace: &str) {
        if let Some(i) = self.surfaces.iter().position(|s| s.namespace == namespace) {
            self.update_glass(i);
            if let Content::Slint(w) = &self.surfaces[i].content {
                w.request_redraw();
            }
        }
    }

    fn surface_index(&self, surface: &wl_surface::WlSurface) -> Option<usize> {
        self.surfaces.iter().position(|s| s.layer.wl_surface() == surface)
    }

    fn slint_window(&self, surface: &wl_surface::WlSurface) -> Option<Rc<MinimalSoftwareWindow>> {
        let i = self.surface_index(surface)?;
        match &self.surfaces[i].content {
            Content::Slint(w) => Some(w.clone()),
            _ => None,
        }
    }

    pub fn activate_toplevel(&self, index: usize) {
        if let Some(seat) = self.seat.as_ref() {
            self.toplevels.activate(index, seat);
        }
    }
}

// ------------------------------------------------------------------ handlers

impl CompositorHandler for AppState {
    fn scale_factor_changed(&mut self, _: &Connection, _: &QueueHandle<Self>, surface: &wl_surface::WlSurface, factor: i32) {
        if let Some(i) = self.surface_index(surface) {
            let s = &mut self.surfaces[i];
            s.scale = factor.max(1);
            if let Content::Slint(w) = &s.content {
                w.dispatch_event(WindowEvent::ScaleFactorChanged { scale_factor: s.scale as f32 });
                w.set_size(PhysicalSize::new(s.size.0 * s.scale as u32, s.size.1 * s.scale as u32));
                w.request_redraw();
            }
        }
    }
    fn transform_changed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: wl_output::Transform) {}
    fn frame(&mut self, _: &Connection, _: &QueueHandle<Self>, surface: &wl_surface::WlSurface, _: u32) {
        if let Some(i) = self.surface_index(surface) {
            self.surfaces[i].frame_pending = false;
        }
    }
    fn surface_enter(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: &wl_output::WlOutput) {}
    fn surface_leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: &wl_output::WlOutput) {}
}

impl OutputHandler for AppState {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.output_state
    }
    fn new_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
}

impl LayerShellHandler for AppState {
    fn closed(&mut self, _: &Connection, _: &QueueHandle<Self>, layer: &LayerSurface) {
        self.surfaces.retain(|s| s.layer.wl_surface() != layer.wl_surface());
        if self.surfaces.is_empty() {
            self.quit.set(true);
        }
    }

    fn configure(&mut self, _: &Connection, _: &QueueHandle<Self>, layer: &LayerSurface, cfg: LayerSurfaceConfigure, _serial: u32) {
        let Some(i) = self.surface_index(layer.wl_surface()) else { return };
        let s = &mut self.surfaces[i];
        let w = if cfg.new_size.0 == 0 { s.requested.0.max(1) } else { cfg.new_size.0 };
        let h = if cfg.new_size.1 == 0 { s.requested.1.max(1) } else { cfg.new_size.1 };
        s.size = (w, h);
        s.configured = true;
        if let Content::Slint(win) = &s.content {
            win.dispatch_event(WindowEvent::ScaleFactorChanged { scale_factor: s.scale as f32 });
            win.set_size(PhysicalSize::new(w * s.scale as u32, h * s.scale as u32));
            win.request_redraw();
        }
        // After the size is set: the glass may follow the layout.
        self.update_glass(i);
    }
}

impl SeatHandler for AppState {
    fn seat_state(&mut self) -> &mut SeatState {
        &mut self.seat_state
    }
    fn new_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, seat: wl_seat::WlSeat) {
        self.seat.get_or_insert(seat);
    }
    fn new_capability(&mut self, _: &Connection, qh: &QueueHandle<Self>, seat: wl_seat::WlSeat, cap: Capability) {
        self.seat.get_or_insert(seat.clone());
        if cap == Capability::Keyboard && self.keyboard.is_none() {
            let lh = self.loop_handle.clone();
            self.keyboard = self
                .seat_state
                .get_keyboard_with_repeat(qh, &seat, None, lh, Box::new(|state, _kbd, event| state.key(event, KeyKind::Repeat)))
                .ok();
        }
        if cap == Capability::Pointer && self.pointer.is_none() {
            self.pointer = self.seat_state.get_pointer(qh, &seat).ok();
        }
    }
    fn remove_capability(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat, cap: Capability) {
        if cap == Capability::Keyboard {
            if let Some(k) = self.keyboard.take() {
                k.release();
            }
        }
        if cap == Capability::Pointer {
            if let Some(p) = self.pointer.take() {
                p.release();
            }
        }
    }
    fn remove_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}
}

#[derive(Clone, Copy, PartialEq)]
enum KeyKind {
    Press,
    Repeat,
    Release,
}

fn key_text(event: &KeyEvent) -> Option<SharedString> {
    let k = match event.keysym {
        Keysym::BackSpace => Key::Backspace,
        Keysym::Tab | Keysym::ISO_Left_Tab => Key::Tab,
        Keysym::Return | Keysym::KP_Enter => Key::Return,
        Keysym::Escape => Key::Escape,
        Keysym::Delete | Keysym::KP_Delete => Key::Delete,
        Keysym::Left | Keysym::KP_Left => Key::LeftArrow,
        Keysym::Right | Keysym::KP_Right => Key::RightArrow,
        Keysym::Up | Keysym::KP_Up => Key::UpArrow,
        Keysym::Down | Keysym::KP_Down => Key::DownArrow,
        Keysym::Home | Keysym::KP_Home => Key::Home,
        Keysym::End | Keysym::KP_End => Key::End,
        Keysym::Page_Up => Key::PageUp,
        Keysym::Page_Down => Key::PageDown,
        Keysym::Shift_L => Key::Shift,
        Keysym::Shift_R => Key::ShiftR,
        Keysym::Control_L => Key::Control,
        Keysym::Control_R => Key::ControlR,
        Keysym::Alt_L => Key::Alt,
        Keysym::Alt_R | Keysym::ISO_Level3_Shift => Key::AltGr,
        Keysym::Super_L => Key::Meta,
        Keysym::Super_R => Key::MetaR,
        _ => {
            let t = event.utf8.clone()?;
            if t.is_empty() || t.chars().any(|c| c.is_control()) {
                return None;
            }
            return Some(t.into());
        }
    };
    Some(k.into())
}

impl AppState {
    fn key(&mut self, event: KeyEvent, kind: KeyKind) {
        let Some(focus) = self.kb_focus.clone() else { return };
        let Some(w) = self.slint_window(&focus) else { return };
        let Some(text) = key_text(&event) else { return };
        let ev = match kind {
            KeyKind::Press => WindowEvent::KeyPressed { text },
            KeyKind::Repeat => WindowEvent::KeyPressRepeated { text },
            KeyKind::Release => WindowEvent::KeyReleased { text },
        };
        w.dispatch_event(ev);
    }
}

impl KeyboardHandler for AppState {
    fn enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        surface: &wl_surface::WlSurface,
        _: u32,
        _: &[u32],
        _: &[Keysym],
    ) {
        self.kb_focus = Some(surface.clone());
        if let Some(w) = self.slint_window(surface) {
            w.dispatch_event(WindowEvent::WindowActiveChanged(true));
        }
    }
    fn leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, surface: &wl_surface::WlSurface, _: u32) {
        if let Some(w) = self.slint_window(surface) {
            w.dispatch_event(WindowEvent::WindowActiveChanged(false));
        }
        if self.kb_focus.as_ref() == Some(surface) {
            self.kb_focus = None;
        }
    }
    fn press_key(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: u32, event: KeyEvent) {
        self.key(event, KeyKind::Press);
    }
    fn repeat_key(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: u32, event: KeyEvent) {
        self.key(event, KeyKind::Repeat);
    }
    fn release_key(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: u32, event: KeyEvent) {
        self.key(event, KeyKind::Release);
    }
    fn update_modifiers(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: u32,
        _: Modifiers,
        _: RawModifiers,
        _: u32,
    ) {
    }
}

impl PointerHandler for AppState {
    fn pointer_frame(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_pointer::WlPointer, events: &[PointerEvent]) {
        for e in events {
            if let (Some(i), Some(cb)) = (self.surface_index(&e.surface), self.on_pointer.as_mut()) {
                let at = match e.kind {
                    PointerEventKind::Leave { .. } => None,
                    _ => Some((e.position.0 as f32, e.position.1 as f32)),
                };
                cb(self.surfaces[i].namespace, at);
            }
            let Some(w) = self.slint_window(&e.surface) else { continue };
            let position = LogicalPosition::new(e.position.0 as f32, e.position.1 as f32);
            let button = |b: u32| match b {
                0x110 => PointerEventButton::Left,
                0x111 => PointerEventButton::Right,
                0x112 => PointerEventButton::Middle,
                _ => PointerEventButton::Other,
            };
            let ev = match e.kind {
                PointerEventKind::Enter { .. } | PointerEventKind::Motion { .. } => WindowEvent::PointerMoved { position },
                PointerEventKind::Leave { .. } => WindowEvent::PointerExited,
                PointerEventKind::Press { button: b, .. } => WindowEvent::PointerPressed { position, button: button(b) },
                PointerEventKind::Release { button: b, .. } => WindowEvent::PointerReleased { position, button: button(b) },
                PointerEventKind::Axis { horizontal, vertical, .. } => WindowEvent::PointerScrolled {
                    position,
                    delta_x: -horizontal.absolute as f32,
                    delta_y: -vertical.absolute as f32,
                },
            };
            w.dispatch_event(ev);
        }
    }
}

impl ShmHandler for AppState {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}

delegate_registry!(AppState);

impl ProvidesRegistryState for AppState {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry
    }
    registry_handlers![OutputState, SeatState];
}

smithay_client_toolkit::delegate_dispatch2!(AppState);

/// User data for the background-effect objects (they send nothing we need).
pub struct GlassData;

impl Dispatch2<ExtBackgroundEffectManagerV1, AppState> for GlassData {
    fn event(&self, _: &mut AppState, _: &ExtBackgroundEffectManagerV1, _: ext_background_effect_manager_v1::Event, _: &Connection, _: &QueueHandle<AppState>) {}
}

impl Dispatch2<ExtBackgroundEffectSurfaceV1, AppState> for GlassData {
    fn event(&self, _: &mut AppState, _: &ExtBackgroundEffectSurfaceV1, _: ext_background_effect_surface_v1::Event, _: &Connection, _: &QueueHandle<AppState>) {}
}

/// Run a command line detached from the shell.
/// Quotes one argument for the shell command line `spawn` runs.
pub fn quote(arg: &str) -> String {
    format!("'{}'", arg.replace('\'', "'\\''"))
}

pub fn spawn(cmd: &str) {
    use std::os::unix::process::CommandExt;
    let mut c = std::process::Command::new("/bin/sh");
    c.arg("-c").arg(format!("exec {cmd}")).process_group(0);
    match c.spawn() {
        Ok(mut child) => {
            std::thread::spawn(move || {
                let _ = child.wait();
            });
        }
        Err(e) => eprintln!("kalpa-shell: spawn {cmd}: {e}"),
    }
}
