//! A way to drive the browser from outside, for testing it: with
//! KALPA_BROWSER_DEBUG=<dir>, it reads commands from <dir>/cmd (one a line;
//! the file is consumed) and writes what it was asked for into <dir>.
//!
//!   go TEXT          what Enter in the address field does
//!   type TEXT        typing in the address field (suggestions)
//!   act NAME         a menu action: NewTab, Back, Tab(2), …
//!   eval JS          runs JS in the page
//!   shot NAME        NAME-bar.tga (the toolbar) and NAME-page.tiff
//!   state            state.json: windows, tabs, the address field
//!   quit

use super::engine::MacEngine;
use super::menu::ACTIONS;
use kalpa_browser::browser::{Browser, Engine, UiEvent};
use std::path::PathBuf;

thread_local! {
    static DIR: Option<PathBuf> = std::env::var_os("KALPA_BROWSER_DEBUG").map(PathBuf::from);
}

pub fn poll(b: &mut Browser<MacEngine>) {
    let Some(dir) = DIR.with(|d| d.clone()) else { return };
    let cmd = dir.join("cmd");
    let Ok(text) = std::fs::read_to_string(&cmd) else { return };
    let _ = std::fs::remove_file(&cmd);
    for line in text.lines() {
        let (verb, arg) = line.split_once(' ').unwrap_or((line, ""));
        let win = b.engine.key_window().unwrap_or(b.focused);
        match verb {
            "go" => b.ui_event(win, UiEvent::Navigate(arg.into())),
            "type" => {
                if let Some(w) = b.win(win) {
                    w.ui.set_address(arg.into());
                }
                b.ui_event(win, UiEvent::Typed(arg.into()));
            }
            "act" => {
                if let Some(a) = ACTIONS.iter().find(|a| format!("{a:?}") == arg) {
                    super::act(*a);
                }
            }
            "eval" => {
                if let Some(w) = b.win(win) {
                    if let Some(t) = w.tabs.get(w.active) {
                        let v = t.view.clone();
                        b.engine.eval(&v, arg);
                    }
                }
            }
            "shot" => {
                if let Some(w) = b.win(win) {
                    let v = w.tabs.get(w.active).map(|t| t.view.clone());
                    b.engine.snapshot(win, v.as_deref(), dir.join(arg));
                }
            }
            "state" => {
                let wins: Vec<_> = b
                    .windows
                    .iter()
                    .map(|w| {
                        serde_json::json!({
                            "id": w.id,
                            "private": w.private,
                            "active": w.active,
                            "address": w.ui.get_address().to_string(),
                            "address_focused": w.ui.get_address_focused(),
                            "bar_height": w.ui.get_bar_height(),
                            "suggestion": w.ui.get_suggestion(),
                            "finding": w.ui.get_finding(),
                            "find_status": w.ui.get_find_status().to_string(),
                            "info": w.ui.get_info_text().to_string(),
                            "geometry": b.engine.geometry(w.id),
                            "tabs": w.tabs.iter().map(|t| serde_json::json!({
                                "title": t.title, "url": t.url, "loading": t.loading,
                                "progress": t.progress, "zoom": t.zoom, "back": t.can_back, "forward": t.can_forward,
                            })).collect::<Vec<_>>(),
                        })
                    })
                    .collect();
                let s = serde_json::json!({
                    "focused": b.focused,
                    "windows": wins,
                    "bookmarks": b.profile.bookmarks.iter().map(|x| &x.url).collect::<Vec<_>>(),
                    "downloads": b.profile.downloads.iter().map(|d| serde_json::json!({"path": d.path, "state": d.state, "received": d.received, "size": d.size})).collect::<Vec<_>>(),
                    "history": b.profile.history.recent(10).iter().map(|v| &v.url).collect::<Vec<_>>(),
                });
                let _ = std::fs::write(dir.join("state.json"), serde_json::to_string_pretty(&s).unwrap_or_default());
            }
            "quit" => super::act(kalpa_browser::browser::Action::Quit),
            _ => {}
        }
    }
}

/// An uncompressed 32-bit TGA (sips turns it into a PNG).
pub fn write_tga(path: &std::path::Path, w: u32, h: u32, rgba: &[u8]) {
    let mut out = Vec::with_capacity(18 + rgba.len());
    out.extend_from_slice(&[0, 0, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    out.extend_from_slice(&(w as u16).to_le_bytes());
    out.extend_from_slice(&(h as u16).to_le_bytes());
    out.extend_from_slice(&[32, 0x28]);
    for p in rgba.chunks_exact(4) {
        out.extend_from_slice(&[p[2], p[1], p[0], p[3]]);
    }
    let _ = std::fs::write(path, out);
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Rect {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
}

#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    fn CGWindowListCreateImage(bounds: Rect, list: u32, window: u32, image: u32) -> *mut std::ffi::c_void;
    fn CGImageRelease(img: *mut std::ffi::c_void);
}

#[link(name = "ImageIO", kind = "framework")]
extern "C" {
    fn CGImageDestinationCreateWithURL(url: *const std::ffi::c_void, ty: *const std::ffi::c_void, count: usize, opts: *const std::ffi::c_void) -> *mut std::ffi::c_void;
    fn CGImageDestinationAddImage(d: *mut std::ffi::c_void, img: *mut std::ffi::c_void, props: *const std::ffi::c_void);
    fn CGImageDestinationFinalize(d: *mut std::ffi::c_void) -> bool;
}

#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    fn CFRelease(p: *const std::ffi::c_void);
}

/// The window as it is on screen (an app may capture its own windows).
pub fn capture_window(number: u32, path: &std::path::Path) {
    use objc2_foundation::{ns_string, NSString, NSURL};
    let null = Rect { x: f64::INFINITY, y: f64::INFINITY, w: 0.0, h: 0.0 };
    unsafe {
        // Including the window; its own bounds, no shadow.
        let img = CGWindowListCreateImage(null, 1 << 3, number, 1 | (1 << 3));
        if img.is_null() {
            eprintln!("kalpa-browser: could not capture window {number}");
            return;
        }
        let url = NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy()));
        let ty = ns_string!("public.png");
        let d = CGImageDestinationCreateWithURL(objc2::rc::Retained::as_ptr(&url) as *const _, ty as *const NSString as *const _, 1, std::ptr::null());
        if !d.is_null() {
            CGImageDestinationAddImage(d, img, std::ptr::null());
            CGImageDestinationFinalize(d);
            CFRelease(d);
        }
        CGImageRelease(img);
    }
}
