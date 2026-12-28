//! kalpa-files, Files: browse folders, open text files in Text, make,
//! rename and trash files. `kalpa-files [FOLDER]`.

use chrono::{DateTime, Local};
use kalpa_shell::{
    platform::{quote, spawn},
    sysinfo, FileRow, FilesWindow, Icons, Place,
};
use slint::{Color, ComponentHandle, SharedString, Timer, TimerMode, VecModel};
use std::{
    cell::RefCell,
    io::Read,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    rc::Rc,
    time::{Duration, SystemTime},
};

fn hex(c: u32) -> Color {
    Color::from_rgb_u8((c >> 16) as u8, (c >> 8) as u8, c as u8)
}

fn home() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| "/".into())
}

fn trash_dir() -> PathBuf {
    let data = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).unwrap_or_else(|| home().join(".local/share"));
    data.join("Trash")
}

/// A folder's colour in the tile view: the sand of the nearest hill, paler
/// for hidden ones (ADR-0047).
fn folder_tint(name: &str) -> Color {
    hex(if name.starts_with('.') { 0xD3C8B8 } else { 0xDDAE78 })
}

/// The short type on a document's tile: its extension, as "TXT".
fn badge(e: &Entry, k: Kind) -> String {
    match Path::new(&e.name).extension().map(|x| x.to_string_lossy().to_uppercase()) {
        Some(x) if !x.is_empty() && x.chars().count() <= 4 => x,
        _ => match k {
            Kind::Text(_) => "TEXT".into(),
            Kind::Program => "APP".into(),
            _ => String::new(),
        },
    }
}

struct Entry {
    name: String,
    path: PathBuf,
    is_dir: bool,
    size: u64,
    items: Option<usize>,
    mtime: Option<SystemTime>,
    exec: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Folder,
    Text(&'static str),
    Image,
    Audio,
    Video,
    Archive,
    /// A Mac disk image, which Anuvad opens.
    DiskImage,
    Pdf,
    Program,
    /// A Windows program or installer, which kalpa-run runs.
    Windows,
    Other,
}

fn kind(e: &Entry) -> Kind {
    if e.is_dir {
        return Kind::Folder;
    }
    let ext = Path::new(&e.name).extension().map(|x| x.to_string_lossy().to_lowercase()).unwrap_or_default();
    match ext.as_str() {
        "txt" | "text" => Kind::Text("Text"),
        "md" | "markdown" => Kind::Text("Markdown"),
        "rs" => Kind::Text("Rust source"),
        "go" => Kind::Text("Go source"),
        "py" => Kind::Text("Python script"),
        "sh" | "bash" => Kind::Text("Shell script"),
        "c" | "h" | "cc" | "cpp" | "hpp" => Kind::Text("C source"),
        "js" | "ts" | "mjs" => Kind::Text("JavaScript"),
        "json" => Kind::Text("JSON"),
        "toml" => Kind::Text("TOML"),
        "yaml" | "yml" => Kind::Text("YAML"),
        "html" | "htm" => Kind::Text("HTML"),
        "css" => Kind::Text("CSS"),
        "xml" | "svg" => Kind::Text("XML"),
        "csv" => Kind::Text("CSV"),
        "log" => Kind::Text("Log"),
        "conf" | "ini" | "cfg" | "desktop" | "service" | "preset" | "rules" => Kind::Text("Settings file"),
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "avif" => Kind::Image,
        "mp3" | "flac" | "ogg" | "opus" | "wav" | "m4a" => Kind::Audio,
        "mp4" | "mkv" | "webm" | "mov" | "avi" => Kind::Video,
        "zip" | "tar" | "gz" | "xz" | "zst" | "bz2" | "7z" | "kpk" => Kind::Archive,
        "dmg" | "cdr" => Kind::DiskImage,
        "pdf" => Kind::Pdf,
        "exe" | "msi" => Kind::Windows,
        _ if e.exec => Kind::Program,
        _ if looks_like_text(&e.path) => Kind::Text("Text"),
        _ => Kind::Other,
    }
}

/// UTF-8 with no NUL bytes in its first 8 KiB.
fn looks_like_text(p: &Path) -> bool {
    let Ok(mut f) = std::fs::File::open(p) else { return false };
    let mut buf = vec![0u8; 8192];
    let Ok(n) = f.read(&mut buf) else { return false };
    let b = &buf[..n];
    if b.contains(&0) {
        return false;
    }
    match std::str::from_utf8(b) {
        Ok(_) => true,
        // A character cut off at the end of the sample is fine.
        Err(e) => e.error_len().is_none(),
    }
}

fn kind_name(k: Kind, e: &Entry) -> String {
    match k {
        Kind::Folder => "Folder".into(),
        Kind::Text(t) => t.into(),
        Kind::Image => format!("{} image", ext_upper(e)),
        Kind::Audio => "Audio".into(),
        Kind::Video => "Video".into(),
        Kind::Archive => "Archive".into(),
        Kind::DiskImage => "Disk image".into(),
        Kind::Pdf => "PDF document".into(),
        Kind::Program => "Program".into(),
        Kind::Windows => "Windows program".into(),
        Kind::Other => "Document".into(),
    }
}

/// Says what is happening, below the files.
fn note(ui: &FilesWindow, text: impl Into<SharedString>) {
    ui.set_message_calm(true);
    ui.set_message(text.into());
}

/// Says what went wrong there, or with nothing to say clears it.
fn complain(ui: &FilesWindow, text: impl Into<SharedString>) {
    ui.set_message_calm(false);
    ui.set_message(text.into());
}

/// Mounts a Mac disk image with `anuvad open`, which shows it in a new
/// window as the Finder does; a failure (an encrypted image, say) shows here.
fn open_disk_image(ui: &FilesWindow, path: PathBuf) {
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    note(&ui, format!("Opening \u{201c}{name}\u{201d}\u{2026}"));
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let out = std::process::Command::new("anuvad").arg("open").arg(&path).stdin(std::process::Stdio::null()).output();
        let msg = match out {
            Ok(o) if o.status.success() => String::new(),
            Ok(o) => {
                let err = String::from_utf8_lossy(&o.stderr);
                let line = err.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("").trim();
                format!("Couldn't open \u{201c}{name}\u{201d}: {}", line.trim_start_matches("anuvad: "))
            }
            Err(_) => "Disk images open with Anuvad, which isn't installed".into(),
        };
        let _ = slint::invoke_from_event_loop(move || {
            if let Some(ui) = weak.upgrade() {
                complain(&ui, msg);
            }
        });
    });
}

/// Runs a Windows program with `kalpa-run`. Its first start sets things up for
/// a while, and what can go wrong goes wrong there, so that is done first and
/// said here.
fn open_windows(ui: &FilesWindow, path: PathBuf) {
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    note(&ui, format!("Getting \u{201c}{name}\u{201d} ready\u{2026}"));
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let out = std::process::Command::new("kalpa-run").arg("--prepare").arg("--").arg(&path).stdin(std::process::Stdio::null()).output();
        let msg = match out {
            Ok(o) if o.status.success() => {
                spawn(&format!("kalpa-run -- {}", quote(&path.to_string_lossy())));
                String::new()
            }
            Ok(o) => {
                let err = String::from_utf8_lossy(&o.stderr);
                let why = err.lines().rev().find_map(|l| l.strip_prefix("kalpa-run: ")).unwrap_or("it didn't start");
                // The path is known here; the name will do.
                format!("Couldn't open \u{201c}{name}\u{201d}: {}", why.replace(&*path.to_string_lossy(), "it"))
            }
            Err(_) => "Windows programs open with Kalpa Proton, which isn't installed".into(),
        };
        let _ = slint::invoke_from_event_loop(move || {
            if let Some(ui) = weak.upgrade() {
                complain(&ui, msg);
            }
        });
    });
}

/// The folders under `$XDG_RUNTIME_DIR/anuvad` that something is mounted on.
fn mounted_images() -> Vec<(String, PathBuf)> {
    let Some(rt) = std::env::var_os("XDG_RUNTIME_DIR") else { return Vec::new() };
    let base = PathBuf::from(rt).join("anuvad");
    let mounts = std::fs::read_to_string("/proc/self/mountinfo").unwrap_or_default();
    let points: Vec<String> = mounts
        .lines()
        .filter_map(|l| l.split(' ').nth(4))
        .map(|p| p.replace("\\040", " ").replace("\\011", "\t").replace("\\012", "\n").replace("\\134", "\\"))
        .collect();
    let Ok(dir) = std::fs::read_dir(&base) else { return Vec::new() };
    let mut out: Vec<(String, PathBuf)> = dir
        .flatten()
        .map(|e| e.path())
        .filter(|p| points.iter().any(|m| Path::new(m) == p.as_path()))
        .filter_map(|p| Some((p.file_name()?.to_string_lossy().into_owned(), p)))
        .collect();
    out.sort();
    out
}

fn ext_upper(e: &Entry) -> String {
    Path::new(&e.name).extension().map(|x| x.to_string_lossy().to_uppercase()).unwrap_or_default()
}

fn when(t: Option<SystemTime>) -> String {
    let Some(t) = t else { return String::new() };
    let t: DateTime<Local> = t.into();
    let today = Local::now().date_naive();
    let d = t.date_naive();
    if d == today {
        format!("Today {}", t.format("%H:%M"))
    } else if today.pred_opt() == Some(d) {
        format!("Yesterday {}", t.format("%H:%M"))
    } else {
        t.format("%-d %b %Y").to_string()
    }
}

fn list(dir: &Path) -> std::io::Result<Vec<Entry>> {
    let mut out = Vec::new();
    for e in std::fs::read_dir(dir)?.flatten() {
        let path = e.path();
        let name = e.file_name().to_string_lossy().into_owned();
        // Follow links, so a link to a folder opens like one.
        let meta = std::fs::metadata(&path).or_else(|_| std::fs::symlink_metadata(&path));
        let Ok(meta) = meta else { continue };
        let is_dir = meta.is_dir();
        out.push(Entry {
            items: if is_dir { std::fs::read_dir(&path).ok().map(|d| d.count()) } else { None },
            size: meta.len(),
            mtime: meta.modified().ok(),
            exec: !is_dir && meta.permissions().mode() & 0o111 != 0,
            is_dir,
            name,
            path,
        });
    }
    out.sort_by(|a, b| b.is_dir.cmp(&a.is_dir).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
    Ok(out)
}

struct State {
    history: Vec<PathBuf>,
    at: usize,
    show_hidden: bool,
    filter: String,
    shown: Vec<Entry>,
    places: Vec<PathBuf>,
    stamp: Option<SystemTime>,
}

impl State {
    fn dir(&self) -> PathBuf {
        self.history[self.at].clone()
    }
}

/// The usual folders in the home folder, made if missing, and a note in
/// Documents the first time.
fn ensure_home() {
    let h = home();
    for d in ["Documents", "Downloads", "Pictures", "Music", "Videos"] {
        let p = h.join(d);
        if !p.exists() && std::fs::create_dir_all(&p).is_ok() && d == "Documents" {
            let _ = std::fs::write(
                p.join("Welcome to Kalpa.txt"),
                "Welcome to Kalpa.\n\nThis is a first look at the desktop. Things to try:\n\n\
                 - Option+Space (Super+Space on a PC keyboard) opens Kalpa Bar: type an app's name, or a sum such as 12*7+3.\n\
                 - Files, Text, Terminal and Settings are in the dock.\n\
                 - Double-click a text file in Files to open it here; Ctrl+S saves.\n\
                 - The toggles button at the top right has Restart and Shut down.\n",
            );
        }
    }
}

/// How Files was started: `kalpa-files [--pick [--title T] [--button B]] [FOLDER]`.
///
/// With --pick, Files chooses a file for another app (Kalpa Browser's
/// uploads): it prints the chosen file's path on stdout and exits 0, or
/// exits 1 if the user cancelled.
#[derive(Default)]
struct Args {
    dir: Option<PathBuf>,
    pick: bool,
    title: Option<String>,
    button: Option<String>,
}

fn args() -> Args {
    let mut a = Args::default();
    let mut it = std::env::args().skip(1);
    while let Some(x) = it.next() {
        match x.as_str() {
            "--pick" => a.pick = true,
            "--title" => a.title = it.next(),
            "--button" => a.button = it.next(),
            _ if a.dir.is_none() && !x.starts_with("--") => a.dir = Some(PathBuf::from(x)),
            _ => {}
        }
    }
    a
}

fn main() {
    if std::env::args().any(|a| a == "--version") {
        println!("kalpa-files {}", env!("CARGO_PKG_VERSION"));
        return;
    }
    let args = args();
    let pick = args.pick;
    match run(args) {
        Ok(Some(chosen)) => println!("{}", chosen.display()),
        Ok(None) if pick => std::process::exit(1),
        Ok(None) => {}
        Err(e) => {
            eprintln!("kalpa-files: {e}");
            std::process::exit(1);
        }
    }
}

/// Runs the window; when picking, returns the chosen file.
fn run(args: Args) -> Result<Option<PathBuf>, Box<dyn std::error::Error>> {
    ensure_home();
    let ui = FilesWindow::new()?;
    let chosen: Rc<RefCell<Option<PathBuf>>> = Rc::new(RefCell::new(None));
    ui.set_picking(args.pick);
    if let Some(t) = &args.title {
        ui.set_pick_title(t.into());
    }
    if let Some(b) = &args.button {
        ui.set_pick_button(b.into());
    }
    // Only works once Slint's platform exists, and before the window shows.
    slint::set_xdg_app_id("org.kalpa.files")?;
    let icons = ui.global::<Icons>();
    let h = home();
    let favourites: Vec<(&str, SharedString, PathBuf)> = vec![
        ("Home", icons.get_home(), h.clone()),
        ("Documents", icons.get_doc_text(), h.join("Documents")),
        ("Downloads", icons.get_download(), h.join("Downloads")),
        ("Pictures", icons.get_image(), h.join("Pictures")),
        ("Music", icons.get_music(), h.join("Music")),
        ("Videos", icons.get_video(), h.join("Videos")),
    ];
    // Disk images Anuvad has open, as the Finder lists them under Locations.
    let images = mounted_images();
    let mut locations: Vec<(&str, SharedString, PathBuf)> =
        images.iter().map(|(name, dir)| (name.as_str(), icons.get_drive(), dir.clone())).collect();
    locations.push(("Trash", icons.get_trash(), trash_dir().join("files")));
    let model = |v: &[(&str, SharedString, PathBuf)]| {
        Rc::new(VecModel::from(v.iter().map(|(n, i, _)| Place { name: (*n).into(), icon: i.clone() }).collect::<Vec<_>>()))
    };
    ui.set_favourites(model(&favourites).into());
    ui.set_locations(model(&locations).into());
    let place_list: Vec<_> = favourites.into_iter().chain(locations).collect();
    let start = args
        .dir
        .clone()
        .filter(|p| p.is_dir())
        .and_then(|p| p.canonicalize().ok())
        .unwrap_or_else(|| h.clone());
    let state = Rc::new(RefCell::new(State {
        history: vec![start],
        at: 0,
        show_hidden: false,
        filter: String::new(),
        shown: Vec::new(),
        places: place_list.into_iter().map(|(_, _, p)| p).collect(),
        stamp: None,
    }));
    let rows = Rc::new(VecModel::<FileRow>::default());
    ui.set_rows(rows.clone().into());

    // Re-reads the folder and fills the list; keeps the selection on `select`.
    let reload: Rc<dyn Fn(Option<String>)> = {
        let ui = ui.as_weak();
        let state = state.clone();
        let rows = rows.clone();
        Rc::new(move |select: Option<String>| {
            let Some(ui) = ui.upgrade() else { return };
            let icons = ui.global::<Icons>();
            let mut st = state.borrow_mut();
            let dir = st.dir();
            let prev = select.or_else(|| {
                let i = ui.get_selected();
                (i >= 0).then(|| st.shown.get(i as usize).map(|e| e.name.clone())).flatten()
            });
            st.stamp = std::fs::metadata(&dir).and_then(|m| m.modified()).ok();
            let (all, err) = match list(&dir) {
                Ok(v) => (v, None),
                Err(e) => (Vec::new(), Some(e)),
            };
            let total = all.len();
            let f = st.filter.to_lowercase();
            let show_hidden = st.show_hidden;
            st.shown = all
                .into_iter()
                .filter(|e| show_hidden || !e.name.starts_with('.'))
                .filter(|e| f.is_empty() || e.name.to_lowercase().contains(&f))
                .collect();
            let mut out = Vec::with_capacity(st.shown.len());
            for e in &st.shown {
                let k = kind(e);
                let (icon, tint, filled) = match k {
                    Kind::Folder => (icons.get_folder(), hex(0x5B8EC4), true),
                    Kind::Text(_) => (icons.get_doc_text(), hex(0x2E5E8C), false),
                    Kind::Image => (icons.get_image(), hex(0xB9603D), false),
                    Kind::Audio => (icons.get_music(), hex(0x7A4E9C), false),
                    Kind::Video => (icons.get_video(), hex(0x3B2F52), false),
                    Kind::Program | Kind::Windows => (icons.get_terminal(), hex(0x1C1B19), false),
                    Kind::Pdf => (icons.get_doc(), hex(0xB9603D), false),
                    Kind::DiskImage => (icons.get_drive(), hex(0x5A6B7A), false),
                    Kind::Archive | Kind::Other => (icons.get_doc(), hex(0x8A857B), false),
                };
                let folder = k == Kind::Folder;
                let tile = if folder { folder_tint(&e.name) } else { tint };
                out.push(FileRow {
                    tile,
                    badge: if folder { SharedString::new() } else { badge(e, k).into() },
                    folder,
                    name: e.name.clone().into(),
                    kind: kind_name(k, e).into(),
                    size: match e.items {
                        Some(1) => "1 item".into(),
                        Some(n) => format!("{n} items").into(),
                        None if e.is_dir => "—".into(),
                        None => sysinfo::human_size(e.size).into(),
                    },
                    modified: when(e.mtime).into(),
                    icon,
                    tint,
                    filled,
                    dimmed: e.name.starts_with('.'),
                });
            }
            rows.set_vec(out);
            let sel = prev.and_then(|n| st.shown.iter().position(|e| e.name == n)).map(|i| i as i32).unwrap_or(-1);
            ui.set_selected(sel);
            let name = if dir == home() {
                "Home".to_string()
            } else if dir == trash_dir().join("files") {
                "Trash".to_string()
            } else {
                dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "Kalpa Disk".into())
            };
            ui.set_folder_name(name.into());
            ui.set_in_trash(dir.starts_with(trash_dir()));
            ui.set_can_back(st.at > 0);
            ui.set_can_forward(st.at + 1 < st.history.len());
            ui.set_can_up(dir.parent().is_some());
            ui.set_show_hidden(st.show_hidden);
            ui.set_current_place(st.places.iter().position(|p| *p == dir).map(|i| i as i32).unwrap_or(-1));
            ui.set_empty_text(
                match &err {
                    Some(e) if e.kind() == std::io::ErrorKind::PermissionDenied => "You don't have permission to see this folder".to_string(),
                    Some(e) => format!("Can't open this folder: {e}"),
                    None if !f.is_empty() => "Nothing matches the filter".into(),
                    None => "This folder is empty".into(),
                }
                .into(),
            );
            let mut status = match st.shown.len() {
                1 => "1 item".to_string(),
                n => format!("{n} items"),
            };
            if total > st.shown.len() && f.is_empty() {
                status += &format!(" ({} hidden)", total - st.shown.len());
            }
            if let Some((_, free)) = sysinfo::disk(&dir.to_string_lossy()) {
                status += &format!(" · {} free", sysinfo::human_size(free));
            }
            ui.set_status(status.into());
        })
    };

    // Opens a folder, keeping history; `select` names an entry to select.
    let go: Rc<dyn Fn(PathBuf, Option<String>)> = {
        let state = state.clone();
        let reload = reload.clone();
        let ui = ui.as_weak();
        Rc::new(move |p: PathBuf, select: Option<String>| {
            {
                let mut st = state.borrow_mut();
                if st.dir() == p {
                    return;
                }
                let at = st.at;
                st.history.truncate(at + 1);
                st.history.push(p);
                st.at += 1;
            }
            if let Some(ui) = ui.upgrade() {
                complain(&ui, "");
                ui.set_selected(-1);
                ui.set_renaming(-1);
            }
            reload(select);
        })
    };

    {
        let state = state.clone();
        let go = go.clone();
        ui.on_go_place(move |i| {
            let p = state.borrow().places.get(i as usize).cloned();
            if let Some(p) = p {
                let _ = std::fs::create_dir_all(&p);
                go(p, None);
            }
        });
    }
    {
        let state = state.clone();
        let reload = reload.clone();
        ui.on_back(move || {
            {
                let mut st = state.borrow_mut();
                if st.at == 0 {
                    return;
                }
                st.at -= 1;
            }
            reload(None);
        });
    }
    {
        let state = state.clone();
        let reload = reload.clone();
        ui.on_forward(move || {
            {
                let mut st = state.borrow_mut();
                if st.at + 1 >= st.history.len() {
                    return;
                }
                st.at += 1;
            }
            reload(None);
        });
    }
    {
        let state = state.clone();
        let go = go.clone();
        ui.on_up(move || {
            let dir = state.borrow().dir();
            if let Some(parent) = dir.parent() {
                let came_from = dir.file_name().map(|n| n.to_string_lossy().into_owned());
                go(parent.to_path_buf(), came_from);
            }
        });
    }
    {
        let state = state.clone();
        let go = go.clone();
        let ui_weak = ui.as_weak();
        let chosen = chosen.clone();
        ui.on_open(move |i| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let target = {
                let st = state.borrow();
                st.shown.get(i as usize).map(|e| (e.path.clone(), e.is_dir, kind(e), kind_name(kind(e), e)))
            };
            let Some((path, is_dir, k, kname)) = target else { return };
            if is_dir {
                go(path, None);
            } else if ui.get_picking() {
                *chosen.borrow_mut() = Some(path);
                let _ = slint::quit_event_loop();
            } else if matches!(k, Kind::Text(_)) {
                spawn(&format!("kalpa-text {}", quote(&path.to_string_lossy())));
                complain(&ui, "");
            } else if k == Kind::DiskImage {
                open_disk_image(&ui, path);
            } else if k == Kind::Windows {
                open_windows(&ui, path);
            } else {
                complain(&ui, format!("No app on Kalpa opens {} files yet", kname.to_lowercase()));
            }
        });
    }
    {
        let state = state.clone();
        let reload = reload.clone();
        let ui_weak = ui.as_weak();
        ui.on_new_folder(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let dir = state.borrow().dir();
            let mut name = "untitled folder".to_string();
            let mut n = 2;
            while dir.join(&name).exists() {
                name = format!("untitled folder {n}");
                n += 1;
            }
            match std::fs::create_dir(dir.join(&name)) {
                Ok(()) => {
                    // Show it even if a filter would hide it.
                    state.borrow_mut().filter.clear();
                    reload(Some(name));
                    ui.set_renaming(ui.get_selected());
                }
                Err(e) => complain(&ui, format!("Couldn't make a folder: {e}")),
            }
        });
    }
    {
        let state = state.clone();
        let reload = reload.clone();
        let ui_weak = ui.as_weak();
        ui.on_rename(move |i, new| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let new = new.trim().to_string();
            let Some(old) = state.borrow().shown.get(i as usize).map(|e| e.path.clone()) else { return };
            if new.is_empty() || new.contains('/') || new == "." || new == ".." {
                complain(&ui, "A name can't be empty or contain /");
                return;
            }
            let to = old.with_file_name(&new);
            if to == old {
                return;
            }
            if to.exists() {
                complain(&ui, format!("“{new}” already exists here"));
                return;
            }
            match std::fs::rename(&old, &to) {
                Ok(()) => {
                    complain(&ui, "");
                    reload(Some(new));
                }
                Err(e) => complain(&ui, format!("Couldn't rename: {e}")),
            }
        });
    }
    {
        let state = state.clone();
        let reload = reload.clone();
        let ui_weak = ui.as_weak();
        ui.on_trash(move |i| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let Some(path) = state.borrow().shown.get(i as usize).map(|e| e.path.clone()) else { return };
            let in_trash = path.starts_with(trash_dir());
            let r = if in_trash {
                // Already in the Trash: delete for good.
                if path.is_dir() {
                    std::fs::remove_dir_all(&path)
                } else {
                    std::fs::remove_file(&path)
                }
                .map(|_| String::new())
            } else {
                move_to_trash(&path)
            };
            match r {
                Ok(_) => {
                    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                    note(&ui, if in_trash { format!("Deleted “{name}”") } else { format!("Moved “{name}” to the Trash") });
                    let next = {
                        let st = state.borrow();
                        st.shown.get(i as usize + 1).or_else(|| if i > 0 { st.shown.get(i as usize - 1) } else { None }).map(|e| e.name.clone())
                    };
                    reload(next);
                }
                Err(e) => complain(&ui, format!("Couldn't move it to the Trash: {e}")),
            }
        });
    }
    {
        let state = state.clone();
        let reload = reload.clone();
        ui.on_toggle_hidden(move || {
            {
                let mut st = state.borrow_mut();
                st.show_hidden = !st.show_hidden;
            }
            reload(None);
        });
    }
    {
        let state = state.clone();
        let reload = reload.clone();
        ui.on_filter(move |t| {
            state.borrow_mut().filter = t.to_string();
            reload(None);
        });
    }
    {
        let state = state.clone();
        ui.on_open_terminal(move || {
            let dir = state.borrow().dir();
            spawn(&format!("foot --working-directory={}", quote(&dir.to_string_lossy())));
        });
    }

    kalpa_shell::wire_chrome!(ui);
    ui.on_win_close(|| {
        let _ = slint::quit_event_loop();
    });
    ui.on_pick_cancel(|| {
        let _ = slint::quit_event_loop();
    });
    {
        // The choose button: opens the selected item, which for a file chooses it.
        let ui_weak = ui.as_weak();
        ui.on_pick(move || {
            if let Some(ui) = ui_weak.upgrade() {
                let i = ui.get_selected();
                if i >= 0 {
                    ui.invoke_open(i);
                }
            }
        });
    }

    reload(None);

    // Follow changes made elsewhere (a terminal, Text saving a file).
    let watch = Timer::default();
    {
        let state = state.clone();
        let reload = reload.clone();
        let ui_weak = ui.as_weak();
        watch.start(TimerMode::Repeated, Duration::from_millis(1500), move || {
            let changed = {
                let st = state.borrow();
                std::fs::metadata(st.dir()).and_then(|m| m.modified()).ok() != st.stamp
            };
            let renaming = ui_weak.upgrade().map(|u| u.get_renaming() >= 0).unwrap_or(false);
            if changed && !renaming {
                reload(None);
            }
        });
    }
    ui.run()?;
    let picked = chosen.borrow_mut().take();
    Ok(picked)
}

/// Moves a file or folder into the freedesktop.org Trash, with the
/// .trashinfo that says where it came from. Returns the name it got there.
fn move_to_trash(path: &Path) -> std::io::Result<String> {
    let trash = trash_dir();
    std::fs::create_dir_all(trash.join("files"))?;
    std::fs::create_dir_all(trash.join("info"))?;
    let base = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "item".into());
    let mut name = base.clone();
    let mut n = 2;
    while trash.join("files").join(&name).exists() || trash.join("info").join(format!("{name}.trashinfo")).exists() {
        name = format!("{base}.{n}");
        n += 1;
    }
    let info = format!(
        "[Trash Info]\nPath={}\nDeletionDate={}\n",
        encode_path(&path.to_string_lossy()),
        Local::now().format("%Y-%m-%dT%H:%M:%S")
    );
    std::fs::write(trash.join("info").join(format!("{name}.trashinfo")), info)?;
    if let Err(e) = std::fs::rename(path, trash.join("files").join(&name)) {
        let _ = std::fs::remove_file(trash.join("info").join(format!("{name}.trashinfo")));
        return Err(e);
    }
    Ok(name)
}

/// Percent-encodes a path for a .trashinfo file.
fn encode_path(p: &str) -> String {
    let mut out = String::new();
    for b in p.bytes() {
        if b.is_ascii_alphanumeric() || b"/-_.~".contains(&b) {
            out.push(b as char);
        } else {
            out += &format!("%{b:02X}");
        }
    }
    out
}
