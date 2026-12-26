//! Kalpa Browser on the Mac (ADR-0025): the same browser (kalpa_browser::browser)
//! and toolbar (ChromeBar), with the Mac's own WebKit (WKWebView) for pages.
//!
//! The toolbar is a Slint window (winit), drawn by Skia on the GPU: the
//! software renderer redrew the whole window on the CPU for every frame
//! (ADR-0033); KALPA_BROWSER_RENDERER=software brings it back. Each window's
//! pages are WKWebViews in a container view laid over the window's content
//! under the toolbar. Everything WebKit and AppKit report goes through one
//! queue (`post`), so the browser is never re-entered while it is working.

mod debug;
mod delegate;
mod engine;
mod icon;
mod lights;
mod menu;
mod more;
mod passkeys;
mod phone;
mod site_info;

use kalpa_browser::browser::{Action, Browser, DownloadEvent, Pressure, TabId, UiEvent, WebEvent, WinId};
use kalpa_browser::profile::{self, Profile, SavedWindow};
use kalpa_browser::ChromeBar;
use engine::MacEngine;
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2_web_kit::{WKContentRuleList, WKURLSchemeTask, WKWebView};
use slint::ComponentHandle;
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::time::{Duration, Instant};

pub(crate) enum Ev {
    Ui(WinId, UiEvent),
    Action(Action),
    Web(TabId, WebEvent),
    Download(DownloadEvent),
    /// A page opened a window: its view, made by WebKit's request.
    Adopt { opener: TabId, id: TabId, view: Retained<WKWebView> },
    Scheme(Retained<WKWebView>, Retained<ProtocolObject<dyn WKURLSchemeTask>>),
    RuleList(Retained<WKContentRuleList>),
    /// WebKit couldn't compile the rule list with this name.
    RuleListFailed(String),
    CloseWindow(WinId),
    /// A link from another app.
    OpenUrl(String),
    /// The user answered a passkey prompt (passkeys.rs).
    PasskeyAnswer(u64, kalpa_browser::passkeys::Answer),
    /// The phone's reply to a passkey request, or why there is none
    /// (phone.rs).
    PasskeyPhone(u64, Result<Vec<u8>, kalpa_browser::passkeys::Fail>),
    /// The ⋮ menu's answer (more.rs).
    Menu(more::MenuEv),
    Tick,
}

struct App {
    browser: RefCell<Option<Browser<MacEngine>>>,
    queue: RefCell<VecDeque<Ev>>,
    busy: Cell<bool>,
    /// Work that runs its own event loop (a pop-up menu): after the queue.
    later: RefCell<Vec<Box<dyn FnOnce()>>>,
}

thread_local! {
    static APP: App = App {
        browser: RefCell::new(None),
        queue: RefCell::new(VecDeque::new()),
        busy: Cell::new(false),
        later: RefCell::new(Vec::new()),
    };
}

/// Hands an event to the browser, now or once it has finished what it is
/// doing.
pub(crate) fn post(e: Ev) {
    if !matches!(e, Ev::Tick) {
        wake();
    }
    APP.with(|a| a.queue.borrow_mut().push_back(e));
    drain();
}

// How often the pages are looked at (Ev::Tick): often while something is
// happening, seldom when nothing is, so an idle browser lets the Mac sleep
// its CPU.
const FAST: Duration = Duration::from_millis(60);
const IDLE: Duration = Duration::from_millis(250);
const AWAY: Duration = Duration::from_secs(1);
/// After anything happens, the pages are looked at often for this long.
const AWAKE_FOR: Duration = Duration::from_millis(1500);

thread_local! {
    static TICK: slint::Timer = slint::Timer::default();
    static WOKEN: Cell<Option<Instant>> = const { Cell::new(None) };
    static TICKS: Cell<u64> = const { Cell::new(0) };
}

/// For testing (debug.rs): ticks so far, and the time between them now.
pub(crate) fn tick_stats() -> (u64, u128) {
    (TICKS.with(|t| t.get()), TICK.with(|t| t.interval().as_millis()))
}

/// Something happened (the user, a page, AppKit): look at the pages often
/// for a while.
pub(crate) fn wake() {
    WOKEN.with(|w| w.set(Some(Instant::now())));
    pace(FAST);
}

fn pace(every: Duration) {
    TICK.with(|t| {
        if t.running() && t.interval() != every {
            t.set_interval(every);
        }
    });
}

thread_local! {
    /// The memory pressure last acted on, and when.
    static PRESSURE: Cell<(Pressure, Option<Instant>)> = const { Cell::new((Pressure::Normal, None)) };
}

/// When the Mac gets short of memory, unload tabs that aren't being looked
/// at: at once when it gets worse, then once in a while as more tabs go
/// unused.
fn watch_memory(b: &mut Browser<MacEngine>) {
    let now = engine::memory_pressure();
    let (last, at) = PRESSURE.with(|p| p.get());
    let again = at.is_none_or(|t| t.elapsed() > Duration::from_secs(30));
    if now > Pressure::Normal && (now > last || again) {
        let n = b.memory_pressure(now);
        if n > 0 {
            eprintln!("kalpa-browser: memory {now:?}: unloaded {n} tab(s)");
            b.sync_all();
        }
        PRESSURE.with(|p| p.set((now, Some(Instant::now()))));
    } else if now == Pressure::Normal && last != Pressure::Normal {
        PRESSURE.with(|p| p.set((now, None)));
    }
}

/// After a tick: how soon the next one.
fn next_pace(b: &Browser<MacEngine>) -> Duration {
    let recent = WOKEN.with(|w| w.get().is_some_and(|t| t.elapsed() < AWAKE_FOR));
    if recent || b.engine.busy() {
        FAST
    } else if b.engine.app_active() {
        IDLE
    } else {
        AWAY
    }
}

/// Runs `f` once the queue is empty, outside the browser.
pub(crate) fn later(f: impl FnOnce() + 'static) {
    APP.with(|a| a.later.borrow_mut().push(Box::new(f)));
}

fn drain() {
    APP.with(|a| {
        if a.busy.replace(true) {
            return;
        }
        loop {
            let next = a.queue.borrow_mut().pop_front();
            let Some(e) = next else { break };
            if let Some(b) = a.browser.borrow_mut().as_mut() {
                handle(b, e);
            }
        }
        a.busy.set(false);
    });
    let jobs: Vec<_> = APP.with(|a| a.later.borrow_mut().drain(..).collect());
    for j in jobs {
        j();
    }
}

fn handle(b: &mut Browser<MacEngine>, e: Ev) {
    match e {
        Ev::Ui(win, ui) => b.ui_event(win, ui),
        Ev::Action(a) => {
            let win = b.engine.key_window().unwrap_or(b.focused);
            act_in(b, win, a);
        }
        Ev::Menu(m) => more::handle(b, m),
        Ev::Web(tab, w) => b.web_event(tab, w),
        Ev::Download(d) => b.download_event(d),
        Ev::Adopt { opener, id, view } => {
            b.engine.track(id, &view);
            b.adopt_tab(opener, id, view);
        }
        Ev::Scheme(view, task) => {
            let url = engine::task_url(&task);
            let html = b.internal_page(&url);
            b.engine.answer(&view, &task, &url, &html);
        }
        Ev::RuleList(list) => b.engine.rules_ready(list),
        Ev::RuleListFailed(id) => b.engine.rules_failed(id),
        Ev::PasskeyAnswer(req, a) => b.passkey_answer(req, a),
        Ev::PasskeyPhone(req, r) => b.passkey_phone_done(req, r),
        Ev::CloseWindow(win) => b.close_window(win),
        Ev::OpenUrl(url) => {
            let win = b.engine.key_window().unwrap_or(b.focused);
            if b.win(win).is_some() {
                b.add_tab(win, Some(&url), false);
            } else if let Some(w) = b.windows.first().map(|w| w.id) {
                b.add_tab(w, Some(&url), false);
            } else {
                let id = new_window(b, false, None);
                b.ui_event(id, UiEvent::Navigate(url));
            }
        }
        Ev::Tick => {
            TICKS.with(|t| t.set(t.get() + 1));
            for (tab, w) in b.engine.poll() {
                b.web_event(tab, w);
            }
            for d in b.engine.poll_downloads() {
                b.download_event(d);
            }
            b.engine.attach_pending();
            more::tick(b.engine.app_active());
            debug::poll(b);
            b.tick();
            watch_memory(b);
            pace(next_pace(b));
        }
    }
}

/// Runs action `a` in window `win`.
pub(crate) fn act_in(b: &mut Browser<MacEngine>, win: WinId, a: Action) {
    match a {
        Action::NewWindow | Action::NewPrivateWindow => {
            new_window(b, a == Action::NewPrivateWindow, None);
        }
        _ => b.action(win, a),
    }
}

/// A browser window, with a New Tab page or the tabs of a saved one.
fn new_window(b: &mut Browser<MacEngine>, private: bool, saved: Option<&SavedWindow>) -> WinId {
    let ui = ChromeBar::new().expect("making the browser window");
    ui.set_left_inset(78.0);
    ui.window().set_size(slint::LogicalSize::new(1280.0, 820.0));
    let id = b.open_window(ui.clone_strong(), private);
    kalpa_browser::browser::wire(&ui, id, |w, e| post(Ev::Ui(w, e)));
    let weak = ui.as_weak();
    ui.on_drag_window(move || {
        if let Some(ui) = weak.upgrade() {
            engine::drag_window(&ui);
        }
    });
    ui.on_zoom_window(move || later(move || post_zoom(id)));
    ui.window().on_close_requested(move || {
        post(Ev::CloseWindow(id));
        slint::CloseRequestResponse::KeepWindowShown
    });
    match saved {
        Some(s) => b.restore(id, s),
        None => {
            b.add_tab(id, None, false);
        }
    }
    id
}

fn post_zoom(win: WinId) {
    APP.with(|a| {
        if let Ok(b) = a.browser.try_borrow() {
            if let Some(b) = b.as_ref() {
                b.engine.zoom_window(win);
            }
        }
    });
}

thread_local! {
    /// Links that came before the first window.
    static EARLY: RefCell<Option<Vec<String>>> = const { RefCell::new(Some(Vec::new())) };
}

pub(crate) fn open_url(url: String) {
    let early = EARLY.with(|e| e.borrow_mut().as_mut().map(|v| v.push(url.clone())).is_some());
    if !early {
        post(Ev::OpenUrl(url));
    }
}

/// Runs an action from the menu bar.
pub(crate) fn act(a: Action) {
    post(Ev::Action(a));
}

pub fn main() {
    // Pages, alerts and menus are AppKit's; the toolbar is winit's window,
    // drawn on the GPU.
    let renderer = std::env::var("KALPA_BROWSER_RENDERER").unwrap_or_else(|_| "skia".into());
    slint::BackendSelector::new()
        .backend_name("winit".into())
        .renderer_name(renderer)
        .with_winit_window_attributes_hook(|attrs| {
            use slint::winit_030::winit::platform::macos::WindowAttributesExtMacOS;
            attrs.with_titlebar_transparent(true).with_fullsize_content_view(true).with_title_hidden(true)
        })
        .select()
        .expect("starting the window system");

    let profile = Profile::open(profile::dir());
    let engine = MacEngine::new();
    let browser = Browser::new(engine, profile);
    APP.with(|a| *a.browser.borrow_mut() = Some(browser));

    menu::listen_for_links();

    // Once the event loop runs: the menu bar, then the windows.
    slint::Timer::single_shot(Duration::from_millis(0), || {
        menu::install();
        APP.with(|a| {
            let mut guard = a.browser.borrow_mut();
            let b = guard.as_mut().unwrap();
            a.busy.set(true);
            let session = b.profile.load_session();
            let restore = b.profile.settings.startup == "restore" && !session.windows.is_empty();
            let links = EARLY.with(|e| e.borrow_mut().take()).unwrap_or_default();
            if restore {
                for w in &session.windows {
                    new_window(b, false, Some(w));
                }
                if let Some(id) = b.windows.last().map(|w| w.id) {
                    for l in &links {
                        b.add_tab(id, Some(l), false);
                    }
                }
            } else if let Some((first, rest)) = links.split_first() {
                let id = new_window(b, false, None);
                b.ui_event(id, UiEvent::Navigate(first.clone()));
                for l in rest {
                    b.add_tab(id, Some(l), false);
                }
            } else {
                new_window(b, false, None);
            }
            a.busy.set(false);
        });
        drain();
    });

    TICK.with(|t| t.start(slint::TimerMode::Repeated, FAST, || post(Ev::Tick)));

    slint::run_event_loop_until_quit().expect("running the browser");
    APP.with(|a| {
        if let Ok(mut b) = a.browser.try_borrow_mut() {
            if let Some(b) = b.as_mut() {
                b.finish();
            }
        }
    });
}
