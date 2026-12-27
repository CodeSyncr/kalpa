//! kalpa-pad: a handheld's built-in controls as one standard gamepad, with
//! back buttons, the gyro as a mouse or a stick, and a mouse on the desktop
//! (docs/adr/0038-controller-stack.md).

// Without Linux there are no devices, only the tests.
#![cfg_attr(not(target_os = "linux"), allow(dead_code))]

mod client;
mod dbus;
#[cfg(target_os = "linux")]
mod devices;
mod engine;
mod find;
mod pad;
mod settings;
mod shared;
#[cfg(test)]
mod tests;

use std::process::ExitCode;

const USAGE: &str = "usage:
  kalpa-pad daemon [--root DIR] [--settings FILE]  serve in.kalpa.Controller1 (kalpa-pad.service);
                                                   DIR has another sys/class/dmi and sys/bus/iio, for tests
  kalpa-pad mode game|desktop                      tell the daemon which session this is
  kalpa-pad game ID                                the game now in front, empty for none
  kalpa-pad watch                                  the settings, a line of JSON a second until stdin ends;
                                                   meanwhile every button does its usual job
  kalpa-pad set button BUTTON TARGET               a pad's button (a, l4), a key (key-e, mouse-left) or none
  kalpa-pad set buttons usual                      undo all of those
  kalpa-pad set gyro off|mouse|stick
  kalpa-pad set gyro-hold BUTTON|always            the gyro works only while it is held
  kalpa-pad set gyro-speed N                       1 is the usual, 0.1 to 10
  kalpa-pad set gyro-invert-x|gyro-invert-y on|off
  kalpa-pad set own-profile on|off                 the running game's own settings
";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let option = |name: &str| args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned();
    let done = match args.first().map(String::as_str) {
        Some("daemon") => daemon(
            option("--root").unwrap_or_else(|| "/".into()),
            option("--settings").unwrap_or_else(|| "/var/lib/kalpa-pad/settings.toml".into()),
        ),
        Some("mode") if args.len() == 2 => client::tell("SetMode", &args[1]),
        Some("game") if args.len() == 2 => client::tell("SetGame", &args[1]),
        Some("watch") => client::watch(),
        Some("set") if args.len() > 2 => client::set(&args[1..].iter().map(String::as_str).collect::<Vec<_>>()),
        _ => {
            eprint!("{USAGE}");
            return ExitCode::from(2);
        }
    };
    match done {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("kalpa-pad: {e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(not(target_os = "linux"))]
fn daemon(_: String, _: String) -> Result<(), String> {
    Err("the daemon needs Linux".into())
}

#[cfg(target_os = "linux")]
fn daemon(root: String, settings: String) -> Result<(), String> {
    use std::sync::{Arc, Mutex};
    let model = find::Model::detect(root.as_ref());
    eprintln!("kalpa-pad: {}", model.name());
    let shared = Arc::new(Mutex::new(shared::Shared {
        model,
        mode: engine::Mode::Desktop,
        game: String::new(),
        settings: settings::Settings::load(settings.as_ref()),
        path: settings.into(),
        connected: false,
        menu: None,
    }));
    let _bus = zbus::block_on(zbus::connection::Builder::system().name(dbus::NAME).serve_at(dbus::PATH, dbus::Api(shared.clone())).build())
        .map_err(|e| e.to_string())?;
    devices::run(root.into(), shared).map_err(|e| e.to_string())
}
