//! kalpa-settings, Settings: what this machine is and how it is set up, the
//! keyboard layout, and Restart / Shut down. `kalpa-settings [--section
//! about|network|display|keyboard|time|storage|power]`.

use chrono::Local;
use kalpa_shell::{
    platform::spawn, sysinfo, Icons, Section, SettingAction, SettingGroup, SettingRow, SettingsWindow,
};
use slint::{ComponentHandle, ModelRc, SharedString, Timer, TimerMode, VecModel};
use std::{
    cell::RefCell,
    path::PathBuf,
    rc::Rc,
    time::{Duration, Instant},
};

const SECTIONS: [(&str, &str); 7] = [
    ("about", "About"),
    ("network", "Network"),
    ("display", "Display"),
    ("keyboard", "Keyboard"),
    ("time", "Date & Time"),
    ("storage", "Storage"),
    ("power", "Power"),
];

const LAYOUTS: [(&str, &str, &str); 5] = [
    ("us", "", "English (US)"),
    ("gb", "", "English (UK)"),
    ("in", "eng", "English (India)"),
    ("de", "", "German"),
    ("fr", "", "French"),
];

fn row(label: &str, value: impl Into<String>) -> SettingRow {
    SettingRow { label: label.into(), value: value.into().into() }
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
    let (id, name) = SECTIONS[st.section];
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
                "THIS COMPUTER",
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
                "SOFTWARE",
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
                groups.push(group(if i.wifi { "WI-FI" } else { "ETHERNET" }, rows, vec![], ""));
            }
            groups.push(group(
                "INTERNET",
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
            groups.push(group("", rows, vec![], "Changing the resolution and scale here comes in a later preview."));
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
                "LAYOUT",
                vec![],
                LAYOUTS
                    .iter()
                    .map(|(l, v, n)| act(&format!("layout:{l}:{v}"), n, SharedString::new(), *l == layout && *v == variant, false))
                    .collect(),
                "A new layout takes effect when the session restarts.",
            ));
            groups.push(group("", vec![], vec![act("session", "Restart session", icons.get_restart(), false, false)], ""));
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
                "The time zone is set when Kalpa is installed.",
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
            groups.push(group("YOUR FILES AND APPS", rows, vec![act("files", "Open Home in Files", icons.get_folder(), false, false)], ""));
            if let Some((total, _)) = sysinfo::disk("/usr") {
                groups.push(group(
                    "SYSTEM",
                    vec![row("Kalpa itself", sysinfo::human_size(total))],
                    vec![],
                    "Kalpa's own files are read-only and checked as they are read; updates replace them whole.",
                ));
            }
        }
        _ => {
            let armed = st.armed.as_ref().filter(|(_, t)| t.elapsed() < Duration::from_secs(5)).map(|(a, _)| a.as_str());
            groups.push(group(
                "THIS COMPUTER",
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
                "SESSION",
                vec![],
                vec![act("session", "Restart session", icons.get_restart(), false, false)],
                "Closes every app and starts the desktop again.",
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
    // Only works once Slint's platform exists, and before the window shows.
    slint::set_xdg_app_id("org.kalpa.settings")?;
    let icons = ui.global::<Icons>();
    let section_icons = [
        icons.get_info(),
        icons.get_wired(),
        icons.get_display(),
        icons.get_keyboard(),
        icons.get_clock(),
        icons.get_drive(),
        icons.get_power(),
    ];
    ui.set_sections(ModelRc::new(VecModel::from(
        SECTIONS.iter().zip(section_icons).map(|((_, n), i)| Section { name: (*n).into(), icon: i }).collect::<Vec<_>>(),
    )));
    let args: Vec<String> = std::env::args().collect();
    let start = args
        .iter()
        .position(|a| a == "--section")
        .and_then(|i| args.get(i + 1))
        .and_then(|s| SECTIONS.iter().position(|(id, _)| id == s))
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
                build(&ui, &st);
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
