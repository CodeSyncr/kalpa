//! kalpa-compositor: Kalpa's Wayland compositor, built on Smithay.
//!
//! Runs on DRM/KMS from a logind session (`kalpa-session`), draws windows
//! with Kalpa's decorations, hosts the shell's layer surfaces, and starts the
//! shell. See docs/adr/0018-desktop-preview.md.

mod backend;
mod blur;
mod boot;
mod config;
mod cursor;
mod dawn;
mod deco;
mod focus;
mod ghost;
mod foreign;
mod grabs;
mod handlers;
mod input;
mod lock;
mod nested;
mod protocols;
mod render;
mod screencopy;
mod state;
mod timing;
mod win;
mod wm;
mod xwayland;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--version" || a == "-V") {
        println!("kalpa-compositor {}", env!("CARGO_PKG_VERSION"));
        return;
    }
    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!("kalpa-compositor [--nested] [--protocol-log]");
        println!();
        println!("  --nested        run in a window of another Wayland or X11 session, for development");
        println!("  --protocol-log  log every Wayland request and event (WAYLAND_DEBUG=server)");
        println!();
        println!("Environment: KALPA_LOG (log filter), KALPA_SCALE, KALPA_MODE (WIDTHxHEIGHT),");
        println!("KALPA_FRAME_LOG (a file to write one line per presented frame to).");
        println!("Super+Shift+T shows the frame-timing overlay.");
        return;
    }
    if args.iter().any(|a| a == "--protocol-log") {
        // Read by wayland-server when the display is created. "server" logs
        // our side only: clients started from here don't log theirs.
        std::env::set_var("WAYLAND_DEBUG", "server");
    }
    let filter = tracing_subscriber::EnvFilter::try_from_env("KALPA_LOG")
        .or_else(|_| tracing_subscriber::EnvFilter::try_from_default_env())
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info"));
    tracing_subscriber::fmt().with_env_filter(filter).with_target(false).init();
    let config = config::Config::load();
    let scale = if config.scale > 0.0 { config.scale.to_string() } else { "auto".into() };
    tracing::info!("kalpa-compositor {} (scale {scale})", env!("CARGO_PKG_VERSION"));
    let run = if args.iter().any(|a| a == "--nested") { nested::run } else { backend::run };
    if let Err(e) = run(config) {
        tracing::error!("{e}");
        std::process::exit(1);
    }
}
