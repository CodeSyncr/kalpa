//! kalpa-hw: the handheld's power limit, fans, charging and lights, with a
//! profile per game (docs/adr/0036-game-mode.md).

mod client;
mod dbus;
mod device;
mod fan;
mod hw;
mod intents;
mod power;
mod profile;
mod sysfs;
#[cfg(test)]
mod tests;

use std::{
    process::ExitCode,
    sync::{Arc, Mutex},
    time::Duration,
};

const SETTINGS: &str = "/var/lib/kalpa-hw/settings.toml";
const USAGE: &str = "usage:
  kalpa-hw daemon [--root DIR] [--settings FILE]
                                serve in.kalpa.Hardware1 on the system bus (kalpa-hw.service)
  kalpa-hw status [--root DIR]  the device, what it can do, and its readings
  kalpa-hw watch                all of that from the daemon, a line of JSON a second
  kalpa-hw set tdp WATTS | fps N | refresh HZ | height LINES | filter smooth|sharp|pixel
               | hdr on|off | brightness PERCENT | own-profile on|off
                                0 is no limit, a refresh rate to suit it, the screen's own height;
                                own-profile: the running game's own settings
  kalpa-hw game ID              the game now in front, empty for none (the compositor says so)
  kalpa-hw intents              the intents it offers, as JSON
";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let option = |name: &str, or: &str| args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).map_or(or, String::as_str).to_string();
    let done = |r: Result<(), String>| match r {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("kalpa-hw: {e}");
            ExitCode::FAILURE
        }
    };
    match args.first().map(String::as_str) {
        Some("daemon") => done(daemon(&option("--root", "/"), &option("--settings", SETTINGS)).map_err(|e| e.to_string())),
        Some("watch") => done(client::watch()),
        Some("set") if args.len() == 3 => done(client::set(&args[1], &args[2])),
        Some("game") if args.len() == 2 => done(client::game(&args[1])),
        Some("status") => {
            status(&hw::Hw::new(option("--root", "/"), SETTINGS));
            ExitCode::SUCCESS
        }
        Some("intents") => {
            print!("{}", intents::SPEC);
            ExitCode::SUCCESS
        }
        _ => {
            eprint!("{USAGE}");
            ExitCode::from(2)
        }
    }
}

fn status(hw: &hw::Hw) {
    println!("device:  {}", hw.model.name());
    println!("can set: {}", hw.capabilities().join(", "));
    if let (Some(w), Some((min, max))) = (power::get(&hw.sys, hw.model), power::range(&hw.sys, hw.model)) {
        println!("tdp:     {w} W ({min} to {max})");
    }
    println!("now:     {}", serde_json::to_string(&hw.telemetry()).unwrap_or_default());
}

fn report(errors: Vec<String>) {
    for e in errors {
        eprintln!("kalpa-hw: {e}");
    }
}

fn daemon(root: &str, settings: &str) -> zbus::Result<()> {
    let hw = hw::Hw::new(root, settings);
    eprintln!("kalpa-hw: {} ({})", hw.model.name(), hw.capabilities().join(", "));
    report(hw.apply());
    let hw = Arc::new(Mutex::new(hw));
    let _bus = zbus::block_on(zbus::connection::Builder::system().name(dbus::NAME).serve_at(dbus::PATH, dbus::Api(hw.clone())).build())?;
    loop {
        std::thread::sleep(Duration::from_secs(1));
        report(hw.lock().unwrap_or_else(|e| e.into_inner()).tick());
    }
}
