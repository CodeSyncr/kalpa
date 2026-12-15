//! Kalpa's desktop shell (Phase 5 preview, ADR-0018): a Slint platform on
//! wlr-layer-shell, the Dawn wallpaper, and the components in ui/main.slint.

pub mod apps;
pub mod platform;
pub mod chrome;
pub mod popup;
pub mod sysinfo;
pub mod toplevels;
pub mod wallpaper;

slint::include_modules!();
