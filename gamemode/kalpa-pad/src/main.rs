//! kalpa-pad: a handheld's built-in controls as one standard gamepad, with
//! back buttons, the gyro as a mouse or a stick, and a mouse on the desktop
//! (docs/adr/0038-controller-stack.md).

// Without Linux there are no devices, only the tests.
#![cfg_attr(not(target_os = "linux"), allow(dead_code))]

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
";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let option = |name: &str| args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned();
    let done = match args.first().map(String::as_str) {
        Some("daemon") => daemon(
            option("--root").unwrap_or_else(|| "/".into()),
            option("--settings").unwrap_or_else(|| "/var/lib/kalpa-pad/settings.toml".into()),
        ),
        Some("mode") if args.len() == 2 => zbus::block_on(dbus::call("SetMode", &args[1])).map_err(|e| e.to_string()),
        Some("game") if args.len() == 2 => zbus::block_on(dbus::call("SetGame", &args[1])).map_err(|e| e.to_string()),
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
    }));
    let _bus = zbus::block_on(zbus::connection::Builder::system().name(dbus::NAME).serve_at(dbus::PATH, dbus::Api(shared.clone())).build())
        .map_err(|e| e.to_string())?;
    devices::run(root.into(), shared).map_err(|e| e.to_string())
}
