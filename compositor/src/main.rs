//! kalpa-compositor: Kalpa's Wayland compositor, built on Smithay.
//!
//! Runs on DRM/KMS from a logind session (`kalpa-session`), draws windows
//! with Kalpa's decorations, hosts the shell's layer surfaces, and starts the
//! shell. See docs/adr/0018-desktop-preview.md.

mod backend;
mod blur;
mod boot;
mod colour;
mod config;
mod cursor;
mod dawn;
mod deco;
mod focus;
mod game;
mod ghost;
mod foreign;
mod grabs;
mod handlers;
mod hdr;
mod input;
mod limiter;
mod lock;
mod nested;
mod pacing;
mod protocols;
mod render;
mod screencopy;
mod state;
mod tearing;
mod timing;
mod upscale;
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
        println!("kalpa-compositor [--nested] [--game-mode] [--protocol-log]");
        println!("kalpa-compositor --ctl COMMAND");
        println!();
        println!("  --nested        run in a window of another Wayland or X11 session, for development");
        println!("  --game-mode     start in Game Mode, as handhelds do (Super+Shift+G switches)");
        println!("  --ctl COMMAND   tell the running compositor: \"mode game|desktop|toggle\", \"library\",");
        println!("                  \"quick\" (the Quick Access overlay), \"fps N\" (0: no limit), \"refresh HZ\" (0: to suit the limit),");
        println!("                  \"height LINES\" (0: the screen's), \"filter smooth|sharp|pixel\", \"hdr on|off\", \"hud 0|1|2\", \"status\"");
        println!("  --protocol-log  log every Wayland request and event (WAYLAND_DEBUG=server)");
        println!();
        println!("Environment: KALPA_LOG (log filter), KALPA_SCALE, KALPA_MODE (WIDTHxHEIGHT),");
        println!("KALPA_FRAME_LOG (a file to write one line per presented frame to).");
        println!("Super+Shift+T shows the frame-timing overlay.");
        return;
    }
    if let Some(i) = args.iter().position(|a| a == "--ctl") {
        match game::send(&args[i + 1..].join(" ")) {
            Ok(answer) => println!("{answer}"),
            Err(e) => {
                eprintln!("kalpa-compositor: {e}");
                std::process::exit(1);
            }
        }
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
    let mut config = config::Config::load();
    config.game_mode |= args.iter().any(|a| a == "--game-mode");
    let scale = if config.scale > 0.0 { config.scale.to_string() } else { "auto".into() };
    tracing::info!("kalpa-compositor {} (scale {scale})", env!("CARGO_PKG_VERSION"));
    let run = if args.iter().any(|a| a == "--nested") { nested::run } else { backend::run };
    if let Err(e) = run(config) {
        tracing::error!("{e}");
        std::process::exit(1);
    }
}
