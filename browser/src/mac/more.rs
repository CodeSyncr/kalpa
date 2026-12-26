//! The browser's menu on the Mac, under the ⋮ button: the toolbar's own
//! MenuWindow, drawn as on Kalpa, in a child window that never takes the
//! keyboard from the browser window (ADR-0037).
//!
//! AppKit sends the pointer's moves only to the key window, so while the
//! menu is open a local event monitor hands it the pointer, its clicks and
//! its keys (Up, Down, Return, Escape). A click anywhere else closes it,
//! as a click outside an NSMenu does, and the click goes no further.

use super::engine::{ns_window_of, MacEngine};
use super::{post, Ev};
use kalpa_browser::browser::{self, Action, Browser, Keys, WinId};
use kalpa_browser::{ChromeBar, MenuEntry, MenuWindow};
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_app_kit::{NSColor, NSEvent, NSEventMask, NSEventType, NSWindow, NSWindowOrderingMode};
use objc2_foundation::{MainThreadMarker, NSRect};
use slint::platform::{PointerEventButton, WindowEvent};
use slint::{ComponentHandle, LogicalPosition, Model, ModelRc, VecModel};
use std::cell::RefCell;
use std::ptr::NonNull;
use std::rc::Rc;
use std::time::Duration;

/// What the menu asks of the browser, after the event that asked.
#[derive(Clone, Copy, Debug)]
pub enum MenuEv {
    Pick(usize),
    /// -1 smaller, 0 actual size, 1 larger.
    Zoom(i32),
    FullScreen,
    Close,
}

struct Open {
    win: WinId,
    ui: slint::Weak<ChromeBar>,
    parent: Retained<NSWindow>,
    /// The browser window's frame when the menu opened: moved or resized,
    /// the menu closes.
    parent_frame: NSRect,
    menu: MenuWindow,
    rows: Rc<VecModel<MenuEntry>>,
    acts: Vec<Option<Action>>,
    /// The menu's own window, once winit has made it and it hangs on the
    /// browser window.
    ns: Option<Retained<NSWindow>>,
    monitor: Option<Retained<AnyObject>>,
    /// The browser was the app in front when the menu opened: once it
    /// isn't, the menu closes.
    active: bool,
    /// The pointer is over the menu; a button went down in it.
    inside: bool,
    pressed: bool,
}

thread_local! {
    static OPEN: RefCell<Option<Open>> = const { RefCell::new(None) };
}

/// Whether a menu is open, in any window.
pub fn is_open() -> bool {
    OPEN.with(|o| o.borrow().is_some())
}

/// Opens window `win`'s menu under its ⋮ button, or closes it if open.
pub fn toggle(win: WinId, ui: &ChromeBar, parent: &Retained<NSWindow>, private: bool) {
    let again = OPEN.with(|o| o.borrow().as_ref().is_some_and(|m| m.win == win));
    close();
    if again {
        return;
    }
    let (rows, acts): (Vec<MenuEntry>, Vec<Option<Action>>) =
        browser::more_menu(Keys::Mac, ui.get_show_bookmarks(), &ui.get_zoom_label()).into_iter().unzip();
    let height = browser::menu_height(&rows);
    let Ok(menu) = MenuWindow::new() else { return };
    let rows = Rc::new(VecModel::from(rows));
    menu.set_items(ModelRc::from(rows.clone()));
    menu.set_icons(true);
    menu.set_private(private);
    menu.on_pick(|n| soon(MenuEv::Pick(n.max(0) as usize)));
    menu.on_zoom(|d| soon(MenuEv::Zoom(d)));
    menu.on_toggle_full_screen(|| soon(MenuEv::FullScreen));

    // Its right edge under the button's, just below it.
    let scale = ui.window().scale_factor();
    let pos = ui.window().position();
    let x = pos.x as f32 + (ui.get_menu_x() + 32.0 - browser::MENU_WIDTH) * scale;
    let y = pos.y as f32 + (ui.get_menu_y() + 4.0) * scale;
    menu.window().set_size(slint::LogicalSize::new(browser::MENU_WIDTH, height));
    menu.window().set_position(slint::PhysicalPosition::new(x.round() as i32, y.round() as i32));
    if menu.show().is_err() {
        return;
    }
    ui.set_menu_open(true);
    let monitor = watch();
    OPEN.with(|o| {
        *o.borrow_mut() = Some(Open {
            win,
            ui: ui.as_weak(),
            parent: parent.clone(),
            parent_frame: parent.frame(),
            menu,
            rows,
            acts,
            ns: None,
            monitor,
            active: objc2_app_kit::NSApplication::sharedApplication(MainThreadMarker::new().unwrap()).isActive(),
            inside: false,
            pressed: false,
        })
    });
    hang();
}

/// Closes the menu, if one is open.
pub fn close() {
    let Some(o) = OPEN.with(|o| o.borrow_mut().take()) else { return };
    if let Some(m) = &o.monitor {
        unsafe { NSEvent::removeMonitor(m) };
    }
    if let Some(ns) = &o.ns {
        o.parent.removeChildWindow(ns);
    }
    let _ = o.menu.hide();
    if let Some(ui) = o.ui.upgrade() {
        ui.set_menu_open(false);
    }
}

/// Closes window `win`'s menu, if it is open.
pub fn close_in(win: WinId) {
    if OPEN.with(|o| o.borrow().as_ref().is_some_and(|m| m.win == win)) {
        close();
    }
}

/// Each tick while the menu is open: hangs it on the browser window once
/// winit has made it, keeps its zoom row's label up to date, and closes it
/// when the browser isn't the app in front or the window moved.
pub fn tick(app_active: bool) {
    if !is_open() {
        return;
    }
    let gone = OPEN.with(|o| {
        o.borrow().as_ref().is_some_and(|m| {
            let (a, b) = (m.parent.frame(), m.parent_frame);
            let moved = a.origin.x != b.origin.x || a.origin.y != b.origin.y || a.size.width != b.size.width || a.size.height != b.size.height;
            moved || (m.active && !app_active)
        })
    });
    if gone {
        close();
        return;
    }
    hang();
    refresh();
}

/// What the menu asked, now that the event that asked is over.
pub fn handle(b: &mut Browser<MacEngine>, e: MenuEv) {
    let Some((win, parent)) = OPEN.with(|o| o.borrow().as_ref().map(|m| (m.win, m.parent.clone()))) else { return };
    match e {
        MenuEv::Pick(n) => {
            let act = OPEN.with(|o| o.borrow().as_ref().and_then(|m| m.acts.get(n).copied().flatten()));
            close();
            if let Some(a) = act {
                super::act_in(b, win, a);
            }
        }
        MenuEv::Zoom(d) => {
            let a = match d {
                ..0 => Action::ZoomOut,
                0 => Action::ZoomReset,
                _ => Action::ZoomIn,
            };
            b.action(win, a);
            refresh();
        }
        MenuEv::FullScreen => {
            close();
            parent.toggleFullScreen(None);
        }
        MenuEv::Close => close(),
    }
}

/// Posts `e` once the event being handled (the pointer's, a key's) is
/// over: the menu may close, and its window go, in answer.
fn soon(e: MenuEv) {
    slint::Timer::single_shot(Duration::ZERO, move || post(Ev::Menu(e)));
}

/// Hangs the menu's window on the browser window, which keeps the keyboard.
fn hang() {
    OPEN.with(|o| {
        let mut o = o.borrow_mut();
        let Some(m) = o.as_mut() else { return };
        if m.ns.is_some() {
            return;
        }
        let Some(ns) = ns_window_of(m.menu.window()) else { return };
        unsafe { m.parent.addChildWindow_ordered(&ns, NSWindowOrderingMode::Above) };
        ns.setOpaque(false);
        ns.setBackgroundColor(Some(&NSColor::clearColor()));
        ns.setHasShadow(true);
        if let Some(cv) = ns.contentView() {
            cv.setWantsLayer(true);
            if let Some(l) = cv.layer() {
                l.setCornerRadius(12.0);
                l.setMasksToBounds(true);
            }
        }
        m.parent.makeKeyWindow();
        m.ns = Some(ns);
    });
}

/// The zoom row's label: the page's zoom.
fn refresh() {
    OPEN.with(|o| {
        let o = o.borrow();
        let Some(m) = o.as_ref() else { return };
        let Some(ui) = m.ui.upgrade() else { return };
        let label = ui.get_zoom_label();
        let label: slint::SharedString = if label.is_empty() { "100%".into() } else { label };
        for i in 0..m.rows.row_count() {
            if let Some(mut e) = m.rows.row_data(i) {
                if e.zoom && e.label != label {
                    e.label = label.clone();
                    m.rows.set_row_data(i, e);
                }
            }
        }
    });
}

/// A local event monitor, for as long as the menu is open.
fn watch() -> Option<Retained<AnyObject>> {
    let mask = NSEventMask::MouseMoved
        | NSEventMask::LeftMouseDown
        | NSEventMask::LeftMouseUp
        | NSEventMask::LeftMouseDragged
        | NSEventMask::RightMouseDown
        | NSEventMask::OtherMouseDown
        | NSEventMask::ScrollWheel
        | NSEventMask::KeyDown;
    let block = block2::RcBlock::new(|e: NonNull<NSEvent>| -> *mut NSEvent {
        if on_event(unsafe { e.as_ref() }) {
            e.as_ptr()
        } else {
            std::ptr::null_mut()
        }
    });
    unsafe { NSEvent::addLocalMonitorForEventsMatchingMask_handler(mask, &block) }
}

// macOS virtual key codes.
const KEY_RETURN: u16 = 36;
const KEY_ENTER: u16 = 76;
const KEY_ESCAPE: u16 = 53;
const KEY_DOWN: u16 = 125;
const KEY_UP: u16 = 126;

/// One event while the menu is open; false keeps it from going further.
fn on_event(ev: &NSEvent) -> bool {
    // The menu, and where the pointer is on it, in its logical pixels.
    let Some((menu, at, inside, was_inside, pressed)) = OPEN.with(|o| {
        let o = o.try_borrow().ok()?;
        let m = o.as_ref()?;
        let f = m.ns.as_ref()?.frame();
        // The event's place on the screen: a window's events have it in
        // the window.
        let mtm = MainThreadMarker::new()?;
        let p = match ev.window(mtm) {
            Some(w) => w.convertPointToScreen(ev.locationInWindow()),
            None => ev.locationInWindow(),
        };
        let at = LogicalPosition::new((p.x - f.origin.x) as f32, (f.origin.y + f.size.height - p.y) as f32);
        let inside = at.x >= 0.0 && at.y >= 0.0 && (at.x as f64) < f.size.width && (at.y as f64) < f.size.height;
        Some((m.menu.clone_strong(), at, inside, m.inside, m.pressed))
    }) else {
        return true;
    };
    let set = |inside: bool, pressed: bool| {
        OPEN.with(|o| {
            if let Some(m) = o.borrow_mut().as_mut() {
                m.inside = inside;
                m.pressed = pressed;
            }
        })
    };
    let w = menu.window();
    match ev.r#type() {
        NSEventType::MouseMoved | NSEventType::LeftMouseDragged => {
            if inside {
                if menu.get_current() >= 0 {
                    menu.set_current(-1);
                }
                w.dispatch_event(WindowEvent::PointerMoved { position: at });
            } else if was_inside {
                w.dispatch_event(WindowEvent::PointerExited);
            }
            set(inside, pressed);
            !inside && !pressed
        }
        NSEventType::LeftMouseDown if inside => {
            w.dispatch_event(WindowEvent::PointerPressed { position: at, button: PointerEventButton::Left });
            set(inside, true);
            false
        }
        NSEventType::LeftMouseUp if pressed => {
            set(inside, false);
            w.dispatch_event(WindowEvent::PointerReleased { position: at, button: PointerEventButton::Left });
            false
        }
        NSEventType::LeftMouseUp => true,
        NSEventType::LeftMouseDown | NSEventType::RightMouseDown | NSEventType::OtherMouseDown => {
            if !inside {
                soon(MenuEv::Close);
            }
            false
        }
        NSEventType::ScrollWheel => {
            if !inside {
                soon(MenuEv::Close);
            }
            !inside
        }
        NSEventType::KeyDown => match ev.keyCode() {
            KEY_ESCAPE => {
                soon(MenuEv::Close);
                false
            }
            KEY_UP | KEY_DOWN => {
                step(&menu, if ev.keyCode() == KEY_DOWN { 1 } else { -1 });
                false
            }
            KEY_RETURN | KEY_ENTER => {
                let n = menu.get_current();
                if n >= 0 {
                    soon(MenuEv::Pick(n as usize));
                }
                false
            }
            _ => {
                // A shortcut, or typing: the menu goes, the key goes on.
                soon(MenuEv::Close);
                true
            }
        },
        _ => true,
    }
}

/// Up or Down: the next row that does something.
fn step(menu: &MenuWindow, by: i32) {
    let usable: Vec<bool> = OPEN.with(|o| o.borrow().as_ref().map(|m| m.acts.iter().map(Option::is_some).collect()).unwrap_or_default());
    let n = usable.len() as i32;
    if n == 0 {
        return;
    }
    let mut k = menu.get_current();
    if k < 0 && by < 0 {
        k = n;
    }
    for _ in 0..n {
        k = (k + by).rem_euclid(n);
        if usable[k as usize] {
            menu.set_current(k);
            return;
        }
    }
}

/// For testing (debug.rs): the menu's window, to post events to.
pub fn debug_window() -> Option<Retained<NSWindow>> {
    OPEN.with(|o| o.borrow().as_ref().and_then(|m| m.ns.clone()))
}

/// For testing (debug.rs): the highlighted row and the rows' labels.
pub fn debug_state() -> Option<(i32, Vec<String>)> {
    OPEN.with(|o| {
        o.borrow().as_ref().map(|m| (m.menu.get_current(), m.rows.iter().map(|e| e.label.to_string()).collect()))
    })
}

/// For testing (debug.rs): the menu as Slint draws it.
pub fn debug_snapshot(path: &std::path::Path) {
    OPEN.with(|o| {
        if let Some(m) = o.borrow().as_ref() {
            if let Ok(img) = m.menu.window().take_snapshot() {
                super::debug::write_tga(path, img.width(), img.height(), img.as_bytes());
            }
        }
    });
}
