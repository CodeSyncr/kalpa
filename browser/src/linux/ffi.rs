//! The C side of the browser (src/wpe/kalpa-wpe.h): WebKit and GLib's
//! main loop. Every function here is called from the main thread only.

#![allow(non_camel_case_types, dead_code)]

use std::ffi::{c_char, c_int, c_uint, c_void};

#[repr(C)]
pub struct WebKitWebView {
    _private: [u8; 0],
}

#[repr(C)]
pub struct WPEBuffer {
    _private: [u8; 0],
}

#[repr(C)]
pub struct Hit {
    pub link: c_int,
    pub image: c_int,
    pub media: c_int,
    pub editable: c_int,
    pub selection: c_int,
    pub link_uri: *const c_char,
    pub image_uri: *const c_char,
    pub media_uri: *const c_char,
}

#[repr(C)]
pub struct Callbacks {
    pub buffer: extern "C" fn(u64, *mut WPEBuffer),
    pub buffers_changed: extern "C" fn(u64),
    pub cursor: extern "C" fn(u64, *const c_char),
    pub title: extern "C" fn(u64, *const c_char),
    pub uri: extern "C" fn(u64, *const c_char),
    pub progress: extern "C" fn(u64, f64, c_int),
    pub history: extern "C" fn(u64, c_int, c_int),
    pub open_tab: extern "C" fn(u64, *const c_char, c_int),
    pub created: extern "C" fn(u64, u64, *mut WebKitWebView),
    pub crashed: extern "C" fn(u64),
    pub close: extern "C" fn(u64),
    pub finished: extern "C" fn(u64),
    pub failed: extern "C" fn(u64, *const c_char, *const c_char),
    pub find_result: extern "C" fn(u64, c_int, c_uint),
    pub message: extern "C" fn(u64, *const c_char),
    pub scheme: extern "C" fn(u64, *mut c_void, *const c_char),
    pub download_started: extern "C" fn(u64, *const c_char, *const c_char, u64),
    pub download_progress: extern "C" fn(u64, u64, u64),
    pub download_finished: extern "C" fn(u64, c_int, c_int),
    pub icon: extern "C" fn(u64, c_int, c_int, *const u8),
    pub fullscreen: extern "C" fn(u64, c_int),
    pub context_menu: extern "C" fn(u64, *const Hit),
    pub copied: extern "C" fn(*const c_char),
    pub ask: extern "C" fn(u64, u64, c_int, *const c_char, *const c_char, *const c_char),
    pub ask_gone: extern "C" fn(u64),
    pub next_id: extern "C" fn() -> u64,
    pub passkey: extern "C" fn(u64, *const c_char, *const u64, *const *const c_char, c_uint),
}

pub const POINTER_MOVE: c_int = 0;
pub const POINTER_DOWN: c_int = 1;
pub const POINTER_UP: c_int = 2;
pub const POINTER_ENTER: c_int = 3;
pub const POINTER_LEAVE: c_int = 4;

pub const ASK_ALERT: c_int = 0;
pub const ASK_CONFIRM: c_int = 1;
pub const ASK_PROMPT: c_int = 2;
pub const ASK_LEAVE: c_int = 3;
pub const ASK_PERMISSION: c_int = 4;
pub const ASK_SIGN_IN: c_int = 5;
pub const ASK_SIGN_IN_AGAIN: c_int = 6;
pub const ASK_FILES: c_int = 7;

pub const BUFFER_SHM: c_int = 1;
pub const BUFFER_DMABUF: c_int = 2;

// WPEModifiers
pub const MOD_CONTROL: c_uint = 1 << 0;
pub const MOD_SHIFT: c_uint = 1 << 1;
pub const MOD_ALT: c_uint = 1 << 2;
pub const MOD_META: c_uint = 1 << 3;
pub const MOD_CAPS_LOCK: c_uint = 1 << 4;
pub const MOD_BUTTON1: c_uint = 1 << 8;

#[repr(C)]
pub struct BufferInfo {
    pub kind: c_int,
    pub width: c_int,
    pub height: c_int,
    pub data: *const u8,
    pub size: u64,
    pub stride: u32,
    pub format: u32,
    pub n_planes: u32,
    pub fds: [c_int; 4],
    pub offsets: [u32; 4],
    pub strides: [u32; 4],
    pub modifier: u64,
}

impl Default for BufferInfo {
    fn default() -> Self {
        BufferInfo {
            kind: 0,
            width: 0,
            height: 0,
            data: std::ptr::null(),
            size: 0,
            stride: 0,
            format: 0,
            n_planes: 0,
            fds: [-1; 4],
            offsets: [0; 4],
            strides: [0; 4],
            modifier: 0,
        }
    }
}

pub type LoopFn = extern "C" fn(*mut c_void);

extern "C" {
    pub fn kalpa_wpe_init(
        callbacks: *const Callbacks,
        data_dir: *const c_char,
        cache_dir: *const c_char,
        downloads_dir: *const c_char,
        error: *mut *const c_char,
    ) -> c_int;

    pub fn kalpa_set_passkey_scripts(page: *const c_char, bridge: *const c_char, world: *const c_char, handler: *const c_char);
    pub fn kalpa_passkey_reply(req: u64, json: *const c_char);

    pub fn kalpa_web_new(id: u64, private: c_int) -> *mut WebKitWebView;
    pub fn kalpa_web_destroy(web: *mut WebKitWebView);
    pub fn kalpa_web_load(web: *mut WebKitWebView, uri: *const c_char);
    pub fn kalpa_web_load_html(web: *mut WebKitWebView, html: *const c_char, base_uri: *const c_char);
    pub fn kalpa_web_back(web: *mut WebKitWebView);
    pub fn kalpa_web_forward(web: *mut WebKitWebView);
    pub fn kalpa_web_reload(web: *mut WebKitWebView, bypass_cache: c_int);
    pub fn kalpa_web_stop(web: *mut WebKitWebView);
    pub fn kalpa_web_set_zoom(web: *mut WebKitWebView, zoom: f64);
    pub fn kalpa_web_get_zoom(web: *mut WebKitWebView) -> f64;
    pub fn kalpa_web_find(web: *mut WebKitWebView, text: *const c_char, backwards: c_int);
    pub fn kalpa_web_find_clear(web: *mut WebKitWebView);
    pub fn kalpa_web_eval(web: *mut WebKitWebView, script: *const c_char);
    pub fn kalpa_web_editing(web: *mut WebKitWebView, command: *const c_char);
    pub fn kalpa_web_fetch_icon(web: *mut WebKitWebView);
    pub fn kalpa_web_fullscreen_done(web: *mut WebKitWebView, on: c_int);
    pub fn kalpa_web_resize(web: *mut WebKitWebView, width: c_int, height: c_int, scale: f64);
    pub fn kalpa_web_set_visible(web: *mut WebKitWebView, visible: c_int);
    pub fn kalpa_screen_set(output: u32, x: c_int, y: c_int, width: c_int, height: c_int, width_mm: c_int, height_mm: c_int, scale: f64, refresh: c_int);
    pub fn kalpa_screen_removed(output: u32);
    pub fn kalpa_input_devices(mouse: c_int, keyboard: c_int);
    pub fn kalpa_web_set_output(web: *mut WebKitWebView, output: u32);
    pub fn kalpa_web_focus(web: *mut WebKitWebView, focused: c_int);
    pub fn kalpa_web_pointer(web: *mut WebKitWebView, kind: c_int, time: u32, x: f64, y: f64, button: c_uint, modifiers: c_uint);
    pub fn kalpa_web_scroll(web: *mut WebKitWebView, time: u32, dx: f64, dy: f64, precise: c_int, stop: c_int, x: f64, y: f64, modifiers: c_uint);
    pub fn kalpa_web_key(web: *mut WebKitWebView, pressed: c_int, time: u32, keycode: c_uint, keyval: c_uint, modifiers: c_uint);
    pub fn kalpa_keymap_update(fd: c_int, size: c_uint);
    pub fn kalpa_keymap_update_mask(depressed: u32, latched: u32, locked: u32, group: u32);

    pub fn kalpa_scheme_finish(request: *mut c_void, data: *const c_char, length: u64, content_type: *const c_char);
    pub fn kalpa_set_content_filter(json: *const c_char, version: *const c_char, enabled: c_int);
    /// New rules were asked for and aren't in place yet.
    pub fn kalpa_content_filter_pending() -> c_int;
    pub fn kalpa_clear_data(cookies: c_int, cache: c_int);
    pub fn kalpa_clear_site_data(domain: *const c_char, reload: *mut WebKitWebView);
    pub fn kalpa_download_cancel(id: u64);
    pub fn kalpa_clipboard_set_text(text: *const c_char);
    pub fn kalpa_ask_answer(ask: u64, ok: c_int, text: *const c_char, password: *const c_char);
    pub fn kalpa_ask_files(ask: u64, paths: *const *const c_char, n: c_uint);

    pub fn kalpa_buffer_rendered(web: *mut WebKitWebView, buffer: *mut WPEBuffer);
    pub fn kalpa_buffer_released(web: *mut WebKitWebView, buffer: *mut WPEBuffer);
    pub fn kalpa_buffer_info(buffer: *mut WPEBuffer, info: *mut BufferInfo) -> c_int;

    pub fn kalpa_loop_watch_fd(fd: c_int, f: LoopFn, data: *mut c_void) -> c_uint;
    pub fn kalpa_loop_idle(f: LoopFn, data: *mut c_void) -> c_uint;
    pub fn kalpa_loop_timeout(ms: c_uint, f: LoopFn, data: *mut c_void) -> c_uint;
    pub fn kalpa_loop_cancel(id: c_uint);
    pub fn kalpa_loop_run();
    pub fn kalpa_loop_quit();
}
