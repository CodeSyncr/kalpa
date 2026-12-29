//! The compositor's state: protocol globals, the window space, the seat, and
//! the window-management operations (focus, place, maximize, snap, minimize).

use crate::{
    backend::Udev,
    config::{Bind, Config},
    deco,
    focus::KeyFocus,
    lock::Lock,
    timing::FrameTiming,
    win,
};
use smithay::{
    backend::renderer::gles::element::PixelShaderElement,
    desktop::{layer_map_for_output, PopupManager, Space, Window, WindowSurfaceType},
    input::{
        keyboard::XkbConfig,
        pointer::{CursorImageStatus, PointerHandle},
        Seat, SeatState,
    },
    output::Output,
    reexports::{
        calloop::{generic::Generic, Interest, LoopHandle, LoopSignal, Mode, PostAction},
        wayland_server::{
            backend::{ClientData, ClientId, DisconnectReason},
            protocol::wl_surface::WlSurface,
            Display, DisplayHandle,
        },
    },
    utils::{Clock, Logical, Monotonic, Point, Rectangle, Serial, Size, SERIAL_COUNTER},
    wayland::{
        compositor::{CompositorClientState, CompositorState},
        dmabuf::DmabufState,
        fractional_scale::FractionalScaleManagerState,
        output::OutputManagerState,
        selection::{
            data_device::DataDeviceState, primary_selection::PrimarySelectionState,
            wlr_data_control::DataControlState,
        },
        shell::{
            wlr_layer::{Layer as WlrLayer, WlrLayerShellState},
            xdg::{decoration::XdgDecorationState, XdgShellState},
        },
        shm::ShmState,
        socket::ListeningSocketSource,
        viewporter::ViewporterState,
        xdg_activation::XdgActivationState,
        alpha_modifier::AlphaModifierState,
        content_type::ContentTypeState,
        cursor_shape::CursorShapeManagerState,
        idle_inhibit::IdleInhibitManagerState,
        idle_notify::IdleNotifierState,
        input_method::InputMethodManagerState,
        keyboard_shortcuts_inhibit::KeyboardShortcutsInhibitState,
        pointer_constraints::PointerConstraintsState,
        pointer_gestures::PointerGesturesState,
        presentation::PresentationState,
        relative_pointer::RelativePointerManagerState,
        session_lock::{LockSurface, SessionLockManagerState},
        single_pixel_buffer::SinglePixelBufferState,
        text_input::TextInputManagerState,
        xdg_foreign::XdgForeignState,
        xdg_system_bell::XdgSystemBellState,
        xwayland_shell::XWaylandShellState,
    },
    xwayland::X11Wm,
};
use std::{cell::RefCell, os::unix::process::CommandExt, process::Command, sync::Arc, time::Instant};

/// Per-window compositor data, kept in the window's user data.
#[derive(Default)]
pub struct WinData {
    /// When the window first showed (drives the open animation).
    pub opened: Option<Instant>,
    /// Geometry before a maximize or snap, to go back to.
    pub restore: Option<Rectangle<i32, Logical>>,
    pub shadow: Option<PixelShaderElement>,
    /// What the shadow was last drawn for: its uniforms change only with it.
    pub shadow_key: Vec<f32>,
    pub titlebar: Option<PixelShaderElement>,
    pub titlebar_key: Vec<f32>,
    pub title: Option<deco::TitleTexture>,
    /// Title-bar button under the pointer: 0 none, 1 minimize, 2 full screen, 3 close.
    pub hover: u8,
    /// The space (virtual desktop) the window lives on.
    pub space_index: usize,
    /// Where it is snapped, if it is.
    pub zone: Option<crate::wm::Zone>,
    /// Full screen: the rectangle and snap zone to go back to.
    pub fullscreen: Option<(Rectangle<i32, Logical>, Option<crate::wm::Zone>)>,
    /// Full screen with the pointer at the top edge: when our title bar
    /// started coming down over the window.
    pub peek: Option<Instant>,
    /// The game it was started as, by the library ("steam:620").
    pub game: Option<String>,
}

/// Whether `w` is full screen. Safe inside `win_data` (reads false there).
pub fn is_fullscreen(w: &Window) -> bool {
    w.user_data()
        .get::<RefCell<WinData>>()
        .and_then(|c| c.try_borrow().ok().map(|d| d.fullscreen.is_some()))
        .unwrap_or(false)
}

/// The window on top of `output`'s stack, if it is full screen: it covers
/// the menu bar and the dock, and may be scanned out directly.
pub fn fullscreen_on(space: &smithay::desktop::Space<Window>, output: &Output) -> Option<Window> {
    space.elements_for_output(output).last().filter(|w| is_fullscreen(w)).cloned()
}

pub fn win_data<T>(w: &Window, f: impl FnOnce(&mut WinData) -> T) -> T {
    w.user_data().insert_if_missing(|| RefCell::new(WinData::default()));
    let cell = w.user_data().get::<RefCell<WinData>>().unwrap();
    let mut d = cell.borrow_mut();
    f(&mut d)
}

#[derive(Default)]
pub struct ClientState {
    pub compositor_state: CompositorClientState,
}

impl ClientData for ClientState {
    fn initialized(&self, _id: ClientId) {}
    fn disconnected(&self, _id: ClientId, _reason: DisconnectReason) {}
}

pub struct Kalpa {
    pub dh: DisplayHandle,
    pub lh: LoopHandle<'static, Kalpa>,
    pub signal: LoopSignal,
    pub clock: Clock<Monotonic>,
    pub socket: String,
    pub config: Config,
    /// The scale in use: configured, or chosen for the screen (see choose_scale).
    pub scale: f64,
    pub binds: Vec<Bind>,
    /// shortcuts.toml's modification time when `binds` were made.
    pub shortcuts_mtime: Option<std::time::SystemTime>,
    pub started: Instant,

    pub space: Space<Window>,
    /// Toplevels that exist but have not drawn a first buffer yet.
    pub unmapped: Vec<Window>,
    pub minimized: Vec<Window>,
    pub popups: PopupManager,

    pub seat: Seat<Kalpa>,
    pub seat_state: SeatState<Kalpa>,
    pub pointer: PointerHandle<Kalpa>,
    pub cursor_status: CursorImageStatus,
    /// Keys pressed while a binding fired, swallowed on release too.
    pub suppressed_keys: Vec<u32>,
    pub last_titlebar_click: Option<(Instant, Window)>,

    pub compositor_state: CompositorState,
    pub xdg_shell_state: XdgShellState,
    pub layer_shell_state: WlrLayerShellState,
    pub shm_state: ShmState,
    pub dmabuf_state: DmabufState,
    pub output_manager_state: OutputManagerState,
    pub data_device_state: DataDeviceState,
    pub primary_selection_state: PrimarySelectionState,
    pub data_control_state: DataControlState,
    pub decoration_state: XdgDecorationState,
    pub fractional_scale_state: FractionalScaleManagerState,
    pub viewporter_state: ViewporterState,
    pub activation_state: XdgActivationState,
    pub foreign: crate::foreign::ForeignToplevels,
    pub screencopy: crate::screencopy::Screencopy,
    pub xwayland_shell_state: XWaylandShellState,
    /// The X11 window manager, once Xwayland is up.
    pub xwm: Option<X11Wm>,
    pub xdisplay: Option<u32>,
    pub presentation_state: PresentationState,
    pub idle_notifier: IdleNotifierState<Kalpa>,
    pub idle_inhibitors: Vec<WlSurface>,
    pub lock_state: SessionLockManagerState,
    pub lock: Lock,
    pub lock_surfaces: Vec<(Output, LockSurface)>,
    pub shortcuts_inhibit_state: KeyboardShortcutsInhibitState,
    pub xdg_foreign_state: XdgForeignState,
    pub timing: FrameTiming,
    pub pacing: crate::pacing::Pacing,
    pub game: crate::game::Game,
    pub colour: crate::colour::Colour,
    /// Windows on the spaces not shown, with where they were.
    pub hidden: Vec<(Window, Point<i32, Logical>)>,
    pub current_space: usize,
    /// Where a window being dragged would snap to, drawn as a preview.
    pub snap_preview: Option<Rectangle<i32, Logical>>,
    /// Windows closing or minimising, as snapshots (ghost.rs).
    pub ghosts: Vec<crate::ghost::Ghost>,
    _globals: Globals,

    pub backend: Option<Udev>,
    pub fonts: deco::Fonts,
    /// The logo on black that the boot left on screen, until the shell is up.
    pub boot: Option<crate::boot::BootScreen>,
}

/// Globals that need no state of their own beyond existing.
#[allow(dead_code)]
struct Globals {
    text_input: TextInputManagerState,
    input_method: InputMethodManagerState,
    cursor_shape: CursorShapeManagerState,
    constraints: PointerConstraintsState,
    relative: RelativePointerManagerState,
    gestures: PointerGesturesState,
    single_pixel: SinglePixelBufferState,
    content_type: ContentTypeState,
    alpha: AlphaModifierState,
    bell: XdgSystemBellState,
    idle_inhibit: IdleInhibitManagerState,
}

impl Kalpa {
    pub fn new(display: Display<Kalpa>, lh: LoopHandle<'static, Kalpa>, signal: LoopSignal, config: Config) -> Kalpa {
        let dh = display.handle();
        let clock = Clock::new();

        let source = ListeningSocketSource::new_auto().expect("no free Wayland socket");
        let socket = source.socket_name().to_string_lossy().into_owned();
        lh.insert_source(source, |stream, _, state| {
            if let Err(e) = state.dh.insert_client(stream, Arc::new(ClientState::default())) {
                tracing::warn!("adding a client: {e}");
            }
        })
        .expect("socket source");
        lh.insert_source(Generic::new(display, Interest::READ, Mode::Level), |_, display, state| {
            // Safety: the display is never dropped while the loop runs.
            unsafe {
                display.get_mut().dispatch_clients(state).unwrap();
            }
            Ok(PostAction::Continue)
        })
        .expect("display source");
        tracing::info!("listening on WAYLAND_DISPLAY={socket}");

        let compositor_state = CompositorState::new::<Self>(&dh);
        let xdg_shell_state = XdgShellState::new::<Self>(&dh);
        let layer_shell_state = WlrLayerShellState::new::<Self>(&dh);
        let shm_state = ShmState::new::<Self>(&dh, vec![]);
        let dmabuf_state = DmabufState::new();
        let output_manager_state = OutputManagerState::new_with_xdg_output::<Self>(&dh);
        let data_device_state = DataDeviceState::new::<Self>(&dh);
        let primary_selection_state = PrimarySelectionState::new::<Self>(&dh);
        let data_control_state = DataControlState::new::<Self, _>(&dh, Some(&primary_selection_state), |_| true);
        let decoration_state = XdgDecorationState::new::<Self>(&dh);
        let fractional_scale_state = FractionalScaleManagerState::new::<Self>(&dh);
        let viewporter_state = ViewporterState::new::<Self>(&dh);
        let activation_state = XdgActivationState::new::<Self>(&dh);
        let foreign = crate::foreign::ForeignToplevels::new(&dh);
        let screencopy = crate::screencopy::Screencopy::new(&dh);
        crate::blur::init(&dh);
        crate::colour::init(&dh);
        let xwayland_shell_state = XWaylandShellState::new::<Self>(&dh);
        let presentation_state = PresentationState::new::<Self>(&dh, clock.id() as u32);
        let idle_notifier = IdleNotifierState::<Self>::new(&dh, lh.clone());
        let lock_state = SessionLockManagerState::new::<Self, _>(&dh, |_| true);
        let shortcuts_inhibit_state = KeyboardShortcutsInhibitState::new::<Self>(&dh);
        let xdg_foreign_state = XdgForeignState::new::<Self>(&dh);
        let pacing = crate::pacing::Pacing::new(&dh);
        let globals = Globals {
            text_input: TextInputManagerState::new::<Self>(&dh),
            input_method: InputMethodManagerState::new::<Self, _>(&dh, |_| true),
            cursor_shape: CursorShapeManagerState::new::<Self>(&dh),
            constraints: PointerConstraintsState::new::<Self>(&dh),
            relative: RelativePointerManagerState::new::<Self>(&dh),
            gestures: PointerGesturesState::new::<Self>(&dh),
            single_pixel: SinglePixelBufferState::new::<Self>(&dh),
            content_type: ContentTypeState::new::<Self>(&dh),
            alpha: AlphaModifierState::new::<Self>(&dh),
            bell: XdgSystemBellState::new::<Self>(&dh),
            idle_inhibit: IdleInhibitManagerState::new::<Self>(&dh),
        };

        let mut seat_state = SeatState::new();
        let mut seat = seat_state.new_wl_seat(&dh, "seat0");
        let kb = &config.keyboard;
        let xkb = XkbConfig {
            layout: &kb.layout,
            variant: &kb.variant,
            options: kb.options.clone(),
            ..Default::default()
        };
        if let Err(e) = seat.add_keyboard(xkb, kb.repeat_delay, kb.repeat_rate) {
            tracing::warn!("keyboard layout {}: {e:?}; falling back to us", kb.layout);
            seat.add_keyboard(XkbConfig::default(), kb.repeat_delay, kb.repeat_rate).expect("keyboard");
        }
        let pointer = seat.add_pointer();

        let shortcuts_mtime = crate::config::Shortcuts::modified();
        let binds = config.binds();
        Kalpa {
            dh,
            lh,
            signal,
            clock,
            socket,
            scale: if config.scale > 0.0 { config.scale } else { 1.0 },
            config,
            binds,
            shortcuts_mtime,
            started: Instant::now(),
            space: Space::default(),
            unmapped: Vec::new(),
            minimized: Vec::new(),
            popups: PopupManager::default(),
            seat,
            seat_state,
            pointer,
            cursor_status: CursorImageStatus::default_named(),
            suppressed_keys: Vec::new(),
            last_titlebar_click: None,
            compositor_state,
            xdg_shell_state,
            layer_shell_state,
            shm_state,
            dmabuf_state,
            output_manager_state,
            data_device_state,
            primary_selection_state,
            data_control_state,
            decoration_state,
            fractional_scale_state,
            viewporter_state,
            activation_state,
            foreign,
            screencopy,
            xwayland_shell_state,
            xwm: None,
            xdisplay: None,
            presentation_state,
            idle_notifier,
            idle_inhibitors: Vec::new(),
            lock_state,
            lock: Lock::Unlocked,
            lock_surfaces: Vec::new(),
            shortcuts_inhibit_state,
            xdg_foreign_state,
            timing: FrameTiming::new(),
            pacing,
            game: Default::default(),
            colour: Default::default(),
            hidden: Vec::new(),
            current_space: 0,
            snap_preview: None,
            ghosts: Vec::new(),
            _globals: globals,
            backend: None,
            fonts: deco::Fonts::load(),
            boot: crate::boot::BootScreen::new(),
        }
    }

    /// Run a command line through /bin/sh, as a child of no one in particular.
    pub fn spawn(&self, cmd: &str) {
        tracing::info!("spawn: {cmd}");
        let mut c = Command::new("/bin/sh");
        c.arg("-c")
            .arg(format!("exec {cmd}"))
            .env("WAYLAND_DISPLAY", &self.socket)
            .env("XDG_SESSION_TYPE", "wayland")
            .env("XDG_CURRENT_DESKTOP", "Kalpa")
            .process_group(0);
        match self.xdisplay {
            Some(n) => c.env("DISPLAY", format!(":{n}")),
            None => c.env_remove("DISPLAY"),
        };
        match c.spawn() {
            Ok(mut child) => {
                std::thread::spawn(move || {
                    let _ = child.wait();
                });
            }
            Err(e) => tracing::warn!("spawn {cmd}: {e}"),
        }
    }

    /// The first output: the shell's menu bar and dock live there.
    pub fn output(&self) -> Option<Output> {
        self.space.outputs().next().cloned()
    }

    /// The output at `pos`, else the first.
    pub fn output_at(&self, pos: Point<f64, Logical>) -> Option<Output> {
        self.space.output_under(pos).next().cloned().or_else(|| self.output())
    }

    /// The output showing most of `w` (its centre), else the first.
    pub fn output_of(&self, w: &Window) -> Option<Output> {
        let loc = self.space.element_location(w)?;
        let size = w.geometry().size;
        self.output_at((loc + Point::from((size.w / 2, size.h / 2))).to_f64())
    }

    /// The part of `o` windows may use: minus the menu bar and dock.
    pub fn usable_area_on(&self, o: &Output) -> Rectangle<i32, Logical> {
        let geo = self.space.output_geometry(o).unwrap_or_default();
        let mut zone = layer_map_for_output(o).non_exclusive_zone();
        zone.loc += geo.loc;
        zone
    }

    /// The usable area of the output under the pointer.
    pub fn usable_area(&self) -> Rectangle<i32, Logical> {
        match self.output_at(self.pointer.current_location()) {
            Some(o) => self.usable_area_on(&o),
            None => Rectangle::from_size((1280, 800).into()),
        }
    }

    /// The usable area of the output `w` is on.
    pub fn usable_area_for(&self, w: &Window) -> Rectangle<i32, Logical> {
        match self.output_of(w) {
            Some(o) => self.usable_area_on(&o),
            None => self.usable_area(),
        }
    }

    /// Move a window (and tell an X11 one where it is now).
    pub fn place(&mut self, w: &Window, loc: Point<i32, Logical>, activate: bool) {
        self.space.map_element(w.clone(), loc, activate);
        win::moved(w, loc);
    }

    pub fn window_for_surface(&self, surface: &WlSurface) -> Option<Window> {
        self.space
            .elements()
            .chain(self.unmapped.iter())
            .chain(self.minimized.iter())
            .find(|w| win::has(w, surface))
            .cloned()
    }

    pub fn focused_window(&self) -> Option<Window> {
        let kb = self.seat.get_keyboard()?;
        match kb.current_focus()? {
            KeyFocus::X11(x) => self.space.elements().find(|w| w.x11_surface() == Some(&x)).cloned(),
            KeyFocus::Surface(s) => self.space.elements().find(|w| win::has(w, &s)).cloned(),
        }
    }

    /// Raise, activate and give keyboard focus to `window`.
    pub fn focus_window(&mut self, window: &Window, serial: Serial) {
        if self.lock.is_locked() || win::is_override_redirect(window) {
            return;
        }
        self.space.raise_element(window, true);
        if let (Some(xwm), Some(x)) = (self.xwm.as_mut(), window.x11_surface()) {
            let _ = xwm.raise_window(x);
        }
        let others: Vec<Window> = self.space.elements().filter(|w| !win::is_override_redirect(w)).cloned().collect();
        for w in &others {
            win::set_activated(w, w == window);
        }
        if let Some(kb) = self.seat.get_keyboard() {
            let target = match window.x11_surface() {
                Some(x) => Some(KeyFocus::X11(x.clone())),
                None => win::surface(window).map(KeyFocus::Surface),
            };
            if target.is_some() {
                kb.set_focus(self, target, serial);
            }
        }
        self.refresh_foreign();
        self.queue_redraw();
    }

    /// Focus the topmost window, or nothing.
    pub fn focus_top(&mut self) {
        if self.lock.is_locked() {
            return;
        }
        let serial = SERIAL_COUNTER.next_serial();
        let top = self.space.elements().filter(|w| !win::is_override_redirect(w)).last().cloned();
        if let Some(w) = top {
            self.focus_window(&w, serial);
        } else if let Some(kb) = self.seat.get_keyboard() {
            kb.set_focus(self, None, serial);
            self.refresh_foreign();
        }
    }

    /// A toplevel drew its first buffer (or an X11 window asked to map):
    /// place it on the output under the pointer and show it.
    pub fn map_new_window(&mut self, window: Window) {
        win_data(&window, |d| d.space_index = self.current_space);
        self.game_new_window(&window);
        let area = self.usable_area();
        let tb = deco::titlebar_height(&window);
        let mut size = window.geometry().size;
        if size.w <= 0 || size.h <= 0 {
            size = Size::from((640, 480));
        }
        let max: Size<i32, Logical> = Size::from((area.size.w - 40, area.size.h - tb - 40));
        let shrink = size.w > max.w || size.h > max.h;
        if shrink {
            size = Size::from((size.w.min(max.w).max(200), size.h.min(max.h).max(120)));
        }
        // Centre in the usable area; cascade from the windows already there.
        let n = self.space.elements().count() as i32;
        let cascade = (n % 6) * 28;
        let x = area.loc.x + (area.size.w - size.w) / 2 + cascade;
        let y = area.loc.y + tb + ((area.size.h - tb - size.h) / 2).max(16) + cascade;
        // Asked for full screen before it showed: cover its screen, and
        // remember where it would have gone.
        let full = self.output().and_then(|o| self.space.output_geometry(&o));
        if let (Some(geo), true) = (full, win_data(&window, |d| d.fullscreen.is_some())) {
            win_data(&window, |d| d.fullscreen = Some((Rectangle::new((x, y).into(), size), None)));
            win::set_fullscreen(&window, true, self.game_rect(&window, geo));
            win_data(&window, |d| d.opened = Some(Instant::now()));
            self.space.map_element(window.clone(), geo.loc, true);
            self.focus_window(&window, SERIAL_COUNTER.next_serial());
            return;
        }
        if shrink || window.is_x11() {
            win::configure(&window, (x, y).into(), size, None);
        }
        win_data(&window, |d| d.opened = Some(Instant::now()));
        self.space.map_element(window.clone(), (x, y), true);
        self.focus_window(&window, SERIAL_COUNTER.next_serial());
    }

    pub fn close(&mut self, window: &Window) {
        win::close(window);
    }

    pub fn minimize(&mut self, window: &Window) {
        // Game Mode has no dock to bring it back from.
        if self.game.on {
            return;
        }
        self.ghost(window, crate::ghost::GhostKind::Minimize);
        self.space.unmap_elem(window);
        self.minimized.push(window.clone());
        win::set_activated(window, false);
        self.focus_top();
        self.queue_redraw();
    }

    /// Bring a minimized window back (or just focus a mapped one).
    pub fn activate(&mut self, window: &Window) {
        if let Some(i) = self.minimized.iter().position(|w| w == window) {
            let w = self.minimized.remove(i);
            let area = self.usable_area();
            let loc = win_data(&w, |d| d.restore.map(|r| r.loc)).unwrap_or(area.loc + Point::from((80, 80)));
            win_data(&w, |d| d.opened = Some(Instant::now()));
            self.place(&w, loc, true);
        }
        self.focus_window(window, SERIAL_COUNTER.next_serial());
    }

    pub fn set_window_rect(&mut self, window: &Window, rect: Rectangle<i32, Logical>, maximized: bool) {
        win::configure(window, rect.loc, rect.size, Some(maximized));
        self.space.map_element(window.clone(), rect.loc, true);
        self.queue_redraw();
    }

    pub fn current_rect(&self, window: &Window) -> Rectangle<i32, Logical> {
        let loc = self.space.element_location(window).unwrap_or_default();
        Rectangle::new(loc, window.geometry().size)
    }

    pub fn toggle_maximize(&mut self, window: &Window) {
        if win_data(window, |d| d.zone) == Some(crate::wm::Zone::Maximized) {
            self.unsnap(window);
        } else {
            self.snap_to(window, crate::wm::Zone::Maximized);
        }
    }

    /// Dragging a maximized window: restore its size under the pointer.
    pub fn unmaximize_under_pointer(&mut self, window: &Window, pointer: Point<f64, Logical>) {
        let Some(r) = win_data(window, |d| {
            d.zone = None;
            d.restore.take()
        }) else {
            return;
        };
        let cur = self.current_rect(window);
        let frac = ((pointer.x - cur.loc.x as f64) / cur.size.w.max(1) as f64).clamp(0.0, 1.0);
        let x = (pointer.x - frac * r.size.w as f64) as i32;
        let y = (pointer.y as i32) + deco::titlebar_height(window) / 2;
        self.set_window_rect(window, Rectangle::new((x, y).into(), r.size), false);
    }

    /// What is under a point: a layer surface, a window's client area, or its
    /// title bar / frame edge.
    pub fn surface_under(&self, pos: Point<f64, Logical>) -> Option<(WlSurface, Point<f64, Logical>)> {
        let output = self.output_at(pos)?;
        if self.lock.is_locked() {
            // Only the lock screen takes input.
            let ogeo = self.space.output_geometry(&output)?;
            let ls = self.lock_surface(&output)?;
            return Some((ls.wl_surface().clone(), ogeo.loc.to_f64()));
        }
        let ogeo = self.space.output_geometry(&output)?;
        let map = layer_map_for_output(&output);
        let layer_hit = |layer: WlrLayer| {
            map.layer_under(layer, pos - ogeo.loc.to_f64()).and_then(|l| {
                let lgeo = map.layer_geometry(l)?;
                l.surface_under(pos - ogeo.loc.to_f64() - lgeo.loc.to_f64(), WindowSurfaceType::ALL)
                    .map(|(s, p)| (s, (p + lgeo.loc + ogeo.loc).to_f64()))
            })
        };
        let covered = self.game.on || fullscreen_on(&self.space, &output).is_some();
        if let Some(hit) = layer_hit(WlrLayer::Overlay).or_else(|| if covered { None } else { layer_hit(WlrLayer::Top) }) {
            return Some(hit);
        }
        for w in self.space.elements().rev() {
            // A full-screen window's title bar, brought down over it.
            if deco::peeking(w) && deco::frame_hit(self, w, pos).is_some() {
                return None;
            }
            let loc = self.space.element_location(w)?;
            let render_loc = loc - w.geometry().loc;
            let at = self.in_window(w, pos);
            if let Some((s, p)) = w.surface_under(at - render_loc.to_f64(), WindowSurfaceType::ALL) {
                // `pos` less this is where in the surface the pointer is,
                // whatever size it is drawn at.
                return Some((s, (p + render_loc).to_f64() + (pos - at)));
            }
            // The decoration hides what is under it.
            if deco::frame_hit(self, w, pos).is_some() {
                return None;
            }
        }
        layer_hit(WlrLayer::Bottom).or_else(|| layer_hit(WlrLayer::Background))
    }

    /// The topmost window whose title bar or frame edge is at `pos`.
    pub fn decoration_under(&self, pos: Point<f64, Logical>) -> Option<(Window, deco::Hit)> {
        if self.lock.is_locked() {
            return None;
        }
        let output = self.output_at(pos)?;
        let ogeo = self.space.output_geometry(&output)?;
        let map = layer_map_for_output(&output);
        // A layer surface above the windows takes the click, where its input region says so.
        let takes = |layer: WlrLayer| {
            let p = pos - ogeo.loc.to_f64();
            map.layer_under(layer, p).is_some_and(|l| {
                map.layer_geometry(l).is_some_and(|g| l.surface_under(p - g.loc.to_f64(), WindowSurfaceType::ALL).is_some())
            })
        };
        let covered = self.game.on || fullscreen_on(&self.space, &output).is_some();
        if takes(WlrLayer::Overlay) || (!covered && takes(WlrLayer::Top)) {
            return None;
        }
        drop(map);
        for w in self.space.elements().rev() {
            if deco::peeking(w) {
                if let Some(hit) = deco::frame_hit(self, w, pos) {
                    return Some((w.clone(), hit));
                }
            }
            let loc = self.space.element_location(w)?;
            let render_loc = loc - w.geometry().loc;
            if w.surface_under(self.in_window(w, pos) - render_loc.to_f64(), WindowSurfaceType::ALL).is_some() {
                return None;
            }
            if let Some(hit) = deco::frame_hit(self, w, pos) {
                return Some((w.clone(), hit));
            }
        }
        None
    }
}
