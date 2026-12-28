//! Installed applications, from freedesktop `.desktop` files.

use std::path::PathBuf;

#[derive(Clone, Debug, Default)]
pub struct DesktopApp {
    /// File name without `.desktop` (matches the Wayland app id for most apps).
    pub id: String,
    pub name: String,
    pub generic: String,
    pub comment: String,
    pub exec: String,
    pub keywords: String,
    pub wm_class: String,
    pub terminal: bool,
    /// "Game;ArcadeGame;" as the file has it.
    pub categories: String,
    /// A theme icon name, or a path.
    pub icon: String,
}

pub fn dirs() -> Vec<PathBuf> {
    let mut v = Vec::new();
    if let Some(h) = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share"))) {
        v.push(h.join("applications"));
    }
    let sys = std::env::var("XDG_DATA_DIRS").unwrap_or_else(|_| "/usr/local/share:/usr/share".into());
    for d in sys.split(':').filter(|d| !d.is_empty()) {
        v.push(PathBuf::from(d).join("applications"));
    }
    v.push("/var/lib/flatpak/exports/share/applications".into());
    v
}

fn parse(id: &str, text: &str) -> Option<DesktopApp> {
    let mut app = DesktopApp { id: id.to_string(), ..Default::default() };
    let mut in_entry = false;
    let mut hidden = false;
    let mut kind = String::new();
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_entry = line == "[Desktop Entry]";
            continue;
        }
        if !in_entry {
            continue;
        }
        let Some((k, v)) = line.split_once('=') else { continue };
        let (k, v) = (k.trim(), v.trim());
        match k {
            "Name" => app.name = v.to_string(),
            "GenericName" => app.generic = v.to_string(),
            "Comment" => app.comment = v.to_string(),
            "Exec" => app.exec = v.to_string(),
            "Keywords" => app.keywords = v.replace(';', " "),
            "StartupWMClass" => app.wm_class = v.to_string(),
            "Terminal" => app.terminal = v == "true",
            "Categories" => app.categories = v.to_string(),
            "Icon" => app.icon = v.to_string(),
            "NoDisplay" | "Hidden" => hidden |= v == "true",
            "Type" => kind = v.to_string(),
            _ => {}
        }
    }
    (!hidden && kind == "Application" && !app.name.is_empty() && !app.exec.is_empty()).then_some(app)
}

pub fn load() -> Vec<DesktopApp> {
    load_from(&dirs())
}

/// The apps in these `applications` directories (earlier ones win).
pub fn load_from(dirs: &[PathBuf]) -> Vec<DesktopApp> {
    let mut apps: Vec<DesktopApp> = Vec::new();
    for d in dirs {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            let Some(name) = p.file_name().and_then(|n| n.to_str()) else { continue };
            let Some(id) = name.strip_suffix(".desktop") else { continue };
            if apps.iter().any(|a| a.id == id) {
                continue; // earlier directories win
            }
            if let Some(a) = std::fs::read_to_string(&p).ok().and_then(|t| parse(id, &t)) {
                apps.push(a);
            }
        }
    }
    apps.sort_by_key(|a| a.name.to_lowercase());
    apps
}

/// The command line for an Exec= value: field codes removed.
pub fn command(app: &DesktopApp) -> String {
    let mut out = String::new();
    let mut chars = app.exec.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '%' {
            match chars.next() {
                Some('%') => out.push('%'),
                _ => {}
            }
        } else {
            out.push(c);
        }
    }
    let cmd = out.trim().to_string();
    if app.terminal {
        format!("foot -e {cmd}")
    } else {
        cmd
    }
}

/// A display name for a window's app id: its desktop entry's Name, else
/// the id made readable ("org.gnome.TextEditor" → "TextEditor", and a
/// Windows program's "river.exe" → "River").
pub fn display_name(app_id: &str, apps: &[DesktopApp]) -> String {
    if app_id.is_empty() {
        return String::new();
    }
    let lower = app_id.to_lowercase();
    if let Some(a) = apps.iter().find(|a| a.id.to_lowercase() == lower || a.wm_class.to_lowercase() == lower) {
        return a.name.clone();
    }
    let last = match lower.strip_suffix(".exe") {
        Some(stem) if !stem.is_empty() => app_id.get(..stem.len()).unwrap_or(app_id),
        _ => app_id.rsplit('.').next().unwrap_or(app_id),
    };
    let mut c = last.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => String::new(),
    }
}

/// Kalpa's own apps (and the terminal), by app id or desktop file name: the
/// kind of their drawing in ui/appicons.slint, then a tile colour, glyph
/// colour and line icon for places a drawing does not fit. None for other
/// apps, which get a letter tile. Shared by Kalpa Bar and the dock.
pub fn own_tile(icons: &crate::Icons, id: &str) -> Option<(&'static str, u32, u32, slint::SharedString)> {
    let id = id.to_lowercase();
    let has = |k: &str| id.contains(k);
    Some(if has("foot") {
        ("terminal", 0x1C1B19, 0x7CF0D4, icons.get_terminal())
    } else if has("org.kalpa.files") {
        ("files", 0x5B8EC4, 0xFFFFFF, icons.get_folder())
    } else if has("org.kalpa.text") {
        ("text", 0x2E5E8C, 0xFFFFFF, icons.get_doc_text())
    } else if has("org.kalpa.settings") {
        ("settings", 0x8E897F, 0xFFFFFF, icons.get_gear())
    } else if has("org.kalpa.browser") {
        ("browser", 0x2F6B4F, 0xFBF3E4, icons.get_browser())
    } else if has("org.kalpa.activity") {
        ("activity", 0x1C1B19, 0x7CF0D4, icons.get_activity())
    } else if has("org.kalpa.sysinfo") {
        ("sysinfo", 0x6B675F, 0xFFFFFF, icons.get_info())
    } else if has("org.kalpa.disks") {
        ("disks", 0x8E897F, 0xFFFFFF, icons.get_drive())
    } else if has("org.kalpa.shortcuts") {
        ("shortcuts", 0x7B57B5, 0xFFFFFF, icons.get_sparkle())
    } else if has("org.kalpa.calendar") {
        ("calendar", 0xFFFFFF, 0xB9603D, icons.get_calendar())
    } else if has("org.kalpa.calculator") {
        ("calculator", 0xECE6DA, 0x2F6B4F, icons.get_calculator())
    } else if has("org.kalpa.clock") {
        ("clock", 0x1C1B19, 0xFFFFFF, icons.get_clock())
    } else if has("org.kalpa.games") {
        ("games", 0x3B2F52, 0xEBB07A, icons.get_gamepad())
    } else {
        return None;
    })
}

/// Sets the time and date the Clock and Calendar icons show, in one
/// window's IconTime (each Slint window has its own globals).
pub fn set_icon_time(t: &crate::IconTime, now: &chrono::DateTime<chrono::Local>) {
    use chrono::Timelike;
    use chrono::Datelike;
    t.set_hour(now.hour() as i32);
    t.set_minute(now.minute() as i32);
    t.set_second(now.second() as i32);
    t.set_day(now.day() as i32);
    t.set_weekday(now.format("%a").to_string().into());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn apps_without_an_entry_get_a_readable_name() {
        for (id, name) in [("org.gnome.TextEditor", "TextEditor"), ("river.exe", "River"), ("Setup.v2.EXE", "Setup.v2"), (".exe", "Exe"), ("foot", "Foot"), ("", "")] {
            assert_eq!(display_name(id, &[]), name, "{id}");
        }
    }
}
