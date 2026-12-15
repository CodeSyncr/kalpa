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
}

fn dirs() -> Vec<PathBuf> {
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
            "NoDisplay" | "Hidden" => hidden |= v == "true",
            "Type" => kind = v.to_string(),
            _ => {}
        }
    }
    (!hidden && kind == "Application" && !app.name.is_empty() && !app.exec.is_empty()).then_some(app)
}

pub fn load() -> Vec<DesktopApp> {
    let mut apps: Vec<DesktopApp> = Vec::new();
    for d in dirs() {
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
/// the id made readable ("org.gnome.TextEditor" → "TextEditor").
pub fn display_name(app_id: &str, apps: &[DesktopApp]) -> String {
    if app_id.is_empty() {
        return String::new();
    }
    let lower = app_id.to_lowercase();
    if let Some(a) = apps.iter().find(|a| a.id.to_lowercase() == lower || a.wm_class.to_lowercase() == lower) {
        return a.name.clone();
    }
    let last = app_id.rsplit('.').next().unwrap_or(app_id);
    let mut c = last.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => String::new(),
    }
}
