//! The browser itself, apart from any one WebKit: windows and their tabs,
//! what the toolbar shows, navigation, history, bookmarks, find, zoom,
//! downloads, address suggestions, the saved session, and what the
//! browser's own pages ask for. A platform (mac/ now, linux.rs next)
//! implements `Engine` for its WebKit and feeds events in.

use crate::{
    blocklist, hybrid,
    omni::{self, Kind},
    pages,
    passkeys::{self, Answer, Fail, Op, Prompt, PromptKind, Verify},
    profile::{self, Download, History, Profile, SavedTab, SavedWindow, Session},
    BarBookmark, ChromeBar, ChromeTab, MenuEntry, Suggestion as UiSuggestion,
};
use slint::{Color, Model, ModelRc, SharedString, VecModel};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

pub type TabId = u64;
pub type WinId = u64;

/// How short of memory the system is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Pressure {
    Normal,
    Warn,
    Critical,
}

/// Memory saver: a tab hidden this long is unloaded...
pub const SAVER_AFTER: Duration = Duration::from_secs(30 * 60);
/// ...or this long, when the system is getting short of memory.
pub const WARN_AFTER: Duration = Duration::from_secs(5 * 60);
/// How often tabs are looked at for memory saver.
const SWEEP_EVERY: Duration = Duration::from_secs(60);

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

/// A fresh id for a window or a tab, including tabs a platform makes for a
/// page that opens a window.
pub fn next_id() -> u64 {
    NEXT_ID.fetch_add(1, Ordering::Relaxed) + 1
}

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
const ZOOMS: [f64; 13] = [0.5, 0.67, 0.75, 0.8, 0.9, 1.0, 1.1, 1.25, 1.5, 1.75, 2.0, 2.5, 3.0];

/// What a platform's WebKit does for the browser.
pub trait Engine {
    type View;
    /// A new page view for a tab of window `win`; `private` keeps nothing.
    fn create_view(&mut self, win: WinId, tab: TabId, private: bool) -> Self::View;
    fn close_view(&mut self, v: Self::View);
    /// Shows `v` as the window's page (under the toolbar), hiding the others.
    fn show_view(&mut self, win: WinId, v: &Self::View);
    fn load(&mut self, v: &Self::View, url: &str);
    fn load_html(&mut self, v: &Self::View, html: &str, base_url: &str);
    fn back(&mut self, v: &Self::View);
    fn forward(&mut self, v: &Self::View);
    fn reload(&mut self, v: &Self::View, bypass_cache: bool);
    fn stop(&mut self, v: &Self::View);
    fn set_zoom(&mut self, v: &Self::View, zoom: f64);
    fn find(&mut self, v: &Self::View, text: &str, backwards: bool);
    fn find_clear(&mut self, v: &Self::View);
    fn eval(&mut self, v: &Self::View, js: &str);
    fn focus_page(&mut self, win: WinId, v: &Self::View);
    fn focus_toolbar(&mut self, win: WinId);
    /// The toolbar's height changed: move the page.
    fn layout(&mut self, win: WinId);
    /// What pages are to block (blocklist::rules); None, nothing. May take
    /// a moment: blocking_pending until it's in place.
    fn set_blocking(&mut self, rules: Option<&blocklist::Rules>);
    /// New rules given to set_blocking aren't in place yet.
    fn blocking_pending(&self) -> bool {
        false
    }
    /// Fetch the page's icon (answer with WebEvent::Icon); none by default.
    fn fetch_icon(&mut self, _tab: TabId, _v: &Self::View) {}
    /// "history" is the browser's; "cookies" and "cache" are WebKit's.
    fn clear_data(&mut self, what: &[String]);
    /// Removes the cookies and everything else sites keep (storage, caches)
    /// for `domain` (a registrable domain: "google.com") and its hosts;
    /// then, once it's gone, reloads `reload`.
    fn clear_site_data(&mut self, domain: &str, reload: Option<&Self::View>);
    /// The site-info pop-up, under the lock in `ui`'s address field
    /// (lock-x, lock-y, lock-width, lock-height); its buttons come back as
    /// UiEvent::SiteAction.
    fn show_site_info(&mut self, win: WinId, ui: &ChromeBar, info: &SiteInfo);
    fn open_file(&mut self, path: &str);
    fn reveal_file(&mut self, path: &str);
    fn cancel_download(&mut self, id: u64);
    fn show_suggestions(&mut self, win: WinId, ui: &ChromeBar, items: &[UiSuggestion], current: i32);
    fn hide_suggestions(&mut self, win: WinId);
    fn show_menu(&mut self, win: WinId, ui: &ChromeBar);
    /// The window's title: the active page's, as the toolbar shows it. On
    /// the Mac the toolbar's window is the native window and titles itself.
    fn set_title(&mut self, _win: WinId, _title: &str) {}
    /// A page's passkey request needs the user (ADR-0028): show `p` over
    /// the page of `v` (when its tab is showing) and answer with
    /// Browser::passkey_answer(req, ..), having verified the user first if
    /// `p.verify`.
    fn passkey_prompt(&mut self, win: WinId, v: &Self::View, req: u64, p: &Prompt);
    /// The prompt for `req` is no longer wanted (its page went away).
    fn passkey_dismiss(&mut self, req: u64);
    /// The page's answer to passkey request `req` (JSON, for the bridge).
    fn passkey_reply(&mut self, req: u64, json: &str);
    /// Whether the user can be verified here (an account password, Touch ID).
    fn can_verify_user(&mut self) -> bool;
    /// Whether a passkey on the user's phone can be used here (hybrid.rs:
    /// Bluetooth, and a relay over the internet).
    fn can_use_phone(&mut self) -> bool {
        false
    }
    /// The user chose their phone for passkey request `req`: show
    /// `phone.qr` over the page of `v`, find the phone's Bluetooth advert
    /// (Phone::find), run the exchange through its tunnel (Phone::run), and
    /// answer with Browser::passkey_phone_done(req, ..). passkey_dismiss
    /// stops it all.
    fn passkey_phone(&mut self, _win: WinId, _v: &Self::View, _req: u64, _p: &Prompt, _phone: hybrid::Phone) {}
    /// Puts a fresh view, which loads nothing yet, in `v`'s place for tab
    /// `tab` and closes the old one: its page and the memory it holds go.
    /// Keeps what `revive` needs to bring the page back (its history and
    /// where it was scrolled). False if the engine can't; the tab keeps its
    /// page.
    fn replace_view(&mut self, _win: WinId, _tab: TabId, _v: &mut Self::View, _private: bool) -> bool {
        false
    }
    /// Brings back in `v` the page `replace_view` kept for `tab`; false if
    /// there is none (the browser loads the tab's address).
    fn revive(&mut self, _tab: TabId, _v: &Self::View) -> bool {
        false
    }
    /// Whether the page is doing something its user would miss if it were
    /// unloaded: playing sound, or using the camera or microphone.
    fn in_use(&mut self, _v: &Self::View) -> bool {
        false
    }
    /// A new native window holding `ui`.
    fn create_window(&mut self, win: WinId, ui: &ChromeBar, private: bool);
    fn close_window(&mut self, win: WinId);
    fn quit(&mut self);
}

/// From a page's WebKit to the browser.
#[derive(Debug, Clone)]
pub enum WebEvent {
    Title(String),
    Url(String),
    Progress(f64),
    Loading(bool),
    Nav { back: bool, forward: bool },
    Finished,
    Failed { url: String, message: String },
    Crashed,
    /// Open `url` in a new tab (a link to a new window, or Cmd/Ctrl-click).
    OpenTab { url: String, background: bool },
    CloseRequest,
    /// From a kalpa:// page: JSON.
    Message(String),
    FindResult { found: bool, count: Option<u32> },
    /// The site's icon, decoded (straight RGBA).
    Icon { width: u32, height: u32, rgba: Vec<u8> },
    /// A passkey request from the page's top frame (ADR-0028), whose
    /// `origin` the platform has checked: answer with Engine::passkey_reply.
    Passkey { req: u64, origin: String, json: String },
}

#[derive(Debug, Clone)]
pub enum DownloadEvent {
    Started { id: u64, url: String, path: String, size: u64 },
    Progress { id: u64, received: u64, size: u64 },
    Finished { id: u64, ok: bool, cancelled: bool },
}

/// From the toolbar.
#[derive(Debug, Clone)]
pub enum UiEvent {
    Back,
    Forward,
    Reload,
    Stop,
    Home,
    Navigate(String),
    Typed(String),
    PickSuggestion(i32),
    SuggestionMoved(i32),
    Escape,
    SelectTab(i32),
    CloseTab(i32),
    NewTab,
    ToggleBookmark,
    ResetZoom,
    OpenDownloads,
    OpenMenu,
    OpenBookmark(i32),
    Find(String),
    FindNext(bool),
    FindClose,
    InfoAction(i32),
    BarChanged,
    AddressFocus(bool),
    /// The lock (or "Not secure") in the address field was clicked.
    SiteInfo,
    /// Chosen in the site-info pop-up.
    SiteAction(SiteAction),
}

/// What the site-info pop-up (the lock in the address field) says about
/// the page's site.
#[derive(Debug, Clone, PartialEq)]
pub struct SiteInfo {
    /// As the page's address has it (with a port, if any).
    pub host: String,
    /// https; else plain http, which anyone on the way can read.
    pub secure: bool,
    /// Passkeys saved for the site (or a domain it is under).
    pub passkeys: usize,
    /// Trackers and ads are blocked on the site; false, the user turned
    /// that off for it; None, nothing is blocked anywhere.
    pub blocking: Option<bool>,
    /// The switch's words: what is blocked.
    pub blocks: &'static str,
}

impl SiteInfo {
    /// The pop-up's status line and what it means.
    pub fn words(&self) -> (&'static str, &'static str) {
        if self.secure {
            ("Connection is secure", "What you send to this site, like passwords or card numbers, stays private on its way there.")
        } else {
            ("Connection isn't secure", "Don't enter passwords, card numbers or anything private here: others on your network could see or change it.")
        }
    }

    pub fn passkey_words(&self) -> Option<String> {
        match self.passkeys {
            0 => None,
            1 => Some("1 passkey saved in Kalpa Browser for this site".into()),
            n => Some(format!("{n} passkeys saved in Kalpa Browser for this site")),
        }
    }
}

/// The site-info pop-up's buttons.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SiteAction {
    /// The site's cookies and other data (its whole registrable domain).
    ClearData,
    Settings,
    /// Blocking on this site, on or off; the page reloads.
    ToggleBlocking,
}

/// From the menu bar or keyboard.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Action {
    NewTab,
    NewWindow,
    NewPrivateWindow,
    CloseTab,
    CloseWindow,
    ReopenClosedTab,
    FocusAddress,
    Reload,
    ForceReload,
    Stop,
    Back,
    Forward,
    Home,
    ZoomIn,
    ZoomOut,
    ZoomReset,
    Find,
    FindNext,
    FindPrevious,
    ToggleBookmarksBar,
    BookmarkPage,
    ShowHistory,
    ShowBookmarks,
    ShowDownloads,
    ShowSettings,
    NextTab,
    PreviousTab,
    /// 0-based; 8 is the last tab, as in other browsers.
    Tab(usize),
    Quit,
}

pub struct Tab<V> {
    pub id: TabId,
    pub view: V,
    pub title: String,
    pub url: String,
    pub loading: bool,
    pub progress: f64,
    pub can_back: bool,
    pub can_forward: bool,
    pub zoom: f64,
    pub crashed: bool,
    /// What was typed in the address field and not yet sent.
    pub typed: Option<String>,
    /// A restored tab loads its page when first shown.
    pub pending: Option<String>,
    pub find_status: String,
    /// Its page was unloaded to free memory (it comes back when shown).
    pub discarded: bool,
    /// Since when the tab hasn't been its window's active tab; None while
    /// it is.
    pub hidden_since: Option<Instant>,
}

impl<V> Tab<V> {
    pub fn display_title(&self) -> String {
        if !self.title.is_empty() {
            return self.title.clone();
        }
        if let Some(t) = pages::title_of(&self.url) {
            return t.into();
        }
        let u = self.pending.as_deref().unwrap_or(&self.url);
        if u.is_empty() {
            return "New Tab".into();
        }
        omni::bare(u).to_string()
    }

    fn current_url(&self) -> &str {
        self.pending.as_deref().unwrap_or(&self.url)
    }
}

pub struct Info {
    pub text: String,
    pub actions: Vec<String>,
    pub id: u64,
}

pub struct Window<V> {
    pub id: WinId,
    pub ui: ChromeBar,
    pub tabs: Vec<Tab<V>>,
    pub active: usize,
    pub private: bool,
    pub info: Option<Info>,
    suggestions: Vec<omni::Suggestion>,
    suggesting: bool,
    // The toolbar's lists, kept for the window's life: a new model, or a
    // reset one, makes Slint build every row's widgets again.
    tab_model: std::rc::Rc<VecModel<ChromeTab>>,
    bookmark_model: std::rc::Rc<VecModel<BarBookmark>>,
    info_model: std::rc::Rc<VecModel<SharedString>>,
}

/// Puts `items` in `model`, changing only the rows that differ, so the
/// widgets of the rest stay as they are.
pub fn update_model<T: Clone + PartialEq + 'static>(model: &VecModel<T>, items: Vec<T>) {
    let len = items.len();
    for (i, item) in items.into_iter().enumerate() {
        match model.row_data(i) {
            Some(old) if old == item => {}
            Some(_) => model.set_row_data(i, item),
            None => model.push(item),
        }
    }
    while model.row_count() > len {
        model.remove(model.row_count() - 1);
    }
}

/// Where the shortcuts in the browser's menus are written for.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Keys {
    Mac,
    Kalpa,
}

/// A row of a menu drawn by the browser (MenuWindow).
pub fn menu_item(icon: &str, label: &str, shortcut: &str) -> MenuEntry {
    MenuEntry {
        label: label.into(),
        shortcut: shortcut.into(),
        icon: icon.into(),
        enabled: true,
        separator: false,
        zoom: false,
    }
}

/// A line between groups of rows.
pub fn menu_separator() -> MenuEntry {
    MenuEntry { enabled: false, separator: true, ..menu_item("", "", "") }
}

/// The browser's menu, under the ⋮ button: its rows, and what each does.
/// The zoom row's buttons work in place (MenuWindow's zoom and
/// toggle-full-screen); its label is `zoom`, the page's zoom ("100%" at
/// actual size).
pub fn more_menu(keys: Keys, bookmarks_bar: bool, zoom: &str) -> Vec<(MenuEntry, Option<Action>)> {
    let mac = keys == Keys::Mac;
    let k = |m: &'static str, l: &'static str| if mac { m } else { l };
    let row = |icon, label, shortcut, act| (menu_item(icon, label, shortcut), Some(act));
    let sep = || (menu_separator(), None);
    let bar = if bookmarks_bar { "Hide Bookmarks Bar" } else { "Show Bookmarks Bar" };
    let zoom = if zoom.is_empty() { "100%" } else { zoom };
    vec![
        row("tab", "New Tab", k("⌘T", "Ctrl+T"), Action::NewTab),
        row("window", "New Window", k("⌘N", "Ctrl+N"), Action::NewWindow),
        row("private", "New Private Window", k("⇧⌘N", "Ctrl+Shift+N"), Action::NewPrivateWindow),
        sep(),
        row("history", "History", k("⌘Y", "Ctrl+H"), Action::ShowHistory),
        row("bookmarks", "Bookmarks", k("⌥⌘B", "Ctrl+Shift+O"), Action::ShowBookmarks),
        row("download", "Downloads", k("⌥⌘L", "Ctrl+J"), Action::ShowDownloads),
        row("reopen", "Reopen Closed Tab", k("⇧⌘T", "Ctrl+Shift+T"), Action::ReopenClosedTab),
        sep(),
        (MenuEntry { zoom: true, ..menu_item("", zoom, "") }, None),
        sep(),
        row("find", "Find…", k("⌘F", "Ctrl+F"), Action::Find),
        row("star", "Bookmark This Page", k("⌘D", "Ctrl+D"), Action::BookmarkPage),
        row("bar", bar, k("⇧⌘B", "Ctrl+Shift+B"), Action::ToggleBookmarksBar),
        sep(),
        row("settings", "Settings", k("⌘,", ""), Action::ShowSettings),
        row("quit", "Quit Kalpa Browser", k("⌘Q", "Ctrl+Shift+Q"), Action::Quit),
    ]
}

/// The menu's width, in logical pixels.
pub const MENU_WIDTH: f32 = 280.0;

/// How tall MenuWindow draws `items`, in logical pixels: its padding,
/// border and rows.
pub fn menu_height<'a>(items: impl IntoIterator<Item = &'a MenuEntry>) -> f32 {
    12.0 + items.into_iter().map(|e| if e.separator { 9.0 } else if e.zoom { 38.0 } else { 30.0 }).sum::<f32>()
}

/// How the address field shows `url` while it isn't being edited: the site
/// (without "www."), then the rest, which the field dims. ("", "") for
/// anything but a web address: the field shows it as it is.
pub fn display_address(url: &str) -> (&str, &str) {
    let Some(after) = url.strip_prefix("https://").or_else(|| url.strip_prefix("http://")) else { return ("", "") };
    let end = after.find(['/', '?', '#']).unwrap_or(after.len());
    let (host, rest) = after.split_at(end);
    let host = host.strip_prefix("www.").unwrap_or(host);
    if host.is_empty() {
        return ("", "");
    }
    (host, if rest == "/" { "" } else { rest })
}

/// A site's letter and colour, the same as the internal pages' avatars.
pub fn letter_tint(url: &str) -> (SharedString, Color) {
    const TINTS: [u32; 8] = [0x2F6B4F, 0x5B8EC4, 0xB9603D, 0xD99A2B, 0x6B4E8C, 0x3F8F8A, 0xC2577A, 0x5F6B73];
    if url.is_empty() || pages::is_internal(url) {
        return ("K".into(), Color::from_argb_encoded(0xFF2F6B4F));
    }
    let h = profile::host(url);
    let mut x: u32 = 0;
    for c in h.chars() {
        x = x.wrapping_mul(31).wrapping_add(c as u32);
    }
    let letter = h.chars().next().map(|c| c.to_uppercase().to_string()).unwrap_or_else(|| "?".into());
    (letter.into(), Color::from_argb_encoded(0xFF000000 | TINTS[(x % TINTS.len() as u32) as usize]))
}

pub struct Browser<E: Engine> {
    pub engine: E,
    pub profile: Profile,
    pub windows: Vec<Window<E::View>>,
    closed: Vec<SavedTab>,
    session_dirty: bool,
    history_dirty: bool,
    downloads_dirty: bool,
    downloads_seen: bool,
    last_save: Instant,
    last_sweep: Instant,
    /// The last window the user acted in.
    pub focused: WinId,
    /// Site icons by host, and hosts already looked for this session.
    icons: std::collections::HashMap<String, slint::Image>,
    icon_fetched: std::collections::HashSet<String>,
    /// Passkey requests waiting for the user, and the passkeys (read when
    /// first wanted).
    passkey_asks: Vec<PasskeyAsk>,
    passkeys: Option<passkeys::Store>,
    /// A tab to reload once the blocking rules just asked for are in place
    /// (blocking turned on or off for its site).
    reload_after_rules: Option<TabId>,
}

/// A page's passkey request on a prompt.
struct PasskeyAsk {
    req: u64,
    tab: TabId,
    request: passkeys::Request,
    prompt: Prompt,
    /// Get: the ids of the prompt's accounts' passkeys, in its order.
    matches: Vec<String>,
    /// Using the user's phone: the client data its answer carries.
    client: Option<String>,
}

impl<E: Engine> Browser<E> {
    pub fn new(engine: E, profile: Profile) -> Self {
        let mut b = Browser {
            engine,
            profile,
            windows: Vec::new(),
            closed: Vec::new(),
            session_dirty: false,
            history_dirty: false,
            downloads_dirty: false,
            downloads_seen: true,
            last_save: Instant::now(),
            last_sweep: Instant::now(),
            focused: 0,
            icons: Default::default(),
            icon_fetched: Default::default(),
            passkey_asks: Vec::new(),
            passkeys: None,
            reload_after_rules: None,
        };
        b.apply_blocking();
        b
    }

    /// Gives the engine the rules for what the settings block.
    pub fn apply_blocking(&mut self) {
        let st = &self.profile.settings;
        let rules = blocklist::rules(st.block_trackers, st.block_ads, &st.unblocked_sites);
        self.engine.set_blocking(rules.as_ref());
    }

    fn id(&mut self) -> u64 {
        next_id()
    }

    // -------------------------------------------------------------- icons

    /// The site's icon: from this session, or saved by an earlier one.
    fn icon(&mut self, url: &str) -> slint::Image {
        if !(url.starts_with("http://") || url.starts_with("https://")) {
            return slint::Image::default();
        }
        let host = profile::host(url).to_string();
        if let Some(i) = self.icons.get(&host) {
            return i.clone();
        }
        let img = load_icon(&self.profile.dir.join("icons").join(icon_file(&host))).unwrap_or_default();
        self.icons.insert(host, img.clone());
        img
    }

    fn set_icon(&mut self, url: &str, width: u32, height: u32, rgba: &[u8]) {
        if width == 0 || height == 0 || rgba.len() != (width * height * 4) as usize {
            return;
        }
        let host = profile::host(url).to_string();
        let buf = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(rgba, width, height);
        self.icons.insert(host.clone(), slint::Image::from_rgba8(buf));
        let mut data = Vec::with_capacity(8 + rgba.len());
        data.extend_from_slice(&width.to_le_bytes());
        data.extend_from_slice(&height.to_le_bytes());
        data.extend_from_slice(rgba);
        profile::write_file(&self.profile.dir.join("icons").join(icon_file(&host)), data);
    }

    // ------------------------------------------------------------ windows

    pub fn win(&self, id: WinId) -> Option<&Window<E::View>> {
        self.windows.iter().find(|w| w.id == id)
    }

    fn win_index(&self, id: WinId) -> Option<usize> {
        self.windows.iter().position(|w| w.id == id)
    }

    /// Where a tab is: (window index, tab index).
    fn find_tab(&self, tab: TabId) -> Option<(usize, usize)> {
        self.windows.iter().enumerate().find_map(|(wi, w)| w.tabs.iter().position(|t| t.id == tab).map(|ti| (wi, ti)))
    }

    /// Opens a window. `ui` is made by the platform, which wires its
    /// callbacks to `ui_event` with the returned id.
    pub fn open_window(&mut self, ui: ChromeBar, private: bool) -> WinId {
        let id = self.id();
        let tab_model = std::rc::Rc::new(VecModel::<ChromeTab>::default());
        let bookmark_model = std::rc::Rc::new(VecModel::<BarBookmark>::default());
        let info_model = std::rc::Rc::new(VecModel::<SharedString>::default());
        ui.set_tabs(ModelRc::from(tab_model.clone()));
        ui.set_bookmarks(ModelRc::from(bookmark_model.clone()));
        ui.set_info_actions(ModelRc::from(info_model.clone()));
        ui.set_private(private);
        self.engine.create_window(id, &ui, private);
        self.windows.push(Window { id, ui, tabs: Vec::new(), active: 0, private, info: None, suggestions: Vec::new(), suggesting: false, tab_model, bookmark_model, info_model });
        self.focused = id;
        id
    }

    /// The window's tabs from a saved session, the active one loaded.
    pub fn restore(&mut self, win: WinId, saved: &SavedWindow) {
        for t in &saved.tabs {
            let id = self.insert_tab(win, Some(&t.url), true, true);
            if let Some((wi, ti)) = self.find_tab(id) {
                self.windows[wi].tabs[ti].title = t.title.clone();
                // In order: each restored tab after the last.
                self.windows[wi].active = ti;
            }
        }
        if let Some(wi) = self.win_index(win) {
            let n = self.windows[wi].tabs.len();
            if n > 0 {
                self.select(wi, saved.active.min(n - 1));
            }
        }
    }

    pub fn close_window(&mut self, win: WinId) {
        let Some(wi) = self.win_index(win) else { return };
        let last = self.windows.iter().filter(|w| !w.private).count() == 1 && !self.windows[wi].private;
        if last {
            // Keep this window's tabs for next time.
            self.save_session();
        }
        let w = self.windows.remove(wi);
        self.engine.hide_suggestions(win);
        for t in w.tabs {
            self.end_passkey_asks(t.id, Fail::not_allowed());
            self.engine.close_view(t.view);
        }
        self.engine.close_window(win);
        if !last {
            self.session_dirty = true;
        }
        if self.windows.is_empty() {
            self.finish();
            self.engine.quit();
        }
    }

    // --------------------------------------------------------------- tabs

    /// A new tab after the active one; loads `url`, or the New Tab page.
    pub fn add_tab(&mut self, win: WinId, url: Option<&str>, background: bool) -> TabId {
        self.insert_tab(win, url, background, false)
    }

    /// `lazy`: the page loads when the tab is first shown.
    fn insert_tab(&mut self, win: WinId, url: Option<&str>, background: bool, lazy: bool) -> TabId {
        let Some(wi) = self.win_index(win) else { return 0 };
        let id = self.id();
        let private = self.windows[wi].private;
        let view = self.engine.create_view(win, id, private);
        let zoom = self.profile.settings.zoom as f64 / 100.0;
        if (zoom - 1.0).abs() > 0.001 {
            self.engine.set_zoom(&view, zoom);
        }
        let w = &mut self.windows[wi];
        let at = if w.tabs.is_empty() { 0 } else { w.active + 1 };
        let target = url.map(String::from).unwrap_or_else(|| pages::NEWTAB.into());
        w.tabs.insert(
            at,
            Tab {
                id,
                view,
                title: String::new(),
                url: String::new(),
                loading: false,
                progress: 0.0,
                can_back: false,
                can_forward: false,
                zoom,
                crashed: false,
                typed: None,
                pending: lazy.then(|| target.clone()),
                find_status: String::new(),
                discarded: false,
                hidden_since: Some(Instant::now()),
            },
        );
        if !lazy {
            self.engine.load(&w.tabs[at].view, &target);
        }
        if background {
            if at <= w.active && w.tabs.len() > 1 {
                w.active += 1;
            }
            self.sync(wi);
        } else {
            self.select(wi, at);
            if url.is_none() {
                self.focus_address(wi);
            }
        }
        self.session_dirty = true;
        id
    }

    /// A tab whose view the platform made (a page opening a new window).
    pub fn adopt_tab(&mut self, opener: TabId, id: TabId, view: E::View) {
        let Some((wi, ti)) = self.find_tab(opener) else {
            self.engine.close_view(view);
            return;
        };
        let w = &mut self.windows[wi];
        let at = ti + 1;
        w.tabs.insert(
            at,
            Tab {
                id,
                view,
                title: String::new(),
                url: String::new(),
                loading: true,
                progress: 0.0,
                can_back: false,
                can_forward: false,
                zoom: 1.0,
                crashed: false,
                typed: None,
                pending: None,
                find_status: String::new(),
                discarded: false,
                hidden_since: Some(Instant::now()),
            },
        );
        self.select(wi, at);
        self.session_dirty = true;
    }

    pub fn close_tab(&mut self, wi: usize, ti: usize) {
        let Some(w) = self.windows.get_mut(wi) else { return };
        if ti >= w.tabs.len() {
            return;
        }
        if w.tabs.len() == 1 {
            let id = w.id;
            self.close_window(id);
            return;
        }
        let t = w.tabs.remove(ti);
        let private = w.private;
        self.end_passkey_asks(t.id, Fail::not_allowed());
        if !private {
            let url = t.current_url().to_string();
            if !url.is_empty() {
                self.closed.push(SavedTab { url, title: t.title.clone() });
                if self.closed.len() > 25 {
                    self.closed.remove(0);
                }
            }
        }
        self.engine.close_view(t.view);
        let w = &mut self.windows[wi];
        let next = if ti < w.active || (ti == w.active && ti == w.tabs.len()) { w.active.saturating_sub(1) } else { w.active };
        w.active = usize::MAX; // force select to switch
        self.select(wi, next.min(self.windows[wi].tabs.len() - 1));
        self.session_dirty = true;
    }

    pub fn select(&mut self, wi: usize, ti: usize) {
        let Some(w) = self.windows.get_mut(wi) else { return };
        if ti >= w.tabs.len() {
            return;
        }
        // Keep what was being typed in the tab being left.
        if let Some(old) = w.tabs.get_mut(w.active) {
            if w.ui.get_address_focused() {
                let typed = w.ui.get_address().to_string();
                old.typed = (typed != old.current_url()).then_some(typed);
            }
            if w.active != ti {
                old.hidden_since = Some(Instant::now());
            }
        }
        w.active = ti;
        let win = w.id;
        let t = &mut w.tabs[ti];
        t.hidden_since = None;
        if let Some(url) = t.pending.take() {
            // A discarded page comes back as it was if the engine kept it;
            // otherwise (or a restored tab) its address loads.
            let revived = std::mem::take(&mut t.discarded) && self.engine.revive(t.id, &t.view);
            if !revived {
                self.engine.load(&t.view, &url);
            }
            t.url = url;
        }
        let w = &mut self.windows[wi];
        self.engine.show_view(win, &w.tabs[ti].view);
        w.ui.set_finding(false);
        self.engine.hide_suggestions(win);
        w.suggesting = false;
        let typed = w.tabs[ti].typed.take();
        let start = w.tabs[ti].url.is_empty() || w.tabs[ti].url.starts_with(pages::NEWTAB);
        match typed {
            Some(t) => {
                w.ui.set_address(t.into());
                self.focus_address(wi);
            }
            None if start => {
                w.ui.set_address("".into());
                self.focus_address(wi);
            }
            None => {
                let v = &self.windows[wi].tabs[ti].view;
                self.engine.focus_page(win, v);
                let w = &self.windows[wi];
                w.ui.invoke_blur_address();
            }
        }
        self.sync(wi);
        self.session_dirty = true;
    }

    fn focus_address(&mut self, wi: usize) {
        let w = &self.windows[wi];
        self.engine.focus_toolbar(w.id);
        w.ui.invoke_focus_address();
    }

    fn active(&self, wi: usize) -> Option<&Tab<E::View>> {
        let w = self.windows.get(wi)?;
        w.tabs.get(w.active)
    }

    // --------------------------------------------------------- the toolbar

    fn security(url: &str) -> i32 {
        if url.starts_with("https://") {
            1
        } else if url.starts_with("http://") && !url.starts_with("http://localhost") && !url.starts_with("http://127.0.0.1") {
            2
        } else {
            0
        }
    }

    fn address_text(url: &str) -> String {
        if url.is_empty() || url.starts_with(pages::NEWTAB) {
            String::new()
        } else {
            url.to_string()
        }
    }

    fn downloads_indicator(&self) -> f32 {
        let running: Vec<&Download> = self.profile.downloads.iter().filter(|d| d.state == "running").collect();
        if !running.is_empty() {
            let (r, s) = running.iter().fold((0u64, 0u64), |(r, s), d| (r + d.received, s + d.size.max(d.received)));
            return if s == 0 { 0.05 } else { (r as f32 / s as f32).clamp(0.02, 0.99) };
        }
        if self.downloads_seen {
            -1.0
        } else {
            1.0
        }
    }

    /// Everything the toolbar shows, from the window's state. Only what
    /// changed is handed to Slint: this runs on every page event.
    pub fn sync(&mut self, wi: usize) {
        let downloads = self.downloads_indicator();
        let show_marks = self.profile.settings.bookmarks_bar;
        let urls: Vec<(String, String)> = if show_marks { self.profile.bookmarks.iter().take(16).map(|b| (b.url.clone(), b.title.clone())).collect() } else { Vec::new() };
        let marks: Vec<BarBookmark> = urls
            .iter()
            .map(|(url, title)| {
                let (letter, tint) = letter_tint(url);
                BarBookmark { title: title.clone().into(), icon: self.icon(url), letter, tint }
            })
            .collect();
        let tab_urls: Vec<String> = self.windows.get(wi).map(|w| w.tabs.iter().map(|t| t.current_url().to_string()).collect()).unwrap_or_default();
        let tab_icons: Vec<slint::Image> = tab_urls.iter().map(|u| self.icon(u)).collect();
        let Some(w) = self.windows.get(wi) else { return };
        let items: Vec<ChromeTab> = w
            .tabs
            .iter()
            .zip(tab_icons)
            .map(|(t, icon)| {
                let (letter, tint) = letter_tint(t.current_url());
                ChromeTab { title: t.display_title().into(), icon, letter, tint, loading: t.loading, crashed: t.crashed }
            })
            .collect();
        update_model(&w.tab_model, items);
        let ui = &w.ui;
        ui.set_active_tab(w.active as i32);
        ui.set_spinning(w.tabs.iter().any(|t| t.loading));
        ui.set_downloads(downloads);
        ui.set_show_bookmarks(show_marks);
        update_model(&w.bookmark_model, marks);
        if let Some(i) = &w.info {
            ui.set_info_text(i.text.clone().into());
            update_model(&w.info_model, i.actions.iter().map(SharedString::from).collect());
        } else {
            ui.set_info_text("".into());
        }
        let Some(t) = w.tabs.get(w.active) else { return };
        let url = t.current_url();
        ui.set_can_back(t.can_back);
        ui.set_can_forward(t.can_forward);
        ui.set_loading(t.loading);
        ui.set_progress(t.progress as f32);
        ui.set_security(Self::security(url));
        let web = url.starts_with("http") || url.starts_with("file:");
        ui.set_can_bookmark(web);
        ui.set_bookmarked(web && self.profile.is_bookmarked(url));
        ui.set_zoom_label(if (t.zoom - 1.0).abs() < 0.01 { SharedString::new() } else { format!("{:.0}%", t.zoom * 100.0).into() });
        ui.set_find_status(t.find_status.clone().into());
        if !ui.get_address_focused() {
            let shown = Self::address_text(url);
            if ui.get_address() != shown.as_str() {
                ui.set_address(shown.as_str().into());
            }
            let (host, rest) = display_address(&shown);
            ui.set_display_host(host.into());
            ui.set_display_rest(rest.into());
            ui.set_display_url(shown.into());
        }
        let title = t.display_title();
        let title = if w.private { format!("{title} — Private") } else { title };
        ui.set_page_title(title.as_str().into());
        self.engine.set_title(w.id, &title);
    }

    pub fn sync_all(&mut self) {
        for i in 0..self.windows.len() {
            self.sync(i);
        }
    }

    // ---------------------------------------------------------- navigation

    fn go(&mut self, wi: usize, url: &str) {
        let win = self.windows[wi].id;
        self.engine.hide_suggestions(win);
        let w = &mut self.windows[wi];
        w.suggesting = false;
        let Some(t) = w.tabs.get_mut(w.active) else { return };
        t.pending = None;
        t.typed = None;
        t.url = url.to_string();
        t.crashed = false;
        self.engine.load(&t.view, url);
        let w = &self.windows[wi];
        w.ui.invoke_blur_address();
        self.engine.focus_page(win, &w.tabs[w.active].view);
        self.sync(wi);
    }

    fn navigate_text(&mut self, wi: usize, text: &str) {
        if let Some(url) = omni::resolve_with(text, &self.profile.settings.search) {
            self.go(wi, &url);
        }
    }

    fn zoom(&mut self, wi: usize, step: i32) {
        let w = &mut self.windows[wi];
        let Some(t) = w.tabs.get_mut(w.active) else { return };
        let i = ZOOMS.iter().position(|z| (z - t.zoom).abs() < 0.01).unwrap_or(5) as i32;
        t.zoom = if step == 0 { 1.0 } else { ZOOMS[(i + step).clamp(0, ZOOMS.len() as i32 - 1) as usize] };
        self.engine.set_zoom(&t.view, t.zoom);
        self.sync(wi);
    }

    pub fn ui_event(&mut self, win: WinId, e: UiEvent) {
        let Some(wi) = self.win_index(win) else { return };
        self.focused = win;
        match e {
            UiEvent::Back => self.with_view(wi, |en, v| en.back(v)),
            UiEvent::Forward => self.with_view(wi, |en, v| en.forward(v)),
            UiEvent::Reload => self.reload(wi, false),
            UiEvent::Stop => self.with_view(wi, |en, v| en.stop(v)),
            UiEvent::Home => self.go(wi, pages::NEWTAB),
            UiEvent::Navigate(text) => self.navigate_text(wi, &text),
            UiEvent::Typed(text) => self.typed(wi, &text),
            UiEvent::PickSuggestion(i) => {
                if let Some(s) = self.windows[wi].suggestions.get(i.max(0) as usize).cloned() {
                    self.go(wi, &s.url);
                }
            }
            UiEvent::SuggestionMoved(i) => {
                let w = &self.windows[wi];
                if w.suggesting {
                    let items = Self::ui_suggestions(&w.suggestions);
                    self.engine.show_suggestions(win, &self.windows[wi].ui, &items, i);
                }
            }
            UiEvent::Escape => {
                if self.windows[wi].suggesting {
                    self.engine.hide_suggestions(win);
                    self.windows[wi].suggesting = false;
                } else {
                    let w = &mut self.windows[wi];
                    if let Some(t) = w.tabs.get_mut(w.active) {
                        t.typed = None;
                        w.ui.set_address(Self::address_text(t.current_url()).into());
                        self.engine.focus_page(win, &t.view);
                    }
                    self.windows[wi].ui.invoke_blur_address();
                }
            }
            UiEvent::SelectTab(i) => self.select(wi, i.max(0) as usize),
            UiEvent::CloseTab(i) => self.close_tab(wi, i.max(0) as usize),
            UiEvent::NewTab => {
                self.add_tab(win, None, false);
            }
            UiEvent::ToggleBookmark => self.action(win, Action::BookmarkPage),
            UiEvent::ResetZoom => self.zoom(wi, 0),
            UiEvent::OpenDownloads => self.action(win, Action::ShowDownloads),
            UiEvent::OpenMenu => {
                let w = &self.windows[wi];
                self.engine.show_menu(win, &w.ui);
            }
            UiEvent::OpenBookmark(i) => {
                if let Some(b) = self.profile.bookmarks.get(i.max(0) as usize) {
                    let url = b.url.clone();
                    self.go(wi, &url);
                }
            }
            UiEvent::Find(text) => {
                let w = &mut self.windows[wi];
                if let Some(t) = w.tabs.get_mut(w.active) {
                    if text.is_empty() {
                        t.find_status.clear();
                        self.engine.find_clear(&t.view);
                    } else {
                        self.engine.find(&t.view, &text, false);
                    }
                }
                self.sync(wi);
            }
            UiEvent::FindNext(forward) => {
                let w = &self.windows[wi];
                let text = w.ui.get_find_text().to_string();
                if let Some(t) = w.tabs.get(w.active) {
                    if !text.is_empty() {
                        self.engine.find(&t.view, &text, !forward);
                    }
                }
            }
            UiEvent::FindClose => {
                let w = &mut self.windows[wi];
                w.ui.set_finding(false);
                if let Some(t) = w.tabs.get_mut(w.active) {
                    t.find_status.clear();
                    self.engine.find_clear(&t.view);
                    self.engine.focus_page(win, &t.view);
                }
            }
            UiEvent::InfoAction(_) => {
                self.windows[wi].info = None;
                self.sync(wi);
            }
            UiEvent::BarChanged => self.engine.layout(win),
            UiEvent::AddressFocus(on) => {
                if !on && self.windows[wi].suggesting {
                    self.engine.hide_suggestions(win);
                    self.windows[wi].suggesting = false;
                }
            }
            UiEvent::SiteInfo => {
                if let Some(info) = self.site_info(wi) {
                    self.engine.show_site_info(win, &self.windows[wi].ui, &info);
                }
            }
            UiEvent::SiteAction(SiteAction::ClearData) => {
                let Some(info) = self.site_info(wi) else { return };
                let host = info.host.rsplit_once(':').map_or(info.host.as_str(), |(h, _)| h);
                let domain = psl::domain_str(host).unwrap_or(host).to_string();
                let w = &self.windows[wi];
                self.engine.clear_site_data(&domain, w.tabs.get(w.active).map(|t| &t.view));
                let text = format!("Cookies and site data for {domain} were cleared.");
                self.windows[wi].info = Some(Info { text, actions: vec!["OK".into()], id: 0 });
                self.sync(wi);
            }
            UiEvent::SiteAction(SiteAction::Settings) => self.action(win, Action::ShowSettings),
            UiEvent::SiteAction(SiteAction::ToggleBlocking) => {
                let Some(info) = self.site_info(wi) else { return };
                let list = &mut self.profile.settings.unblocked_sites;
                match blocklist::unblocked_by(&info.host, list).cloned() {
                    Some(entry) => list.retain(|u| *u != entry),
                    None => {
                        list.push(blocklist::site(&info.host));
                        list.sort();
                    }
                }
                self.profile.save_settings();
                self.apply_blocking();
                let w = &self.windows[wi];
                self.reload_after_rules = w.tabs.get(w.active).map(|t| t.id);
                self.reload_when_rules_ready();
            }
        }
    }

    /// What the site-info pop-up says about window `wi`'s page: only for
    /// pages on the web (the lock, or "Not secure").
    fn site_info(&mut self, wi: usize) -> Option<SiteInfo> {
        let w = &self.windows[wi];
        let url = w.tabs.get(w.active)?.current_url().to_string();
        let security = Self::security(&url);
        if security == 0 {
            return None;
        }
        let origin = passkeys::origin_of(&url)?;
        let host = origin.split_once("://").map(|(_, h)| h.to_string())?;
        let bare = host.rsplit_once(':').map_or(host.as_str(), |(h, _)| h).to_string();
        let passkeys = self.passkey_store().count_for(&bare);
        let st = &self.profile.settings;
        let blocking = (st.block_trackers || st.block_ads).then(|| blocklist::unblocked_by(&bare, &st.unblocked_sites).is_none());
        let blocks = match (st.block_ads, st.block_trackers) {
            (true, true) => "Block ads and trackers",
            (true, false) => "Block ads",
            _ => "Block trackers",
        };
        Some(SiteInfo { host, secure: security == 1, passkeys, blocking, blocks })
    }

    fn with_view(&mut self, wi: usize, f: impl FnOnce(&mut E, &E::View)) {
        let w = &self.windows[wi];
        if let Some(t) = w.tabs.get(w.active) {
            f(&mut self.engine, &t.view);
        }
    }

    fn reload(&mut self, wi: usize, bypass: bool) {
        let w = &mut self.windows[wi];
        let Some(t) = w.tabs.get_mut(w.active) else { return };
        if t.crashed {
            // A crashed page shows our page: load the address again.
            t.crashed = false;
            let url = t.url.clone();
            self.engine.load(&t.view, &url);
        } else {
            self.engine.reload(&t.view, bypass);
        }
    }

    fn ui_suggestions(list: &[omni::Suggestion]) -> Vec<UiSuggestion> {
        list.iter()
            .map(|s| UiSuggestion {
                kind: match s.kind {
                    Kind::Search => 0,
                    Kind::History => 1,
                    Kind::Bookmark => 2,
                    Kind::Address => 3,
                },
                title: s.title.clone().into(),
                detail: s.detail.clone().into(),
            })
            .collect()
    }

    fn typed(&mut self, wi: usize, text: &str) {
        let list = omni::suggest(&self.profile, text, 7);
        let w = &mut self.windows[wi];
        let win = w.id;
        if list.is_empty() {
            w.suggestions.clear();
            w.suggesting = false;
            w.ui.set_suggestion(-1);
            self.engine.hide_suggestions(win);
            return;
        }
        // A page the text is the start of: Enter goes there.
        let first = matches!(list[0].kind, Kind::History | Kind::Bookmark | Kind::Address) as i32 - 1;
        let current = if first == 0 { 0 } else { -1 };
        w.suggestions = list;
        w.suggesting = true;
        w.ui.set_suggestion(current);
        let items = Self::ui_suggestions(&w.suggestions);
        self.engine.show_suggestions(win, &self.windows[wi].ui, &items, current);
    }

    // ------------------------------------------------------------ actions

    pub fn action(&mut self, win: WinId, a: Action) {
        let wi = match self.win_index(win).or_else(|| self.win_index(self.focused)).or(if self.windows.is_empty() { None } else { Some(0) }) {
            Some(i) => i,
            None => {
                // No window: only making one makes sense.
                if !matches!(a, Action::NewWindow | Action::NewPrivateWindow | Action::Quit) {
                    return;
                }
                usize::MAX
            }
        };
        let win = self.windows.get(wi).map(|w| w.id).unwrap_or(0);
        match a {
            Action::NewTab => {
                self.add_tab(win, None, false);
            }
            Action::NewWindow | Action::NewPrivateWindow => {
                // The platform makes the window (it owns the UI), then calls
                // open_window and add_tab.
            }
            Action::CloseTab => {
                let ti = self.windows[wi].active;
                self.close_tab(wi, ti);
            }
            Action::CloseWindow => self.close_window(win),
            Action::ReopenClosedTab => {
                if let Some(t) = self.closed.pop() {
                    self.add_tab(win, Some(&t.url), false);
                }
            }
            Action::FocusAddress => {
                self.engine.hide_suggestions(win);
                self.focus_address(wi);
            }
            Action::Reload => self.reload(wi, false),
            Action::ForceReload => self.reload(wi, true),
            Action::Stop => self.with_view(wi, |en, v| en.stop(v)),
            Action::Back => self.with_view(wi, |en, v| en.back(v)),
            Action::Forward => self.with_view(wi, |en, v| en.forward(v)),
            Action::Home => self.go(wi, pages::NEWTAB),
            Action::ZoomIn => self.zoom(wi, 1),
            Action::ZoomOut => self.zoom(wi, -1),
            Action::ZoomReset => self.zoom(wi, 0),
            Action::Find => {
                let w = &self.windows[wi];
                w.ui.set_finding(true);
                self.engine.focus_toolbar(win);
                w.ui.invoke_focus_find();
            }
            Action::FindNext | Action::FindPrevious => {
                if !self.windows[wi].ui.get_finding() {
                    self.action(win, Action::Find);
                } else {
                    self.ui_event(win, UiEvent::FindNext(a == Action::FindNext));
                }
            }
            Action::ToggleBookmarksBar => {
                self.profile.settings.bookmarks_bar = !self.profile.settings.bookmarks_bar;
                self.profile.save_settings();
                self.sync_all();
            }
            Action::BookmarkPage => {
                if let Some(t) = self.active(wi) {
                    let (url, title) = (t.current_url().to_string(), t.title.clone());
                    if url.starts_with("http") || url.starts_with("file:") {
                        self.profile.toggle_bookmark(&url, &title);
                        self.sync_all();
                    }
                }
            }
            Action::ShowHistory => self.open_page(wi, pages::HISTORY),
            Action::ShowBookmarks => self.open_page(wi, pages::BOOKMARKS),
            Action::ShowDownloads => {
                self.downloads_seen = true;
                self.open_page(wi, pages::DOWNLOADS);
            }
            Action::ShowSettings => self.open_page(wi, pages::SETTINGS),
            Action::NextTab | Action::PreviousTab => {
                let w = &self.windows[wi];
                let n = w.tabs.len();
                if n > 1 {
                    let i = if a == Action::NextTab { (w.active + 1) % n } else { (w.active + n - 1) % n };
                    self.select(wi, i);
                }
            }
            Action::Tab(i) => {
                let n = self.windows[wi].tabs.len();
                if n > 0 {
                    self.select(wi, if i >= 8 { n - 1 } else { i.min(n - 1) });
                }
            }
            Action::Quit => {
                self.save_session();
                self.finish();
                self.engine.quit();
            }
        }
    }

    /// Switches to a tab showing `url` if there is one, else opens one.
    fn open_page(&mut self, wi: usize, url: &str) {
        if let Some(ti) = self.windows[wi].tabs.iter().position(|t| t.current_url().starts_with(url)) {
            self.select(wi, ti);
            let v = &self.windows[wi].tabs[ti].view;
            self.engine.reload(v, false);
            return;
        }
        let blank = self.active(wi).is_some_and(|t| t.current_url().starts_with(pages::NEWTAB) || t.current_url().is_empty());
        if blank {
            self.go(wi, url);
        } else {
            let win = self.windows[wi].id;
            self.add_tab(win, Some(url), false);
        }
    }

    // ------------------------------------------------------- page events

    pub fn web_event(&mut self, tab: TabId, e: WebEvent) {
        let Some((wi, ti)) = self.find_tab(tab) else { return };
        let private = self.windows[wi].private;
        let is_active = self.windows[wi].active == ti;
        if let WebEvent::Progress(p) = e {
            // Many a second while a page loads: only the bar moves, and in
            // steps of 5% (it animates each step, a redraw a frame).
            let w = &mut self.windows[wi];
            w.tabs[ti].progress = p;
            if is_active {
                let shown = w.ui.get_progress() as f64;
                if (p - shown).abs() >= 0.05 || p < shown || p >= 1.0 {
                    w.ui.set_progress(p as f32);
                }
            }
            return;
        }
        let mut ended_page = false;
        {
            let t = &mut self.windows[wi].tabs[ti];
            match &e {
                WebEvent::Title(s) => {
                    t.title = s.clone();
                    if !private {
                        self.profile.history.set_title(&t.url, s);
                    }
                }
                WebEvent::Url(u) => {
                    if !u.is_empty() && u != "about:blank" {
                        if passkeys::origin_of(&t.url) != passkeys::origin_of(u) {
                            ended_page = true;
                        }
                        t.url = u.clone();
                        t.pending = None;
                    }
                    self.session_dirty = true;
                }
                WebEvent::Progress(p) => t.progress = *p,
                WebEvent::Loading(l) => {
                    t.loading = *l;
                    if *l {
                        t.crashed = false;
                    }
                }
                WebEvent::Nav { back, forward } => {
                    t.can_back = *back;
                    t.can_forward = *forward;
                }
                WebEvent::Finished => {
                    t.loading = false;
                    if !private && History::keeps(&t.url) {
                        self.profile.history.visit(&t.url, &t.title);
                        self.history_dirty = true;
                    }
                    // Not for private tabs: the fetch would go outside the
                    // private data store (the Mac's shared NSURLSession, its
                    // cookies and on-disk cache) and set_icon saves the icon.
                    if !private && t.url.starts_with("http") && self.icon_fetched.insert(profile::host(&t.url).to_string()) {
                        self.engine.fetch_icon(tab, &t.view);
                    }
                }
                WebEvent::Failed { url, message } => {
                    t.loading = false;
                    let html = pages::error_page(url, message);
                    self.engine.load_html(&t.view, &html, url);
                }
                WebEvent::Crashed => {
                    t.crashed = true;
                    t.loading = false;
                    let html = crate::crashed_page(&t.url);
                    self.engine.load_html(&t.view, &html, "about:blank");
                }
                WebEvent::FindResult { found, count } => {
                    t.find_status = match (found, count) {
                        (false, _) => "Not found".into(),
                        (true, Some(1)) => "1 match".into(),
                        (true, Some(n)) => format!("{n} matches"),
                        (true, None) => String::new(),
                    };
                }
                WebEvent::OpenTab { .. } | WebEvent::CloseRequest | WebEvent::Message(_) | WebEvent::Icon { .. } | WebEvent::Passkey { .. } => {}
            }
        }
        if ended_page {
            self.end_passkey_asks(tab, Fail::not_allowed());
            // What the bar said was about the site that was there.
            if is_active && self.windows[wi].info.take().is_some() {
                self.sync(wi);
            }
        }
        match e {
            WebEvent::OpenTab { url, background } => {
                let win = self.windows[wi].id;
                // Next to the opener.
                self.windows[wi].active = ti;
                self.add_tab(win, Some(&url), background);
                if background {
                    self.windows[wi].active = self.windows[wi].tabs.iter().position(|t| t.id == tab).unwrap_or(0);
                    self.sync(wi);
                }
            }
            WebEvent::CloseRequest => self.close_tab(wi, ti),
            WebEvent::Message(m) => self.page_message(wi, ti, &m),
            WebEvent::Passkey { req, origin, json } => self.passkey_request(wi, ti, req, &origin, &json),
            // set_icon writes the icon into the profile: none for private tabs.
            WebEvent::Icon { .. } if private => {}
            WebEvent::Icon { width, height, rgba } => {
                let url = self.windows[wi].tabs[ti].url.clone();
                self.set_icon(&url, width, height, &rgba);
                self.sync_all();
            }
            _ => {
                if is_active || matches!(e, WebEvent::Title(_) | WebEvent::Loading(_)) {
                    self.sync(wi);
                }
            }
        }
    }

    /// What a kalpa:// page asked for.
    fn page_message(&mut self, wi: usize, ti: usize, json: &str) {
        let url = self.windows[wi].tabs[ti].url.clone();
        if !pages::is_internal(&url) {
            return;
        }
        let Ok(m) = serde_json::from_str::<serde_json::Value>(json) else { return };
        let s = |k: &str| m.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string();
        match s("cmd").as_str() {
            "navigate" => {
                let text = s("text");
                let w = &mut self.windows[wi];
                w.active = ti;
                self.navigate_text(wi, &text);
            }
            "history.remove" => {
                self.profile.history.remove(&s("url"));
                self.history_dirty = true;
            }
            "history.clear" => {
                self.profile.history.clear();
                self.history_dirty = true;
            }
            "bookmark.remove" => {
                let u = s("url");
                self.profile.bookmarks.retain(|b| b.url != u);
                self.profile.save_bookmarks();
                self.sync_all();
            }
            "bookmark.rename" => {
                let (u, t) = (s("url"), s("title"));
                if let Some(b) = self.profile.bookmarks.iter_mut().find(|b| b.url == u) {
                    b.title = t;
                }
                self.profile.save_bookmarks();
                self.sync_all();
            }
            "setting" => {
                let key = s("key");
                let v = m.get("value").cloned().unwrap_or_default();
                let st = &mut self.profile.settings;
                match key.as_str() {
                    "search" => st.search = v.as_str().unwrap_or("duckduckgo").into(),
                    "startup" => st.startup = v.as_str().unwrap_or("restore").into(),
                    "bookmarks_bar" => st.bookmarks_bar = v.as_bool().unwrap_or(true),
                    "block_trackers" => st.block_trackers = v.as_bool().unwrap_or(true),
                    "block_ads" => st.block_ads = v.as_bool().unwrap_or(true),
                    "unblock_remove" => {
                        let site = v.as_str().unwrap_or_default().to_string();
                        st.unblocked_sites.retain(|u| *u != site);
                    }
                    "ask_where_to_save" => st.ask_where_to_save = v.as_bool().unwrap_or(false),
                    "memory_saver" => st.memory_saver = v.as_bool().unwrap_or(true),
                    "zoom" => st.zoom = v.as_u64().unwrap_or(100).clamp(50, 300) as u32,
                    _ => {}
                }
                self.profile.save_settings();
                if matches!(key.as_str(), "block_trackers" | "block_ads" | "unblock_remove") {
                    self.apply_blocking();
                }
                self.sync_all();
            }
            "download.open" | "download.reveal" | "download.cancel" => {
                let id = m.get("id").and_then(|v| v.as_u64()).unwrap_or(0);
                if let Some(d) = self.profile.downloads.iter().find(|d| d.id == id) {
                    let path = d.path.clone();
                    match s("cmd").as_str() {
                        "download.open" => self.engine.open_file(&path),
                        "download.reveal" => self.engine.reveal_file(&path),
                        _ => self.engine.cancel_download(id),
                    }
                }
            }
            "downloads.clear" => {
                self.profile.downloads.retain(|d| d.state == "running");
                self.profile.save_downloads();
                self.push_downloads();
                self.sync_all();
            }
            "data.clear" => {
                let what: Vec<String> = m.get("what").and_then(|v| v.as_array()).map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default();
                if what.iter().any(|w| w == "history") {
                    self.profile.history.clear();
                    self.history_dirty = true;
                }
                self.engine.clear_data(&what);
            }
            _ => {}
        }
    }

    // ------------------------------------------------------------ passkeys

    fn passkey_store(&mut self) -> &mut passkeys::Store {
        let dir = &self.profile.dir;
        self.passkeys.get_or_insert_with(|| passkeys::Store::open(dir))
    }

    /// A page's passkey request (ADR-0028): checked, then put to the user.
    fn passkey_request(&mut self, wi: usize, ti: usize, req: u64, origin: &str, json: &str) {
        let tab = self.windows[wi].tabs[ti].id;
        let r = match passkeys::parse(json, origin) {
            Ok(r) => r,
            Err(f) => return self.engine.passkey_reply(req, &f.json()),
        };
        match r.op {
            Op::Available => {
                let ok = self.engine.can_verify_user();
                return self.engine.passkey_reply(req, &serde_json::json!({ "ok": ok }).to_string());
            }
            Op::Cancel => {
                if let Some(pos) = self.passkey_asks.iter().position(|a| a.tab == tab && a.request.page_id == r.page_id) {
                    let a = self.passkey_asks.remove(pos);
                    self.engine.passkey_dismiss(a.req);
                    self.engine.passkey_reply(a.req, &Fail::new("AbortError", "The operation was aborted.").json());
                }
                return self.engine.passkey_reply(req, r#"{"ok":true}"#);
            }
            Op::Create | Op::Get => {}
        }
        if self.passkey_asks.iter().any(|a| a.tab == tab) {
            return self.engine.passkey_reply(req, &Fail::new("NotAllowedError", "A passkey request is already pending.").json());
        }
        let can_verify = self.engine.can_verify_user();
        let phone = self.engine.can_use_phone();
        if r.verify == Verify::Required && !can_verify && !phone {
            let f = Fail::new("NotAllowedError", "This computer can't verify you: your account needs a password.");
            return self.engine.passkey_reply(req, &f.json());
        }
        let (prompt, matches) = passkeys::prompt_for(&r, self.passkey_store(), can_verify && r.verify != Verify::Discouraged, phone);
        let win = self.windows[wi].id;
        self.engine.passkey_prompt(win, &self.windows[wi].tabs[ti].view, req, &prompt);
        self.passkey_asks.push(PasskeyAsk { req, tab, request: r, prompt, matches, client: None });
    }

    /// The user answered passkey prompt `req`.
    pub fn passkey_answer(&mut self, req: u64, a: Answer) {
        let Some(pos) = self.passkey_asks.iter().position(|p| p.req == req && p.client.is_none()) else { return };
        let mut ask = self.passkey_asks.remove(pos);
        if a.ok && a.phone && ask.prompt.phone {
            // The phone answers instead: its QR code goes up next.
            let Some((wi, ti)) = self.find_tab(ask.tab) else { return self.engine.passkey_reply(req, &Fail::not_allowed().json()) };
            let (phone, client) = hybrid::Phone::new(&ask.request);
            ask.client = Some(client);
            let win = self.windows[wi].id;
            self.engine.passkey_phone(win, &self.windows[wi].tabs[ti].view, req, &ask.prompt, phone);
            return self.passkey_asks.push(ask);
        }
        let verified = a.verified && ask.prompt.verify;
        let required = ask.request.verify == Verify::Required;
        let reply = match ask.prompt.kind {
            _ if !a.ok || (required && !verified) => Fail::not_allowed().json(),
            PromptKind::Create => passkeys::register(&ask.request, self.passkey_store(), verified),
            PromptKind::Get => match ask.matches.get(a.account) {
                Some(id) => passkeys::sign(&ask.request, self.passkey_store(), id, verified),
                None => Fail::not_allowed().json(),
            },
            PromptKind::Exists => Fail::new("InvalidStateError", "The user has a passkey for this site already.").json(),
            PromptKind::NoPasskey => Fail::not_allowed().json(),
        };
        self.engine.passkey_reply(req, &reply);
    }

    /// The phone's reply to passkey request `req` (its CTAP2 status and
    /// CBOR), or why there is none.
    pub fn passkey_phone_done(&mut self, req: u64, reply: Result<Vec<u8>, Fail>) {
        let Some(pos) = self.passkey_asks.iter().position(|p| p.req == req && p.client.is_some()) else { return };
        let ask = self.passkey_asks.remove(pos);
        let json = hybrid::answer(&ask.request, ask.client.as_deref().unwrap_or_default(), reply);
        self.engine.passkey_reply(req, &json);
    }

    /// The tab's page went away: its passkey request ends with `f`.
    fn end_passkey_asks(&mut self, tab: TabId, f: Fail) {
        let (gone, kept): (Vec<_>, Vec<_>) = std::mem::take(&mut self.passkey_asks).into_iter().partition(|a| a.tab == tab);
        self.passkey_asks = kept;
        for a in gone {
            self.engine.passkey_dismiss(a.req);
            self.engine.passkey_reply(a.req, &f.json());
        }
    }

    // ----------------------------------------------------------- downloads

    pub fn download_event(&mut self, e: DownloadEvent) {
        match e {
            DownloadEvent::Started { id, url, path, size } => {
                self.profile.downloads.push(Download { id, url, path, size, received: 0, state: "running".into(), started: profile::now() });
                self.downloads_seen = false;
            }
            DownloadEvent::Progress { id, received, size } => {
                if let Some(d) = self.profile.downloads.iter_mut().find(|d| d.id == id) {
                    d.received = received;
                    if size > 0 {
                        d.size = size;
                    }
                }
            }
            DownloadEvent::Finished { id, ok, cancelled } => {
                if let Some(d) = self.profile.downloads.iter_mut().find(|d| d.id == id) {
                    d.state = if ok { "done" } else if cancelled { "cancelled" } else { "failed" }.into();
                    if ok && d.size == 0 {
                        d.size = d.received;
                    }
                }
                self.profile.save_downloads();
            }
        }
        self.downloads_dirty = true;
    }

    /// Tells open Downloads pages what changed.
    fn push_downloads(&mut self) {
        let js = format!("window.kalpaUpdate && window.kalpaUpdate({})", pages::downloads_json(&self.profile));
        for w in &self.windows {
            for t in &w.tabs {
                if t.url.starts_with(pages::DOWNLOADS) {
                    self.engine.eval(&t.view, &js);
                }
            }
        }
    }

    // ------------------------------------------------------------- upkeep

    /// Every second or so: save what changed, update downloads, free the
    /// memory of tabs not used for a while.
    pub fn tick(&mut self) {
        self.reload_when_rules_ready();
        if self.downloads_dirty {
            self.downloads_dirty = false;
            self.push_downloads();
            self.sync_all();
        }
        if self.last_save.elapsed() > Duration::from_secs(5) {
            self.flush();
        }
        if self.last_sweep.elapsed() > SWEEP_EVERY {
            self.last_sweep = Instant::now();
            if self.profile.settings.memory_saver {
                self.discard_idle(SAVER_AFTER);
            }
        }
    }

    /// Reloads the tab waiting for new blocking rules, once they're in place.
    fn reload_when_rules_ready(&mut self) {
        let Some(tab) = self.reload_after_rules else { return };
        if self.engine.blocking_pending() {
            return;
        }
        self.reload_after_rules = None;
        if let Some(t) = self.windows.iter().flat_map(|w| w.tabs.iter()).find(|t| t.id == tab) {
            self.engine.reload(&t.view, false);
        }
    }

    /// The system is short of memory (Pressure::Warn: getting low;
    /// Critical: very low): unload pages that aren't being looked at.
    /// Returns how many tabs were unloaded.
    pub fn memory_pressure(&mut self, level: Pressure) -> usize {
        match level {
            Pressure::Normal => 0,
            Pressure::Warn if self.profile.settings.memory_saver => self.discard_idle(WARN_AFTER),
            Pressure::Warn => 0,
            Pressure::Critical => self.discard_idle(Duration::ZERO),
        }
    }

    /// Unloads every tab hidden for at least `after` (never a window's
    /// active tab, one still loading, or one playing sound or using the
    /// camera): it loads again, as it was, when shown.
    pub fn discard_idle(&mut self, after: Duration) -> usize {
        let mut n = 0;
        for wi in 0..self.windows.len() {
            for ti in 0..self.windows[wi].tabs.len() {
                let w = &self.windows[wi];
                let t = &w.tabs[ti];
                let idle = t.hidden_since.is_some_and(|h| h.elapsed() >= after);
                let asked = self.passkey_asks.iter().any(|a| a.tab == t.id);
                if ti == w.active || !idle || t.discarded || t.pending.is_some() || t.loading || t.crashed || asked || t.current_url().is_empty() {
                    continue;
                }
                if self.discard(wi, ti) {
                    n += 1;
                }
            }
        }
        n
    }

    fn discard(&mut self, wi: usize, ti: usize) -> bool {
        let w = &mut self.windows[wi];
        let (win, private) = (w.id, w.private);
        let t = &mut w.tabs[ti];
        if self.engine.in_use(&t.view) {
            return false;
        }
        let url = t.current_url().to_string();
        if !self.engine.replace_view(win, t.id, &mut t.view, private) {
            return false;
        }
        if (t.zoom - 1.0).abs() > 0.001 {
            self.engine.set_zoom(&t.view, t.zoom);
        }
        t.discarded = true;
        t.pending = Some(url);
        t.loading = false;
        t.progress = 0.0;
        t.find_status.clear();
        true
    }

    /// Saves what changed and waits until it is on disk: before quitting.
    pub fn finish(&mut self) {
        self.flush();
        profile::wait_saved();
    }

    pub fn flush(&mut self) {
        self.last_save = Instant::now();
        if self.history_dirty {
            self.history_dirty = false;
            self.profile.save_history();
        }
        if self.session_dirty {
            self.session_dirty = false;
            self.save_session();
        }
    }

    pub fn session(&self) -> Session {
        Session {
            windows: self
                .windows
                .iter()
                .filter(|w| !w.private)
                .map(|w| SavedWindow {
                    tabs: w
                        .tabs
                        .iter()
                        .filter(|t| !t.current_url().is_empty())
                        .map(|t| SavedTab { url: t.current_url().to_string(), title: t.title.clone() })
                        .collect(),
                    active: w.active,
                })
                .filter(|w| !w.tabs.is_empty())
                .collect(),
        }
    }

    fn save_session(&mut self) {
        let s = self.session();
        if !s.windows.is_empty() {
            self.profile.save_session(&s);
        }
    }

    /// The HTML for a kalpa:// address (the platform's scheme handler).
    pub fn internal_page(&self, url: &str) -> String {
        pages::render(url, &self.profile, VERSION).unwrap_or_else(|| pages::error_page(url, "The browser has no page at this address."))
    }
}

pub(crate) fn icon_file(host: &str) -> String {
    host.chars().map(|c| if c.is_ascii_alphanumeric() || c == '.' || c == '-' { c } else { '_' }).collect::<String>() + ".rgba"
}

fn load_icon(path: &std::path::Path) -> Option<slint::Image> {
    let d = std::fs::read(path).ok()?;
    let w = u32::from_le_bytes(d.get(0..4)?.try_into().ok()?);
    let h = u32::from_le_bytes(d.get(4..8)?.try_into().ok()?);
    let px = d.get(8..)?;
    if w == 0 || h == 0 || w > 256 || h > 256 || px.len() != (w * h * 4) as usize {
        return None;
    }
    Some(slint::Image::from_rgba8(slint::SharedPixelBuffer::clone_from_slice(px, w, h)))
}

/// Connects a window's toolbar to the browser: `send` delivers each event.
pub fn wire(ui: &ChromeBar, win: WinId, send: impl Fn(WinId, UiEvent) + Clone + 'static) {
    macro_rules! on {
        ($cb:ident, |$a:ident| $ev:expr) => {{
            let s = send.clone();
            ui.$cb(move |$a| s(win, $ev));
        }};
        ($cb:ident, $ev:expr) => {{
            let s = send.clone();
            ui.$cb(move || s(win, $ev));
        }};
    }
    on!(on_back, UiEvent::Back);
    on!(on_forward, UiEvent::Forward);
    on!(on_reload, UiEvent::Reload);
    on!(on_stop, UiEvent::Stop);
    on!(on_home, UiEvent::Home);
    on!(on_navigate, |t| UiEvent::Navigate(t.to_string()));
    on!(on_typed, |t| UiEvent::Typed(t.to_string()));
    on!(on_pick_suggestion, |i| UiEvent::PickSuggestion(i));
    on!(on_suggestion_moved, |i| UiEvent::SuggestionMoved(i));
    on!(on_escape, UiEvent::Escape);
    on!(on_select_tab, |i| UiEvent::SelectTab(i));
    on!(on_close_tab, |i| UiEvent::CloseTab(i));
    on!(on_new_tab, UiEvent::NewTab);
    on!(on_toggle_bookmark, UiEvent::ToggleBookmark);
    on!(on_reset_zoom, UiEvent::ResetZoom);
    on!(on_open_downloads, UiEvent::OpenDownloads);
    on!(on_open_menu, UiEvent::OpenMenu);
    on!(on_open_bookmark, |i| UiEvent::OpenBookmark(i));
    on!(on_find, |t| UiEvent::Find(t.to_string()));
    on!(on_find_next, |f| UiEvent::FindNext(f));
    on!(on_find_close, UiEvent::FindClose);
    on!(on_info_action, |i| UiEvent::InfoAction(i));
    on!(on_bar_changed, UiEvent::BarChanged);
    on!(on_address_focus_changed, |f| UiEvent::AddressFocus(f));
    on!(on_open_site_info, UiEvent::SiteInfo);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::rc::Rc;
    use std::cell::RefCell;

    /// An engine that remembers what it was asked to do.
    #[derive(Default)]
    struct Fake {
        log: Rc<RefCell<Vec<String>>>,
        /// Pages playing sound (in_use).
        sounding: std::collections::HashSet<TabId>,
        /// Pages replace_view kept.
        kept: std::collections::HashSet<TabId>,
        /// Rules given to set_blocking and not yet in place.
        pending: std::cell::Cell<bool>,
    }

    impl Engine for Fake {
        type View = TabId;
        fn create_view(&mut self, _w: WinId, tab: TabId, private: bool) -> TabId {
            self.log.borrow_mut().push(format!("create {tab} {private}"));
            tab
        }
        fn close_view(&mut self, v: TabId) {
            self.log.borrow_mut().push(format!("close {v}"));
        }
        fn show_view(&mut self, _w: WinId, v: &TabId) {
            self.log.borrow_mut().push(format!("show {v}"));
        }
        fn load(&mut self, v: &TabId, url: &str) {
            self.log.borrow_mut().push(format!("load {v} {url}"));
        }
        fn load_html(&mut self, v: &TabId, _h: &str, base: &str) {
            self.log.borrow_mut().push(format!("html {v} {base}"));
        }
        fn back(&mut self, _v: &TabId) {}
        fn forward(&mut self, _v: &TabId) {}
        fn reload(&mut self, v: &TabId, _b: bool) {
            self.log.borrow_mut().push(format!("reload {v}"));
        }
        fn stop(&mut self, _v: &TabId) {}
        fn set_zoom(&mut self, v: &TabId, z: f64) {
            self.log.borrow_mut().push(format!("zoom {v} {z}"));
        }
        fn find(&mut self, _v: &TabId, _t: &str, _b: bool) {}
        fn find_clear(&mut self, _v: &TabId) {}
        fn eval(&mut self, _v: &TabId, _js: &str) {}
        fn focus_page(&mut self, _w: WinId, _v: &TabId) {}
        fn focus_toolbar(&mut self, _w: WinId) {}
        fn layout(&mut self, _w: WinId) {}
        fn set_blocking(&mut self, rules: Option<&blocklist::Rules>) {
            let what = match rules {
                None => "none".to_string(),
                Some(r) => {
                    let v: serde_json::Value = serde_json::from_str(&r.json).unwrap();
                    format!("{} rules", v.as_array().unwrap().len())
                }
            };
            self.log.borrow_mut().push(format!("block {what}"));
        }
        fn blocking_pending(&self) -> bool {
            self.pending.get()
        }
        fn fetch_icon(&mut self, tab: TabId, _v: &TabId) {
            self.log.borrow_mut().push(format!("icon {tab}"));
        }
        fn clear_data(&mut self, what: &[String]) {
            self.log.borrow_mut().push(format!("clear {}", what.join(",")));
        }
        fn clear_site_data(&mut self, domain: &str, reload: Option<&TabId>) {
            self.log.borrow_mut().push(format!("clear-site {domain}"));
            if let Some(v) = reload {
                self.log.borrow_mut().push(format!("reload {v}"));
            }
        }
        fn show_site_info(&mut self, w: WinId, _ui: &ChromeBar, info: &SiteInfo) {
            self.log.borrow_mut().push(format!("site-info {w} {} {} {}", info.host, info.secure, info.passkeys));
        }
        fn open_file(&mut self, _p: &str) {}
        fn reveal_file(&mut self, _p: &str) {}
        fn cancel_download(&mut self, _id: u64) {}
        fn show_suggestions(&mut self, _w: WinId, _ui: &ChromeBar, items: &[UiSuggestion], _c: i32) {
            self.log.borrow_mut().push(format!("suggest {}", items.len()));
        }
        fn hide_suggestions(&mut self, _w: WinId) {}
        fn show_menu(&mut self, _w: WinId, _ui: &ChromeBar) {}
        fn set_title(&mut self, w: WinId, title: &str) {
            self.log.borrow_mut().push(format!("title {w} {title}"));
        }
        fn passkey_prompt(&mut self, _w: WinId, v: &TabId, req: u64, p: &Prompt) {
            self.log.borrow_mut().push(format!("passkey-prompt {v} {req} {:?} {} {:?} {}", p.kind, p.rp_id, p.accounts, p.verify));
        }
        fn passkey_dismiss(&mut self, req: u64) {
            self.log.borrow_mut().push(format!("passkey-dismiss {req}"));
        }
        fn passkey_reply(&mut self, req: u64, json: &str) {
            self.log.borrow_mut().push(format!("passkey-reply {req} {json}"));
        }
        fn can_verify_user(&mut self) -> bool {
            true
        }
        fn can_use_phone(&mut self) -> bool {
            true
        }
        fn passkey_phone(&mut self, _w: WinId, v: &TabId, req: u64, _p: &Prompt, phone: hybrid::Phone) {
            self.log.borrow_mut().push(format!("passkey-phone {v} {req} {}", &phone.qr[..6]));
        }
        fn replace_view(&mut self, _w: WinId, tab: TabId, v: &mut TabId, _p: bool) -> bool {
            self.log.borrow_mut().push(format!("replace {tab}"));
            self.kept.insert(tab);
            *v = tab;
            true
        }
        fn revive(&mut self, tab: TabId, _v: &TabId) -> bool {
            self.log.borrow_mut().push(format!("revive {tab}"));
            self.kept.remove(&tab)
        }
        fn in_use(&mut self, v: &TabId) -> bool {
            self.sounding.contains(v)
        }
        fn create_window(&mut self, _w: WinId, _ui: &ChromeBar, _p: bool) {}
        fn close_window(&mut self, _w: WinId) {}
        fn quit(&mut self) {
            self.log.borrow_mut().push("quit".into());
        }
    }

    struct Headless(std::rc::Rc<slint::platform::software_renderer::MinimalSoftwareWindow>);
    impl slint::platform::Platform for Headless {
        fn create_window_adapter(&self) -> Result<std::rc::Rc<dyn slint::platform::WindowAdapter>, slint::PlatformError> {
            Ok(self.0.clone())
        }
    }

    fn browser(name: &str) -> (Browser<Fake>, Rc<RefCell<Vec<String>>>, WinId) {
        // Each test thread has its own Slint state.
        let _ = slint::platform::set_platform(Box::new(Headless(slint::platform::software_renderer::MinimalSoftwareWindow::new(Default::default()))));
        let dir = std::env::temp_dir().join(format!("kalpa-browser-core-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let log = Rc::new(RefCell::new(Vec::new()));
        let mut b = Browser::new(Fake { log: log.clone(), ..Default::default() }, Profile::open(dir));
        let win = b.open_window(ChromeBar::new().unwrap(), false);
        (b, log, win)
    }

    fn tab_ids(b: &Browser<Fake>, win: WinId) -> Vec<TabId> {
        b.win(win).unwrap().tabs.iter().map(|t| t.id).collect()
    }

    #[test]
    fn a_new_tab_shows_the_start_page_and_wants_an_address() {
        let (mut b, log, win) = browser("newtab");
        let t = b.add_tab(win, None, false);
        assert!(log.borrow().contains(&format!("load {t} {}", pages::NEWTAB)));
        let w = b.win(win).unwrap();
        assert_eq!(w.tabs.len(), 1);
        assert_eq!(w.ui.get_address(), "");
    }

    #[test]
    fn typing_goes_to_a_page_or_searches_and_visits_are_kept() {
        let (mut b, log, win) = browser("navigate");
        let t = b.add_tab(win, None, false);
        b.ui_event(win, UiEvent::Navigate("example.com".into()));
        assert!(log.borrow().contains(&format!("load {t} https://example.com")));
        b.ui_event(win, UiEvent::Navigate("kalpa os".into()));
        assert!(log.borrow().contains(&format!("load {t} https://duckduckgo.com/?q=kalpa+os")));
        b.web_event(t, WebEvent::Url("https://example.com/".into()));
        b.web_event(t, WebEvent::Title("Example Domain".into()));
        b.web_event(t, WebEvent::Finished);
        assert_eq!(b.profile.history.recent(5)[0].url, "https://example.com/");
        assert_eq!(b.win(win).unwrap().ui.get_page_title(), "Example Domain");
        assert_eq!(log.borrow().iter().rev().find(|l| l.starts_with("title ")).map(String::as_str), Some(format!("title {win} Example Domain").as_str()));
        assert_eq!(b.win(win).unwrap().ui.get_security(), 1);
    }

    #[test]
    fn closed_tabs_come_back_and_the_last_one_closes_the_window() {
        let (mut b, log, win) = browser("close");
        let a = b.add_tab(win, Some("https://a.test/"), false);
        b.web_event(a, WebEvent::Url("https://a.test/".into()));
        let c = b.add_tab(win, Some("https://c.test/"), false);
        b.web_event(c, WebEvent::Url("https://c.test/".into()));
        b.action(win, Action::CloseTab);
        assert_eq!(tab_ids(&b, win), vec![a]);
        b.action(win, Action::ReopenClosedTab);
        assert_eq!(tab_ids(&b, win).len(), 2);
        assert!(log.borrow().iter().any(|l| l.ends_with(" https://c.test/") && l.starts_with("load")));
        b.action(win, Action::CloseTab);
        b.action(win, Action::CloseTab);
        assert!(b.windows.is_empty());
        assert_eq!(log.borrow().last().unwrap(), "quit");
    }

    #[test]
    fn a_saved_session_loads_only_the_tab_on_show() {
        let (mut b, log, win) = browser("restore");
        let saved = SavedWindow {
            tabs: vec![
                SavedTab { url: "https://one.test/".into(), title: "One".into() },
                SavedTab { url: "https://two.test/".into(), title: "Two".into() },
                SavedTab { url: "https://three.test/".into(), title: "Three".into() },
            ],
            active: 1,
        };
        b.restore(win, &saved);
        let loads: Vec<String> = log.borrow().iter().filter(|l| l.starts_with("load")).cloned().collect();
        assert_eq!(loads.len(), 1, "{loads:?}");
        assert!(loads[0].ends_with("https://two.test/"));
        assert_eq!(b.win(win).unwrap().active, 1);
        // Titles show before the pages load; the session keeps all three.
        assert_eq!(b.win(win).unwrap().tabs[2].display_title(), "Three");
        assert_eq!(b.session().windows[0].tabs.len(), 3);
        b.action(win, Action::Tab(8));
        assert!(log.borrow().last().unwrap().ends_with("https://three.test/") || log.borrow().iter().any(|l| l.ends_with("https://three.test/")));
    }

    #[test]
    fn blocking_starts_on_and_can_be_turned_off_for_a_site() {
        let (mut b, log, win) = browser("blocking");
        let all = blocklist::HOSTS.len() + blocklist::AD_HOSTS.len() + 1;
        assert!(log.borrow().contains(&format!("block {all} rules")));
        let t = b.add_tab(win, Some("https://www.news.example/story"), false);
        b.web_event(t, WebEvent::Url("https://www.news.example/story".into()));
        let wi = b.windows.iter().position(|w| w.id == win).unwrap();
        assert_eq!(b.site_info(wi).unwrap().blocking, Some(true));

        // Off for the site: its exception is added, and the page reloads
        // once the new rules are in place.
        b.engine.pending.set(true);
        log.borrow_mut().clear();
        b.ui_event(win, UiEvent::SiteAction(SiteAction::ToggleBlocking));
        assert_eq!(b.profile.settings.unblocked_sites, vec!["news.example".to_string()]);
        assert_eq!(log.borrow().as_slice(), [format!("block {} rules", all + 1)]);
        b.tick();
        assert!(!log.borrow().iter().any(|l| l.starts_with("reload")));
        b.engine.pending.set(false);
        b.tick();
        assert!(log.borrow().contains(&format!("reload {t}")));
        assert_eq!(b.site_info(wi).unwrap().blocking, Some(false));

        // On a page under it, blocking is off too; turning it on there
        // takes the site's exception away.
        b.web_event(t, WebEvent::Url("https://m.news.example/".into()));
        assert_eq!(b.site_info(wi).unwrap().blocking, Some(false));
        b.ui_event(win, UiEvent::SiteAction(SiteAction::ToggleBlocking));
        assert!(b.profile.settings.unblocked_sites.is_empty());
        assert_eq!(b.site_info(wi).unwrap().blocking, Some(true));

        // Nothing blocked anywhere: the pop-up has no switch.
        b.profile.settings.block_trackers = false;
        b.profile.settings.block_ads = false;
        assert_eq!(b.site_info(wi).unwrap().blocking, None);
    }

    #[test]
    fn only_the_browsers_own_pages_may_change_things() {
        let (mut b, log, win) = browser("messages");
        let t = b.add_tab(win, Some("https://evil.test/"), false);
        b.web_event(t, WebEvent::Url("https://evil.test/".into()));
        b.web_event(t, WebEvent::Finished);
        b.web_event(t, WebEvent::Message(r#"{"cmd":"history.clear"}"#.into()));
        assert_eq!(b.profile.history.recent(5).len(), 1);
        b.web_event(t, WebEvent::Message(r#"{"cmd":"setting","key":"block_trackers","value":false}"#.into()));
        assert!(b.profile.settings.block_trackers);
        b.web_event(t, WebEvent::Url(pages::SETTINGS.into()));
        b.web_event(t, WebEvent::Message(r#"{"cmd":"setting","key":"block_trackers","value":false}"#.into()));
        assert!(!b.profile.settings.block_trackers);
        // Ads are still blocked: their hosts and the hidden slots.
        let ads = blocklist::AD_HOSTS.len() + 1;
        assert_eq!(log.borrow().iter().rev().find(|l| l.starts_with("block ")).cloned(), Some(format!("block {ads} rules")));
        b.web_event(t, WebEvent::Message(r#"{"cmd":"setting","key":"block_ads","value":false}"#.into()));
        assert_eq!(log.borrow().iter().rev().find(|l| l.starts_with("block ")).cloned(), Some("block none".into()));
        b.web_event(t, WebEvent::Message(r#"{"cmd":"data.clear","what":["history","cookies"]}"#.into()));
        assert!(b.profile.history.recent(5).is_empty());
        assert!(log.borrow().contains(&"clear history,cookies".to_string()));
    }

    #[test]
    fn bookmarks_zoom_and_private_windows() {
        let (mut b, log, win) = browser("misc");
        let t = b.add_tab(win, Some("https://site.test/"), false);
        b.web_event(t, WebEvent::Url("https://site.test/".into()));
        b.web_event(t, WebEvent::Title("Site".into()));
        b.action(win, Action::BookmarkPage);
        assert!(b.profile.is_bookmarked("https://site.test/"));
        assert!(b.win(win).unwrap().ui.get_bookmarked());
        b.action(win, Action::ZoomIn);
        assert!(log.borrow().contains(&format!("zoom {t} 1.1")));
        assert_eq!(b.win(win).unwrap().ui.get_zoom_label(), "110%");
        let p = b.open_window(ChromeBar::new().unwrap(), true);
        let pt = b.add_tab(p, Some("https://secret.test/"), false);
        assert!(log.borrow().contains(&format!("create {pt} true")));
        b.web_event(pt, WebEvent::Url("https://secret.test/".into()));
        b.web_event(pt, WebEvent::Finished);
        assert!(!b.profile.history.recent(10).iter().any(|v| v.url.contains("secret")));
        assert!(b.session().windows.iter().all(|w| w.tabs.iter().all(|t| !t.url.contains("secret"))));
    }

    #[test]
    fn private_tabs_neither_fetch_nor_save_site_icons() {
        let (mut b, log, win) = browser("private-icons");
        let icons = b.profile.dir.join("icons");
        let px = vec![255u8; 2 * 2 * 4];
        // A normal tab asks for the icon and keeps it.
        let t = b.add_tab(win, Some("https://shown.test/"), false);
        b.web_event(t, WebEvent::Url("https://shown.test/".into()));
        b.web_event(t, WebEvent::Finished);
        assert!(log.borrow().contains(&format!("icon {t}")));
        b.web_event(t, WebEvent::Icon { width: 2, height: 2, rgba: px.clone() });
        profile::wait_saved();
        assert!(icons.join(icon_file("shown.test")).exists());
        // A private one does neither, even if an icon comes anyway.
        let p = b.open_window(ChromeBar::new().unwrap(), true);
        let pt = b.add_tab(p, Some("https://secret.test/"), false);
        b.web_event(pt, WebEvent::Url("https://secret.test/".into()));
        b.web_event(pt, WebEvent::Finished);
        assert!(!log.borrow().contains(&format!("icon {pt}")));
        b.web_event(pt, WebEvent::Icon { width: 2, height: 2, rgba: px });
        profile::wait_saved();
        let saved: Vec<_> = std::fs::read_dir(&icons).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(saved, vec![std::ffi::OsString::from(icon_file("shown.test"))]);
        // The private visit doesn't stop a normal tab fetching that icon later.
        let t2 = b.add_tab(win, Some("https://secret.test/"), false);
        b.web_event(t2, WebEvent::Url("https://secret.test/".into()));
        b.web_event(t2, WebEvent::Finished);
        assert!(log.borrow().contains(&format!("icon {t2}")));
    }

    #[test]
    fn suggestions_follow_typing() {
        let (mut b, log, win) = browser("suggest");
        b.add_tab(win, None, false);
        b.profile.history.visit("https://github.com/", "GitHub");
        b.ui_event(win, UiEvent::Typed("git".into()));
        assert!(log.borrow().iter().any(|l| l.starts_with("suggest ")));
        // A page the text starts: Enter goes there.
        assert_eq!(b.win(win).unwrap().ui.get_suggestion(), 0);
        b.ui_event(win, UiEvent::PickSuggestion(0));
        assert!(log.borrow().iter().any(|l| l.ends_with(" https://github.com/") && l.starts_with("load")));
    }

    #[test]
    fn the_address_shows_the_site_then_the_rest() {
        assert_eq!(display_address("https://www.example.com/"), ("example.com", ""));
        assert_eq!(display_address("https://example.com/a/b?q=1#x"), ("example.com", "/a/b?q=1#x"));
        assert_eq!(display_address("http://127.0.0.1:8765/page?t=A"), ("127.0.0.1:8765", "/page?t=A"));
        assert_eq!(display_address("https://example.com?q"), ("example.com", "?q"));
        assert_eq!(display_address("kalpa://settings"), ("", ""));
        assert_eq!(display_address("file:///tmp/a.html"), ("", ""));
        assert_eq!(display_address("https://"), ("", ""));
    }

    #[test]
    fn toolbar_lists_change_only_the_rows_that_differ() {
        let m = VecModel::from(vec![1, 2, 3]);
        update_model(&m, vec![1, 5, 3, 4]);
        assert_eq!(m.iter().collect::<Vec<_>>(), vec![1, 5, 3, 4]);
        update_model(&m, vec![1, 5]);
        assert_eq!(m.iter().collect::<Vec<_>>(), vec![1, 5]);
        update_model(&m, vec![]);
        assert_eq!(m.row_count(), 0);
    }

    #[test]
    fn progress_moves_only_the_bar() {
        let (mut b, _log, win) = browser("progress");
        let t = b.add_tab(win, Some("https://a.test/"), false);
        b.web_event(t, WebEvent::Loading(true));
        b.web_event(t, WebEvent::Progress(0.5));
        let w = b.win(win).unwrap();
        assert_eq!(w.ui.get_progress(), 0.5);
        assert!(w.ui.get_spinning());
        assert_eq!(w.tabs[0].progress, 0.5);
        b.web_event(t, WebEvent::Loading(false));
        assert!(!b.win(win).unwrap().ui.get_spinning());
    }

    #[test]
    fn memory_saver_unloads_hidden_tabs_and_they_come_back() {
        let (mut b, log, win) = browser("saver");
        let open = |b: &mut Browser<Fake>, url: &str, background: bool| {
            let t = b.add_tab(win, Some(url), background);
            b.web_event(t, WebEvent::Url(url.into()));
            b.web_event(t, WebEvent::Title(url.into()));
            t
        };
        let a = open(&mut b, "https://a.test/", false);
        let c = open(&mut b, "https://c.test/", true);
        let d = open(&mut b, "https://d.test/", true);
        b.engine.sounding.insert(d);
        // Not hidden long enough, and memory isn't short: nothing goes.
        assert_eq!(b.discard_idle(SAVER_AFTER), 0);
        assert_eq!(b.memory_pressure(Pressure::Normal), 0);
        // Short of memory: the hidden tab goes; the one in front and the
        // one playing sound stay.
        assert_eq!(b.memory_pressure(Pressure::Critical), 1);
        let tab = |b: &Browser<Fake>, id: TabId| b.win(win).unwrap().tabs.iter().find(|t| t.id == id).map(|t| (t.discarded, t.pending.clone(), t.display_title())).unwrap();
        assert_eq!(tab(&b, c), (true, Some("https://c.test/".into()), "https://c.test/".into()));
        assert!(!tab(&b, a).0 && !tab(&b, d).0);
        assert!(log.borrow().contains(&format!("replace {c}")));
        // Unloaded again: nothing to do. The session still has it.
        assert_eq!(b.memory_pressure(Pressure::Critical), 0);
        assert!(b.session().windows[0].tabs.iter().any(|t| t.url == "https://c.test/"));
        // Shown: it comes back as it was, rather than loading afresh.
        log.borrow_mut().clear();
        let ti = b.win(win).unwrap().tabs.iter().position(|t| t.id == c).unwrap();
        b.ui_event(win, UiEvent::SelectTab(ti as i32));
        assert!(log.borrow().contains(&format!("revive {c}")), "{:?}", log.borrow());
        assert!(!log.borrow().iter().any(|l| l.starts_with(&format!("load {c}"))));
        assert!(!tab(&b, c).0);
        // Memory saver off: only a critical shortage unloads.
        b.profile.settings.memory_saver = false;
        assert_eq!(b.memory_pressure(Pressure::Warn), 0);
        assert_eq!(b.discard_idle(Duration::ZERO), 1, "a.test, now hidden");
    }

    #[test]
    fn leaving_the_new_tab_page_keeps_its_view() {
        // The New Tab page stays up until the site arrives (a fresh view
        // would show nothing until the site drew, ADR-0033).
        let (mut b, log, win) = browser("keeps-view");
        let t = b.add_tab(win, None, false);
        b.web_event(t, WebEvent::Url(pages::NEWTAB.into()));
        log.borrow_mut().clear();
        b.ui_event(win, UiEvent::Navigate("example.com".into()));
        assert!(log.borrow().iter().any(|l| l == &format!("load {t} https://example.com")), "{:?}", log.borrow());
        assert!(!log.borrow().iter().any(|l| l.starts_with("replace")), "{:?}", log.borrow());
    }

    #[test]
    fn letters_and_tints_match_the_pages() {
        let (l, c) = letter_tint("https://www.github.com/x");
        assert_eq!(l.as_str(), "G");
        // The JS: x = x*31 + code, over "github.com".
        let mut x: u32 = 0;
        for ch in "github.com".chars() {
            x = x.wrapping_mul(31).wrapping_add(ch as u32);
        }
        assert_eq!(c.as_argb_encoded() & 0xFFFFFF, [0x2F6B4F, 0x5B8EC4, 0xB9603D, 0xD99A2B, 0x6B4E8C, 0x3F8F8A, 0xC2577A, 0x5F6B73][(x % 8) as usize]);
        assert_eq!(letter_tint("kalpa://newtab").0.as_str(), "K");
    }

    #[test]
    fn the_lock_tells_about_the_site() {
        let (mut b, log, win) = browser("siteinfo");
        let tab = b.add_tab(win, Some("https://login.example.com/start"), false);
        let go = |b: &mut Browser<Fake>, url: &str| b.web_event(tab, WebEvent::Url(url.into()));
        let shown = |b: &mut Browser<Fake>, log: &Rc<RefCell<Vec<String>>>| {
            log.borrow_mut().clear();
            b.ui_event(win, UiEvent::SiteInfo);
            log.borrow().iter().find(|l| l.starts_with("site-info")).cloned()
        };
        go(&mut b, "https://login.example.com/start");
        assert_eq!(shown(&mut b, &log).as_deref(), Some(format!("site-info {win} login.example.com true 0").as_str()));

        // A passkey made there is counted there and under it, not beside it.
        let create = serde_json::json!({ "op": "create", "id": "p1", "options": {
            "challenge": passkeys::b64(b"challenge-create"), "rp": { "name": "Example" },
            "user": { "id": passkeys::b64(b"user-1"), "name": "ada@example.com", "displayName": "Ada" } } }).to_string();
        b.web_event(tab, WebEvent::Passkey { req: 601, origin: "https://login.example.com".into(), json: create });
        b.passkey_answer(601, Answer { ok: true, verified: true, ..Default::default() });
        assert_eq!(shown(&mut b, &log).as_deref(), Some(format!("site-info {win} login.example.com true 1").as_str()));
        go(&mut b, "https://eu.login.example.com/");
        assert_eq!(shown(&mut b, &log).as_deref(), Some(format!("site-info {win} eu.login.example.com true 1").as_str()));
        go(&mut b, "https://xlogin.example.com/");
        assert_eq!(shown(&mut b, &log).as_deref(), Some(format!("site-info {win} xlogin.example.com true 0").as_str()));

        // Plain http says so; pages that aren't on the web have no lock.
        go(&mut b, "http://shop.example.co.uk:8080/cart");
        assert_eq!(shown(&mut b, &log).as_deref(), Some(format!("site-info {win} shop.example.co.uk:8080 false 0").as_str()));
        let info = SiteInfo { host: "a".into(), secure: false, passkeys: 2, blocking: Some(true), blocks: "Block ads" };
        assert_eq!(info.words().0, "Connection isn't secure");
        assert_eq!(info.passkey_words().as_deref(), Some("2 passkeys saved in Kalpa Browser for this site"));
        for url in ["http://localhost:8000/", "about:blank", "kalpa://settings"] {
            go(&mut b, url);
            assert_eq!(shown(&mut b, &log), None, "{url}");
        }

        // Clearing: the whole registrable domain, then the page again.
        go(&mut b, "http://shop.example.co.uk:8080/cart");
        log.borrow_mut().clear();
        b.ui_event(win, UiEvent::SiteAction(SiteAction::ClearData));
        assert!(log.borrow().contains(&"clear-site example.co.uk".to_string()), "{:?}", log.borrow());
        assert!(log.borrow().iter().any(|l| l.starts_with("reload")), "{:?}", log.borrow());
        assert_eq!(b.win(win).unwrap().ui.get_info_text(), "Cookies and site data for example.co.uk were cleared.");
        // It's about that site: it goes when the page goes elsewhere.
        go(&mut b, "http://shop.example.co.uk:8080/checkout");
        assert_ne!(b.win(win).unwrap().ui.get_info_text(), "");
        go(&mut b, "https://example.org/");
        assert_eq!(b.win(win).unwrap().ui.get_info_text(), "");
    }

    #[test]
    fn passkeys_are_asked_for_answered_and_ended() {
        let (mut b, log, win) = browser("passkeys");
        let tab = b.add_tab(win, Some("https://login.example.com/start"), false);
        b.web_event(tab, WebEvent::Url("https://login.example.com/start".into()));
        let origin = "https://login.example.com".to_string();
        let last = |log: &Rc<RefCell<Vec<String>>>, what: &str| log.borrow().iter().rev().find(|l| l.starts_with(what)).cloned().unwrap_or_default();
        let b64 = passkeys::b64;
        let create = serde_json::json!({ "op": "create", "id": "p1", "options": {
            "challenge": b64(b"challenge-create"), "rp": { "name": "Example" },
            "user": { "id": b64(b"user-1"), "name": "ada@example.com", "displayName": "Ada" },
            "authenticatorSelection": { "userVerification": "required" } } }).to_string();
        let get = serde_json::json!({ "op": "get", "id": "p2", "options": { "challenge": b64(b"challenge-get-01") } }).to_string();

        // Made: the prompt, then the user's yes, then the page's answer.
        b.web_event(tab, WebEvent::Passkey { req: 501, origin: origin.clone(), json: create.clone() });
        assert_eq!(last(&log, "passkey-prompt"), format!(r#"passkey-prompt {tab} 501 Create login.example.com ["ada@example.com"] true"#));
        // One request at a time.
        b.web_event(tab, WebEvent::Passkey { req: 502, origin: origin.clone(), json: get.clone() });
        assert!(last(&log, "passkey-reply 502").contains("already pending"));
        // Verification was required: a yes without it is a no.
        b.passkey_answer(501, Answer { ok: true, ..Default::default() });
        assert!(last(&log, "passkey-reply 501").contains("NotAllowedError"));
        b.web_event(tab, WebEvent::Passkey { req: 503, origin: origin.clone(), json: create.clone() });
        b.passkey_answer(503, Answer { ok: true, verified: true, ..Default::default() });
        assert!(last(&log, "passkey-reply 503").contains(r#""attestationObject""#));
        assert_eq!(passkeys::Store::open(&b.profile.dir).keys.len(), 1);

        // Used.
        b.web_event(tab, WebEvent::Passkey { req: 504, origin: origin.clone(), json: get.clone() });
        assert_eq!(last(&log, "passkey-prompt"), format!(r#"passkey-prompt {tab} 504 Get login.example.com ["ada@example.com"] true"#));
        b.passkey_answer(504, Answer { ok: true, verified: true, ..Default::default() });
        assert!(last(&log, "passkey-reply 504").contains(r#""signature""#));
        // No.
        b.web_event(tab, WebEvent::Passkey { req: 505, origin: origin.clone(), json: get.clone() });
        b.passkey_answer(505, Answer::default());
        assert!(last(&log, "passkey-reply 505").contains("NotAllowedError"));

        // The page gave up (an AbortSignal).
        b.web_event(tab, WebEvent::Passkey { req: 506, origin: origin.clone(), json: get.clone() });
        b.web_event(tab, WebEvent::Passkey { req: 507, origin: origin.clone(), json: r#"{"op":"cancel","id":"p2-cancel","target":"p2"}"#.into() });
        assert_eq!(last(&log, "passkey-dismiss"), "passkey-dismiss 506");
        assert!(last(&log, "passkey-reply 506").contains("AbortError"));
        assert_eq!(last(&log, "passkey-reply 507"), r#"passkey-reply 507 {"ok":true}"#);

        // The page went to another site, or its tab closed: the prompt goes.
        b.web_event(tab, WebEvent::Passkey { req: 508, origin: origin.clone(), json: get.clone() });
        b.web_event(tab, WebEvent::Url("https://login.example.com/next".into()));
        assert_ne!(last(&log, "passkey-dismiss"), "passkey-dismiss 508");
        b.web_event(tab, WebEvent::Url("https://elsewhere.example.org/".into()));
        assert_eq!(last(&log, "passkey-dismiss"), "passkey-dismiss 508");
        b.web_event(tab, WebEvent::Url("https://login.example.com/".into()));
        b.add_tab(win, Some("https://example.org/"), false);
        b.web_event(tab, WebEvent::Passkey { req: 509, origin: origin.clone(), json: get.clone() });
        let ti = b.win(win).unwrap().tabs.iter().position(|t| t.id == tab).unwrap();
        b.close_tab(0, ti);
        assert_eq!(last(&log, "passkey-dismiss"), "passkey-dismiss 509");
        assert!(last(&log, "passkey-reply 509").contains("NotAllowedError"));

        // Another site gets nothing, and says so; an insecure page can't ask.
        let other = b.win(win).unwrap().tabs[0].id;
        b.web_event(other, WebEvent::Passkey { req: 510, origin: "https://example.org".into(), json: get.clone() });
        assert!(last(&log, "passkey-prompt").contains("510 NoPasskey example.org [] false"));
        b.passkey_answer(510, Answer { ok: true, ..Default::default() });
        assert!(last(&log, "passkey-reply 510").contains("NotAllowedError"));
        // Their phone may have one: its QR code goes up, and its reply is
        // the page's answer.
        b.web_event(other, WebEvent::Passkey { req: 513, origin: "https://example.org".into(), json: get.clone() });
        b.passkey_answer(513, Answer { ok: true, phone: true, ..Default::default() });
        assert_eq!(last(&log, "passkey-phone"), format!("passkey-phone {other} 513 FIDO:/"));
        b.passkey_answer(513, Answer { ok: true, ..Default::default() });
        assert_eq!(last(&log, "passkey-reply 513"), "", "the phone is still being asked");
        b.passkey_phone_done(513, Ok(vec![0x27]));
        assert!(last(&log, "passkey-reply 513").contains("NotAllowedError"));
        b.web_event(other, WebEvent::Passkey { req: 514, origin: "https://example.org".into(), json: get.clone() });
        b.passkey_answer(514, Answer { ok: true, phone: true, ..Default::default() });
        b.web_event(other, WebEvent::Url("https://elsewhere.example.net/".into()));
        assert_eq!(last(&log, "passkey-dismiss"), "passkey-dismiss 514");
        b.passkey_phone_done(514, Err(Fail::not_allowed()));
        assert_eq!(log.borrow().iter().filter(|l| l.starts_with("passkey-reply 514")).count(), 1);
        b.web_event(other, WebEvent::Url("https://example.org/".into()));
        b.web_event(other, WebEvent::Passkey { req: 511, origin: "http://example.org".into(), json: get });
        assert!(last(&log, "passkey-reply 511").contains("SecurityError"));
        b.web_event(other, WebEvent::Passkey { req: 512, origin: "http://example.org".into(), json: r#"{"op":"available"}"#.into() });
        assert_eq!(last(&log, "passkey-reply 512"), r#"passkey-reply 512 {"ok":true}"#);
        let _ = std::fs::remove_dir_all(&b.profile.dir);
    }
}
