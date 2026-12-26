//! Kalpa Browser on Kalpa (ADR-0021): the shared browser
//! (kalpa_browser::browser) and toolbar (ChromeBar), with WPE WebKit for
//! pages, under our own Wayland client.
//!
//! Each window is an xdg toplevel drawing its own title bar (the tab strip,
//! with Kalpa's window buttons). Its main surface is the toolbar, drawn with
//! Slint's software renderer; the page is a subsurface under it, and the
//! address suggestions and menus a second subsurface over the page.
//!
//! The main loop is GLib's (WebKit needs it). The Wayland connection is an fd
//! watched by that loop. Everything WebKit, Wayland and the toolbar report
//! goes through one queue (`post`), handled from an idle callback, so the
//! browser is never re-entered while it is working.

mod ask;
mod engine;
mod ffi;
mod input;
mod pam;

use engine::WpeEngine;
use kalpa_browser::browser::{self, Action, Browser, DownloadEvent, TabId, UiEvent, WebEvent, WinId};
use kalpa_browser::profile::{self, Profile, SavedWindow};
use kalpa_browser::ChromeBar;
use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::{Clipboard, Platform, WindowAdapter};
use slint::{ComponentHandle, PlatformError};
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr, CString};
use std::io::{Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::net::{UnixListener, UnixStream};
use std::rc::Rc;
use std::time::{Duration, Instant};
use wayland_client::{globals::registry_queue_init, Connection, EventQueue};

/// Work for the browser, from WebKit, Wayland, the toolbar or another start.
pub(crate) enum Ev {
    Ui(WinId, UiEvent),
    Action(WinId, Action),
    Web(TabId, WebEvent),
    Download(DownloadEvent),
    /// A page opened a window: its view, made at WebKit's request.
    Adopt { opener: TabId, id: TabId, web: *mut ffi::WebKitWebView },
    /// A kalpa:// address to answer.
    Scheme { request: *mut c_void, url: String },
    Buffer(TabId, *mut ffi::WPEBuffer),
    BuffersChanged(TabId),
    Cursor(TabId, String),
    Fullscreen(TabId, bool),
    ContextMenu(TabId, Hit),
    /// Text for the system clipboard; `to_pages` if WebKit hasn't got it.
    Copied { text: String, to_pages: bool },
    CloseWindow(WinId),
    Window(WinId, WinCmd),
    MenuPick(WinId, usize),
    /// The ⋮ menu's zoom buttons: -1 smaller, 0 actual size, 1 larger.
    MenuZoom(WinId, i32),
    /// The ⋮ menu's full-screen button.
    MenuFullScreen(WinId),
    /// A page asks something (ask.rs).
    Ask(TabId, ask::Ask),
    /// WebKit dropped a question.
    AskGone(u64),
    /// The question sheet in the window was answered (OK, Allow, ...).
    AskAnswer(WinId, bool),
    /// Another `kalpa-browser` was started: what it was asked to open.
    Remote(Vec<String>),
    /// The user answered a passkey prompt (ask.rs).
    PasskeyAnswer(u64, kalpa_browser::passkeys::Answer),
    /// The password for a passkey prompt was checked (pam.rs).
    PasswordChecked { req: u64, account: usize, ok: bool },
}

/// What was right-clicked.
pub(crate) struct Hit {
    pub link: Option<String>,
    pub image: Option<String>,
    pub media: Option<String>,
    pub editable: bool,
    pub selection: bool,
}

/// From the title bar (the tab strip): the window's own buttons.
#[derive(Clone, Copy)]
pub(crate) enum WinCmd {
    Drag,
    Minimize,
    /// Double-click on the strip: maximize.
    Zoom,
    /// The third button: full screen.
    Fullscreen,
    /// A pop-up's button was used (the site-info card's).
    ClosePopup,
}

/// What a menu item does.
#[derive(Clone)]
pub(crate) enum MenuAct {
    Do(Action),
    OpenTab(String, bool),
    OpenWindow(String, bool),
    Copy(String),
    Edit(&'static str),
}

struct App {
    queue: EventQueue<WpeEngine>,
    browser: Browser<WpeEngine>,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
    static QUEUE: RefCell<VecDeque<Ev>> = const { RefCell::new(VecDeque::new()) };
    static WAKE_PENDING: Cell<bool> = const { Cell::new(false) };
    /// The system clipboard's text, as far as the browser knows it.
    pub(crate) static CLIPBOARD: RefCell<Option<String>> = const { RefCell::new(None) };
    /// The Slint window made for the last component created.
    static NEW_ADAPTER: RefCell<Option<Rc<MinimalSoftwareWindow>>> = const { RefCell::new(None) };
}

/// Hands an event to the browser, from the main loop (never re-entering it).
pub(crate) fn post(e: Ev) {
    QUEUE.with(|q| q.borrow_mut().push_back(e));
    wake();
}

/// Run the browser soon, from the main loop (once, however often asked).
pub(crate) fn wake() {
    if WAKE_PENDING.with(|w| w.replace(true)) {
        return;
    }
    unsafe { ffi::kalpa_loop_idle(on_wake, std::ptr::null_mut()) };
}

extern "C" fn on_wake(_: *mut c_void) {
    WAKE_PENDING.with(|w| w.set(false));
    with_app(|app| app.run());
}

extern "C" fn on_wayland(_: *mut c_void) {
    with_app(|app| {
        if let Err(e) = app.read_wayland() {
            eprintln!("kalpa-browser: the Wayland connection closed: {e}");
            app.browser.finish();
            unsafe { ffi::kalpa_loop_quit() };
            return;
        }
        app.run();
    });
}

pub(crate) extern "C" fn on_timer(_: *mut c_void) {
    with_app(|app| {
        app.browser.engine.timer = 0;
        app.run();
    });
}

pub(crate) extern "C" fn on_repeat(_: *mut c_void) {
    with_app(|app| {
        app.browser.engine.repeat_timer = 0;
        app.browser.engine.repeat_fired();
        app.run();
    });
}

pub(crate) extern "C" fn on_clipboard(_: *mut c_void) {
    with_app(|app| {
        app.browser.engine.clipboard_readable();
        app.run();
    });
}

/// Saves what changed now and then, even when nothing else happens.
extern "C" fn on_tick(_: *mut c_void) {
    with_app(|app| {
        app.browser.tick();
        app.run();
    });
    unsafe { ffi::kalpa_loop_timeout(2000, on_tick, std::ptr::null_mut()) };
}

fn with_app(f: impl FnOnce(&mut App)) {
    APP.with(|a| match a.try_borrow_mut() {
        Ok(mut guard) => {
            if let Some(app) = guard.as_mut() {
                f(app);
            }
        }
        // Only if WebKit ran the main loop from inside a call: again later.
        Err(_) => wake(),
    });
}

impl App {
    fn read_wayland(&mut self) -> Result<(), String> {
        let engine = &mut self.browser.engine;
        self.queue.dispatch_pending(engine).map_err(|e| e.to_string())?;
        if let Some(guard) = self.queue.prepare_read() {
            match guard.read() {
                Ok(_) => {}
                Err(wayland_client::backend::WaylandError::Io(e)) if e.kind() == std::io::ErrorKind::WouldBlock => {}
                Err(e) => return Err(e.to_string()),
            }
        }
        self.queue.dispatch_pending(engine).map_err(|e| e.to_string())?;
        Ok(())
    }

    /// Everything queued, then what Slint has to do (which may queue more),
    /// then the windows are drawn and the Wayland requests go out.
    fn run(&mut self) {
        for _ in 0..64 {
            let mut any = false;
            while let Some(e) = QUEUE.with(|q| q.borrow_mut().pop_front()) {
                handle(&mut self.browser, e);
                any = true;
            }
            slint::platform::update_timers_and_animations();
            if !any && QUEUE.with(|q| q.borrow().is_empty()) {
                break;
            }
        }
        if self.browser.windows.is_empty() {
            self.browser.finish();
            unsafe { ffi::kalpa_loop_quit() };
            return;
        }
        self.browser.engine.after();
    }
}

fn handle(b: &mut Browser<WpeEngine>, e: Ev) {
    match e {
        Ev::Ui(win, ui) => {
            b.focused = win;
            b.ui_event(win, ui);
        }
        Ev::Action(win, a) => {
            b.focused = win;
            match a {
                Action::NewWindow | Action::NewPrivateWindow => {
                    new_window(b, a == Action::NewPrivateWindow, None);
                }
                _ => b.action(win, a),
            }
        }
        Ev::Web(tab, w) => b.web_event(tab, w),
        Ev::Download(d) => b.download_event(d),
        Ev::Adopt { opener, id, web } => {
            let v = b.engine.adopt_view(opener, id, web);
            b.adopt_tab(opener, id, v);
        }
        Ev::Scheme { request, url } => {
            let html = b.internal_page(&url);
            b.engine.answer(request, &html);
        }
        Ev::Buffer(tab, buf) => b.engine.frame_from(tab, buf),
        Ev::BuffersChanged(tab) => b.engine.buffers_changed(tab),
        Ev::Cursor(tab, name) => b.engine.page_cursor(tab, name),
        Ev::Fullscreen(tab, on) => b.engine.page_fullscreen(tab, on),
        Ev::ContextMenu(tab, hit) => {
            let nav = b.windows.iter().flat_map(|w| w.tabs.iter()).find(|t| t.id == tab).map(|t| (t.can_back, t.can_forward));
            if let Some((back, forward)) = nav {
                b.engine.context_menu(tab, hit, back, forward);
            }
        }
        Ev::Copied { text, to_pages } => b.engine.set_clipboard(text, to_pages),
        Ev::CloseWindow(win) => b.close_window(win),
        Ev::Window(win, cmd) => b.engine.window_cmd(win, cmd),
        Ev::MenuPick(win, i) => {
            if let Some(act) = b.engine.take_menu_act(win, i) {
                menu_act(b, win, act);
            }
        }
        Ev::MenuZoom(win, d) => {
            let a = match d {
                ..0 => Action::ZoomOut,
                0 => Action::ZoomReset,
                _ => Action::ZoomIn,
            };
            b.action(win, a);
            let zoom = b.win(win).map(|w| w.ui.get_zoom_label()).unwrap_or_default();
            b.engine.refresh_menu_zoom(win, &zoom);
        }
        Ev::MenuFullScreen(win) => {
            b.engine.close_popup(win);
            b.engine.window_cmd(win, WinCmd::Fullscreen);
        }
        Ev::Remote(args) => remote(b, args),
        Ev::Ask(tab, a) => b.engine.ask(tab, a),
        Ev::AskGone(id) => b.engine.ask_gone(id),
        Ev::AskAnswer(win, ok) => b.engine.answer_ask(win, ok),
        Ev::PasskeyAnswer(req, a) => b.passkey_answer(req, a),
        Ev::PasswordChecked { req, account, ok } => b.engine.password_checked(req, account, ok),
    }
}

fn menu_act(b: &mut Browser<WpeEngine>, win: WinId, act: MenuAct) {
    match act {
        MenuAct::Do(a) => handle(b, Ev::Action(win, a)),
        MenuAct::OpenTab(url, background) => {
            b.add_tab(win, Some(&url), background);
        }
        MenuAct::OpenWindow(url, private) => {
            let id = new_window(b, private, None);
            b.ui_event(id, UiEvent::Navigate(url));
        }
        MenuAct::Copy(text) => b.engine.set_clipboard(text, true),
        MenuAct::Edit(cmd) => b.engine.edit(win, cmd),
    }
}

/// A browser window, with a New Tab page or the tabs of a saved one.
fn new_window(b: &mut Browser<WpeEngine>, private: bool, saved: Option<&SavedWindow>) -> WinId {
    let ui = ChromeBar::new().expect("making the browser window");
    b.engine.pending_bar = NEW_ADAPTER.with(|n| n.borrow_mut().take());
    ui.set_window_buttons(true);
    let id = b.open_window(ui.clone_strong(), private);
    browser::wire(&ui, id, |w, e| post(Ev::Ui(w, e)));
    ui.on_drag_window(move || post(Ev::Window(id, WinCmd::Drag)));
    ui.on_zoom_window(move || post(Ev::Window(id, WinCmd::Zoom)));
    ui.on_fullscreen_window(move || post(Ev::Window(id, WinCmd::Fullscreen)));
    ui.on_minimize_window(move || post(Ev::Window(id, WinCmd::Minimize)));
    ui.on_close_window(move || post(Ev::CloseWindow(id)));
    match saved {
        Some(s) => b.restore(id, s),
        None => {
            b.add_tab(id, None, false);
        }
    }
    id
}

/// What another start of the browser asked for: "window", "private", or
/// addresses to open in the last window used.
fn remote(b: &mut Browser<WpeEngine>, args: Vec<String>) {
    let urls: Vec<&String> = args.iter().filter(|a| !a.starts_with("--")).collect();
    if args.iter().any(|a| a == "--private") {
        let id = new_window(b, true, None);
        if let Some(u) = urls.first() {
            b.ui_event(id, UiEvent::Navigate(u.to_string()));
        }
        return;
    }
    let existing = b.win(b.focused).map(|w| w.id).or_else(|| b.windows.last().map(|w| w.id));
    let win = match existing {
        Some(w) if !args.iter().any(|a| a == "--new-window") => w,
        _ => {
            let id = new_window(b, false, None);
            if let Some((first, rest)) = urls.split_first() {
                b.ui_event(id, UiEvent::Navigate(first.to_string()));
                for u in rest {
                    b.add_tab(id, Some(u), false);
                }
            }
            b.engine.raise(id);
            return;
        }
    };
    if urls.is_empty() {
        b.add_tab(win, None, false);
    }
    for u in urls {
        b.add_tab(win, Some(u), false);
    }
    b.engine.raise(win);
}

// ------------------------------------------------------------------ WebKit's callbacks

fn string(p: *const c_char) -> String {
    if p.is_null() {
        return String::new();
    }
    unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned()
}

fn opt_string(p: *const c_char) -> Option<String> {
    Some(string(p)).filter(|s| !s.is_empty())
}

fn web(tab: u64, e: WebEvent) {
    post(Ev::Web(tab, e));
}

extern "C" fn cb_buffer(id: u64, b: *mut ffi::WPEBuffer) {
    post(Ev::Buffer(id, b));
}
extern "C" fn cb_buffers_changed(id: u64) {
    post(Ev::BuffersChanged(id));
}
extern "C" fn cb_cursor(id: u64, name: *const c_char) {
    post(Ev::Cursor(id, string(name)));
}
extern "C" fn cb_title(id: u64, t: *const c_char) {
    web(id, WebEvent::Title(string(t)));
}
extern "C" fn cb_uri(id: u64, u: *const c_char) {
    web(id, WebEvent::Url(string(u)));
}
extern "C" fn cb_progress(id: u64, p: f64, loading: c_int) {
    web(id, WebEvent::Progress(p));
    web(id, WebEvent::Loading(loading != 0));
}
extern "C" fn cb_history(id: u64, back: c_int, forward: c_int) {
    web(id, WebEvent::Nav { back: back != 0, forward: forward != 0 });
}
extern "C" fn cb_open_tab(id: u64, u: *const c_char, background: c_int) {
    web(id, WebEvent::OpenTab { url: string(u), background: background != 0 });
}
extern "C" fn cb_created(opener: u64, id: u64, w: *mut ffi::WebKitWebView) {
    post(Ev::Adopt { opener, id, web: w });
}
extern "C" fn cb_crashed(id: u64) {
    web(id, WebEvent::Crashed);
}
extern "C" fn cb_close(id: u64) {
    web(id, WebEvent::CloseRequest);
}
extern "C" fn cb_finished(id: u64) {
    web(id, WebEvent::Finished);
}
extern "C" fn cb_failed(id: u64, url: *const c_char, message: *const c_char) {
    web(id, WebEvent::Failed { url: string(url), message: string(message) });
}
extern "C" fn cb_find_result(id: u64, found: c_int, count: c_uint) {
    web(id, WebEvent::FindResult { found: found != 0, count: (count > 0).then_some(count) });
}
extern "C" fn cb_message(id: u64, json: *const c_char) {
    web(id, WebEvent::Message(string(json)));
}
extern "C" fn cb_scheme(_id: u64, request: *mut c_void, url: *const c_char) {
    post(Ev::Scheme { request, url: string(url) });
}
extern "C" fn cb_download_started(id: u64, url: *const c_char, path: *const c_char, size: u64) {
    post(Ev::Download(DownloadEvent::Started { id, url: string(url), path: string(path), size }));
}
extern "C" fn cb_download_progress(id: u64, received: u64, size: u64) {
    post(Ev::Download(DownloadEvent::Progress { id, received, size }));
}
extern "C" fn cb_download_finished(id: u64, ok: c_int, cancelled: c_int) {
    post(Ev::Download(DownloadEvent::Finished { id, ok: ok != 0, cancelled: cancelled != 0 }));
}
extern "C" fn cb_icon(id: u64, width: c_int, height: c_int, rgba: *const u8) {
    if rgba.is_null() || width <= 0 || height <= 0 {
        return;
    }
    let len = width as usize * height as usize * 4;
    let rgba = unsafe { std::slice::from_raw_parts(rgba, len) }.to_vec();
    web(id, WebEvent::Icon { width: width as u32, height: height as u32, rgba });
}
extern "C" fn cb_fullscreen(id: u64, on: c_int) {
    post(Ev::Fullscreen(id, on != 0));
}
extern "C" fn cb_context_menu(id: u64, hit: *const ffi::Hit) {
    let Some(h) = (unsafe { hit.as_ref() }) else { return };
    post(Ev::ContextMenu(
        id,
        Hit {
            link: (h.link != 0).then(|| opt_string(h.link_uri)).flatten(),
            image: (h.image != 0).then(|| opt_string(h.image_uri)).flatten(),
            media: (h.media != 0).then(|| opt_string(h.media_uri)).flatten(),
            editable: h.editable != 0,
            selection: h.selection != 0,
        },
    ));
}
extern "C" fn cb_copied(text: *const c_char) {
    post(Ev::Copied { text: string(text), to_pages: false });
}
extern "C" fn cb_ask(id: u64, ask: u64, kind: c_int, origin: *const c_char, text: *const c_char, value: *const c_char) {
    post(Ev::Ask(id, ask::Ask { id: ask, kind, origin: string(origin), text: string(text), value: string(value), prompt: None, wrong: false, checking: false }));
}
extern "C" fn cb_ask_gone(ask: u64) {
    post(Ev::AskGone(ask));
}
extern "C" fn cb_next_id() -> u64 {
    browser::next_id()
}
/// A passkey request from a page (ADR-0028). WebKit names the views it may
/// have come from; the bridge, in its isolated world, names its origin: the
/// request belongs to the view with that origin, and to none if no view has
/// it (the page moved on, or something lied).
extern "C" fn cb_passkey(req: u64, json: *const c_char, views: *const u64, uris: *const *const c_char, n: c_uint) {
    use kalpa_browser::passkeys::{origin_of, Fail};
    let json = string(json);
    let n = if views.is_null() || uris.is_null() { 0 } else { n as usize };
    let candidates: Vec<(u64, String)> = (0..n).map(|i| unsafe { (*views.add(i), string(*uris.add(i))) }).collect();
    let claimed = serde_json::from_str::<serde_json::Value>(&json).ok().and_then(|m| m["origin"].as_str().map(String::from));
    let tab = claimed.as_ref().and_then(|o| candidates.iter().find(|(_, u)| origin_of(u).as_ref() == Some(o)).map(|(t, _)| *t));
    match (tab, claimed) {
        (Some(tab), Some(origin)) => web(tab, WebEvent::Passkey { req, origin, json }),
        _ => {
            let no = CString::new(Fail::new("SecurityError", "This request didn't come from the page on screen.").json()).unwrap_or_default();
            unsafe { ffi::kalpa_passkey_reply(req, no.as_ptr()) };
        }
    }
}

// ------------------------------------------------------------------ Slint

struct SlintPlatform {
    start: Instant,
}

impl Platform for SlintPlatform {
    /// Every component gets a window of its own; the engine picks it up.
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
        let w = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
        NEW_ADAPTER.with(|n| *n.borrow_mut() = Some(w.clone()));
        Ok(w)
    }
    fn duration_since_start(&self) -> Duration {
        self.start.elapsed()
    }
    fn set_clipboard_text(&self, text: &str, clipboard: Clipboard) {
        if clipboard == Clipboard::DefaultClipboard {
            CLIPBOARD.with(|c| *c.borrow_mut() = Some(text.to_string()));
            post(Ev::Copied { text: text.to_string(), to_pages: true });
        }
    }
    fn clipboard_text(&self, clipboard: Clipboard) -> Option<String> {
        if clipboard != Clipboard::DefaultClipboard {
            return None;
        }
        CLIPBOARD.with(|c| c.borrow().clone())
    }
}

/// The Slint window of the component made last.
pub(crate) fn take_adapter() -> Option<Rc<MinimalSoftwareWindow>> {
    NEW_ADAPTER.with(|n| n.borrow_mut().take())
}

// ------------------------------------------------------------------ one browser

/// Where the running browser listens for later starts.
fn socket_path() -> std::path::PathBuf {
    let dir = std::env::var_os("XDG_RUNTIME_DIR").map(std::path::PathBuf::from).unwrap_or_else(std::env::temp_dir);
    let mut name = std::ffi::OsString::from("kalpa-browser");
    if let Some(p) = std::env::var_os("KALPA_BROWSER_PROFILE") {
        // A separate profile is a separate browser.
        let h = p.to_string_lossy().bytes().fold(5381u32, |h, b| h.wrapping_mul(33) ^ b as u32);
        name.push(format!("-{h:08x}"));
    }
    name.push(".sock");
    dir.join(name)
}

/// Hands the arguments to a browser already running; true if there is one.
fn hand_over(args: &[String]) -> bool {
    let Ok(mut s) = UnixStream::connect(socket_path()) else { return false };
    let msg = args.join("\n") + "\n\n";
    s.write_all(msg.as_bytes()).is_ok()
}

thread_local! {
    static LISTENER: RefCell<Option<UnixListener>> = const { RefCell::new(None) };
}

fn listen() {
    let path = socket_path();
    let _ = std::fs::remove_file(&path);
    let Ok(l) = UnixListener::bind(&path) else { return };
    let _ = l.set_nonblocking(true);
    let fd = l.as_raw_fd();
    LISTENER.with(|s| *s.borrow_mut() = Some(l));
    unsafe { ffi::kalpa_loop_watch_fd(fd, on_listener, std::ptr::null_mut()) };
}

extern "C" fn on_listener(_: *mut c_void) {
    let conns: Vec<UnixStream> = LISTENER.with(|s| {
        let s = s.borrow();
        let Some(l) = s.as_ref() else { return Vec::new() };
        std::iter::from_fn(|| l.accept().ok().map(|(c, _)| c)).collect()
    });
    for c in conns {
        let _ = c.set_nonblocking(false);
        let _ = c.set_read_timeout(Some(Duration::from_millis(500)));
        let mut text = String::new();
        let _ = (&c).take(64 * 1024).read_to_string(&mut text);
        let args: Vec<String> = text.lines().filter(|l| !l.is_empty()).map(str::to_string).collect();
        post(Ev::Remote(args));
    }
}

// ------------------------------------------------------------------ main

const HELP: &str = "Usage: kalpa-browser [--new-window] [--private] [ADDRESS...]

Kalpa's web browser. Addresses open in tabs of the window last used; with
no address, a new tab. If the browser is running already, it does this.

  --new-window   in a new window
  --private      in a new private window (keeps no history or cookies)

KALPA_BROWSER_SOFTWARE=1 draws pages on the CPU even when a GPU could.
KALPA_BROWSER_PROFILE=DIR uses another profile (a separate browser).";

pub fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    // The browser checking a password for a passkey (pam.rs).
    if args.first().map(String::as_str) == Some("--check-password") {
        std::process::exit(pam::check_from_stdin());
    }
    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!("{HELP}");
        return;
    }
    if args.iter().any(|a| a == "--version") {
        println!("kalpa-browser {}", browser::VERSION);
        return;
    }
    // Addresses as the browser would take them from the address field.
    let args: Vec<String> =
        args.into_iter().map(|a| if a.starts_with("--") { a } else { kalpa_browser::resolve(&a).unwrap_or(a) }).collect();
    if hand_over(&args) {
        return;
    }
    if let Err(e) = run(args) {
        eprintln!("kalpa-browser: {e}");
        std::process::exit(1);
    }
}

fn run(args: Vec<String>) -> Result<(), Box<dyn std::error::Error>> {
    let profile = Profile::open(profile::dir());
    let data = CString::new(profile.dir.join("webkit").to_string_lossy().as_bytes())?;
    let cache_base = std::env::var_os("XDG_CACHE_HOME")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".cache"));
    let cache = CString::new(cache_base.join("kalpa-browser").to_string_lossy().as_bytes())?;
    let downloads = CString::new(profile::downloads_dir().to_string_lossy().as_bytes())?;
    let callbacks = ffi::Callbacks {
        buffer: cb_buffer,
        buffers_changed: cb_buffers_changed,
        cursor: cb_cursor,
        title: cb_title,
        uri: cb_uri,
        progress: cb_progress,
        history: cb_history,
        open_tab: cb_open_tab,
        created: cb_created,
        crashed: cb_crashed,
        close: cb_close,
        finished: cb_finished,
        failed: cb_failed,
        find_result: cb_find_result,
        message: cb_message,
        scheme: cb_scheme,
        download_started: cb_download_started,
        download_progress: cb_download_progress,
        download_finished: cb_download_finished,
        icon: cb_icon,
        fullscreen: cb_fullscreen,
        context_menu: cb_context_menu,
        copied: cb_copied,
        ask: cb_ask,
        ask_gone: cb_ask_gone,
        next_id: cb_next_id,
        passkey: cb_passkey,
    };
    {
        use kalpa_browser::passkeys;
        let c = |s: &str| CString::new(s).unwrap_or_default();
        let (page, bridge, world, handler) = (c(passkeys::PAGE_JS), c(passkeys::BRIDGE_JS), c(passkeys::WORLD), c(passkeys::HANDLER));
        unsafe { ffi::kalpa_set_passkey_scripts(page.as_ptr(), bridge.as_ptr(), world.as_ptr(), handler.as_ptr()) };
    }
    let mut err: *const c_char = std::ptr::null();
    if unsafe { ffi::kalpa_wpe_init(&callbacks, data.as_ptr(), cache.as_ptr(), downloads.as_ptr(), &mut err) } != 0 {
        return Err(string(err).into());
    }

    slint::platform::set_platform(Box::new(SlintPlatform { start: Instant::now() })).map_err(|e| format!("slint platform: {e:?}"))?;

    let conn = Connection::connect_to_env().map_err(|e| format!("Wayland: {e} (is WAYLAND_DISPLAY set?)"))?;
    let (globals, queue) = registry_queue_init::<WpeEngine>(&conn)?;
    let qh = queue.handle();
    let engine = WpeEngine::new(&conn, &globals, &qh)?;
    let mut b = Browser::new(engine, profile);

    let session = b.profile.load_session();
    let restore = b.profile.settings.startup == "restore" && !session.windows.is_empty();
    let urls: Vec<String> = args.iter().filter(|a| !a.starts_with("--")).cloned().collect();
    let private = args.iter().any(|a| a == "--private");
    if restore && !private {
        for w in &session.windows {
            new_window(&mut b, false, Some(w));
        }
        if let Some(id) = b.windows.last().map(|w| w.id) {
            for u in &urls {
                b.add_tab(id, Some(u), false);
            }
        }
    } else if let Some((first, rest)) = urls.split_first() {
        let id = new_window(&mut b, private, None);
        b.ui_event(id, UiEvent::Navigate(first.clone()));
        for u in rest {
            b.add_tab(id, Some(u), false);
        }
    } else {
        new_window(&mut b, private, None);
    }
    conn.flush()?;

    let fd = conn.backend().poll_fd().as_raw_fd();
    APP.with(|a| *a.borrow_mut() = Some(App { queue, browser: b }));
    listen();
    unsafe {
        ffi::kalpa_loop_watch_fd(fd, on_wayland, std::ptr::null_mut());
        ffi::kalpa_loop_timeout(2000, on_tick, std::ptr::null_mut());
    }
    wake();
    unsafe { ffi::kalpa_loop_run() };
    APP.with(|a| {
        if let Some(mut app) = a.borrow_mut().take() {
            app.browser.finish();
        }
    });
    let _ = std::fs::remove_file(socket_path());
    Ok(())
}
