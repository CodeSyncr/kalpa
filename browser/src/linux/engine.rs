//! Kalpa's side of the browser: its windows on Wayland, their toolbar and
//! pop-ups drawn with Slint, and the pages from WPE WebKit.

use super::{ffi, input::Ignore, post, take_adapter, wake, Ev, Hit, MenuAct, WinCmd, CLIPBOARD};
use kalpa_browser::browser::{self, Action, Engine, SiteAction, SiteInfo, TabId, UiEvent, WinId};
use kalpa_browser::passkeys::Prompt;
use super::ask::Ask;
use kalpa_browser::{blocklist, AskWindow, ChromeBar, MenuEntry, MenuWindow, SiteInfoWindow, Suggestion, SuggestWindow};
use slint::platform::software_renderer::{MinimalSoftwareWindow, PremultipliedRgbaColor, TargetPixel};
use slint::platform::{PointerEventButton, WindowAdapter, WindowEvent};
use slint::{ComponentHandle, LogicalPosition, Model, ModelRc, PhysicalSize, SharedString, VecModel};
use smithay_client_toolkit::{
    compositor::{CompositorState, FrameCallbackData},
    data_device_manager::{data_device::DataDevice, data_source::CopyPasteSource, DataDeviceManagerState, ReadPipe},
    output::OutputState,
    registry::RegistryState,
    seat::{
        keyboard::{KeyEvent, Modifiers, RepeatInfo},
        pointer::cursor_shape::CursorShapeManager,
        SeatState,
    },
    shell::{
        xdg::{
            window::{Window, WindowDecorations},
            XdgShell, XdgSurface,
        },
        WaylandSurface,
    },
    shm::{slot::SlotPool, Shm},
    subcompositor::SubcompositorState,
};
use std::collections::HashMap;
use std::ffi::CString;
use std::io::Read;
use std::os::fd::{AsRawFd, BorrowedFd};
use std::rc::Rc;
use std::time::Duration;
use wayland_client::{
    globals::GlobalList,
    protocol::{wl_buffer, wl_keyboard, wl_output, wl_pointer, wl_seat, wl_shm, wl_subsurface, wl_surface},
    Connection, QueueHandle,
};
use wayland_protocols::wp::{
    cursor_shape::v1::client::wp_cursor_shape_device_v1::{self, Shape},
    fractional_scale::v1::client::{wp_fractional_scale_manager_v1, wp_fractional_scale_v1},
    linux_dmabuf::zv1::client::{zwp_linux_buffer_params_v1, zwp_linux_dmabuf_v1},
    viewporter::client::{wp_viewport, wp_viewporter},
};

const APP_ID: &str = "org.kalpa.browser";
pub(crate) const DEFAULT_SIZE: (u32, u32) = (1240, 820);
/// The site-info pop-up, under the lock.
const SITE_W: u32 = 320;

/// A tab's page: its WebKit view.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct View {
    pub tab: TabId,
    pub web: *mut ffi::WebKitWebView,
}

/// A frame from WebKit waiting to be shown, or on screen.
pub(crate) struct Frame {
    tab: TabId,
    buffer: *mut ffi::WPEBuffer,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Focus {
    Toolbar,
    Page,
}

/// Which of a window's surfaces.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Part {
    Bar,
    Web,
    Pop,
}

pub(crate) enum PopKind {
    Suggest(SuggestWindow),
    Menu(MenuWindow, Vec<Option<MenuAct>>),
    /// A page's question (ask.rs), by its id.
    Ask(AskWindow, u64),
    /// About the page's site, under the lock; it closes as a menu does.
    SiteInfo(SiteInfoWindow),
}

/// The address suggestions or a menu, over the page.
pub(crate) struct Popup {
    pub kind: PopKind,
    pub slint: Rc<MinimalSoftwareWindow>,
    pub x: i32,
    pub y: i32,
    pub w: u32,
    pub h: u32,
}

pub(crate) struct Win {
    pub id: WinId,
    pub window: Window,
    viewport: Option<wp_viewport::WpViewport>,
    pub fractional: Option<wp_fractional_scale_v1::WpFractionalScaleV1>,
    pub web_surface: wl_surface::WlSurface,
    web_sub: wl_subsurface::WlSubsurface,
    web_viewport: Option<wp_viewport::WpViewport>,
    pub pop_surface: wl_surface::WlSurface,
    pop_sub: wl_subsurface::WlSubsurface,
    pop_viewport: Option<wp_viewport::WpViewport>,
    pub ui: slint::Weak<ChromeBar>,
    pub bar: Rc<MinimalSoftwareWindow>,
    pub popup: Option<Popup>,
    pub size: (u32, u32),
    pub scale: f64,
    /// The monitor it is on (the output's global name); 0 before it shows.
    pub output: u32,
    pub bar_h: u32,
    pub configured: bool,
    pub activated: bool,
    pub maximized: bool,
    /// The window is full screen (as the compositor says).
    pub fullscreen: bool,
    /// F11: the user asked for full screen.
    pub user_fullscreen: bool,
    /// A page asked for full screen (a video): its tab.
    pub page_fullscreen: Option<TabId>,
    /// The title the compositor was given (the active page's).
    title: String,
    main_frame_pending: bool,
    web_frame_pending: bool,
    pop_frame_pending: bool,
    pop_shown: bool,
    /// The pop-up's position changed since it was last placed.
    pop_moved: bool,
    web_has_content: bool,
    shown: Option<Frame>,
    next: Option<Frame>,
    pub active: Option<View>,
    pub focus: Focus,
    pub page_cursor: String,
}

impl Win {
    pub fn px(&self, logical: u32) -> u32 {
        ((logical as f64) * self.scale).round().max(1.0) as u32
    }

    pub fn content_size(&self) -> (u32, u32) {
        (self.size.0, self.size.1.saturating_sub(self.bar_h).max(1))
    }

    /// Where the page starts (the toolbar is hidden for a full-screen page).
    pub fn page_top(&self) -> u32 {
        self.bar_h
    }
}

pub struct WpeEngine {
    pub conn: Connection,
    pub qh: QueueHandle<WpeEngine>,
    pub registry: RegistryState,
    pub seat_state: SeatState,
    pub output_state: OutputState,
    pub shm: Shm,
    compositor: CompositorState,
    subcompositor: SubcompositorState,
    xdg: XdgShell,
    bar_pool: SlotPool,
    web_pool: SlotPool,
    pop_pool: SlotPool,
    viewporter: Option<wp_viewporter::WpViewporter>,
    fractional_mgr: Option<wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1>,
    dmabuf: Option<zwp_linux_dmabuf_v1::ZwpLinuxDmabufV1>,
    pub cursor_shape: Option<CursorShapeManager>,
    pub data_manager: Option<DataDeviceManagerState>,
    pub data_device: Option<DataDevice>,
    pub clip_source: Option<CopyPasteSource>,
    clip_read: Option<(ReadPipe, Vec<u8>, u32)>,

    pub wins: Vec<Win>,
    /// Every page: its window and WebKit view.
    pub views: HashMap<TabId, (WinId, *mut ffi::WebKitWebView)>,
    dmabuf_buffers: HashMap<(TabId, usize), wl_buffer::WlBuffer>,
    /// The Slint window of the next window's toolbar (made with it).
    pub pending_bar: Option<Rc<MinimalSoftwareWindow>>,

    pub seat: Option<wl_seat::WlSeat>,
    pub keyboard: Option<wl_keyboard::WlKeyboard>,
    pub pointer: Option<wl_pointer::WlPointer>,
    pub cursor_device: Option<wp_cursor_shape_device_v1::WpCursorShapeDeviceV1>,
    pub pointer_serial: u32,
    /// The last input event's serial (for the clipboard).
    pub input_serial: u32,
    pub press_serial: u32,
    pub pointer_on: Option<(WinId, Part)>,
    pub pointer_pos: (f64, f64),
    pub buttons: u32,
    /// A press on the title bar that becomes a window move once it moves.
    pub drag: Option<(WinId, u32, (f64, f64))>,
    pub kb_win: Option<WinId>,
    pub modifiers: Modifiers,
    pub repeat: RepeatInfo,
    pub repeat_key: Option<KeyEvent>,
    pub repeat_timer: u32,
    pub timer: u32,
    /// Questions pages are waiting on, oldest first (ask.rs).
    pub asks: Vec<(TabId, Ask)>,
    /// Permissions answered this session: (site, what) -> allowed.
    pub decided: HashMap<(String, String), bool>,
}

/// One pixel of a Wayland ARGB8888 buffer (little-endian B, G, R, A), premultiplied.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub(crate) struct Bgra {
    b: u8,
    g: u8,
    r: u8,
    a: u8,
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

fn cstr(s: &str) -> CString {
    CString::new(s.replace('\0', "")).unwrap_or_default()
}

/// Draws `slint` into a new buffer from `pool` and commits it to `surface`
/// at `size` (logical); true if it drew.
fn draw_surface(
    slint: &MinimalSoftwareWindow,
    pool: &mut SlotPool,
    surface: &wl_surface::WlSurface,
    viewport: Option<&wp_viewport::WpViewport>,
    size: (u32, u32),
    scale: f64,
    qh: &QueueHandle<WpeEngine>,
) -> bool {
    let bw = ((size.0 as f64) * scale).round().max(1.0) as u32;
    let bh = ((size.1 as f64) * scale).round().max(1.0) as u32;
    let mut drew = false;
    slint.draw_if_needed(|r| {
        let Ok((buffer, canvas)) = pool.create_buffer(bw as i32, bh as i32, (bw * 4) as i32, wl_shm::Format::Argb8888) else {
            return;
        };
        // Only the pixels: the pool rounds the buffer's length up.
        let px = unsafe { std::slice::from_raw_parts_mut(canvas.as_mut_ptr() as *mut Bgra, (bw * bh) as usize) };
        px.fill(Bgra::default());
        r.render(px, bw as usize);
        match viewport {
            Some(vp) => vp.set_destination(size.0 as i32, size.1 as i32),
            None => surface.set_buffer_scale(scale.round().max(1.0) as i32),
        }
        surface.damage_buffer(0, 0, bw as i32, bh as i32);
        surface.frame(qh, FrameCallbackData(surface.clone()));
        let _ = buffer.attach_to(surface);
        surface.commit();
        drew = true;
    });
    drew
}

impl WpeEngine {
    pub fn new(conn: &Connection, globals: &GlobalList, qh: &QueueHandle<WpeEngine>) -> Result<Self, Box<dyn std::error::Error>> {
        let compositor = CompositorState::bind(globals, qh)?;
        let subcompositor = SubcompositorState::bind(compositor.wl_compositor().clone(), globals, qh)?;
        let xdg = XdgShell::bind(globals, qh)?;
        let shm = Shm::bind(globals, qh)?;
        let bar_pool = SlotPool::new(8 * 1024 * 1024, &shm)?;
        let web_pool = SlotPool::new(16 * 1024 * 1024, &shm)?;
        let pop_pool = SlotPool::new(2 * 1024 * 1024, &shm)?;
        let e = WpeEngine {
            conn: conn.clone(),
            qh: qh.clone(),
            registry: RegistryState::new(globals),
            seat_state: SeatState::new(globals, qh),
            output_state: OutputState::new(globals, qh),
            shm,
            compositor,
            subcompositor,
            xdg,
            bar_pool,
            web_pool,
            pop_pool,
            viewporter: globals.bind(qh, 1..=1, Ignore).ok(),
            fractional_mgr: globals.bind(qh, 1..=1, Ignore).ok(),
            dmabuf: globals.bind(qh, 3..=3, Ignore).ok(),
            cursor_shape: CursorShapeManager::bind(globals, qh).ok(),
            data_manager: DataDeviceManagerState::bind(globals, qh).ok(),
            data_device: None,
            clip_source: None,
            clip_read: None,
            wins: Vec::new(),
            views: HashMap::new(),
            dmabuf_buffers: HashMap::new(),
            pending_bar: None,
            seat: None,
            keyboard: None,
            pointer: None,
            cursor_device: None,
            pointer_serial: 0,
            input_serial: 0,
            press_serial: 0,
            pointer_on: None,
            pointer_pos: (0.0, 0.0),
            buttons: 0,
            drag: None,
            kb_win: None,
            modifiers: Modifiers::default(),
            repeat: RepeatInfo::Disable,
            repeat_key: None,
            repeat_timer: 0,
            timer: 0,
            asks: Vec::new(),
            decided: HashMap::new(),
        };
        Ok(e)
    }

    pub fn win_index(&self, id: WinId) -> Option<usize> {
        self.wins.iter().position(|w| w.id == id)
    }

    /// The window and part a surface belongs to.
    pub fn surface_part(&self, s: &wl_surface::WlSurface) -> Option<(usize, Part)> {
        self.wins.iter().enumerate().find_map(|(i, w)| {
            if w.window.wl_surface() == s {
                Some((i, Part::Bar))
            } else if &w.web_surface == s {
                Some((i, Part::Web))
            } else if &w.pop_surface == s {
                Some((i, Part::Pop))
            } else {
                None
            }
        })
    }

    fn web_of(&self, tab: TabId) -> Option<*mut ffi::WebKitWebView> {
        self.views.get(&tab).map(|(_, w)| *w)
    }

    /// The window showing `tab`.
    pub(crate) fn showing(&self, tab: TabId) -> Option<usize> {
        self.wins.iter().position(|w| w.active.map(|v| v.tab) == Some(tab))
    }

    /// A view WebKit made for a page's new window, in the opener's window.
    pub fn adopt_view(&mut self, opener: TabId, id: TabId, web: *mut ffi::WebKitWebView) -> View {
        let win = self.views.get(&opener).map(|(w, _)| *w).unwrap_or(0);
        self.views.insert(id, (win, web));
        if let Some(i) = self.win_index(win) {
            let w = &self.wins[i];
            let (cw, ch) = w.content_size();
            unsafe {
                ffi::kalpa_web_set_output(web, w.output);
                ffi::kalpa_web_resize(web, cw as i32, ch as i32, w.scale);
            }
        }
        unsafe { ffi::kalpa_web_set_visible(web, 0) };
        View { tab: id, web }
    }

    /// Answers a kalpa:// request with the browser's page.
    pub fn answer(&mut self, request: *mut std::ffi::c_void, html: &str) {
        let t = cstr("text/html");
        unsafe { ffi::kalpa_scheme_finish(request, html.as_ptr() as *const _, html.len() as u64, t.as_ptr()) };
    }

    pub fn raise(&mut self, win: WinId) {
        // Without xdg-activation a window can't take focus by itself; it
        // is enough that the new tab is there.
        let _ = win;
    }

    // -------------------------------------------------------------- windows

    fn make_window(&mut self, id: WinId, ui: &ChromeBar, private: bool) {
        let bar = self.pending_bar.take().or_else(take_adapter).expect("the toolbar's Slint window");
        let qh = self.qh.clone();
        let surface = self.compositor.create_surface(&qh);
        let window = self.xdg.create_window(surface, WindowDecorations::RequestClient, &qh);
        let title = if private { "Kalpa Browser (Private)" } else { "Kalpa Browser" };
        window.set_title(title);
        window.set_app_id(APP_ID);
        window.set_min_size(Some((480, 320)));
        let viewport = self.viewporter.as_ref().map(|v| v.get_viewport(window.wl_surface(), &qh, Ignore));
        let fractional = self.fractional_mgr.as_ref().map(|m| m.get_fractional_scale(window.wl_surface(), &qh, super::input::Fractional(id)));
        let (web_sub, web_surface) = self.subcompositor.create_subsurface(window.wl_surface().clone(), &qh);
        web_sub.set_desync();
        let web_viewport = self.viewporter.as_ref().map(|v| v.get_viewport(&web_surface, &qh, Ignore));
        let (pop_sub, pop_surface) = self.subcompositor.create_subsurface(window.wl_surface().clone(), &qh);
        pop_sub.set_desync();
        pop_sub.place_above(&web_surface);
        let pop_viewport = self.viewporter.as_ref().map(|v| v.get_viewport(&pop_surface, &qh, Ignore));
        window.commit();
        let _ = ui.show();
        self.wins.push(Win {
            id,
            window,
            viewport,
            fractional,
            web_surface,
            web_sub,
            web_viewport,
            pop_surface,
            pop_sub,
            pop_viewport,
            ui: ui.as_weak(),
            bar,
            popup: None,
            size: DEFAULT_SIZE,
            scale: 1.0,
            output: 0,
            bar_h: 88,
            configured: false,
            activated: false,
            maximized: false,
            fullscreen: false,
            user_fullscreen: false,
            page_fullscreen: None,
            title: title.to_string(),
            main_frame_pending: false,
            web_frame_pending: false,
            pop_frame_pending: false,
            pop_shown: false,
            pop_moved: false,
            web_has_content: false,
            shown: None,
            next: None,
            active: None,
            focus: Focus::Toolbar,
            page_cursor: "default".into(),
        });
    }

    fn drop_window(&mut self, i: usize) {
        let w = self.wins.remove(i);
        if self.kb_win == Some(w.id) {
            self.kb_win = None;
        }
        if self.pointer_on.is_some_and(|(id, _)| id == w.id) {
            self.pointer_on = None;
        }
        for f in [w.shown, w.next].into_iter().flatten() {
            if let Some(web) = self.web_of(f.tab) {
                unsafe {
                    ffi::kalpa_buffer_rendered(web, f.buffer);
                    ffi::kalpa_buffer_released(web, f.buffer);
                }
            }
        }
        if let Some(vp) = w.viewport {
            vp.destroy();
        }
        if let Some(vp) = w.web_viewport {
            vp.destroy();
        }
        if let Some(vp) = w.pop_viewport {
            vp.destroy();
        }
        if let Some(f) = w.fractional {
            f.destroy();
        }
        w.web_sub.destroy();
        w.web_surface.destroy();
        w.pop_sub.destroy();
        w.pop_surface.destroy();
        drop(w.window);
        let _ = self.conn.flush();
    }

    /// Size the toolbar and the page for the window's size and scale.
    pub fn layout_win(&mut self, i: usize) {
        let w = &mut self.wins[i];
        if !w.configured {
            return;
        }
        let ui = w.ui.upgrade();
        let page_full = w.page_fullscreen.is_some() && w.fullscreen;
        let bar_h = if page_full { 0 } else { ui.as_ref().map(|u| u.get_bar_height().ceil() as u32).unwrap_or(88) };
        w.bar_h = bar_h;
        let (ww, wh) = w.size;
        let (cw, ch) = w.content_size();
        // Scale first: Slint turns a physical size into a logical one with
        // the scale it has at that moment.
        w.bar.dispatch_event(WindowEvent::ScaleFactorChanged { scale_factor: w.scale as f32 });
        w.bar.set_size(PhysicalSize::new(w.px(ww), w.px(bar_h.max(1))));
        w.bar.request_redraw();
        w.web_sub.set_position(0, bar_h as i32);
        if let Some(vp) = &w.web_viewport {
            vp.set_destination(cw as i32, ch as i32);
        }
        if !w.web_has_content {
            if let Some(vp) = &w.web_viewport {
                if let Ok((buffer, canvas)) = self.web_pool.create_buffer(1, 1, 4, wl_shm::Format::Argb8888) {
                    canvas[..4].copy_from_slice(&[0xF7, 0xFA, 0xFA, 0xFF]);
                    let _ = buffer.attach_to(&w.web_surface);
                    w.web_surface.damage_buffer(0, 0, 1, 1);
                    vp.set_destination(cw as i32, ch as i32);
                }
            }
        }
        w.web_surface.commit();
        w.window.xdg_surface().set_window_geometry(0, 0, ww as i32, wh as i32);
        if let Some(v) = w.active {
            unsafe { ffi::kalpa_web_resize(v.web, cw as i32, ch as i32, w.scale) };
        }
        if let Some(p) = &w.popup {
            p.slint.dispatch_event(WindowEvent::ScaleFactorChanged { scale_factor: w.scale as f32 });
            p.slint.set_size(PhysicalSize::new(w.px(p.w), w.px(p.h)));
            p.slint.request_redraw();
        }
        // The main surface commits with the toolbar's next frame.
        w.main_frame_pending = false;
    }

    /// Tell WebKit of a monitor: pages see its size, not the page's own.
    pub fn screen_changed(&self, output: &wl_output::WlOutput) {
        let Some(info) = self.output_state.info(output) else { return };
        let Some(mode) = info.modes.iter().find(|m| m.current) else { return };
        let factor = info.scale_factor.max(1);
        let (w, h) = info.logical_size.unwrap_or((mode.dimensions.0 / factor, mode.dimensions.1 / factor));
        if w <= 0 || h <= 0 {
            return;
        }
        let (x, y) = info.logical_position.unwrap_or(info.location);
        let (mm_w, mm_h) = info.physical_size;
        let refresh = if mode.refresh_rate > 0 { mode.refresh_rate } else { -1 };
        // A turned monitor's mode is still the panel's: its longer side gives the scale.
        let scale = mode.dimensions.0.max(mode.dimensions.1) as f64 / w.max(h) as f64;
        unsafe { ffi::kalpa_screen_set(info.id, x, y, w, h, mm_w, mm_h, scale, refresh) };
    }

    /// Tell the window's pages which monitor it is on.
    pub fn tell_output(&self, i: usize) {
        let w = &self.wins[i];
        for (win, web) in self.views.values() {
            if *win == w.id {
                unsafe { ffi::kalpa_web_set_output(*web, w.output) };
            }
        }
    }

    pub fn set_scale(&mut self, win: WinId, scale: f64) {
        let Some(i) = self.win_index(win) else { return };
        if (scale - self.wins[i].scale).abs() < 0.001 || scale <= 0.0 {
            return;
        }
        self.wins[i].scale = scale;
        self.layout_win(i);
        wake();
    }

    pub fn window_cmd(&mut self, win: WinId, cmd: WinCmd) {
        let Some(i) = self.win_index(win) else { return };
        match cmd {
            WinCmd::Drag => self.drag = Some((win, self.press_serial, self.pointer_pos)),
            WinCmd::Minimize => self.wins[i].window.set_minimized(),
            WinCmd::Fullscreen => self.toggle_fullscreen(win),
            WinCmd::ClosePopup => self.hide_popup(i),
            WinCmd::Zoom => {
                let w = &self.wins[i];
                if w.maximized {
                    w.window.unset_maximized();
                } else {
                    w.window.set_maximized();
                }
            }
        }
    }

    /// F11, and the third window button.
    pub fn toggle_fullscreen(&mut self, win: WinId) {
        let Some(i) = self.win_index(win) else { return };
        let w = &mut self.wins[i];
        w.user_fullscreen = !w.fullscreen;
        if w.fullscreen {
            w.window.unset_fullscreen();
        } else {
            w.window.set_fullscreen(None);
        }
    }

    /// A page wants full screen, or is done with it.
    pub fn page_fullscreen(&mut self, tab: TabId, on: bool) {
        let Some(i) = self.showing(tab).or_else(|| {
            let win = self.views.get(&tab)?.0;
            self.win_index(win)
        }) else {
            return;
        };
        let w = &mut self.wins[i];
        if on {
            w.page_fullscreen = Some(tab);
            if w.fullscreen {
                if let Some(web) = self.views.get(&tab).map(|v| v.1) {
                    unsafe { ffi::kalpa_web_fullscreen_done(web, 1) };
                }
                self.layout_win(i);
            } else {
                w.window.set_fullscreen(None);
            }
        } else {
            w.page_fullscreen = None;
            if w.fullscreen && !w.user_fullscreen {
                w.window.unset_fullscreen();
            } else {
                if let Some(web) = self.views.get(&tab).map(|v| v.1) {
                    unsafe { ffi::kalpa_web_fullscreen_done(web, 0) };
                }
                self.layout_win(i);
            }
        }
    }

    /// The compositor changed the window's full screen.
    pub fn fullscreen_changed(&mut self, i: usize, fullscreen: bool) {
        let w = &mut self.wins[i];
        if w.fullscreen == fullscreen {
            return;
        }
        w.fullscreen = fullscreen;
        if !fullscreen {
            w.user_fullscreen = false;
        }
        let tab = if fullscreen { w.page_fullscreen } else { w.page_fullscreen.take() };
        if let Some(tab) = tab {
            if let Some(web) = self.views.get(&tab).map(|v| v.1) {
                unsafe { ffi::kalpa_web_fullscreen_done(web, fullscreen as i32) };
            }
        }
    }

    // -------------------------------------------------------------- drawing

    /// After the queue: Slint's timers, then every toolbar and pop-up that
    /// changed is drawn, and the requests go out.
    pub fn after(&mut self) {
        slint::platform::update_timers_and_animations();
        let qh = self.qh.clone();
        for w in &mut self.wins {
            if !w.configured {
                continue;
            }
            if !w.main_frame_pending {
                let size = (w.size.0, w.bar_h.max(1));
                if draw_surface(&w.bar, &mut self.bar_pool, w.window.wl_surface(), w.viewport.as_ref(), size, w.scale, &qh) {
                    w.main_frame_pending = true;
                }
            }
            match &w.popup {
                Some(p) if !w.pop_frame_pending => {
                    // A new or moved pop-up: its position goes before its own
                    // commit and is followed by the toolbar's, so it lands
                    // whichever of the two a compositor applies it with (the
                    // protocol says the parent's; Smithay used the child's).
                    let place = !w.pop_shown || w.pop_moved;
                    if place {
                        w.pop_sub.set_position(p.x, p.y);
                    }
                    if draw_surface(&p.slint, &mut self.pop_pool, &w.pop_surface, w.pop_viewport.as_ref(), (p.w, p.h), w.scale, &qh) {
                        w.pop_frame_pending = true;
                        w.pop_shown = true;
                        w.pop_moved = false;
                    }
                    if place {
                        w.window.wl_surface().commit();
                    }
                }
                None if w.pop_shown => {
                    w.pop_shown = false;
                    w.pop_surface.attach(None, 0, 0);
                    w.pop_surface.commit();
                }
                _ => {}
            }
        }
        let _ = self.conn.flush();
        self.schedule_timer();
    }

    fn schedule_timer(&mut self) {
        let animating = self.wins.iter().any(|w| w.bar.has_active_animations() || w.popup.as_ref().is_some_and(|p| p.slint.has_active_animations()));
        let next = if animating { Some(Duration::from_millis(16)) } else { slint::platform::duration_until_next_timer_update() };
        if self.timer != 0 {
            unsafe { ffi::kalpa_loop_cancel(self.timer) };
            self.timer = 0;
        }
        if let Some(d) = next {
            self.timer = unsafe { ffi::kalpa_loop_timeout(d.as_millis().clamp(1, 60_000) as u32, super::on_timer, std::ptr::null_mut()) };
        }
    }

    pub fn main_frame_done(&mut self, i: usize) {
        self.wins[i].main_frame_pending = false;
    }

    pub fn pop_frame_done(&mut self, i: usize) {
        self.wins[i].pop_frame_pending = false;
    }

    // -------------------------------------------------------------- pop-ups

    pub(crate) fn show_popup(&mut self, i: usize, kind: PopKind, slint: Rc<MinimalSoftwareWindow>, x: i32, y: i32, w: u32, h: u32) {
        let win = &mut self.wins[i];
        let (ww, wh) = win.size;
        let w = w.min(ww.saturating_sub(8)).max(40);
        let h = h.min(wh.saturating_sub(8)).max(20);
        let x = x.clamp(4, (ww as i32 - w as i32 - 4).max(4));
        let y = y.clamp(4, (wh as i32 - h as i32 - 4).max(4));
        slint.dispatch_event(WindowEvent::ScaleFactorChanged { scale_factor: win.scale as f32 });
        slint.set_size(PhysicalSize::new(win.px(w), win.px(h)));
        slint.dispatch_event(WindowEvent::WindowActiveChanged(true));
        slint.request_redraw();
        if win.popup.as_ref().is_none_or(|p| (p.x, p.y) != (x, y)) {
            // Placed when it is next drawn (after), which request_redraw makes soon.
            win.pop_moved = true;
        }
        win.popup = Some(Popup { kind, slint, x, y, w, h });
    }

    /// Closes the pop-up; a question the page is waiting on comes back.
    pub fn hide_popup(&mut self, i: usize) {
        self.wins[i].popup = None;
        self.show_ask(i);
    }

    /// A menu, or the site-info pop-up: a press outside, the window losing
    /// focus or Escape closes it.
    pub fn menu_open(&self, i: usize) -> bool {
        matches!(self.wins[i].popup, Some(Popup { kind: PopKind::Menu(..) | PopKind::SiteInfo(..), .. }))
    }

    /// A menu at (x, y) in window `i`; `icons`, the ⋮ menu's.
    fn show_menu_items(&mut self, i: usize, items: Vec<(MenuEntry, Option<MenuAct>)>, x: i32, y: i32, icons: bool) {
        let win_id = self.wins[i].id;
        let h = browser::menu_height(items.iter().map(|(e, _)| e)).round() as u32;
        let (entries, acts): (Vec<MenuEntry>, Vec<Option<MenuAct>>) = items.into_iter().unzip();
        let menu = MenuWindow::new().expect("the menu");
        let Some(slint) = take_adapter() else { return };
        menu.set_items(ModelRc::new(VecModel::from(entries)));
        menu.set_icons(icons);
        menu.set_private(self.wins[i].ui.upgrade().is_some_and(|u| u.get_private()));
        menu.on_pick(move |n| post(Ev::MenuPick(win_id, n.max(0) as usize)));
        menu.on_zoom(move |d| post(Ev::MenuZoom(win_id, d)));
        menu.on_toggle_full_screen(move || post(Ev::MenuFullScreen(win_id)));
        let _ = menu.show();
        self.show_popup(i, PopKind::Menu(menu, acts), slint, x, y, browser::MENU_WIDTH as u32, h);
    }

    /// The open menu's zoom row, after its buttons changed the page's zoom.
    pub fn refresh_menu_zoom(&mut self, win: WinId, zoom: &str) {
        let Some(i) = self.win_index(win) else { return };
        let Some(Popup { kind: PopKind::Menu(menu, _), .. }) = &self.wins[i].popup else { return };
        let label: SharedString = if zoom.is_empty() { "100%".into() } else { zoom.into() };
        let rows = menu.get_items();
        for k in 0..rows.row_count() {
            if let Some(mut e) = rows.row_data(k) {
                if e.zoom && e.label != label {
                    e.label = label.clone();
                    rows.set_row_data(k, e);
                }
            }
        }
    }

    /// Closes window `win`'s pop-up, if one is open.
    pub fn close_popup(&mut self, win: WinId) {
        if let Some(i) = self.win_index(win) {
            self.hide_popup(i);
        }
    }

    /// What menu item `n` does; the menu closes.
    pub fn take_menu_act(&mut self, win: WinId, n: usize) -> Option<MenuAct> {
        let i = self.win_index(win)?;
        let act = match &self.wins[i].popup {
            Some(Popup { kind: PopKind::Menu(_, acts), .. }) => acts.get(n).cloned().flatten(),
            _ => None,
        };
        self.hide_popup(i);
        act
    }

    /// Up, Down, Return and Escape in an open menu.
    pub fn menu_key(&mut self, i: usize, key: slint::platform::Key) {
        use slint::platform::Key;
        let win = self.wins[i].id;
        if key == Key::Escape && matches!(self.wins[i].popup, Some(Popup { kind: PopKind::SiteInfo(..), .. })) {
            self.hide_popup(i);
            return;
        }
        let Some(Popup { kind: PopKind::Menu(menu, acts), .. }) = &self.wins[i].popup else { return };
        let n = acts.len() as i32;
        let cur = menu.get_current();
        let usable = |k: i32| acts.get(k as usize).is_some_and(|a| a.is_some());
        match key {
            Key::DownArrow | Key::UpArrow => {
                let step = if key == Key::DownArrow { 1 } else { -1 };
                let mut k = cur;
                for _ in 0..n {
                    k = (k + step).rem_euclid(n.max(1));
                    if usable(k) {
                        break;
                    }
                }
                menu.set_current(k);
            }
            Key::Return => {
                if usable(cur) {
                    post(Ev::MenuPick(win, cur as usize));
                }
            }
            Key::Escape => self.hide_popup(i),
            _ => {}
        }
    }

    /// The right-click menu for what is under the pointer.
    pub fn context_menu(&mut self, tab: TabId, hit: Hit, can_back: bool, can_forward: bool) {
        let Some(i) = self.showing(tab) else { return };
        let e = |label: &str, shortcut: &str, enabled: bool| MenuEntry { enabled, ..browser::menu_item("", label, shortcut) };
        let sep = || (browser::menu_separator(), None);
        let mut items: Vec<(MenuEntry, Option<MenuAct>)> = Vec::new();
        if let Some(link) = &hit.link {
            items.push((e("Open Link in New Tab", "", true), Some(MenuAct::OpenTab(link.clone(), true))));
            items.push((e("Open Link in New Window", "", true), Some(MenuAct::OpenWindow(link.clone(), false))));
            items.push((e("Open Link in Private Window", "", true), Some(MenuAct::OpenWindow(link.clone(), true))));
            items.push((e("Copy Link Address", "", true), Some(MenuAct::Copy(link.clone()))));
        }
        if let Some(img) = &hit.image {
            if !items.is_empty() {
                items.push(sep());
            }
            items.push((e("Open Image in New Tab", "", true), Some(MenuAct::OpenTab(img.clone(), true))));
            items.push((e("Copy Image Address", "", true), Some(MenuAct::Copy(img.clone()))));
        }
        if let Some(m) = &hit.media {
            if !items.is_empty() {
                items.push(sep());
            }
            items.push((e("Open Video in New Tab", "", true), Some(MenuAct::OpenTab(m.clone(), true))));
            items.push((e("Copy Video Address", "", true), Some(MenuAct::Copy(m.clone()))));
        }
        if hit.editable {
            if !items.is_empty() {
                items.push(sep());
            }
            items.push((e("Undo", "Ctrl+Z", true), Some(MenuAct::Edit("Undo"))));
            items.push((e("Redo", "Ctrl+Shift+Z", true), Some(MenuAct::Edit("Redo"))));
            items.push(sep());
            items.push((e("Cut", "Ctrl+X", hit.selection), Some(MenuAct::Edit("Cut"))));
            items.push((e("Copy", "Ctrl+C", hit.selection), Some(MenuAct::Edit("Copy"))));
            items.push((e("Paste", "Ctrl+V", true), Some(MenuAct::Edit("Paste"))));
            items.push((e("Select All", "Ctrl+A", true), Some(MenuAct::Edit("SelectAll"))));
        } else if hit.selection {
            if !items.is_empty() {
                items.push(sep());
            }
            items.push((e("Copy", "Ctrl+C", true), Some(MenuAct::Edit("Copy"))));
        }
        if items.is_empty() {
            items.push((e("Back", "Alt+Left", can_back), Some(MenuAct::Do(Action::Back))));
            items.push((e("Forward", "Alt+Right", can_forward), Some(MenuAct::Do(Action::Forward))));
            items.push((e("Reload", "Ctrl+R", true), Some(MenuAct::Do(Action::Reload))));
            items.push(sep());
            items.push((e("Bookmark This Page", "Ctrl+D", true), Some(MenuAct::Do(Action::BookmarkPage))));
            items.push((e("Find in Page…", "Ctrl+F", true), Some(MenuAct::Do(Action::Find))));
            items.push((e("Select All", "Ctrl+A", true), Some(MenuAct::Edit("SelectAll"))));
        }
        let items: Vec<_> = items.into_iter().map(|(m, a)| (m.clone(), if m.enabled { a } else { None })).collect();
        let w = &self.wins[i];
        let (px, py) = self.pointer_pos;
        let x = px as i32 + 2;
        let mut y = py as i32 + w.page_top() as i32 + 2;
        let h = 10 + items.iter().map(|(e, _)| if e.separator { 9 } else { 30 }).sum::<u32>() as i32;
        if y + h > w.size.1 as i32 - 4 {
            y = (y - h - 4).max(4);
        }
        self.show_menu_items(i, items, x, y, false);
    }

    /// An editing command on the page shown in `win`.
    pub fn edit(&mut self, win: WinId, cmd: &str) {
        let Some(i) = self.win_index(win) else { return };
        if let Some(v) = self.wins[i].active {
            let c = cstr(cmd);
            unsafe { ffi::kalpa_web_editing(v.web, c.as_ptr()) };
        }
    }

    // -------------------------------------------------------------- page frames

    pub fn buffers_changed(&mut self, tab: TabId) {
        self.dmabuf_buffers.retain(|(t, _), b| {
            if *t == tab {
                b.destroy();
                false
            } else {
                true
            }
        });
    }

    pub fn page_cursor(&mut self, tab: TabId, name: String) {
        let Some(i) = self.showing(tab) else { return };
        self.wins[i].page_cursor = name;
        if self.pointer_on == Some((self.wins[i].id, Part::Web)) {
            let n = self.wins[i].page_cursor.clone();
            self.set_cursor(&n);
        }
    }

    pub fn frame_from(&mut self, tab: TabId, buffer: *mut ffi::WPEBuffer) {
        let Some(web) = self.web_of(tab) else { return };
        let Some(i) = self.showing(tab) else {
            unsafe {
                ffi::kalpa_buffer_rendered(web, buffer);
                ffi::kalpa_buffer_released(web, buffer);
            }
            return;
        };
        if self.wins[i].web_frame_pending || !self.wins[i].configured {
            // Keep only the newest frame; the one it replaces is done with.
            if let Some(old) = self.wins[i].next.replace(Frame { tab, buffer }) {
                if let Some(w) = self.web_of(old.tab) {
                    unsafe {
                        ffi::kalpa_buffer_rendered(w, old.buffer);
                        ffi::kalpa_buffer_released(w, old.buffer);
                    }
                }
            }
            return;
        }
        self.present(i, Frame { tab, buffer });
    }

    fn present(&mut self, i: usize, f: Frame) {
        let Some(web) = self.web_of(f.tab) else { return };
        let mut info = ffi::BufferInfo::default();
        if unsafe { ffi::kalpa_buffer_info(f.buffer, &mut info) } != 0 || info.width <= 0 || info.height <= 0 {
            unsafe {
                ffi::kalpa_buffer_rendered(web, f.buffer);
                ffi::kalpa_buffer_released(web, f.buffer);
            }
            return;
        }
        let attached = match info.kind {
            ffi::BUFFER_SHM => {
                let ok = self.attach_shm(i, &info);
                // Copied: WebKit may draw into it again.
                unsafe { ffi::kalpa_buffer_released(web, f.buffer) };
                ok
            }
            ffi::BUFFER_DMABUF => self.attach_dmabuf(i, f.tab, f.buffer, &info),
            _ => false,
        };
        if !attached {
            unsafe { ffi::kalpa_buffer_rendered(web, f.buffer) };
            return;
        }
        let w = &mut self.wins[i];
        let (cw, ch) = w.content_size();
        if let Some(vp) = &w.web_viewport {
            vp.set_destination(cw as i32, ch as i32);
        } else {
            w.web_surface.set_buffer_scale(w.scale.round().max(1.0) as i32);
        }
        w.web_surface.damage_buffer(0, 0, info.width, info.height);
        w.web_surface.frame(&self.qh, FrameCallbackData(w.web_surface.clone()));
        w.web_surface.commit();
        w.web_has_content = true;
        w.web_frame_pending = true;
        w.shown = Some(f);
    }

    fn attach_shm(&mut self, i: usize, info: &ffi::BufferInfo) -> bool {
        let (w, h) = (info.width as usize, info.height as usize);
        let src_stride = info.stride as usize;
        if info.data.is_null() || (info.size as usize) < src_stride * (h - 1) + w * 4 {
            return false;
        }
        let Ok((buffer, canvas)) = self.web_pool.create_buffer(w as i32, h as i32, (w * 4) as i32, wl_shm::Format::Argb8888) else {
            return false;
        };
        let src = unsafe { std::slice::from_raw_parts(info.data, info.size as usize) };
        if src_stride == w * 4 {
            canvas[..w * h * 4].copy_from_slice(&src[..w * h * 4]);
        } else {
            for y in 0..h {
                canvas[y * w * 4..(y + 1) * w * 4].copy_from_slice(&src[y * src_stride..y * src_stride + w * 4]);
            }
        }
        buffer.attach_to(&self.wins[i].web_surface).is_ok()
    }

    fn attach_dmabuf(&mut self, i: usize, tab: TabId, buffer: *mut ffi::WPEBuffer, info: &ffi::BufferInfo) -> bool {
        let key = (tab, buffer as usize);
        if !self.dmabuf_buffers.contains_key(&key) {
            let Some(dmabuf) = &self.dmabuf else { return false };
            let params = dmabuf.create_params(&self.qh, Ignore);
            for p in 0..info.n_planes.min(4) as usize {
                let fd = unsafe { BorrowedFd::borrow_raw(info.fds[p]) };
                params.add(fd, p as u32, info.offsets[p], info.strides[p], (info.modifier >> 32) as u32, info.modifier as u32);
            }
            let wl = params.create_immed(
                info.width,
                info.height,
                info.format,
                zwp_linux_buffer_params_v1::Flags::empty(),
                &self.qh,
                super::input::DmabufBuffer { tab, buffer: buffer as usize },
            );
            params.destroy();
            self.dmabuf_buffers.insert(key, wl);
        }
        let wl = &self.dmabuf_buffers[&key];
        self.wins[i].web_surface.attach(Some(wl), 0, 0);
        true
    }

    pub fn web_frame_done(&mut self, i: usize) {
        self.wins[i].web_frame_pending = false;
        if let Some(f) = self.wins[i].shown.take() {
            if let Some(w) = self.web_of(f.tab) {
                unsafe { ffi::kalpa_buffer_rendered(w, f.buffer) };
            }
        }
        if let Some(f) = self.wins[i].next.take() {
            if self.wins[i].active.map(|v| v.tab) == Some(f.tab) {
                self.present(i, f);
            } else if let Some(w) = self.web_of(f.tab) {
                unsafe {
                    ffi::kalpa_buffer_rendered(w, f.buffer);
                    ffi::kalpa_buffer_released(w, f.buffer);
                }
            }
        }
    }

    pub fn buffer_released(&mut self, tab: TabId, buffer: usize) {
        if let Some(w) = self.web_of(tab) {
            unsafe { ffi::kalpa_buffer_released(w, buffer as *mut ffi::WPEBuffer) };
        }
    }

    // -------------------------------------------------------------- cursor

    pub fn set_cursor(&self, name: &str) {
        let Some(pointer) = &self.pointer else { return };
        let shape = match name {
            "none" => {
                pointer.set_cursor(self.pointer_serial, None, 0, 0);
                return;
            }
            "pointer" | "hand" => Shape::Pointer,
            "text" => Shape::Text,
            "vertical-text" => Shape::VerticalText,
            "wait" => Shape::Wait,
            "progress" => Shape::Progress,
            "crosshair" => Shape::Crosshair,
            "move" => Shape::Move,
            "not-allowed" => Shape::NotAllowed,
            "no-drop" => Shape::NoDrop,
            "grab" => Shape::Grab,
            "grabbing" => Shape::Grabbing,
            "help" => Shape::Help,
            "context-menu" => Shape::ContextMenu,
            "cell" => Shape::Cell,
            "alias" => Shape::Alias,
            "copy" => Shape::Copy,
            "all-scroll" => Shape::AllScroll,
            "col-resize" => Shape::ColResize,
            "row-resize" => Shape::RowResize,
            "n-resize" => Shape::NResize,
            "e-resize" => Shape::EResize,
            "s-resize" => Shape::SResize,
            "w-resize" => Shape::WResize,
            "ne-resize" => Shape::NeResize,
            "nw-resize" => Shape::NwResize,
            "se-resize" => Shape::SeResize,
            "sw-resize" => Shape::SwResize,
            "ew-resize" => Shape::EwResize,
            "ns-resize" => Shape::NsResize,
            "nesw-resize" => Shape::NeswResize,
            "nwse-resize" => Shape::NwseResize,
            "zoom-in" => Shape::ZoomIn,
            "zoom-out" => Shape::ZoomOut,
            _ => Shape::Default,
        };
        if let Some(dev) = &self.cursor_device {
            dev.set_shape(self.pointer_serial, shape);
        }
    }

    // -------------------------------------------------------------- clipboard

    /// Puts text on the system clipboard (and, from the toolbar, in WebKit's).
    pub fn set_clipboard(&mut self, text: String, to_pages: bool) {
        CLIPBOARD.with(|c| *c.borrow_mut() = Some(text.clone()));
        if to_pages {
            let c = cstr(&text);
            unsafe { ffi::kalpa_clipboard_set_text(c.as_ptr()) };
        }
        let (Some(mgr), Some(dev)) = (&self.data_manager, &self.data_device) else { return };
        let source = mgr.create_copy_paste_source(&self.qh, ["text/plain;charset=utf-8", "text/plain", "UTF8_STRING", "TEXT", "STRING"]);
        source.set_selection(dev, self.input_serial);
        self.clip_source = Some(source);
    }

    /// Another app's selection: read it (without blocking) for the
    /// toolbar and for pages to paste.
    pub fn read_selection(&mut self) {
        if self.clip_source.is_some() {
            return; // ours
        }
        let Some(dev) = &self.data_device else { return };
        let Some(offer) = dev.data().selection_offer() else { return };
        let mime = offer.with_mime_types(|m| {
            ["text/plain;charset=utf-8", "UTF8_STRING", "text/plain", "TEXT", "STRING"].into_iter().find(|t| m.iter().any(|x| x == t)).map(str::to_string)
        });
        let Some(mime) = mime else { return };
        let Ok(pipe) = offer.receive(mime) else { return };
        if let Some((_, _, id)) = self.clip_read.take() {
            unsafe { ffi::kalpa_loop_cancel(id) };
        }
        let fd = pipe.as_raw_fd();
        unsafe {
            let flags = libc::fcntl(fd, libc::F_GETFL);
            libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK);
        }
        let id = unsafe { ffi::kalpa_loop_watch_fd(fd, super::on_clipboard, std::ptr::null_mut()) };
        self.clip_read = Some((pipe, Vec::new(), id));
    }

    pub fn clipboard_readable(&mut self) {
        let Some((pipe, buf, _)) = self.clip_read.as_mut() else { return };
        let mut chunk = [0u8; 16384];
        loop {
            match pipe.read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => {
                    buf.extend_from_slice(&chunk[..n]);
                    if buf.len() > 16 * 1024 * 1024 {
                        break;
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => return,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(_) => break,
            }
        }
        let Some((_, buf, id)) = self.clip_read.take() else { return };
        unsafe { ffi::kalpa_loop_cancel(id) };
        let text = String::from_utf8_lossy(&buf).into_owned();
        CLIPBOARD.with(|c| *c.borrow_mut() = Some(text.clone()));
        let c = cstr(&text);
        unsafe { ffi::kalpa_clipboard_set_text(c.as_ptr()) };
    }

    // -------------------------------------------------------------- focus

    pub fn focus_page_of(&mut self, i: usize) {
        let w = &mut self.wins[i];
        w.focus = Focus::Page;
        if let Some(v) = w.active {
            unsafe { ffi::kalpa_web_focus(v.web, w.activated as i32) };
        }
        if let Some(ui) = w.ui.upgrade() {
            ui.invoke_blur_address();
        }
    }

    pub fn focus_toolbar_of(&mut self, i: usize) {
        let w = &mut self.wins[i];
        w.focus = Focus::Toolbar;
        if let Some(v) = w.active {
            unsafe { ffi::kalpa_web_focus(v.web, 0) };
        }
    }

    /// After a press on the toolbar: the keyboard goes where Slint put focus.
    pub fn toolbar_pressed(&mut self, i: usize) {
        let Some(ui) = self.wins[i].ui.upgrade() else { return };
        if ui.get_address_focused() {
            if self.wins[i].focus != Focus::Toolbar {
                self.focus_toolbar_of(i);
            }
        } else if self.wins[i].focus == Focus::Toolbar && !ui.get_finding() {
            self.focus_page_of(i);
        }
    }

    /// Whether `pos` (logical, on the toolbar) is over the address field.
    pub fn over_address(&self, i: usize, pos: (f64, f64)) -> bool {
        let Some(ui) = self.wins[i].ui.upgrade() else { return false };
        let (x, y) = (pos.0 as f32, pos.1 as f32);
        let (ox, oy, ow) = (ui.get_omni_x(), ui.get_omni_y(), ui.get_omni_width());
        x >= ox && x <= ox + ow && y >= oy - 34.0 && y <= oy
    }

    /// Release Slint's pointer grab (the title bar started a window move).
    pub fn release_bar_pointer(&mut self, i: usize) {
        let (x, y) = self.pointer_pos;
        let w = &self.wins[i];
        w.bar.dispatch_event(WindowEvent::PointerReleased { position: LogicalPosition::new(x as f32, y as f32), button: PointerEventButton::Left });
        w.bar.dispatch_event(WindowEvent::PointerExited);
    }
}

/// The rules for pages (blocklist.rs); None, nothing blocked.
fn set_blocking(rules: Option<&blocklist::Rules>) {
    match rules {
        Some(r) => {
            let json = cstr(&r.json());
            let version = cstr(&r.id);
            unsafe { ffi::kalpa_set_content_filter(json.as_ptr(), version.as_ptr(), 1) };
        }
        None => unsafe { ffi::kalpa_set_content_filter(std::ptr::null(), std::ptr::null(), 0) },
    }
}

/// Opens a file or folder with Kalpa's own apps.
fn open_with_apps(path: &str, reveal: bool) {
    let p = std::path::Path::new(path);
    let (prog, arg) = if reveal || p.is_dir() {
        ("kalpa-files", p.parent().filter(|_| !p.is_dir()).unwrap_or(p).to_string_lossy().into_owned())
    } else {
        let text = matches!(
            p.extension().and_then(|e| e.to_str()).map(|e| e.to_ascii_lowercase()).as_deref(),
            Some("txt" | "md" | "json" | "toml" | "csv" | "log" | "rs" | "go" | "py" | "js" | "ts" | "html" | "css" | "xml" | "yaml" | "yml" | "sh" | "c" | "h")
        );
        if text {
            ("kalpa-text", path.to_string())
        } else {
            ("kalpa-files", p.parent().unwrap_or(p).to_string_lossy().into_owned())
        }
    };
    let _ = std::process::Command::new(prog).arg(arg).stdin(std::process::Stdio::null()).spawn();
}

impl Engine for WpeEngine {
    type View = View;

    fn create_view(&mut self, win: WinId, tab: TabId, private: bool) -> View {
        let web = unsafe { ffi::kalpa_web_new(tab, private as i32) };
        self.views.insert(tab, (win, web));
        let (cw, ch, scale) = match self.win_index(win) {
            Some(i) => {
                let w = &self.wins[i];
                let (cw, ch) = w.content_size();
                unsafe { ffi::kalpa_web_set_output(web, w.output) };
                (cw, ch, w.scale)
            }
            None => (DEFAULT_SIZE.0, DEFAULT_SIZE.1 - 88, 1.0),
        };
        unsafe {
            ffi::kalpa_web_resize(web, cw as i32, ch as i32, scale);
            ffi::kalpa_web_set_visible(web, 0);
        }
        View { tab, web }
    }

    fn close_view(&mut self, v: View) {
        for i in 0..self.wins.len() {
            let w = &mut self.wins[i];
            if w.active.map(|a| a.tab) == Some(v.tab) {
                w.active = None;
            }
            if w.page_fullscreen == Some(v.tab) {
                w.page_fullscreen = None;
            }
            for f in [&mut w.shown, &mut w.next] {
                if f.as_ref().is_some_and(|f| f.tab == v.tab) {
                    let f = f.take().unwrap();
                    unsafe {
                        ffi::kalpa_buffer_rendered(v.web, f.buffer);
                        ffi::kalpa_buffer_released(v.web, f.buffer);
                    }
                }
            }
        }
        self.drop_asks(v.tab);
        self.buffers_changed(v.tab);
        self.views.remove(&v.tab);
        unsafe { ffi::kalpa_web_destroy(v.web) };
    }

    fn show_view(&mut self, win: WinId, v: &View) {
        let Some(i) = self.win_index(win) else { return };
        self.views.insert(v.tab, (win, v.web));
        let w = &mut self.wins[i];
        if w.active == Some(*v) {
            return;
        }
        if let Some(old) = w.active.take() {
            unsafe {
                ffi::kalpa_web_focus(old.web, 0);
                ffi::kalpa_web_set_visible(old.web, 0);
            }
            if let Some(f) = w.next.take() {
                unsafe {
                    ffi::kalpa_buffer_rendered(old.web, f.buffer);
                    ffi::kalpa_buffer_released(old.web, f.buffer);
                }
            }
        }
        w.active = Some(*v);
        w.page_cursor = "default".into();
        unsafe {
            ffi::kalpa_web_set_output(v.web, w.output);
            ffi::kalpa_web_set_visible(v.web, 1);
        }
        self.layout_win(i);
        // The other tab's question waits; this tab's comes back.
        if self.ask_open(i) {
            self.hide_popup(i);
        } else {
            self.show_ask(i);
        }
    }

    fn load(&mut self, v: &View, url: &str) {
        let c = cstr(url);
        unsafe { ffi::kalpa_web_load(v.web, c.as_ptr()) };
    }

    fn load_html(&mut self, v: &View, html: &str, base_url: &str) {
        let h = cstr(html);
        let b = cstr(base_url);
        unsafe { ffi::kalpa_web_load_html(v.web, h.as_ptr(), b.as_ptr()) };
    }

    fn back(&mut self, v: &View) {
        unsafe { ffi::kalpa_web_back(v.web) };
    }

    fn forward(&mut self, v: &View) {
        unsafe { ffi::kalpa_web_forward(v.web) };
    }

    fn reload(&mut self, v: &View, bypass_cache: bool) {
        unsafe { ffi::kalpa_web_reload(v.web, bypass_cache as i32) };
    }

    fn stop(&mut self, v: &View) {
        unsafe { ffi::kalpa_web_stop(v.web) };
    }

    fn set_zoom(&mut self, v: &View, zoom: f64) {
        unsafe { ffi::kalpa_web_set_zoom(v.web, zoom) };
    }

    fn find(&mut self, v: &View, text: &str, backwards: bool) {
        let c = cstr(text);
        unsafe { ffi::kalpa_web_find(v.web, c.as_ptr(), backwards as i32) };
    }

    fn find_clear(&mut self, v: &View) {
        unsafe { ffi::kalpa_web_find_clear(v.web) };
    }

    fn eval(&mut self, v: &View, js: &str) {
        let c = cstr(js);
        unsafe { ffi::kalpa_web_eval(v.web, c.as_ptr()) };
    }

    fn focus_page(&mut self, win: WinId, v: &View) {
        let Some(i) = self.win_index(win) else { return };
        let w = &mut self.wins[i];
        w.focus = Focus::Page;
        if w.active == Some(*v) {
            unsafe { ffi::kalpa_web_focus(v.web, w.activated as i32) };
        }
    }

    fn focus_toolbar(&mut self, win: WinId) {
        if let Some(i) = self.win_index(win) {
            self.focus_toolbar_of(i);
        }
    }

    fn layout(&mut self, win: WinId) {
        if let Some(i) = self.win_index(win) {
            self.layout_win(i);
        }
    }

    fn set_blocking(&mut self, rules: Option<&blocklist::Rules>) {
        set_blocking(rules);
    }

    fn blocking_pending(&self) -> bool {
        unsafe { ffi::kalpa_content_filter_pending() != 0 }
    }

    fn fetch_icon(&mut self, _tab: TabId, v: &View) {
        unsafe { ffi::kalpa_web_fetch_icon(v.web) };
    }

    fn clear_data(&mut self, what: &[String]) {
        let has = |k: &str| what.iter().any(|w| w == k);
        unsafe { ffi::kalpa_clear_data(has("cookies") as i32, has("cache") as i32) };
    }

    fn open_file(&mut self, path: &str) {
        open_with_apps(path, false);
    }

    fn reveal_file(&mut self, path: &str) {
        open_with_apps(path, true);
    }

    fn cancel_download(&mut self, id: u64) {
        unsafe { ffi::kalpa_download_cancel(id) };
    }

    fn show_suggestions(&mut self, win: WinId, ui: &ChromeBar, items: &[Suggestion], current: i32) {
        let Some(i) = self.win_index(win) else { return };
        if items.is_empty() {
            self.hide_suggestions(win);
            return;
        }
        let x = ui.get_omni_x().round() as i32;
        let y = ui.get_omni_y().round() as i32 + 6;
        let w = ui.get_omni_width().round().max(200.0) as u32;
        let h = 12 + 38 * items.len() as u32;
        let model = ModelRc::new(VecModel::from(items.to_vec()));
        if let Some(Popup { kind: PopKind::Suggest(s), slint, .. }) = &self.wins[i].popup {
            s.set_items(model);
            s.set_current(current);
            let slint = slint.clone();
            let s = s.clone_strong();
            self.show_popup(i, PopKind::Suggest(s), slint, x, y, w, h);
            return;
        }
        let s = SuggestWindow::new().expect("the suggestions");
        let Some(slint) = take_adapter() else { return };
        s.set_private(ui.get_private());
        s.set_items(model);
        s.set_current(current);
        s.on_pick(move |n| post(Ev::Ui(win, UiEvent::PickSuggestion(n))));
        let _ = s.show();
        self.show_popup(i, PopKind::Suggest(s), slint, x, y, w, h);
    }

    fn hide_suggestions(&mut self, win: WinId) {
        let Some(i) = self.win_index(win) else { return };
        if matches!(self.wins[i].popup, Some(Popup { kind: PopKind::Suggest(_), .. })) {
            self.hide_popup(i);
        }
    }

    fn show_menu(&mut self, win: WinId, ui: &ChromeBar) {
        let Some(i) = self.win_index(win) else { return };
        if self.menu_open(i) {
            self.hide_popup(i);
            return;
        }
        let items = browser::more_menu(browser::Keys::Kalpa, ui.get_show_bookmarks(), &ui.get_zoom_label())
            .into_iter()
            .map(|(e, a)| (e, a.map(MenuAct::Do)))
            .collect();
        let x = (ui.get_menu_x() + 32.0 - browser::MENU_WIDTH).round() as i32;
        let y = ui.get_menu_y().round() as i32 + 4;
        self.show_menu_items(i, items, x, y, true);
    }

    fn show_site_info(&mut self, win: WinId, ui: &ChromeBar, info: &SiteInfo) {
        let Some(i) = self.win_index(win) else { return };
        let card = SiteInfoWindow::new().expect("the site-info pop-up");
        let Some(slint) = take_adapter() else { return };
        card.set_private(ui.get_private());
        let (status, detail) = info.words();
        card.set_host(info.host.as_str().into());
        card.set_secure(info.secure);
        card.set_status(status.into());
        card.set_detail(detail.into());
        card.set_passkeys(info.passkey_words().unwrap_or_default().into());
        card.set_blocking(info.blocking.map_or(-1, |on| on as i32));
        card.set_blocking_label(info.blocks.into());
        card.on_action(move |n| {
            let a = match n {
                0 => SiteAction::ClearData,
                2 => SiteAction::ToggleBlocking,
                _ => SiteAction::Settings,
            };
            post(Ev::Window(win, WinCmd::ClosePopup));
            post(Ev::Ui(win, UiEvent::SiteAction(a)));
        });
        let _ = card.show();
        // The height follows the text: measured at the card's width.
        let w = &self.wins[i];
        slint.dispatch_event(WindowEvent::ScaleFactorChanged { scale_factor: w.scale as f32 });
        slint.set_size(PhysicalSize::new(w.px(SITE_W), w.px(600)));
        let h = (card.get_natural_height().ceil() as u32).clamp(80, 600);
        let x = ui.get_lock_x().round() as i32 - 4;
        let y = (ui.get_lock_y() + ui.get_lock_height()).round() as i32 + 8;
        self.show_popup(i, PopKind::SiteInfo(card), slint, x, y, SITE_W, h);
    }

    fn clear_site_data(&mut self, domain: &str, reload: Option<&View>) {
        let Ok(d) = CString::new(domain) else { return };
        unsafe { ffi::kalpa_clear_site_data(d.as_ptr(), reload.map_or(std::ptr::null_mut(), |v| v.web)) };
    }

    fn set_title(&mut self, win: WinId, title: &str) {
        // The dock and the window switcher show it.
        if let Some(w) = self.win_index(win).map(|i| &mut self.wins[i]) {
            if w.title != title {
                w.title = title.to_string();
                w.window.set_title(title);
            }
        }
    }

    fn passkey_prompt(&mut self, _win: WinId, v: &View, req: u64, p: &Prompt) {
        self.passkey_ask(v.tab, req, p);
    }

    fn passkey_dismiss(&mut self, req: u64) {
        self.ask_gone(super::ask::passkey_id(req));
    }

    fn passkey_reply(&mut self, req: u64, json: &str) {
        let json = CString::new(json).unwrap_or_default();
        unsafe { ffi::kalpa_passkey_reply(req, json.as_ptr()) };
    }

    fn can_verify_user(&mut self) -> bool {
        super::pam::available()
    }

    fn create_window(&mut self, win: WinId, ui: &ChromeBar, private: bool) {
        self.make_window(win, ui, private);
    }

    fn close_window(&mut self, win: WinId) {
        if let Some(i) = self.win_index(win) {
            self.drop_window(i);
        }
    }

    fn quit(&mut self) {
        unsafe { ffi::kalpa_loop_quit() };
    }
}
