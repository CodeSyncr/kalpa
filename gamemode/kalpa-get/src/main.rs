//! kalpa-get: what Game Mode's library can download, and downloading it
//! (ADR-0045). shell/src/getapps.rs reads what it says.
//!
//!   kalpa-get list          a line per app: id, name, "installed" or
//!                           "available", and an icon's path, with tabs between
//!   kalpa-get install ID    "progress N" lines, then "done" or "failed WHY"
//!
//! Apps come from Flathub, for this user only. Stopping it keeps what it has:
//! the next install carries on from there.

use libflatpak::{Error as FlatpakError, Installation, Remote, Transaction, TransactionOperation, TransactionProgress, gio, glib, prelude::*};
use progress::Progress;
use std::{
    cell::RefCell,
    io::{self, Write},
    path::Path,
    process::ExitCode,
    rc::Rc,
};

mod progress;

struct App {
    id: &'static str,
    name: &'static str,
    /// The processors Flathub has it for.
    arches: &'static [&'static str],
}

const APPS: &[App] = &[
    App { id: "com.valvesoftware.Steam", name: "Steam", arches: &["x86_64"] },
    App { id: "com.heroicgameslauncher.hgl", name: "Heroic", arches: &["x86_64", "aarch64"] },
];
const REMOTE: &str = "flathub";
/// Flathub's address and signing key. In the image, so that the first download
/// doesn't have to trust one fetched at that moment.
const FLATHUB: &[u8] = include_bytes!("../data/flathub.flatpakrepo");
const NONE: Option<&gio::Cancellable> = None;

fn here(app: &App) -> bool {
    app.arches.contains(&std::env::consts::ARCH)
}

fn list() -> Result<(), glib::Error> {
    let user = Installation::new_user(NONE)?;
    let base = user.path().and_then(|p| p.path()).unwrap_or_default();
    for a in APPS.iter().filter(|a| here(a)) {
        let state = if user.current_installed_app(a.id, NONE).is_ok() { "installed" } else { "available" };
        println!("{}\t{}\t{state}\t{}", a.id, a.name, icon(&base, a.id).unwrap_or_default());
    }
    Ok(())
}

/// The largest icon it brought with it.
fn icon(base: &Path, id: &str) -> Option<String> {
    ["512x512", "256x256", "128x128", "64x64"]
        .iter()
        .map(|s| base.join(format!("exports/share/icons/hicolor/{s}/apps/{id}.png")))
        .find(|p| p.exists())
        .and_then(|p| p.into_os_string().into_string().ok())
}

/// A line the library waits for. False when nobody is listening any more.
fn say(line: &str) -> bool {
    let mut out = io::stdout().lock();
    writeln!(out, "{line}").and_then(|()| out.flush()).is_ok()
}

fn install(app: &App) -> Result<(), glib::Error> {
    let user = Installation::new_user(NONE)?;
    if user.current_installed_app(app.id, NONE).is_ok() {
        return Ok(());
    }
    if user.remote_by_name(REMOTE, NONE).is_err() {
        user.add_remote(&Remote::from_file(REMOTE, &glib::Bytes::from_static(FLATHUB))?, true, NONE)?;
    }

    let t = Transaction::for_installation(&user, NONE)?;
    t.set_no_interaction(true);
    t.add_install(REMOTE, &format!("app/{}/{}/stable", app.id, std::env::consts::ARCH), &[])?;

    // An app comes with its runtime and more: one ring for all of them.
    let all = Rc::new(RefCell::new(Progress::default()));
    let ready = all.clone();
    t.connect_ready(move |t| {
        *ready.borrow_mut() = Progress::new(t.operations().iter().map(TransactionOperation::download_size));
        true
    });
    say("progress 0");
    let stop = gio::Cancellable::new();
    let cancel = stop.clone();
    t.connect_local("new-operation", false, move |v| {
        let p = v.get(2)?.get::<TransactionProgress>().ok()?;
        all.borrow_mut().next();
        p.set_update_frequency(250);
        let (all, cancel) = (all.clone(), cancel.clone());
        p.connect_changed(move |p| {
            // The library is gone, and with it the one who wanted this.
            if let Some(n) = all.borrow_mut().at(p.progress()) {
                if !say(&format!("progress {n}")) {
                    cancel.cancel();
                }
            }
        });
        None
    });
    t.run(Some(&stop))
}

/// In words for the player.
fn why(e: &glib::Error) -> String {
    use gio::IOErrorEnum as Io;
    let offline = [Io::HostNotFound, Io::HostUnreachable, Io::NetworkUnreachable, Io::ConnectionRefused, Io::TimedOut];
    if offline.iter().any(|k| e.matches(*k)) || e.matches(gio::ResolverError::NotFound) || e.matches(gio::ResolverError::TemporaryFailure) {
        "there is no internet connection.".into()
    } else if e.matches(FlatpakError::OutOfSpace) || e.matches(Io::NoSpace) {
        "there isn't enough space.".into()
    } else {
        e.message().lines().next().unwrap_or("something went wrong.").to_string()
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["list"] => match list() {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("kalpa-get: {e}");
                ExitCode::FAILURE
            }
        },
        // Only what we offer, whatever the command line says.
        ["install", id] => match APPS.iter().find(|a| a.id == id && here(a)) {
            Some(app) => match install(app) {
                Ok(()) => {
                    say("done");
                    ExitCode::SUCCESS
                }
                Err(e) => {
                    eprintln!("kalpa-get: {e}");
                    say(&format!("failed {}", why(&e)));
                    ExitCode::FAILURE
                }
            },
            None => {
                say("failed it isn't available for this computer.");
                ExitCode::FAILURE
            }
        },
        ["--version"] => {
            println!("kalpa-get {}", env!("CARGO_PKG_VERSION"));
            ExitCode::SUCCESS
        }
        _ => {
            eprintln!("usage: kalpa-get list | install ID");
            ExitCode::from(2)
        }
    }
}
