//! kalpa-settings, Settings: what this machine is and how it is set up, the
//! dock and the desktop, the keyboard layout, and Restart / Shut down.
//! `kalpa-settings [--section about|network|display|dock|keyboard|time|storage|power]`.

use chrono::Local;
use kalpa_shell::{
    platform::spawn,
    prefs::{self, DOCK_MAX, DOCK_MIN, MAGNIFIED_MAX},
    sysinfo, Icons, Section, SettingAction, SettingGroup, SettingRow, SettingsWindow,
};
use slint::{Color, ComponentHandle, Model, ModelRc, SharedString, Timer, TimerMode, VecModel};
use std::{
    cell::RefCell,
    path::PathBuf,
    rc::Rc,
    time::{Duration, Instant},
};

// id, name, the words a search finds it by, and its tile.
const SECTIONS: [(&str, &str, &str, u32); 8] = [
    ("about", "About", "kalpa version build computer name processor memory", 0x8E8E93),
    ("network", "Network", "wi-fi wifi ethernet internet ip address router", 0x3D8BF5),
    ("display", "Display", "screen resolution scale", 0x3D8BF5),
    ("dock", "Desktop & Dock", "dock size magnification hide indicators widgets desktop", 0x1D1D1F),
    ("keyboard", "Keyboard", "layout repeat keys", 0x8E8E93),
    ("time", "Date & Time", "clock time zone date", 0x8E8E93),
    ("storage", "Storage", "disk space files", 0x8E8E93),
    ("power", "Power", "restart shut down session uptime", 0x2FA36B),
];

const LAYOUTS: [(&str, &str, &str); 5] = [
    ("us", "", "English (US)"),
    ("gb", "", "English (UK)"),
    ("in", "eng", "English (India)"),
    ("de", "", "German"),
    ("fr", "", "French"),
];

fn row(label: &str, value: impl Into<String>) -> SettingRow {
    SettingRow { label: label.into(), value: value.into().into(), ..Default::default() }
}

fn switch(id: &str, label: &str, on: bool, hint: &str) -> SettingRow {
    SettingRow { label: label.into(), kind: "switch".into(), id: id.into(), on, hint: hint.into(), ..Default::default() }
}

fn slider(id: &str, label: &str, level: f32, ends: (&str, &str), disabled: bool) -> SettingRow {
    SettingRow {
        label: label.into(),
        kind: "slider".into(),
        id: id.into(),
        level: level.clamp(0.0, 1.0),
        low: ends.0.into(),
        high: ends.1.into(),
        disabled,
        ..Default::default()
    }
}

fn rgb(c: u32) -> Color {
    Color::from_rgb_u8((c >> 16) as u8, (c >> 8) as u8, c as u8)
}

/// Settings ▸ Desktop & Dock: a switch or a slider moved.
fn set_pref(id: &str, on: Option<bool>, level: Option<f32>) -> std::io::Result<()> {
    let mut p = prefs::load();
    let at = |lo: u32, hi: u32| level.map(|v| lo + ((hi - lo) as f32 * v.clamp(0.0, 1.0)).round() as u32);
    match (id, on) {
        ("dock.magnify", Some(v)) => p.dock.magnify = v,
        ("dock.autohide", Some(v)) => p.dock.autohide = v,
        ("dock.animate", Some(v)) => p.dock.animate = v,
        ("dock.indicators", Some(v)) => p.dock.indicators = v,
        ("desktop.widgets", Some(v)) => p.desktop.widgets = v,
        ("desktop.characters", Some(v)) => p.desktop.characters = v,
        ("desktop.reduce-motion", Some(v)) => p.desktop.reduce_motion = v,
        ("dock.size", _) => {
            if let Some(v) = at(DOCK_MIN, DOCK_MAX) {
                // The magnified size keeps its lead over the tiles.
                let lead = p.dock.magnified_size.saturating_sub(p.dock.size);
                p.dock.size = v;
                p.dock.magnified_size = v + lead;
            }
        }
        ("dock.magnified", _) => {
            if let Some(v) = at(DOCK_MIN, MAGNIFIED_MAX) {
                p.dock.magnified_size = v;
            }
        }
        _ => return Ok(()),
    }
    prefs::save(&p.clamped())
}

fn act(id: &str, label: &str, icon: SharedString, primary: bool, danger: bool) -> SettingAction {
    SettingAction { id: id.into(), label: label.into(), icon, primary, danger }
}

fn group(title: &str, rows: Vec<SettingRow>, actions: Vec<SettingAction>, note: &str) -> SettingGroup {
    SettingGroup {
        title: title.into(),
        note: note.into(),
        rows: ModelRc::new(VecModel::from(rows)),
        actions: ModelRc::new(VecModel::from(actions)),
    }
}

fn home() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| "/".into())
}

fn user_config() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).unwrap_or_else(|| home().join(".config")).join("kalpa/compositor.toml")
}

/// The compositor.toml the compositor reads: the first one found.
fn compositor_config() -> String {
    for p in [user_config(), "/etc/kalpa/compositor.toml".into(), "/usr/share/kalpa/compositor.toml".into()] {
        if let Ok(t) = std::fs::read_to_string(&p) {
            return t;
        }
    }
    String::new()
}

/// A key's value in a section of a simple TOML file.
fn toml_get(text: &str, section: &str, key: &str) -> Option<String> {
    let mut cur = String::new();
    for l in text.lines() {
        let t = l.trim();
        if t.starts_with('[') {
            cur = t.trim_matches(|c| c == '[' || c == ']').trim().to_string();
            continue;
        }
        if cur != section || t.starts_with('#') {
            continue;
        }
        if let Some((k, v)) = t.split_once('=') {
            if k.trim() == key {
                let v = v.split('#').next().unwrap_or("").trim();
                return Some(v.trim_matches('"').to_string());
            }
        }
    }
    None
}

/// Sets keys of one section in a simple TOML file, keeping everything else;
/// an empty value removes the key.
fn toml_set(text: &str, section: &str, values: &[(&str, &str)]) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut found = false;
    let mut done: Vec<String> = Vec::new();
    let flush = |out: &mut Vec<String>, done: &mut Vec<String>| {
        for (k, v) in values {
            if !done.iter().any(|d| d == k) && !v.is_empty() {
                out.push(format!("{k} = \"{v}\""));
            }
        }
        done.extend(values.iter().map(|(k, _)| k.to_string()));
    };
    for l in text.lines() {
        let t = l.trim();
        if t.starts_with('[') {
            if cur == section {
                flush(&mut out, &mut done);
            }
            cur = t.trim_matches(|c| c == '[' || c == ']').trim().to_string();
            found |= cur == section;
            out.push(l.to_string());
            continue;
        }
        if cur == section && !t.starts_with('#') {
            if let Some((k, _)) = t.split_once('=') {
                if let Some((k, v)) = values.iter().find(|(name, _)| *name == k.trim()) {
                    if !v.is_empty() {
                        out.push(format!("{k} = \"{v}\""));
                    }
                    done.push(k.to_string());
                    continue;
                }
            }
        }
        out.push(l.to_string());
    }
    if cur == section {
        flush(&mut out, &mut done);
    }
    if !found {
        out.push(String::new());
        out.push(format!("[{section}]"));
        flush(&mut out, &mut done);
    }
    out.join("\n") + "\n"
}

struct State {
    section: usize,
    armed: Option<(String, Instant)>,
    message: String,
}

fn build(ui: &SettingsWindow, st: &State) {
    let icons = ui.global::<Icons>();
    let (id, name, _, _) = SECTIONS[st.section];
    ui.set_heading(name.into());
    ui.set_hero(id == "about");
    let mut groups = Vec::new();
    match id {
        "about" => {
            let os = sysinfo::os_release();
            let get = |k: &str| os.get(k).cloned().unwrap_or_default();
            let name = get("NAME");
            ui.set_hero_title(if name.is_empty() { "Kalpa OS".into() } else { name.into() });
            // IMAGE_VERSION is the build's date and time, 20261123.165948.
            let build = get("IMAGE_VERSION");
            let built = chrono::NaiveDate::parse_from_str(build.get(..8).unwrap_or(""), "%Y%m%d").ok();
            ui.set_hero_subtitle(
                match built {
                    Some(d) => format!("Preview · {}", d.format("%-d %B %Y")),
                    None => "Preview".into(),
                }
                .into(),
            );
            groups.push(group(
                "This computer",
                vec![
                    row("Name", sysinfo::hostname()),
                    row("Processor", sysinfo::processor()),
                    row("Memory", sysinfo::memory_size()),
                ]
                .into_iter()
                .chain(sysinfo::screens().into_iter().take(1).map(|(c, m)| row(&sysinfo::screen_name(&c), m)))
                .collect(),
                vec![],
                "",
            ));
            let mut sw = vec![row("Version", match built {
                Some(d) => format!("Preview {}", d.format("%Y.%m")),
                None => "Preview".into(),
            })];
            if !build.is_empty() {
                sw.push(row("Build", build));
            }
            groups.push(group(
                "Software",
                sw,
                vec![],
                "Kalpa's own files are signed and read-only. Updates replace them whole, and if one fails, Kalpa goes back to the version before.",
            ));
        }
        "network" => {
            let ifaces = sysinfo::interfaces();
            if ifaces.is_empty() {
                groups.push(group("", vec![row("Network", "No network hardware found")], vec![], ""));
            }
            for i in ifaces {
                let connected = i.up && !i.addrs.is_empty();
                let mut rows = vec![row(
                    "Status",
                    if connected {
                        "Connected"
                    } else if i.up {
                        "Connecting…"
                    } else {
                        "Not connected"
                    },
                )];
                // The address people look for: IPv4 first, never link-local.
                let addr = i
                    .addrs
                    .iter()
                    .find(|a| a.contains('.'))
                    .or_else(|| i.addrs.iter().find(|a| !a.starts_with("fe80")))
                    .map(|a| a.split('/').next().unwrap_or(a).to_string());
                if let Some(a) = addr {
                    rows.push(row("IP address", a));
                }
                if !i.speed.is_empty() {
                    rows.push(row("Speed", i.speed.clone()));
                }
                groups.push(group(if i.wifi { "Wi-Fi" } else { "Ethernet" }, rows, vec![], ""));
            }
            groups.push(group(
                "Internet",
                vec![row("Router", sysinfo::default_gateway().unwrap_or_else(|| "None".into()))],
                vec![],
                "Kalpa sets up wired networks by itself. Wi-Fi settings come in a later preview.",
            ));
        }
        "display" => {
            let mut rows: Vec<SettingRow> =
                sysinfo::screens().into_iter().map(|(c, m)| row(&sysinfo::screen_name(&c), m)).collect();
            if rows.is_empty() {
                let mode = sysinfo::display_mode();
                if !mode.is_empty() {
                    rows.push(row("Display", mode));
                }
            }
            let scale = std::env::var("KALPA_SCALE").ok().and_then(|s| s.parse::<f64>().ok());
            rows.push(row(
                "Scale",
                match scale {
                    Some(s) => format!("{:.0}%", s * 100.0),
                    None => match toml_get(&compositor_config(), "", "scale").and_then(|s| s.parse::<f64>().ok()) {
                        Some(s) if s > 0.0 => format!("{:.0}%", s * 100.0),
                        _ => "Automatic".into(),
                    },
                },
            ));
            groups.push(group("", rows, vec![], "Changing the resolution and scale here comes in a later preview"));
        }
        "keyboard" => {
            let cfg = compositor_config();
            let layout = toml_get(&cfg, "keyboard", "layout").unwrap_or_else(|| "us".into());
            let variant = toml_get(&cfg, "keyboard", "variant").unwrap_or_default();
            let current = LAYOUTS.iter().find(|(l, v, _)| *l == layout && *v == variant).map(|(_, _, n)| n.to_string());
            groups.push(group(
                "",
                vec![
                    row("Layout", current.unwrap_or_else(|| if variant.is_empty() { layout.clone() } else { format!("{layout} ({variant})") })),
                    row("Repeat after", format!("{} ms", toml_get(&cfg, "keyboard", "repeat_delay").unwrap_or_else(|| "600".into()))),
                    row("Repeat rate", format!("{} per second", toml_get(&cfg, "keyboard", "repeat_rate").unwrap_or_else(|| "25".into()))),
                ],
                vec![],
                "",
            ));
            groups.push(group(
                "Layout",
                vec![],
                LAYOUTS
                    .iter()
                    .map(|(l, v, n)| act(&format!("layout:{l}:{v}"), n, SharedString::new(), *l == layout && *v == variant, false))
                    .collect(),
                "A new layout takes effect when the session restarts",
            ));
            groups.push(group("", vec![], vec![act("session", "Restart session", icons.get_restart(), false, false)], ""));
        }
        "dock" => {
            let p = prefs::load();
            let d = &p.dock;
            let span = |v: u32, lo: u32, hi: u32| (v.saturating_sub(lo)) as f32 / (hi - lo) as f32;
            groups.push(group(
                "Dock",
                vec![
                    slider("dock.size", "Size", span(d.size, DOCK_MIN, DOCK_MAX), ("Small", "Large"), false),
                    switch("dock.magnify", "Magnification", d.magnify, "Tiles grow as the pointer passes over them"),
                    slider("dock.magnified", "Magnified size", span(d.magnified_size, DOCK_MIN, MAGNIFIED_MAX), ("Small", "Large"), !d.magnify),
                    switch("dock.autohide", "Hide the dock until it's needed", d.autohide, ""),
                    switch("dock.animate", "Animate opening apps", d.animate, ""),
                    switch("dock.indicators", "Show indicators for open apps", d.indicators, ""),
                ],
                vec![],
                "Right-clicking the dock opens these settings",
            ));
            groups.push(group(
                "Desktop",
                vec![
                    switch("desktop.widgets", "Show widgets", p.desktop.widgets, "The clock, this month and Ask Kalpa"),
                    switch("desktop.characters", "Show characters", p.desktop.characters, "Kalpa, Surya and Chandra, and a sky that follows the time"),
                    switch("desktop.reduce-motion", "Reduce motion", p.desktop.reduce_motion, "Things change in place, and the dock doesn't magnify"),
                ],
                vec![],
                "",
            ));
        }
        "time" => {
            let now = Local::now();
            groups.push(group(
                "",
                vec![
                    row("Date", now.format("%A, %-d %B %Y").to_string()),
                    row("Time", now.format("%-I:%M %p").to_string()),
                    row("Time zone", sysinfo::timezone_name()),
                    row("Clock", if sysinfo::clock_synced() { "Set from the internet" } else { "Not synchronised yet" }),
                ],
                vec![],
                "The time zone is set when Kalpa is installed",
            ));
        }
        "storage" => {
            let place = home();
            let mut rows = Vec::new();
            if let Some((total, free)) = sysinfo::disk(&place.to_string_lossy()) {
                rows.push(row("Used", sysinfo::human_size(total.saturating_sub(free))));
                rows.push(row("Available", sysinfo::human_size(free)));
                rows.push(row("Size", sysinfo::human_size(total)));
            }
            groups.push(group("Your files and apps", rows, vec![act("files", "Open Home in Files", icons.get_folder(), false, false)], ""));
            if let Some((total, _)) = sysinfo::disk("/usr") {
                groups.push(group(
                    "System",
                    vec![row("Kalpa itself", sysinfo::human_size(total))],
                    vec![],
                    "Kalpa's own files are read-only and checked as they are read; updates replace them whole",
                ));
            }
        }
        _ => {
            let armed = st.armed.as_ref().filter(|(_, t)| t.elapsed() < Duration::from_secs(5)).map(|(a, _)| a.as_str());
            groups.push(group(
                "This computer",
                vec![row("Turned on", format!("{} ago", sysinfo::human_duration(sysinfo::uptime())))],
                vec![
                    act("power:reboot", if armed == Some("power:reboot") { "Restart now" } else { "Restart" }, icons.get_restart(), armed == Some("power:reboot"), false),
                    act(
                        "power:poweroff",
                        if armed == Some("power:poweroff") { "Shut down now" } else { "Shut down" },
                        icons.get_power(),
                        armed == Some("power:poweroff"),
                        armed != Some("power:poweroff"),
                    ),
                ],
                "",
            ));
            groups.push(group(
                "Session",
                vec![],
                vec![act("session", "Restart session", icons.get_restart(), false, false)],
                "Closes every app and starts the desktop again",
            ));
        }
    }
    ui.set_groups(ModelRc::new(VecModel::from(groups)));
    ui.set_message(st.message.clone().into());
}

fn main() {
    if std::env::args().any(|a| a == "--version") {
        println!("kalpa-settings {}", env!("CARGO_PKG_VERSION"));
        return;
    }
    if let Err(e) = run() {
        eprintln!("kalpa-settings: {e}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let ui = SettingsWindow::new()?;
    ui.global::<kalpa_shell::Motion>().set_reduced(kalpa_shell::prefs::load().desktop.reduce_motion);
    // Only works once Slint's platform exists, and before the window shows.
    slint::set_xdg_app_id("org.kalpa.settings")?;
    let icons = ui.global::<Icons>();
    let section_icons = [
        icons.get_info(),
        icons.get_wired(),
        icons.get_display(),
        icons.get_dock(),
        icons.get_keyboard(),
        icons.get_clock(),
        icons.get_drive(),
        icons.get_power(),
    ];
    let sections = Rc::new(VecModel::from(
        SECTIONS
            .iter()
            .zip(section_icons)
            .map(|((_, n, _, tile), i)| Section { name: (*n).into(), icon: i, tile: rgb(*tile), hidden: false })
            .collect::<Vec<_>>(),
    ));
    ui.set_sections(sections.clone().into());
    // The search keeps the sections whose name or words match.
    ui.on_search(move |q| {
        let q = q.trim().to_lowercase();
        for (k, (_, name, words, _)) in SECTIONS.iter().enumerate() {
            if let Some(mut s) = sections.row_data(k) {
                let hidden = !q.is_empty() && !name.to_lowercase().contains(&q) && !words.contains(&q);
                if s.hidden != hidden {
                    s.hidden = hidden;
                    sections.set_row_data(k, s);
                }
            }
        }
    });
    let args: Vec<String> = std::env::args().collect();
    let start = args
        .iter()
        .position(|a| a == "--section")
        .and_then(|i| args.get(i + 1))
        .and_then(|s| SECTIONS.iter().position(|(id, ..)| id == s))
        .unwrap_or(0);
    let state = Rc::new(RefCell::new(State { section: start, armed: None, message: String::new() }));
    ui.set_current(start as i32);
    build(&ui, &state.borrow());

    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_pick(move |i| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut st = state.borrow_mut();
            st.section = (i.max(0) as usize).min(SECTIONS.len() - 1);
            st.armed = None;
            st.message.clear();
            build(&ui, &st);
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_action(move |id| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let id = id.to_string();
            let mut st = state.borrow_mut();
            if let Some(what) = id.strip_prefix("power:") {
                let confirmed = st.armed.as_ref().is_some_and(|(a, t)| *a == id && t.elapsed() < Duration::from_secs(5));
                if confirmed {
                    st.message = match sysinfo::power(what) {
                        Ok(()) => if what == "reboot" { "Restarting…" } else { "Shutting down…" }.into(),
                        Err(e) => format!("Couldn't: {e}"),
                    };
                    st.armed = None;
                } else {
                    st.armed = Some((id.clone(), Instant::now()));
                    st.message = "Click again to confirm.".into();
                }
            } else if let Some(rest) = id.strip_prefix("layout:") {
                let (layout, variant) = rest.split_once(':').unwrap_or((rest, ""));
                let new = toml_set(&compositor_config(), "keyboard", &[("layout", layout), ("variant", variant)]);
                let p = user_config();
                let r = p.parent().map(std::fs::create_dir_all).unwrap_or(Ok(())).and_then(|_| std::fs::write(&p, new));
                st.message = match r {
                    Ok(()) => "Saved. Restart the session to use the new layout.".into(),
                    Err(e) => format!("Couldn't save it: {e}"),
                };
            } else if id == "session" {
                match sysinfo::compositor_pid() {
                    Some(pid) => unsafe {
                        libc::kill(pid, libc::SIGTERM);
                    },
                    None => st.message = "The session isn't running as this user".into(),
                }
            } else if id == "files" {
                spawn("kalpa-files");
            }
            build(&ui, &st);
        });
    }
    // Desktop & Dock: saved at once; the shell picks it up.
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_toggle(move |id, on| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut st = state.borrow_mut();
            st.message = match set_pref(&id, Some(on), None) {
                Ok(()) => String::new(),
                Err(e) => format!("Couldn't save it: {e}"),
            };
            build(&ui, &st);
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_level(move |id, v| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut st = state.borrow_mut();
            st.message = match set_pref(&id, None, Some(v)) {
                Ok(()) => String::new(),
                Err(e) => format!("Couldn't save it: {e}"),
            };
            build(&ui, &st);
        });
    }

    // Keep the time, addresses and uptime current.
    let tick = Timer::default();
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        tick.start(TimerMode::Repeated, Duration::from_secs(5), move || {
            if let Some(ui) = ui_weak.upgrade() {
                let mut st = state.borrow_mut();
                if st.armed.as_ref().is_some_and(|(_, t)| t.elapsed() >= Duration::from_secs(5)) {
                    st.armed = None;
                    st.message.clear();
                }
                // Only what changes by itself; a slider being dragged stays.
                if matches!(SECTIONS[st.section].0, "network" | "time" | "power") {
                    build(&ui, &st);
                }
            }
        });
    }
    kalpa_shell::wire_chrome!(ui);
    ui.on_win_close(|| {
        let _ = slint::quit_event_loop();
    });
    ui.run()?;
    Ok(())
}
