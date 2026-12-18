//! Kalpa Browser. On Kalpa it runs on WPE WebKit and Wayland (linux.rs,
//! ADR-0021); on macOS, for trying it out, on the system's WebKit
//! (mac/, ADR-0025). Tabs, history, bookmarks, settings and the browser's
//! own pages are shared (lib.rs).

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod mac;

fn main() {
    #[cfg(target_os = "linux")]
    linux::main();
    #[cfg(target_os = "macos")]
    mac::main();
}
