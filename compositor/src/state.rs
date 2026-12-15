//! The compositor's state: protocol globals, the window space, the seat, and
//! the window-management operations (focus, place, maximize, snap, minimize).

use crate::{
    backend::Udev,
    config::{Bind, Config},
    deco,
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
        wayland_protocols::xdg::shell::server::xdg_toplevel,
        wayland_server::{
            backend::{ClientData, ClientId, DisconnectReason},
            protocol::wl_surface::WlSurface,
            Display, DisplayHandle, Resource,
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
            wlr_layer::{KeyboardInteractivity, Layer as WlrLayer, WlrLayerShellState},
            xdg::{decoration::XdgDecorationState, XdgShellState},
        },
        shm::ShmState,
        socket::ListeningSocketSource,
        viewporter::ViewporterState,
        xdg_activation::XdgActivationState,
    },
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
    pub titlebar: Option<PixelShaderElement>,
    pub titlebar_key: Vec<f32>,
    pub title: Option<deco::TitleTexture>,
    /// Title-bar button under the pointer: 0 none, 1 minimize, 2 maximize, 3 close.
    pub hover: u8,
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

    pub backend: Option<Udev>,
    pub fonts: deco::Fonts,
    /// The logo on black that the boot left on screen, until the shell is up.
    pub boot: Option<crate::boot::BootScreen>,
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
            .env_remove("DISPLAY")
            .process_group(0);
        match c.spawn() {
            Ok(mut child) => {
                std::thread::spawn(move || {
                    let _ = child.wait();
                });
            }
            Err(e) => tracing::warn!("spawn {cmd}: {e}"),
        }
    }

    pub fn output(&self) -> Option<Output> {
        self.space.outputs().next().cloned()
    }

    /// The part of the output windows may use: minus the menu bar and dock.
    pub fn usable_area(&self) -> Rectangle<i32, Logical> {
        let Some(o) = self.output() else {
            return Rectangle::from_size((1280, 800).into());
        };
        let geo = self.space.output_geometry(&o).unwrap_or_default();
        let mut zone = layer_map_for_output(&o).non_exclusive_zone();
        zone.loc += geo.loc;
        zone
    }

    pub fn window_for_surface(&self, surface: &WlSurface) -> Option<Window> {
        self.space
            .elements()
            .chain(self.unmapped.iter())
            .chain(self.minimized.iter())
            .find(|w| w.toplevel().map(|t| t.wl_surface() == surface).unwrap_or(false))
            .cloned()
    }

    pub fn focused_window(&self) -> Option<Window> {
        let kb = self.seat.get_keyboard()?;
        let focus = kb.current_focus()?;
        self.space.elements().find(|w| w.toplevel().map(|t| *t.wl_surface() == focus).unwrap_or(false)).cloned()
    }

    /// Raise, activate and give keyboard focus to `window`.
    pub fn focus_window(&mut self, window: &Window, serial: Serial) {
        self.space.raise_element(window, true);
        for w in self.space.elements() {
            let active = w == window;
            w.set_activated(active);
            if let Some(t) = w.toplevel() {
                t.send_pending_configure();
            }
        }
        if let (Some(kb), Some(t)) = (self.seat.get_keyboard(), window.toplevel()) {
            kb.set_focus(self, Some(t.wl_surface().clone()), serial);
        }
        self.foreign.refresh(&self.space, &self.minimized, Some(window));
        self.queue_redraw();
    }

    /// Focus the topmost window, or nothing.
    pub fn focus_top(&mut self) {
        let serial = SERIAL_COUNTER.next_serial();
        if let Some(w) = self.space.elements().last().cloned() {
            self.focus_window(&w, serial);
        } else if let Some(kb) = self.seat.get_keyboard() {
            kb.set_focus(self, None, serial);
            self.foreign.refresh(&self.space, &self.minimized, None);
        }
    }

    /// A toplevel drew its first buffer: place it and show it.
    pub fn map_new_window(&mut self, window: Window) {
        let area = self.usable_area();
        let tb = deco::titlebar_height(&window);
        let mut size = window.geometry().size;
        let max: Size<i32, Logical> = Size::from((area.size.w - 40, area.size.h - tb - 40));
        if size.w > max.w || size.h > max.h {
            size = Size::from((size.w.min(max.w).max(200), size.h.min(max.h).max(120)));
            if let Some(t) = window.toplevel() {
                t.with_pending_state(|s| s.size = Some(size));
                t.send_pending_configure();
            }
        }
        // Centre in the usable area; cascade from the windows already there.
        let n = self.space.elements().count() as i32;
        let cascade = (n % 6) * 28;
        let x = area.loc.x + (area.size.w - size.w) / 2 + cascade;
        let y = area.loc.y + tb + ((area.size.h - tb - size.h) / 2).max(16) + cascade;
        win_data(&window, |d| d.opened = Some(Instant::now()));
        self.space.map_element(window.clone(), (x, y), true);
        self.focus_window(&window, SERIAL_COUNTER.next_serial());
    }

    pub fn close(&mut self, window: &Window) {
        if let Some(t) = window.toplevel() {
            t.send_close();
        }
    }

    pub fn minimize(&mut self, window: &Window) {
        self.space.unmap_elem(window);
        self.minimized.push(window.clone());
        window.set_activated(false);
        if let Some(t) = window.toplevel() {
            t.send_pending_configure();
        }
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
            self.space.map_element(w.clone(), loc, true);
        }
        self.focus_window(window, SERIAL_COUNTER.next_serial());
    }

    fn set_window_rect(&mut self, window: &Window, rect: Rectangle<i32, Logical>, maximized: bool) {
        if let Some(t) = window.toplevel() {
            t.with_pending_state(|s| {
                s.size = Some(rect.size);
                if maximized {
                    s.states.set(xdg_toplevel::State::Maximized);
                } else {
                    s.states.unset(xdg_toplevel::State::Maximized);
                }
            });
            t.send_pending_configure();
        }
        self.space.map_element(window.clone(), rect.loc, true);
        self.queue_redraw();
    }

    fn current_rect(&self, window: &Window) -> Rectangle<i32, Logical> {
        let loc = self.space.element_location(window).unwrap_or_default();
        Rectangle::new(loc, window.geometry().size)
    }

    pub fn toggle_maximize(&mut self, window: &Window) {
        if let Some(r) = win_data(window, |d| d.restore.take()) {
            self.set_window_rect(window, r, false);
            return;
        }
        let cur = self.current_rect(window);
        win_data(window, |d| d.restore = Some(cur));
        let area = self.usable_area();
        let tb = deco::titlebar_height(window);
        let gap = 8;
        let rect = Rectangle::new(
            (area.loc.x + gap, area.loc.y + tb + gap).into(),
            (area.size.w - 2 * gap, area.size.h - tb - 2 * gap).into(),
        );
        self.set_window_rect(window, rect, true);
    }

    pub fn snap(&mut self, window: &Window, right: bool) {
        let cur = self.current_rect(window);
        win_data(window, |d| {
            if d.restore.is_none() {
                d.restore = Some(cur)
            }
        });
        let area = self.usable_area();
        let tb = deco::titlebar_height(window);
        let gap = 8;
        let w = (area.size.w - 3 * gap) / 2;
        let x = if right { area.loc.x + 2 * gap + w } else { area.loc.x + gap };
        let rect = Rectangle::new((x, area.loc.y + tb + gap).into(), (w, area.size.h - tb - 2 * gap).into());
        self.set_window_rect(window, rect, false);
    }

    /// Dragging a maximized window: restore its size under the pointer.
    pub fn unmaximize_under_pointer(&mut self, window: &Window, pointer: Point<f64, Logical>) {
        let Some(r) = win_data(window, |d| d.restore.take()) else { return };
        let cur = self.current_rect(window);
        let frac = ((pointer.x - cur.loc.x as f64) / cur.size.w.max(1) as f64).clamp(0.0, 1.0);
        let x = (pointer.x - frac * r.size.w as f64) as i32;
        let y = (pointer.y as i32) + deco::titlebar_height(window) / 2;
        self.set_window_rect(window, Rectangle::new((x, y).into(), r.size), false);
    }

    /// What is under a point: a layer surface, a window's client area, or its
    /// title bar / frame edge.
    pub fn surface_under(&self, pos: Point<f64, Logical>) -> Option<(WlSurface, Point<f64, Logical>)> {
        let output = self.output()?;
        let ogeo = self.space.output_geometry(&output)?;
        let map = layer_map_for_output(&output);
        let layer_hit = |layer: WlrLayer| {
            map.layer_under(layer, pos - ogeo.loc.to_f64()).and_then(|l| {
                let lgeo = map.layer_geometry(l)?;
                l.surface_under(pos - ogeo.loc.to_f64() - lgeo.loc.to_f64(), WindowSurfaceType::ALL)
                    .map(|(s, p)| (s, (p + lgeo.loc + ogeo.loc).to_f64()))
            })
        };
        if let Some(hit) = layer_hit(WlrLayer::Overlay).or_else(|| layer_hit(WlrLayer::Top)) {
            return Some(hit);
        }
        for w in self.space.elements().rev() {
            let loc = self.space.element_location(w)?;
            let render_loc = loc - w.geometry().loc;
            if let Some((s, p)) = w.surface_under(pos - render_loc.to_f64(), WindowSurfaceType::ALL) {
                return Some((s, (p + render_loc).to_f64()));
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
        let output = self.output()?;
        let ogeo = self.space.output_geometry(&output)?;
        let map = layer_map_for_output(&output);
        // A layer surface above the windows takes the click, where its input region says so.
        let takes = |layer: WlrLayer| {
            let p = pos - ogeo.loc.to_f64();
            map.layer_under(layer, p).is_some_and(|l| {
                map.layer_geometry(l).is_some_and(|g| l.surface_under(p - g.loc.to_f64(), WindowSurfaceType::ALL).is_some())
            })
        };
        if takes(WlrLayer::Overlay) || takes(WlrLayer::Top) {
            return None;
        }
        drop(map);
        for w in self.space.elements().rev() {
            let loc = self.space.element_location(w)?;
            let render_loc = loc - w.geometry().loc;
            if w.surface_under(pos - render_loc.to_f64(), WindowSurfaceType::ALL).is_some() {
                return None;
            }
            if let Some(hit) = deco::frame_hit(self, w, pos) {
                return Some((w.clone(), hit));
            }
        }
        None
    }

    /// A layer surface that wants the keyboard exclusively (the launcher).
    pub fn exclusive_layer(&self) -> Option<WlSurface> {
        let output = self.output()?;
        let map = layer_map_for_output(&output);
        for layer in [WlrLayer::Overlay, WlrLayer::Top] {
            for l in map.layers_on(layer).rev() {
                if l.cached_state().keyboard_interactivity == KeyboardInteractivity::Exclusive {
                    return Some(l.wl_surface().clone());
                }
            }
        }
        None
    }

    pub fn is_alive(surface: &WlSurface) -> bool {
        surface.is_alive()
    }
}
