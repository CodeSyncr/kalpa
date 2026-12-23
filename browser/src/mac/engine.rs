//! `Engine` on WKWebView: page views, windows, find, zoom, downloads,
//! tracker blocking, the suggestions pop-up and the "more" menu.

use super::delegate::WebDelegate;
use super::{later, post, Ev};
use kalpa_browser::browser::{DownloadEvent, Engine, TabId, UiEvent, WebEvent, WinId};
use kalpa_browser::passkeys::{self, Prompt};
use kalpa_browser::{ChromeBar, Suggestion, SuggestWindow};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::runtime::NSObjectProtocol;
use objc2::{msg_send, AnyThread, MainThreadMarker, MainThreadOnly, Message};
use objc2_app_kit::{NSApplication, NSAutoresizingMaskOptions, NSView, NSWindow, NSWindowOrderingMode, NSWindowStyleMask, NSWindowTabbingMode, NSWorkspace};
use objc2_foundation::{ns_string, NSData, NSDate, NSNumber, NSProgressReporting, NSRect, NSSet, NSString, NSURLRequest, NSURLResponse, NSURL};
use objc2_web_kit::*;
use slint::{ComponentHandle, Model, ModelRc, VecModel};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

thread_local! {
    /// Which tab a page view is, for WebKit's callbacks.
    static VIEW_TABS: RefCell<HashMap<usize, TabId>> = RefCell::new(HashMap::new());
    /// Downloads by WKDownload: (id, the download, last counts).
    pub(crate) static DOWNLOADS: RefCell<HashMap<usize, (u64, Retained<WKDownload>, i64, i64)>> = RefCell::new(HashMap::new());
    /// kalpa:// requests WebKit has given up on.
    pub(crate) static STOPPED: RefCell<HashSet<usize>> = RefCell::new(HashSet::new());
}

pub(crate) fn ptr<T: ?Sized>(r: &T) -> usize {
    r as *const T as *const () as usize
}

pub(crate) fn tab_of(v: &WKWebView) -> Option<TabId> {
    VIEW_TABS.with(|m| m.borrow().get(&ptr(v)).copied())
}

pub(crate) fn register(v: &WKWebView, tab: TabId) {
    VIEW_TABS.with(|m| m.borrow_mut().insert(ptr(v), tab));
}

pub(crate) fn nsurl(s: &str) -> Option<Retained<NSURL>> {
    NSURL::URLWithString(&NSString::from_str(s))
}

pub(crate) fn url_string(u: Option<Retained<NSURL>>) -> String {
    u.and_then(|u| u.absoluteString()).map(|s| s.to_string()).unwrap_or_default()
}

pub(crate) fn task_url(task: &ProtocolObject<dyn WKURLSchemeTask>) -> String {
    url_string(unsafe { task.request() }.URL())
}

/// What makes a page view: our delegates, and the Mac's gestures.
pub(crate) fn setup_view(v: &WKWebView, d: &WebDelegate) {
    unsafe {
        v.setNavigationDelegate(Some(ProtocolObject::from_ref(d)));
        v.setUIDelegate(Some(ProtocolObject::from_ref(d)));
        v.setAllowsBackForwardNavigationGestures(true);
        v.setAllowsMagnification(true);
        if v.respondsToSelector(objc2::sel!(setInspectable:)) {
            v.setInspectable(true);
        }
    }
    v.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable | NSAutoresizingMaskOptions::ViewHeightSizable);
}

struct Polled {
    view: Retained<WKWebView>,
    title: String,
    url: String,
    loading: bool,
    progress: f64,
    nav: (bool, bool),
}

struct MacWin {
    ui: slint::Weak<ChromeBar>,
    private: bool,
    /// The window, its winit view, and the view the pages go in.
    ns: Option<(Retained<NSWindow>, Retained<NSView>, Retained<NSView>)>,
    current: Option<Retained<WKWebView>>,
    popup: Option<SuggestWindow>,
    popup_model: Rc<VecModel<Suggestion>>,
    popup_shown: bool,
    popup_child: bool,
    full_screen: bool,
}

pub struct MacEngine {
    mtm: MainThreadMarker,
    delegate: Retained<WebDelegate>,
    content: Retained<WKUserContentController>,
    private_store: Option<Retained<WKWebsiteDataStore>>,
    windows: HashMap<WinId, MacWin>,
    views: HashMap<TabId, Polled>,
    rules: Option<Retained<WKContentRuleList>>,
    blocking: bool,
    rules_on: bool,
}

impl MacEngine {
    pub fn new(blocking: bool) -> Self {
        let mtm = MainThreadMarker::new().expect("the browser runs on the main thread");
        let delegate = WebDelegate::new(mtm);
        let content = unsafe { WKUserContentController::new(mtm) };
        unsafe { content.addScriptMessageHandler_name(ProtocolObject::from_ref(&*delegate), ns_string!("kalpa")) };
        // Passkeys (ADR-0028): the page's script in its own world, the
        // bridge to the browser in one of ours, both in top frames only.
        unsafe {
            let ours = WKContentWorld::worldWithName(&NSString::from_str(passkeys::WORLD), mtm);
            for (source, world) in [(passkeys::PAGE_JS, WKContentWorld::pageWorld(mtm)), (passkeys::BRIDGE_JS, ours.clone())] {
                let s = WKUserScript::initWithSource_injectionTime_forMainFrameOnly_inContentWorld(WKUserScript::alloc(mtm), &NSString::from_str(source), WKUserScriptInjectionTime::AtDocumentStart, true, &world);
                content.addUserScript(&s);
            }
            content.addScriptMessageHandlerWithReply_contentWorld_name(ProtocolObject::from_ref(&*delegate), &ours, &NSString::from_str(passkeys::HANDLER));
        }
        let e = MacEngine { mtm, delegate, content, private_store: None, windows: HashMap::new(), views: HashMap::new(), rules: None, blocking, rules_on: false };
        e.compile_rules();
        e
    }

    fn compile_rules(&self) {
        let Some(store) = (unsafe { WKContentRuleListStore::defaultStore(self.mtm) }) else { return };
        let id = NSString::from_str(&format!("kalpa-trackers-{}", kalpa_browser::blocklist::version()));
        let json = NSString::from_str(&kalpa_browser::blocklist::rules());
        let done = block2::RcBlock::new(|list: *mut WKContentRuleList, err: *mut objc2_foundation::NSError| {
            if let Some(list) = unsafe { Retained::retain(list) } {
                post(Ev::RuleList(list));
            } else if let Some(err) = unsafe { err.as_ref() } {
                eprintln!("kalpa-browser: tracker rules: {}", err.localizedDescription());
            }
        });
        unsafe { store.compileContentRuleListForIdentifier_encodedContentRuleList_completionHandler(Some(&id), Some(&json), Some(&done)) };
    }

    pub fn rules_ready(&mut self, list: Retained<WKContentRuleList>) {
        if let Some(old) = self.rules.take() {
            if self.rules_on {
                unsafe { self.content.removeContentRuleList(&old) };
                self.rules_on = false;
            }
        }
        self.rules = Some(list);
        self.apply_rules();
    }

    fn apply_rules(&mut self) {
        let Some(list) = &self.rules else { return };
        if self.blocking && !self.rules_on {
            unsafe { self.content.addContentRuleList(list) };
            self.rules_on = true;
        } else if !self.blocking && self.rules_on {
            unsafe { self.content.removeContentRuleList(list) };
            self.rules_on = false;
        }
    }

    pub fn track(&mut self, tab: TabId, v: &WKWebView) {
        register(v, tab);
        self.views.insert(tab, Polled { view: v.retain(), title: String::new(), url: String::new(), loading: false, progress: 0.0, nav: (false, false) });
    }

    /// What changed in each page since last time.
    pub fn poll(&mut self) -> Vec<(TabId, WebEvent)> {
        let mut out = Vec::new();
        for (&id, p) in self.views.iter_mut() {
            let v = &p.view;
            let title = unsafe { v.title() }.map(|s| s.to_string()).unwrap_or_default();
            if title != p.title {
                p.title = title.clone();
                out.push((id, WebEvent::Title(title)));
            }
            let url = url_string(unsafe { v.URL() });
            if url != p.url {
                p.url = url.clone();
                out.push((id, WebEvent::Url(url)));
            }
            let loading = unsafe { v.isLoading() };
            if loading != p.loading {
                p.loading = loading;
                out.push((id, WebEvent::Loading(loading)));
            }
            let progress = unsafe { v.estimatedProgress() };
            if (progress - p.progress).abs() > 0.005 {
                p.progress = progress;
                out.push((id, WebEvent::Progress(progress)));
            }
            let nav = unsafe { (v.canGoBack(), v.canGoForward()) };
            if nav != p.nav {
                p.nav = nav;
                out.push((id, WebEvent::Nav { back: nav.0, forward: nav.1 }));
            }
        }
        out
    }

    pub fn poll_downloads(&mut self) -> Vec<DownloadEvent> {
        DOWNLOADS.with(|m| {
            let mut out = Vec::new();
            for (_, (id, d, done, total)) in m.borrow_mut().iter_mut() {
                let p = d.progress();
                let (c, t) = (p.completedUnitCount(), p.totalUnitCount());
                if c != *done || t != *total {
                    *done = c;
                    *total = t;
                    out.push(DownloadEvent::Progress { id: *id, received: c.max(0) as u64, size: t.max(0) as u64 });
                }
            }
            out
        })
    }

    /// The window that has the keyboard.
    pub fn key_window(&self) -> Option<WinId> {
        let key = NSApplication::sharedApplication(self.mtm).keyWindow()?;
        self.windows.iter().find(|(_, w)| w.ns.as_ref().is_some_and(|(n, _, _)| ptr(&**n) == ptr(&*key))).map(|(id, _)| *id)
    }

    /// Finds the AppKit side of windows winit has made since last time, and
    /// keeps the toolbar clear of the traffic lights.
    pub fn attach_pending(&mut self) {
        let ids: Vec<WinId> = self.windows.keys().copied().collect();
        for id in ids {
            self.attach(id);
            let Some(w) = self.windows.get_mut(&id) else { continue };
            if let (Some((nswin, host, _)), Some(ui)) = (&w.ns, w.ui.upgrade()) {
                // A click in the page takes the keyboard from the toolbar,
                // which Slint doesn't see: let go of the address field.
                let page_has_keys = nswin.firstResponder().is_some_and(|r| ptr(&*r) != ptr(&**host));
                if page_has_keys && ui.get_address_focused() && !w.popup_shown {
                    ui.invoke_blur_address();
                }
                let fs = nswin.styleMask().contains(NSWindowStyleMask::FullScreen);
                if fs != w.full_screen {
                    w.full_screen = fs;
                    ui.set_left_inset(if fs { 8.0 } else { 78.0 });
                }
            }
            if w.popup_shown && !w.popup_child {
                let main = w.ns.as_ref().map(|n| n.0.clone());
                if let (Some(main), Some(p)) = (main, w.popup.as_ref().and_then(|p| ns_window_of(p.window()))) {
                    unsafe { main.addChildWindow_ordered(&p, NSWindowOrderingMode::Above) };
                    p.setHasShadow(true);
                    if let Some(cv) = p.contentView() {
                        cv.setWantsLayer(true);
                        if let Some(l) = cv.layer() {
                            l.setCornerRadius(12.0);
                            l.setMasksToBounds(true);
                        }
                    }
                    p.setOpaque(false);
                    p.setBackgroundColor(Some(&objc2_app_kit::NSColor::clearColor()));
                    main.makeKeyWindow();
                    w.popup_child = true;
                }
            }
        }
    }

    fn attach(&mut self, win: WinId) -> bool {
        let mtm = self.mtm;
        let Some(w) = self.windows.get_mut(&win) else { return false };
        if w.ns.is_some() {
            return true;
        }
        let Some(ui) = w.ui.upgrade() else { return false };
        let Some(host) = ns_view_of(ui.window()) else { return false };
        let Some(nswin) = host.window() else { return false };
        nswin.setTabbingMode(NSWindowTabbingMode::Disallowed);
        nswin.setMinSize(objc2_foundation::NSSize::new(480.0, 320.0));
        let container = NSView::initWithFrame(NSView::alloc(mtm), host.bounds());
        container.setWantsLayer(true);
        if let Some(l) = container.layer() {
            // Above the layer winit's renderer draws the toolbar in.
            l.setZPosition(10.0);
        }
        container.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable | NSAutoresizingMaskOptions::ViewHeightSizable);
        host.addSubview(&container);
        w.ns = Some((nswin.clone(), host, container));
        let current = w.current.clone();
        self.layout(win);
        if let Some(v) = current {
            self.show_view(win, &v);
            if ui.get_address_focused() {
                self.focus_toolbar(win);
            } else {
                self.focus_page(win, &v);
            }
        }
        nswin.makeKeyAndOrderFront(None);
        #[allow(deprecated)]
        NSApplication::sharedApplication(mtm).activateIgnoringOtherApps(true);
        true
    }

    pub fn answer(&mut self, _view: &WKWebView, task: &ProtocolObject<dyn WKURLSchemeTask>, url: &str, html: &str) {
        if STOPPED.with(|s| s.borrow_mut().remove(&ptr(task))) {
            return;
        }
        let Some(u) = nsurl(url) else { return };
        let data = NSData::with_bytes(html.as_bytes());
        let resp = NSURLResponse::initWithURL_MIMEType_expectedContentLength_textEncodingName(
            NSURLResponse::alloc(),
            &u,
            Some(ns_string!("text/html")),
            data.length() as isize,
            Some(ns_string!("utf-8")),
        );
        unsafe {
            task.didReceiveResponse(&resp);
            task.didReceiveData(&data);
            task.didFinish();
        }
    }

    pub fn zoom_window(&self, win: WinId) {
        if let Some((nswin, _, _)) = self.windows.get(&win).and_then(|w| w.ns.as_ref()) {
            nswin.performZoom(None);
        }
    }

    /// For testing (debug.rs): how the window's views sit.
    pub fn geometry(&self, win: WinId) -> serde_json::Value {
        let Some(w) = self.windows.get(&win) else { return serde_json::Value::Null };
        let Some((nswin, host, container)) = &w.ns else { return serde_json::json!({"attached": false}) };
        let r = |f: NSRect| serde_json::json!([f.origin.x, f.origin.y, f.size.width, f.size.height]);
        let layers: Vec<serde_json::Value> = host
            .layer()
            .and_then(|l| unsafe { l.sublayers() })
            .map(|a| a.iter().map(|l| serde_json::json!({"class": l.class().name().to_str().unwrap_or("?"), "z": l.zPosition(), "frame": r(l.frame())})).collect())
            .unwrap_or_default();
        let cur = w.current.as_ref().map(|v| serde_json::json!({"frame": r(v.frame()), "hidden": v.isHidden(), "in_container": unsafe { v.superview() }.is_some_and(|s| ptr(&*s) == ptr(&**container))}));
        serde_json::json!({
            "attached": true,
            "window_frame": r(nswin.frame()),
            "visible": nswin.isVisible(),
            "alpha": nswin.alphaValue(),
            "key": nswin.isKeyWindow(),
            "host_flipped": host.isFlipped(),
            "host_bounds": r(host.bounds()),
            "container": r(container.frame()),
            "host_layers": layers,
            "page": cur,
            "first_responder": nswin.firstResponder().map(|f| f.class().name().to_str().unwrap_or("?").to_string()),
        })
    }

    /// For testing (debug.rs): the toolbar and the page, as images.
    pub fn snapshot(&self, win: WinId, view: Option<&WKWebView>, base: std::path::PathBuf) {
        if let Some(ui) = self.windows.get(&win).and_then(|w| w.ui.upgrade()) {
            if let Ok(img) = ui.window().take_snapshot() {
                super::debug::write_tga(&base.with_extension("bar.tga"), img.width(), img.height(), img.as_bytes());
            }
        }
        if let Some((nswin, _, _)) = self.windows.get(&win).and_then(|w| w.ns.as_ref()) {
            super::debug::capture_window(nswin.windowNumber() as u32, &base.with_extension("window.png"));
        }
        let Some(v) = view else { return };
        let path = base.with_extension("page.tiff");
        let done = block2::RcBlock::new(move |img: *mut objc2_app_kit::NSImage, _e: *mut objc2_foundation::NSError| {
            if let Some(img) = unsafe { img.as_ref() } {
                if let Some(data) = img.TIFFRepresentation() {
                    let _ = std::fs::write(&path, data.to_vec());
                }
            }
        });
        unsafe { v.takeSnapshotWithConfiguration_completionHandler(None, &done) };
    }

    fn private_store(&mut self) -> Retained<WKWebsiteDataStore> {
        let mtm = self.mtm;
        self.private_store.get_or_insert_with(|| unsafe { WKWebsiteDataStore::nonPersistentDataStore(mtm) }).clone()
    }
}

pub(crate) fn ns_view_of(w: &slint::Window) -> Option<Retained<NSView>> {
    use slint::winit_030::winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use slint::winit_030::WinitWindowAccessor;
    let p = w
        .with_winit_window(|ww| match ww.window_handle().ok()?.as_raw() {
            RawWindowHandle::AppKit(h) => Some(h.ns_view),
            _ => None,
        })
        .flatten()?;
    unsafe { Retained::retain(p.as_ptr() as *mut NSView) }
}

fn ns_window_of(w: &slint::Window) -> Option<Retained<NSWindow>> {
    ns_view_of(w)?.window()
}

/// Moves the window with the pointer, from a press in the tab strip.
pub(crate) fn drag_window(ui: &ChromeBar) {
    use slint::winit_030::WinitWindowAccessor;
    ui.window().with_winit_window(|w| {
        let _ = w.drag_window();
    });
}

impl Engine for MacEngine {
    type View = Retained<WKWebView>;

    fn create_view(&mut self, _win: WinId, tab: TabId, private: bool) -> Self::View {
        let mtm = self.mtm;
        let store = if private { self.private_store() } else { unsafe { WKWebsiteDataStore::defaultDataStore(mtm) } };
        let v = unsafe {
            let cfg = WKWebViewConfiguration::new(mtm);
            cfg.setUserContentController(&self.content);
            cfg.setWebsiteDataStore(&store);
            cfg.setURLSchemeHandler_forURLScheme(Some(ProtocolObject::from_ref(&*self.delegate)), ns_string!("kalpa"));
            cfg.setApplicationNameForUserAgent(Some(ns_string!("Version/26.0 Safari/605.1.15")));
            let prefs = cfg.preferences();
            prefs.setElementFullscreenEnabled(true);
            // Inspect Element in the page's menu, as in Safari's Develop menu.
            let yes = NSNumber::new_bool(true);
            let _: () = msg_send![&*prefs, setValue: &*yes, forKey: ns_string!("developerExtrasEnabled")];
            WKWebView::initWithFrame_configuration(WKWebView::alloc(mtm), NSRect::ZERO, &cfg)
        };
        setup_view(&v, &self.delegate);
        self.track(tab, &v);
        v
    }

    fn close_view(&mut self, v: Self::View) {
        if let Some(tab) = tab_of(&v) {
            self.views.remove(&tab);
        }
        VIEW_TABS.with(|m| m.borrow_mut().remove(&ptr(&*v)));
        unsafe {
            v.stopLoading();
            v.setNavigationDelegate(None);
            v.setUIDelegate(None);
        }
        v.removeFromSuperview();
        for w in self.windows.values_mut() {
            if w.current.as_ref().is_some_and(|c| ptr(&**c) == ptr(&*v)) {
                w.current = None;
            }
        }
    }

    fn show_view(&mut self, win: WinId, v: &Self::View) {
        let Some(w) = self.windows.get_mut(&win) else { return };
        if let Some(old) = &w.current {
            if ptr(&**old) != ptr(&**v) {
                old.setHidden(true);
            }
        }
        w.current = Some(v.clone());
        let Some((_, _, container)) = &w.ns else { return };
        let inside = unsafe { v.superview() }.is_some_and(|s| ptr(&*s) == ptr(&**container));
        if !inside {
            container.addSubview(v);
        }
        v.setFrame(container.bounds());
        v.setHidden(false);
    }

    fn load(&mut self, v: &Self::View, url: &str) {
        let Some(u) = nsurl(url) else { return };
        unsafe {
            if url.starts_with("file:") {
                let root = NSURL::fileURLWithPath(ns_string!("/"));
                v.loadFileURL_allowingReadAccessToURL(&u, &root);
            } else {
                v.loadRequest(&NSURLRequest::requestWithURL(&u));
            }
        }
    }

    fn load_html(&mut self, v: &Self::View, html: &str, base_url: &str) {
        let html = NSString::from_str(html);
        unsafe {
            match nsurl(base_url).filter(|_| base_url != "about:blank") {
                // The page stays at its address: reload asks for it again.
                Some(u) => {
                    v.loadSimulatedRequest_responseHTMLString(&NSURLRequest::requestWithURL(&u), &html);
                }
                None => {
                    v.loadHTMLString_baseURL(&html, None);
                }
            }
        }
    }

    fn back(&mut self, v: &Self::View) {
        unsafe { v.goBack() };
    }
    fn forward(&mut self, v: &Self::View) {
        unsafe { v.goForward() };
    }
    fn reload(&mut self, v: &Self::View, bypass_cache: bool) {
        unsafe {
            if bypass_cache {
                v.reloadFromOrigin();
            } else {
                v.reload();
            }
        }
    }
    fn stop(&mut self, v: &Self::View) {
        unsafe { v.stopLoading() };
    }
    fn set_zoom(&mut self, v: &Self::View, zoom: f64) {
        unsafe { v.setPageZoom(zoom) };
    }

    fn find(&mut self, v: &Self::View, text: &str, backwards: bool) {
        let Some(tab) = tab_of(v) else { return };
        unsafe {
            let cfg = WKFindConfiguration::new(self.mtm);
            cfg.setBackwards(backwards);
            cfg.setCaseSensitive(false);
            cfg.setWraps(true);
            let done = block2::RcBlock::new(move |r: std::ptr::NonNull<WKFindResult>| {
                let found = r.as_ref().matchFound();
                post(Ev::Web(tab, WebEvent::FindResult { found, count: None }));
            });
            v.findString_withConfiguration_completionHandler(&NSString::from_str(text), Some(&cfg), &done);
        }
    }

    fn find_clear(&mut self, v: &Self::View) {
        self.eval(v, "window.getSelection && window.getSelection().removeAllRanges()");
    }

    fn eval(&mut self, v: &Self::View, js: &str) {
        unsafe { v.evaluateJavaScript_completionHandler(&NSString::from_str(js), None) };
    }

    fn focus_page(&mut self, win: WinId, v: &Self::View) {
        if let Some((nswin, _, _)) = self.windows.get(&win).and_then(|w| w.ns.as_ref()) {
            nswin.makeFirstResponder(Some(v));
        }
    }

    fn focus_toolbar(&mut self, win: WinId) {
        if let Some((nswin, host, _)) = self.windows.get(&win).and_then(|w| w.ns.as_ref()) {
            nswin.makeFirstResponder(Some(host));
        }
    }

    fn layout(&mut self, win: WinId) {
        let Some(w) = self.windows.get(&win) else { return };
        let (Some(ui), Some((_, host, container))) = (w.ui.upgrade(), &w.ns) else { return };
        let bar = ui.get_bar_height() as f64;
        let b = host.bounds();
        // winit's view counts from the top.
        container.setFrame(NSRect::new(
            objc2_foundation::NSPoint::new(0.0, bar),
            objc2_foundation::NSSize::new(b.size.width, (b.size.height - bar).max(0.0)),
        ));
    }

    fn fetch_icon(&mut self, tab: TabId, v: &Self::View) {
        super::icon::fetch(tab, v);
    }

    fn set_tracker_blocking(&mut self, on: bool) {
        self.blocking = on;
        self.apply_rules();
    }

    fn clear_data(&mut self, what: &[String]) {
        let mut types: Vec<&NSString> = Vec::new();
        unsafe {
            if what.iter().any(|w| w == "cookies") {
                types.extend([
                    WKWebsiteDataTypeCookies,
                    WKWebsiteDataTypeLocalStorage,
                    WKWebsiteDataTypeSessionStorage,
                    WKWebsiteDataTypeIndexedDBDatabases,
                    WKWebsiteDataTypeWebSQLDatabases,
                    WKWebsiteDataTypeServiceWorkerRegistrations,
                ]);
            }
            if what.iter().any(|w| w == "cache") {
                types.extend([WKWebsiteDataTypeDiskCache, WKWebsiteDataTypeMemoryCache, WKWebsiteDataTypeFetchCache, WKWebsiteDataTypeOfflineWebApplicationCache]);
            }
        }
        if types.is_empty() {
            return;
        }
        let set = NSSet::from_slice(&types);
        let done = block2::RcBlock::new(|| {});
        unsafe { WKWebsiteDataStore::defaultDataStore(self.mtm).removeDataOfTypes_modifiedSince_completionHandler(&set, &NSDate::distantPast(), &done) };
    }

    fn clear_site_data(&mut self, domain: &str, reload: Option<&Self::View>) {
        // Records are a registrable domain each ("google.com"), in the
        // default store and, if one is open, the private windows' store.
        // The page is reloaded when both are done, so it can't send the
        // old cookies again.
        let mtm = self.mtm;
        let types = unsafe { WKWebsiteDataStore::allWebsiteDataTypes(mtm) };
        let stores: Vec<_> = std::iter::once(unsafe { WKWebsiteDataStore::defaultDataStore(mtm) }).chain(self.private_store.clone()).collect();
        let left = std::rc::Rc::new(std::cell::Cell::new(stores.len()));
        let reload = reload.cloned();
        let one_done = std::rc::Rc::new(move || {
            left.set(left.get() - 1);
            if left.get() == 0 {
                if let Some(v) = &reload {
                    unsafe { v.reload() };
                }
            }
        });
        for store in stores {
            let (domain, types2, store2, one_done) = (domain.to_string(), types.clone(), store.clone(), one_done.clone());
            let found = block2::RcBlock::new(move |records: std::ptr::NonNull<objc2_foundation::NSArray<objc2_web_kit::WKWebsiteDataRecord>>| {
                let records = unsafe { records.as_ref() };
                let mine: Vec<_> = records.iter().filter(|r| unsafe { r.displayName() }.to_string() == domain).collect();
                if mine.is_empty() {
                    one_done();
                    return;
                }
                let list = objc2_foundation::NSArray::from_retained_slice(&mine);
                let one_done = one_done.clone();
                let done = block2::RcBlock::new(move || one_done());
                unsafe { store2.removeDataOfTypes_forDataRecords_completionHandler(&types2, &list, &done) };
            });
            unsafe { store.fetchDataRecordsOfTypes_completionHandler(&types, &found) };
        }
    }

    fn show_site_info(&mut self, win: WinId, ui: &ChromeBar, info: &kalpa_browser::browser::SiteInfo) {
        let Some((_, host, _)) = self.windows.get(&win).and_then(|w| w.ns.clone()) else { return };
        let at = objc2_foundation::NSRect::new(
            objc2_foundation::NSPoint::new(ui.get_lock_x() as f64, ui.get_lock_y() as f64),
            objc2_foundation::NSSize::new(ui.get_lock_width() as f64, ui.get_lock_height() as f64),
        );
        super::site_info::show(self.mtm, win, &host, at, info);
    }

    fn open_file(&mut self, path: &str) {
        let u = NSURL::fileURLWithPath(&NSString::from_str(path));
        NSWorkspace::sharedWorkspace().openURL(&u);
    }

    fn reveal_file(&mut self, path: &str) {
        let u = NSURL::fileURLWithPath(&NSString::from_str(path));
        let list = objc2_foundation::NSArray::from_retained_slice(&[u]);
        NSWorkspace::sharedWorkspace().activateFileViewerSelectingURLs(&list);
    }

    fn cancel_download(&mut self, id: u64) {
        DOWNLOADS.with(|m| {
            if let Some((_, (_, d, _, _))) = m.borrow().iter().find(|(_, (i, ..))| *i == id) {
                unsafe { d.cancel(None) };
            }
        });
    }

    fn show_suggestions(&mut self, win: WinId, ui: &ChromeBar, items: &[Suggestion], current: i32) {
        let Some(w) = self.windows.get_mut(&win) else { return };
        if w.popup.is_none() {
            let Ok(p) = SuggestWindow::new() else { return };
            p.set_items(ModelRc::from(w.popup_model.clone()));
            p.on_pick(move |i| post(Ev::Ui(win, UiEvent::PickSuggestion(i))));
            w.popup = Some(p);
        }
        let p = w.popup.as_ref().unwrap();
        let same = w.popup_model.row_count() == items.len() && w.popup_model.iter().zip(items).all(|(a, b)| a == *b);
        if !same {
            w.popup_model.set_vec(items.to_vec());
        }
        p.set_current(current);
        let scale = ui.window().scale_factor();
        let pos = ui.window().position();
        let x = pos.x as f32 + (ui.get_omni_x() - 6.0) * scale;
        let y = pos.y as f32 + (ui.get_omni_y() + 4.0) * scale;
        let width = ui.get_omni_width() + 12.0;
        let height = items.len() as f32 * 38.0 + 12.0;
        p.window().set_size(slint::LogicalSize::new(width, height));
        p.window().set_position(slint::PhysicalPosition::new(x as i32, y as i32));
        if !w.popup_shown {
            let _ = p.show();
            w.popup_shown = true;
            w.popup_child = false;
        }
        if let Some(pw) = ns_window_of(p.window()) {
            // Already made: keep it on the window, which keeps the keyboard.
            if !w.popup_child {
                w.popup_child = false;
            }
            pw.orderFront(None);
        }
    }

    fn hide_suggestions(&mut self, win: WinId) {
        let Some(w) = self.windows.get_mut(&win) else { return };
        if !w.popup_shown {
            return;
        }
        w.popup_shown = false;
        if let Some(p) = &w.popup {
            if let (Some((main, _, _)), Some(pw)) = (&w.ns, ns_window_of(p.window())) {
                main.removeChildWindow(&pw);
            }
            w.popup_child = false;
            let _ = p.hide();
        }
    }

    fn show_menu(&mut self, win: WinId, ui: &ChromeBar) {
        let Some((_, host, _)) = self.windows.get(&win).and_then(|w| w.ns.clone()) else { return };
        let at = objc2_foundation::NSPoint::new(ui.get_menu_x() as f64, ui.get_menu_y() as f64 + 4.0);
        let private = self.windows.get(&win).is_some_and(|w| w.private);
        // A pop-up menu runs its own loop: after the queue.
        later(move || super::menu::pop_up(&host, at, private));
    }

    fn passkey_prompt(&mut self, _win: WinId, v: &Self::View, req: u64, p: &Prompt) {
        super::passkeys::prompt(self.mtm, v, req, p);
    }

    fn passkey_dismiss(&mut self, req: u64) {
        super::passkeys::dismiss(req);
        super::phone::dismiss(req);
    }

    fn can_use_phone(&mut self) -> bool {
        true
    }

    fn passkey_phone(&mut self, _win: WinId, v: &Self::View, req: u64, p: &Prompt, phone: kalpa_browser::hybrid::Phone) {
        super::phone::start(self.mtm, v, req, p, phone);
    }

    fn passkey_reply(&mut self, req: u64, json: &str) {
        super::passkeys::reply(req, json);
    }

    fn can_verify_user(&mut self) -> bool {
        super::passkeys::can_verify()
    }

    fn create_window(&mut self, win: WinId, ui: &ChromeBar, private: bool) {
        let _ = ui.show();
        self.windows.insert(
            win,
            MacWin {
                ui: ui.as_weak(),
                private,
                ns: None,
                current: None,
                popup: None,
                popup_model: Rc::new(VecModel::default()),
                popup_shown: false,
                popup_child: false,
                full_screen: false,
            },
        );
        self.attach(win);
    }

    fn close_window(&mut self, win: WinId) {
        self.hide_suggestions(win);
        if let Some(w) = self.windows.remove(&win) {
            if let Some(ui) = w.ui.upgrade() {
                let _ = ui.hide();
            }
            if let Some((_, _, container)) = &w.ns {
                container.removeFromSuperview();
            }
        }
        if !self.windows.values().any(|w| w.private) {
            // The next private window starts with nothing.
            self.private_store = None;
        }
    }

    fn quit(&mut self) {
        let _ = slint::quit_event_loop();
    }
}

/// Opens a link the page can't (mailto:, tel:, an app's own scheme).
pub(crate) fn open_elsewhere(u: &NSURL) {
    NSWorkspace::sharedWorkspace().openURL(u);
}

#[allow(dead_code)]
fn _assert_any(_: &AnyObject) {}
