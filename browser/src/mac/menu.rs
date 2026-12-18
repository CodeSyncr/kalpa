//! The Mac's menu bar, with the usual browser shortcuts, and the toolbar's
//! "more" menu.

use super::act;
use kalpa_browser::browser::Action;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObject, NSObjectProtocol, Sel};
use objc2::{define_class, msg_send, sel, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{NSApplication, NSEventModifierFlags, NSMenu, NSMenuItem, NSView};
use objc2_foundation::{ns_string, NSAppleEventDescriptor, NSAppleEventManager, NSPoint, NSString};
use std::cell::OnceCell;

/// Every action a menu item can run; its tag is the index.
pub(crate) const ACTIONS: &[Action] = &[
    Action::NewTab,
    Action::NewWindow,
    Action::NewPrivateWindow,
    Action::CloseTab,
    Action::CloseWindow,
    Action::ReopenClosedTab,
    Action::FocusAddress,
    Action::Reload,
    Action::ForceReload,
    Action::Stop,
    Action::Back,
    Action::Forward,
    Action::Home,
    Action::ZoomIn,
    Action::ZoomOut,
    Action::ZoomReset,
    Action::Find,
    Action::FindNext,
    Action::FindPrevious,
    Action::ToggleBookmarksBar,
    Action::BookmarkPage,
    Action::ShowHistory,
    Action::ShowBookmarks,
    Action::ShowDownloads,
    Action::ShowSettings,
    Action::NextTab,
    Action::PreviousTab,
    Action::Tab(0),
    Action::Tab(1),
    Action::Tab(2),
    Action::Tab(3),
    Action::Tab(4),
    Action::Tab(5),
    Action::Tab(6),
    Action::Tab(7),
    Action::Tab(8),
    Action::Quit,
];

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "KalpaMenuTarget"]
    struct MenuTarget;

    unsafe impl NSObjectProtocol for MenuTarget {}

    impl MenuTarget {
        #[unsafe(method(run:))]
        fn run(&self, sender: &NSMenuItem) {
            if let Some(a) = ACTIONS.get(sender.tag() as usize) {
                act(*a);
            }
        }
    }
);

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "KalpaUrlHandler"]
    struct UrlHandler;

    unsafe impl NSObjectProtocol for UrlHandler {}

    impl UrlHandler {
        /// A link opened in another app, with Kalpa Browser the default.
        #[unsafe(method(handleGetURL:withReplyEvent:))]
        fn get_url(&self, event: &NSAppleEventDescriptor, _reply: &NSAppleEventDescriptor) {
            let key: u32 = u32::from_be_bytes(*b"----");
            let d: Option<Retained<NSAppleEventDescriptor>> = unsafe { msg_send![event, paramDescriptorForKeyword: key] };
            let url = d.and_then(|d| unsafe { d.stringValue() });
            if let Some(u) = url {
                super::open_url(u.to_string());
            }
        }
    }
);

thread_local! {
    static TARGET: OnceCell<Retained<MenuTarget>> = const { OnceCell::new() };
    static URLS: OnceCell<Retained<UrlHandler>> = const { OnceCell::new() };
}

/// Links from other apps; before the app has finished starting, so the one
/// it was started for isn't missed.
pub fn listen_for_links() {
    let mtm = MainThreadMarker::new().unwrap();
    let h = URLS.with(|u| {
        u.get_or_init(|| {
            let this = UrlHandler::alloc(mtm).set_ivars(());
            unsafe { msg_send![super(this), init] }
        })
        .clone()
    });
    let gurl = u32::from_be_bytes(*b"GURL");
    let m = NSAppleEventManager::sharedAppleEventManager();
    let s = sel!(handleGetURL:withReplyEvent:);
    let _: () = unsafe { msg_send![&*m, setEventHandler: &*h, andSelector: s, forEventClass: gurl, andEventID: gurl] };
}

fn target(mtm: MainThreadMarker) -> Retained<MenuTarget> {
    TARGET.with(|t| {
        t.get_or_init(|| {
            let this = MenuTarget::alloc(mtm).set_ivars(());
            unsafe { msg_send![super(this), init] }
        })
        .clone()
    })
}

const CMD: NSEventModifierFlags = NSEventModifierFlags::Command;

struct Builder {
    mtm: MainThreadMarker,
    menu: Retained<NSMenu>,
}

impl Builder {
    fn new(mtm: MainThreadMarker, title: &str) -> Self {
        let menu = NSMenu::initWithTitle(NSMenu::alloc(mtm), &NSString::from_str(title));
        Builder { mtm, menu }
    }

    /// An item for one of the browser's actions.
    fn act(self, title: &str, a: Action, key: &str, mods: NSEventModifierFlags) -> Self {
        let tag = ACTIONS.iter().position(|x| *x == a).expect("the action has a tag");
        let item = unsafe { NSMenuItem::initWithTitle_action_keyEquivalent(NSMenuItem::alloc(self.mtm), &NSString::from_str(title), Some(sel!(run:)), &NSString::from_str(key)) };
        item.setKeyEquivalentModifierMask(mods);
        unsafe { item.setTarget(Some(&target(self.mtm))) };
        item.setTag(tag as isize);
        self.menu.addItem(&item);
        self
    }

    /// An item for AppKit's responder chain (copy:, paste:, …).
    fn sys(self, title: &str, action: Sel, key: &str, mods: NSEventModifierFlags) -> Self {
        let item = unsafe { NSMenuItem::initWithTitle_action_keyEquivalent(NSMenuItem::alloc(self.mtm), &NSString::from_str(title), Some(action), &NSString::from_str(key)) };
        item.setKeyEquivalentModifierMask(mods);
        self.menu.addItem(&item);
        self
    }

    fn sep(self) -> Self {
        self.menu.addItem(&NSMenuItem::separatorItem(self.mtm));
        self
    }

    fn sub(self, b: Builder) -> Self {
        let item = NSMenuItem::new(self.mtm);
        item.setSubmenu(Some(&b.menu));
        self.menu.addItem(&item);
        self
    }
}

/// The menu bar, once the app has started.
pub fn install() {
    let mtm = MainThreadMarker::new().unwrap();
    let app = NSApplication::sharedApplication(mtm);
    let shift = CMD | NSEventModifierFlags::Shift;
    let opt = CMD | NSEventModifierFlags::Option;
    let none = NSEventModifierFlags::empty();

    let services = Builder::new(mtm, "Services");
    app.setServicesMenu(Some(&services.menu));
    let app_menu = Builder::new(mtm, "Kalpa Browser")
        .sys("About Kalpa Browser", sel!(orderFrontStandardAboutPanel:), "", none)
        .sep()
        .act("Settings…", Action::ShowSettings, ",", CMD)
        .sep()
        .sub({
            let b = services;
            b
        })
        .sep()
        .sys("Hide Kalpa Browser", sel!(hide:), "h", CMD)
        .sys("Hide Others", sel!(hideOtherApplications:), "h", opt)
        .sys("Show All", sel!(unhideAllApplications:), "", none)
        .sep()
        .act("Quit Kalpa Browser", Action::Quit, "q", CMD);
    if let Some(item) = app_menu.menu.itemArray().iter().find(|i| i.submenu().is_some_and(|s| s.title().to_string() == "Services")) {
        item.setTitle(ns_string!("Services"));
    }

    let file = Builder::new(mtm, "File")
        .act("New Tab", Action::NewTab, "t", CMD)
        .act("New Window", Action::NewWindow, "n", CMD)
        .act("New Private Window", Action::NewPrivateWindow, "n", shift)
        .act("Reopen Closed Tab", Action::ReopenClosedTab, "t", shift)
        .act("Open Location…", Action::FocusAddress, "l", CMD)
        .sep()
        .act("Close Tab", Action::CloseTab, "w", CMD)
        .act("Close Window", Action::CloseWindow, "w", shift);

    let edit = Builder::new(mtm, "Edit")
        .sys("Undo", sel!(undo:), "z", CMD)
        .sys("Redo", sel!(redo:), "z", shift)
        .sep()
        .sys("Cut", sel!(cut:), "x", CMD)
        .sys("Copy", sel!(copy:), "c", CMD)
        .sys("Paste", sel!(paste:), "v", CMD)
        .sys("Paste and Match Style", sel!(pasteAsPlainText:), "v", opt | NSEventModifierFlags::Shift)
        .sys("Select All", sel!(selectAll:), "a", CMD)
        .sep()
        .act("Find…", Action::Find, "f", CMD)
        .act("Find Next", Action::FindNext, "g", CMD)
        .act("Find Previous", Action::FindPrevious, "g", shift);

    let view = Builder::new(mtm, "View")
        .act("Always Show Bookmarks Bar", Action::ToggleBookmarksBar, "b", shift)
        .sep()
        .act("Reload Page", Action::Reload, "r", CMD)
        .act("Reload Without Cache", Action::ForceReload, "r", shift)
        .act("Stop", Action::Stop, ".", CMD)
        .sep()
        .act("Actual Size", Action::ZoomReset, "0", CMD)
        .act("Zoom In", Action::ZoomIn, "=", CMD)
        .act("Zoom Out", Action::ZoomOut, "-", CMD)
        .sep()
        .sys("Enter Full Screen", sel!(toggleFullScreen:), "f", CMD | NSEventModifierFlags::Control);

    let history = Builder::new(mtm, "History")
        .act("Back", Action::Back, "[", CMD)
        .act("Forward", Action::Forward, "]", CMD)
        .act("Home", Action::Home, "h", shift)
        .sep()
        .act("Show All History", Action::ShowHistory, "y", CMD);

    let bookmarks = Builder::new(mtm, "Bookmarks")
        .act("Bookmark This Page", Action::BookmarkPage, "d", CMD)
        .act("Show All Bookmarks", Action::ShowBookmarks, "b", opt);

    let mut window = Builder::new(mtm, "Window")
        .sys("Minimize", sel!(performMiniaturize:), "m", CMD)
        .sys("Zoom", sel!(performZoom:), "", none)
        .sep()
        .act("Show Next Tab", Action::NextTab, "}", CMD)
        .act("Show Previous Tab", Action::PreviousTab, "{", CMD)
        .sep()
        .act("Downloads", Action::ShowDownloads, "l", opt)
        .sep();
    for i in 0..9usize {
        let title = if i == 8 { "Last Tab".to_string() } else { format!("Tab {}", i + 1) };
        window = window.act(&title, Action::Tab(i), &(i + 1).to_string(), CMD);
    }
    app.setWindowsMenu(Some(&window.menu));

    let bar = Builder::new(mtm, "").sub(app_menu).sub(file).sub(edit).sub(view).sub(history).sub(bookmarks).sub(window);
    app.setMainMenu(Some(&bar.menu));
}

/// The toolbar's "more" menu, under its button (`at` in the window's view).
pub fn pop_up(host: &NSView, at: NSPoint, _private: bool) {
    let mtm = MainThreadMarker::new().unwrap();
    let shift = CMD | NSEventModifierFlags::Shift;
    let opt = CMD | NSEventModifierFlags::Option;
    let none = NSEventModifierFlags::empty();
    let m = Builder::new(mtm, "")
        .act("New Tab", Action::NewTab, "t", CMD)
        .act("New Window", Action::NewWindow, "n", CMD)
        .act("New Private Window", Action::NewPrivateWindow, "n", shift)
        .sep()
        .act("History", Action::ShowHistory, "y", CMD)
        .act("Bookmarks", Action::ShowBookmarks, "b", opt)
        .act("Downloads", Action::ShowDownloads, "l", opt)
        .sep()
        .act("Zoom In", Action::ZoomIn, "=", CMD)
        .act("Zoom Out", Action::ZoomOut, "-", CMD)
        .act("Actual Size", Action::ZoomReset, "0", CMD)
        .sep()
        .act("Find…", Action::Find, "f", CMD)
        .act("Bookmark This Page", Action::BookmarkPage, "d", CMD)
        .act("Reopen Closed Tab", Action::ReopenClosedTab, "t", shift)
        .sep()
        .act("Settings", Action::ShowSettings, ",", CMD)
        .act("Quit", Action::Quit, "", none);
    m.menu.popUpMenuPositioningItem_atLocation_inView(None, at, Some(host));
}

#[allow(dead_code)]
fn _unused(_: &AnyObject) {}
