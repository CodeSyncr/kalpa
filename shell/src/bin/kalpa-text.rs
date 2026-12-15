//! kalpa-text, Text: a plain-text editor. `kalpa-text [FILE]`; with no
//! file it starts a new one, saved into Documents. Closing the window saves
//! what was typed, so nothing is lost.

use kalpa_shell::{
    platform::{quote, spawn},
    TextWindow,
};
use slint::{CloseRequestResponse, ComponentHandle};
use std::{
    cell::RefCell,
    io::Write,
    path::{Path, PathBuf},
    rc::Rc,
};

fn home() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| "/".into())
}

/// Where `p` is, for people: "Home", "Documents", "Documents › Notes".
fn pretty(p: &Path) -> String {
    let (rest, skip) = match p.strip_prefix(home()) {
        Ok(rest) if rest.as_os_str().is_empty() => return "Home".into(),
        Ok(rest) => (rest, 0),
        Err(_) => (p, 1),
    };
    rest.iter().skip(skip).map(|c| c.to_string_lossy().into_owned()).collect::<Vec<_>>().join(" › ")
}

/// A new name in Documents: Untitled.txt, Untitled 2.txt, ...
fn untitled() -> PathBuf {
    let docs = home().join("Documents");
    let _ = std::fs::create_dir_all(&docs);
    let mut p = docs.join("Untitled.txt");
    let mut n = 2;
    while p.exists() {
        p = docs.join(format!("Untitled {n}.txt"));
        n += 1;
    }
    p
}

/// Writes through a temporary file, so a crash never leaves half a file.
fn write_file(p: &Path, text: &str) -> std::io::Result<()> {
    let tmp = p.with_file_name(format!(".{}.kalpa-text", p.file_name().map(|n| n.to_string_lossy()).unwrap_or_default()));
    let mut f = std::fs::File::create(&tmp)?;
    f.write_all(text.as_bytes())?;
    f.sync_all()?;
    if let Ok(m) = std::fs::metadata(p) {
        let _ = std::fs::set_permissions(&tmp, m.permissions());
    }
    std::fs::rename(&tmp, p)
}

fn counts(text: &str) -> String {
    let lines = if text.is_empty() { 0 } else { text.lines().count() };
    let words = text.split_whitespace().count();
    let plural = |n: usize, w: &str| if n == 1 { format!("1 {w}") } else { format!("{n} {w}s") };
    format!("{} · {}", plural(lines, "line"), plural(words, "word"))
}

struct Doc {
    path: Option<PathBuf>,
    saved: String,
}

fn main() {
    if std::env::args().any(|a| a == "--version") {
        println!("kalpa-text {}", env!("CARGO_PKG_VERSION"));
        return;
    }
    if let Err(e) = run() {
        eprintln!("kalpa-text: {e}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let ui = TextWindow::new()?;
    // Only works once Slint's platform exists, and before the window shows.
    slint::set_xdg_app_id("org.kalpa.text")?;
    let path = std::env::args().nth(1).map(PathBuf::from);
    let mut text = String::new();
    let mut message = String::new();
    if let Some(p) = &path {
        match std::fs::read(p) {
            Ok(bytes) => {
                text = String::from_utf8_lossy(&bytes).into_owned();
                if std::str::from_utf8(&bytes).is_err() {
                    message = "Some bytes aren't text; saving will replace them".into();
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => message = "New file".into(),
            Err(e) => message = format!("Couldn't open it: {e}"),
        }
    }
    let doc = Rc::new(RefCell::new(Doc { path: path.clone(), saved: text.clone() }));

    let show = {
        let ui = ui.as_weak();
        let doc = doc.clone();
        move || {
            let Some(ui) = ui.upgrade() else { return };
            let d = doc.borrow();
            let text = ui.get_text();
            match &d.path {
                Some(p) => {
                    ui.set_file_name(p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default().into());
                    ui.set_folder(p.parent().map(pretty).unwrap_or_default().into());
                }
                None => {
                    ui.set_file_name("Untitled".into());
                    ui.set_folder("".into());
                }
            }
            ui.set_modified(text.as_str() != d.saved);
            ui.set_status(counts(&text).into());
        }
    };
    ui.set_text(text.into());
    ui.set_message(message.into());
    show();

    let save = {
        let ui = ui.as_weak();
        let doc = doc.clone();
        let show = show.clone();
        move || -> bool {
            let Some(ui) = ui.upgrade() else { return false };
            let text = ui.get_text().to_string();
            let path = {
                let mut d = doc.borrow_mut();
                d.path.get_or_insert_with(untitled).clone()
            };
            match write_file(&path, &text) {
                Ok(()) => {
                    doc.borrow_mut().saved = text;
                    ui.set_message(format!("Saved in {}", path.parent().map(pretty).unwrap_or_default()).into());
                    show();
                    true
                }
                Err(e) => {
                    ui.set_message(format!("Couldn't save: {e}").into());
                    false
                }
            }
        }
    };

    {
        let show = show.clone();
        let ui_weak = ui.as_weak();
        ui.on_edited(move |_| {
            if let Some(ui) = ui_weak.upgrade() {
                ui.set_message("".into());
            }
            show();
        });
    }
    {
        let save = save.clone();
        ui.on_save(move || {
            save();
        });
    }
    ui.on_new_window(|| spawn("kalpa-text"));
    {
        let doc = doc.clone();
        ui.on_show_folder(move || {
            if let Some(dir) = doc.borrow().path.as_ref().and_then(|p| p.parent()) {
                spawn(&format!("kalpa-files {}", quote(&dir.to_string_lossy())));
            }
        });
    }
    // Closing saves first; false keeps the window (the save failed).
    let may_close = {
        let ui_weak = ui.as_weak();
        let doc = doc.clone();
        Rc::new(move || -> bool {
            let Some(ui) = ui_weak.upgrade() else { return true };
            let text = ui.get_text();
            let unsaved = text.as_str() != doc.borrow().saved;
            // An empty new document isn't worth a file.
            let empty_new = doc.borrow().path.is_none() && text.trim().is_empty();
            !(unsaved && !empty_new && !save())
        })
    };
    {
        let may_close = may_close.clone();
        ui.window().on_close_requested(move || {
            if may_close() {
                CloseRequestResponse::HideWindow
            } else {
                CloseRequestResponse::KeepWindowShown
            }
        });
    }
    kalpa_shell::wire_chrome!(ui);
    ui.on_win_close(move || {
        if may_close() {
            let _ = slint::quit_event_loop();
        }
    });
    ui.run()?;
    Ok(())
}
