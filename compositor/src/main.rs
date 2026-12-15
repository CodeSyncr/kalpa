//! kalpa-compositor: Kalpa's Wayland compositor, built on Smithay.
//!
//! Runs on DRM/KMS from a logind session (`kalpa-session`), draws windows
//! with Kalpa's decorations, hosts the shell's layer surfaces, and starts the
//! shell. See docs/adr/0018-desktop-preview.md.

mod backend;
mod boot;
mod config;
mod cursor;
mod deco;
mod foreign;
mod grabs;
mod handlers;
mod input;
mod render;
mod state;

fn main() {
    if std::env::args().any(|a| a == "--version" || a == "-V") {
        println!("kalpa-compositor {}", env!("CARGO_PKG_VERSION"));
        return;
    }
    let filter = tracing_subscriber::EnvFilter::try_from_env("KALPA_LOG")
        .or_else(|_| tracing_subscriber::EnvFilter::try_from_default_env())
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info"));
    tracing_subscriber::fmt().with_env_filter(filter).with_target(false).init();
    let config = config::Config::load();
    let scale = if config.scale > 0.0 { config.scale.to_string() } else { "auto".into() };
    tracing::info!("kalpa-compositor {} (scale {scale})", env!("CARGO_PKG_VERSION"));
    if let Err(e) = backend::run(config) {
        tracing::error!("{e}");
        std::process::exit(1);
    }
}
