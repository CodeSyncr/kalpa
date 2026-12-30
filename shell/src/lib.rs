//! Kalpa's desktop shell (Phase 5 preview, ADR-0018): a Slint platform on
//! wlr-layer-shell, the Dawn wallpaper, and the components in ui/main.slint.

pub mod apps;
pub mod calc;
pub mod chess;
pub mod clockdata;
pub mod controls;
pub mod diskinfo;
pub mod gamelib;
pub mod gamectl;
pub mod games;
pub mod getapps;
pub mod hwinfo;
pub mod keyboard;
pub mod kit;
pub mod store;
pub mod pad;
pub mod platform;
pub mod chrome;
pub mod popup;
pub mod prefs;
pub mod procs;
pub mod shortcuts;
pub mod sysinfo;
pub mod toplevels;
pub mod wallpaper;
pub mod wifi;
pub mod dockorder;
pub mod friends;

slint::include_modules!();
