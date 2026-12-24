//! kalpa-shell: the Dawn wallpaper, the menu bar, the dock and the desktop
//! widgets, each on its own layer surface. Started by the compositor.

use kalpa_shell::{
    apps::{self, DesktopApp},
    platform::{spawn, App, AppState, LayerSpec},
    toplevels::Toplevel,
    wallpaper, Dock, DockItem, IconTime, Icons, MenuBar, Widgets,
};
use slint::{Color, ComponentHandle, SharedString, Timer, TimerMode, VecModel};
use smithay_client_toolkit::shell::wlr_layer::{Anchor, KeyboardInteractivity, Layer};
use std::{cell::RefCell, rc::Rc, time::Duration};

// Must match DockMetrics in ui/main.slint.
const TILE: u32 = 56;
const GAP: u32 = 8;
const PAD: u32 = 7;
const ABOVE: u32 = 50;
const MARGIN: u32 = 16;
const PILL_H: u32 = TILE + 2 * PAD + 4;
const WIDGETS_W: u32 = 336 + 32;

fn hex(c: u32) -> Color {
    Color::from_rgb_u8((c >> 16) as u8, (c >> 8) as u8, c as u8)
}

/// A dock tile that is always there.
struct Pin {
    name: &'static str,
    /// Its drawing in ui/appicons.slint.
    kind: &'static str,
    ids: &'static [&'static str],
    cmds: &'static [&'static str],
    tile: u32,
    glyph: u32,
    icon: fn(&Icons) -> SharedString,
    filled: bool,
}

const PINS: &[Pin] = &[
    Pin { name: "Files", kind: "files", ids: &["org.kalpa.files", "kalpa-files"], cmds: &["kalpa-files"], tile: 0x5B8EC4, glyph: 0xFFFFFF, icon: |i| i.get_folder(), filled: true },
    Pin { name: "Ask Kalpa", kind: "assistant", ids: &[], cmds: &["kalpa-launcher"], tile: 0x2F6B4F, glyph: 0xFFFFFF, icon: |i| i.get_sparkle(), filled: false },
    Pin {
        name: "Browser",
        kind: "browser",
        ids: &["org.kalpa.browser", "firefox", "org.mozilla.firefox", "chromium", "org.chromium.chromium", "epiphany", "org.gnome.epiphany"],
        cmds: &["kalpa-browser", "firefox", "chromium", "epiphany"],
        tile: 0x2F6B4F,
        glyph: 0xFBF3E4,
        icon: |i| i.get_browser(),
        filled: false,
    },
    Pin { name: "Terminal", kind: "terminal", ids: &["foot", "footclient", "org.codeberg.dnkl.foot"], cmds: &["foot"], tile: 0x1C1B19, glyph: 0x7CF0D4, icon: |i| i.get_terminal(), filled: false },
    Pin { name: "Text", kind: "text", ids: &["org.kalpa.text"], cmds: &["kalpa-text"], tile: 0x2E5E8C, glyph: 0xFFFFFF, icon: |i| i.get_doc_text(), filled: false },
    Pin { name: "Store", kind: "store", ids: &["org.kalpa.store"], cmds: &["kalpa-store"], tile: 0xB9603D, glyph: 0xFFFFFF, icon: |i| i.get_bag(), filled: false },
    Pin { name: "Games", kind: "games", ids: &["org.kalpa.games"], cmds: &["kalpa-games"], tile: 0x3B2F52, glyph: 0xEBB07A, icon: |i| i.get_gamepad(), filled: false },
    Pin { name: "Setu", kind: "setu", ids: &["org.kalpa.setu"], cmds: &["setu"], tile: 0xECE6DA, glyph: 0x2F5D46, icon: |i| i.get_glasses(), filled: false },
    Pin { name: "Settings", kind: "settings", ids: &["org.kalpa.settings"], cmds: &["kalpa-settings"], tile: 0x8E897F, glyph: 0xFFFFFF, icon: |i| i.get_gear(), filled: false },
];

fn on_path(cmd: &str) -> bool {
    let path = std::env::var("PATH").unwrap_or_else(|_| "/usr/bin:/bin".into());
    path.split(':').any(|d| std::path::Path::new(d).join(cmd).is_file())
}

/// What a dock tile does when clicked.
#[derive(Clone)]
enum Target {
    Pin { ids: Vec<String>, cmd: Option<String> },
    Window(String),
}

impl Target {
    fn matches(&self, t: &Toplevel) -> bool {
        let id = t.app_id.to_lowercase();
        match self {
            Target::Pin { ids, .. } => ids.iter().any(|i| *i == id),
            Target::Window(a) => *a == id,
        }
    }
}

const LETTER_TILES: [u32; 6] = [0x5B8EC4, 0x2F6B4F, 0x2E5E8C, 0xB9603D, 0x3B2F52, 0x6F8C6B];

fn letter_tile(name: &str) -> Color {
    let h = name.bytes().fold(7u32, |h, b| h.wrapping_mul(31).wrapping_add(b as u32));
    hex(LETTER_TILES[(h as usize) % LETTER_TILES.len()])
}

fn build_dock(icons: &Icons, list: &[Toplevel], apps: &[DesktopApp]) -> (Vec<DockItem>, Vec<Target>) {
    let mut items = Vec::new();
    let mut targets = Vec::new();
    for p in PINS {
        let cmd = p.cmds.iter().find(|c| on_path(c)).map(|c| c.to_string());
        let target = Target::Pin { ids: p.ids.iter().map(|s| s.to_string()).collect(), cmd: cmd.clone() };
        let running = list.iter().any(|t| target.matches(t));
        items.push(DockItem {
            name: p.name.into(),
            hint: "not installed yet".into(),
            kind: p.kind.into(),
            tile: hex(p.tile),
            glyph: hex(p.glyph),
            icon: (p.icon)(icons),
            filled: p.filled,
            letter: SharedString::new(),
            running,
            installed: cmd.is_some(),
            pinned: true,
        });
        targets.push(target);
    }
    // Windows of apps that are not pinned get a tile of their own, once per app.
    for t in list {
        if t.app_id.is_empty() || targets.iter().any(|g| g.matches(t)) {
            continue;
        }
        let name = apps::display_name(&t.app_id, apps);
        let item = match apps::own_tile(icons, &t.app_id) {
            Some((kind, tile, glyph, icon)) => DockItem {
                name: name.clone().into(),
                hint: SharedString::new(),
                kind: kind.into(),
                tile: hex(tile),
                glyph: hex(glyph),
                icon,
                filled: false,
                letter: SharedString::new(),
                running: true,
                installed: true,
                pinned: false,
            },
            None => DockItem {
                name: name.clone().into(),
                hint: SharedString::new(),
                kind: SharedString::new(),
                tile: letter_tile(&name),
                glyph: hex(0xFFFFFF),
                icon: SharedString::new(),
                filled: false,
                letter: name.chars().next().map(|c| c.to_uppercase().collect::<String>()).unwrap_or_default().into(),
                running: true,
                installed: true,
                pinned: false,
            },
        };
        items.push(item);
        targets.push(Target::Window(t.app_id.to_lowercase()));
    }
    (items, targets)
}

fn dock_size(n: usize) -> (u32, u32) {
    let n = n.max(1) as u32;
    (n * TILE + (n - 1) * GAP + 2 * PAD + 2 * MARGIN, ABOVE + PILL_H + MARGIN)
}

fn dock_input(size: (u32, u32)) -> Option<(i32, i32, i32, i32)> {
    Some((MARGIN as i32, ABOVE as i32, (size.0 - 2 * MARGIN) as i32, PILL_H as i32))
}

fn click(state: &mut AppState, target: &Target) {
    let list = state.toplevel_list();
    let matching: Vec<usize> = list.iter().enumerate().filter(|(_, t)| target.matches(t)).map(|(i, _)| i).collect();
    if !matching.is_empty() {
        // Bring the app forward; if it already is, go to its next window.
        let current = matching.iter().position(|&i| list[i].activated && !list[i].minimized);
        let next = match current {
            Some(c) => matching[(c + 1) % matching.len()],
            None => matching[0],
        };
        state.activate_toplevel(next);
        return;
    }
    if let Target::Pin { cmd: Some(cmd), .. } = target {
        spawn(cmd);
    }
}

// ------------------------------------------------------------------ status

fn read(path: &str) -> Option<String> {
    std::fs::read_to_string(path).ok().map(|s| s.trim().to_string())
}

fn network() -> &'static str {
    let Ok(rd) = std::fs::read_dir("/sys/class/net") else { return "" };
    let mut wired = false;
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        if name == "lo" {
            continue;
        }
        let base = format!("/sys/class/net/{name}");
        if read(&format!("{base}/operstate")).as_deref() != Some("up") {
            continue;
        }
        if std::path::Path::new(&format!("{base}/wireless")).exists() {
            return "wifi";
        }
        wired = true;
    }
    if wired {
        "wired"
    } else {
        ""
    }
}

/// The battery's charge ("82%", empty without a battery), as a number, and
/// whether it is charging.
fn battery() -> (String, i32, bool) {
    let Ok(rd) = std::fs::read_dir("/sys/class/power_supply") else { return (String::new(), 0, false) };
    for e in rd.flatten() {
        let base = e.path();
        if read(&base.join("type").to_string_lossy()).as_deref() == Some("Battery") {
            if let Some(c) = read(&base.join("capacity").to_string_lossy()) {
                let charging = read(&base.join("status").to_string_lossy()).as_deref() == Some("Charging");
                return (format!("{c}%"), c.parse().unwrap_or(0), charging);
            }
        }
    }
    (String::new(), 0, false)
}

fn city() -> Option<String> {
    let target = std::fs::read_link("/etc/localtime").ok()?;
    let s = target.to_string_lossy();
    let zone = s.split("zoneinfo/").nth(1)?;
    if !zone.contains('/') {
        return None; // UTC and friends
    }
    let city = zone.rsplit('/').next()?;
    Some(city.replace('_', " "))
}

/// This month for the calendar widget: name, weekday of the 1st (Monday 0),
/// length, today.
fn month(now: chrono::DateTime<chrono::Local>) -> (String, i32, i32, i32) {
    use chrono::{Datelike, NaiveDate};
    let first = now.date_naive().with_day(1).unwrap_or(now.date_naive());
    let next = if first.month() == 12 {
        NaiveDate::from_ymd_opt(first.year() + 1, 1, 1)
    } else {
        NaiveDate::from_ymd_opt(first.year(), first.month() + 1, 1)
    };
    let days = next.map(|n| (n - first).num_days() as i32).unwrap_or(30);
    (first.format("%B %Y").to_string(), first.weekday().num_days_from_monday() as i32, days, now.day() as i32)
}

fn main() {
    if std::env::args().any(|a| a == "--version") {
        println!("kalpa-shell {}", env!("CARGO_PKG_VERSION"));
        return;
    }
    if let Err(e) = run() {
        eprintln!("kalpa-shell: {e}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let mut app = App::new()?;
    let actions = app.actions();
    let apps = Rc::new(apps::load());

    app.add_paint_layer(
        LayerSpec {
            layer: Layer::Background,
            anchor: Anchor::all(),
            size: (0, 0),
            exclusive_zone: -1,
            margin: (0, 0, 0, 0),
            keyboard: KeyboardInteractivity::None,
            namespace: "kalpa-wallpaper",
            input: None,
            glass: None,
        },
        Box::new(wallpaper::paint),
    );

    // Menu bar.
    let bar = MenuBar::new()?;
    app.add_slint_layer(LayerSpec {
        layer: Layer::Top,
        anchor: Anchor::TOP | Anchor::LEFT | Anchor::RIGHT,
        size: (0, 32),
        exclusive_zone: 32,
        margin: (0, 0, 0, 0),
        keyboard: KeyboardInteractivity::None,
        namespace: "kalpa-menubar",
        input: None,
        glass: Some(Box::new(|(w, h)| vec![(0, 0, w as i32, h as i32)])),
    });
    bar.show()?;
    bar.on_search(|| spawn("kalpa-launcher"));
    bar.on_control(|| spawn("kalpa-control"));

    // Desktop widgets: the clock and the month are glass (ADR-0034).
    let widgets = Widgets::new()?;
    let wh = widgets.get_wanted_height().ceil() as u32;
    app.add_slint_layer(LayerSpec {
        layer: Layer::Bottom,
        anchor: Anchor::TOP | Anchor::RIGHT,
        size: (WIDGETS_W, wh.max(200)),
        exclusive_zone: 0,
        margin: (8, 8, 0, 0),
        keyboard: KeyboardInteractivity::None,
        namespace: "kalpa-widgets",
        input: None,
        glass: {
            let w = widgets.as_weak();
            Some(Box::new(move |_| {
                let Some(w) = w.upgrade() else { return Vec::new() };
                let r = |v: f32| v.round() as i32;
                let (x, cw) = (r(w.get_card_x()), r(w.get_card_w()));
                vec![(x, r(w.get_clock_y()), cw, r(w.get_clock_h())), (x, r(w.get_month_y()), cw, r(w.get_month_h()))]
            }))
        },
    });
    widgets.show()?;
    widgets.on_ask(|| spawn("kalpa-launcher"));

    // Dock.
    let dock = Dock::new()?;
    kalpa_shell::apps::set_icon_time(&dock.global::<IconTime>(), &chrono::Local::now());
    let (items, targets) = build_dock(&dock.global::<Icons>(), &[], &apps);
    let size = dock_size(items.len());
    let dock_model = Rc::new(VecModel::from(items));
    dock.set_items(dock_model.clone().into());
    app.add_slint_layer(LayerSpec {
        layer: Layer::Top,
        anchor: Anchor::BOTTOM,
        size,
        exclusive_zone: (PILL_H + MARGIN + 8) as i32,
        margin: (0, 0, 0, 0),
        keyboard: KeyboardInteractivity::None,
        namespace: "kalpa-dock",
        input: dock_input(size),
        glass: Some(Box::new(|size| dock_input(size).into_iter().collect())),
    });
    dock.show()?;
    let targets = Rc::new(RefCell::new(targets));
    {
        let targets = targets.clone();
        dock.on_activate(move |i| {
            let Some(t) = targets.borrow().get(i as usize).cloned() else { return };
            actions.push(move |state| click(state, &t));
        });
    }

    // Windows opening, closing and taking focus.
    {
        let bar = bar.as_weak();
        let dock = dock.as_weak();
        let apps = apps.clone();
        app.on_toplevels(Box::new(move |state, list| {
            let active = list.iter().find(|t| t.activated && !t.minimized);
            if let Some(bar) = bar.upgrade() {
                let name = active.map(|t| apps::display_name(&t.app_id, &apps)).filter(|n| !n.is_empty());
                bar.set_app_name(name.unwrap_or_else(|| "Desktop".into()).into());
            }
            if let Some(dock) = dock.upgrade() {
                let (items, new_targets) = build_dock(&dock.global::<Icons>(), list, &apps);
                let size = dock_size(items.len());
                dock_model.set_vec(items);
                *targets.borrow_mut() = new_targets;
                state.resize_layer("kalpa-dock", size, dock_input(size));
            }
        }));
    }

    // Clock, calendar, network and battery; the time the icons and the
    // dial show.
    let glass_actions = app.actions();
    let tick = {
        let bar = bar.as_weak();
        let widgets = widgets.as_weak();
        let dock = dock.as_weak();
        let city = city();
        let mut n = 0u32;
        let mut weeks = 0;
        move || {
            let now = chrono::Local::now();
            if let Some(bar) = bar.upgrade() {
                bar.set_clock(now.format("%a %-d %b  %-I:%M %p").to_string().into());
                if n % 5 == 0 {
                    bar.set_network(network().into());
                    let (text, level, charging) = battery();
                    bar.set_battery(text.into());
                    bar.set_battery_level(level);
                    bar.set_charging(charging);
                }
            }
            if let Some(dock) = dock.upgrade() {
                kalpa_shell::apps::set_icon_time(&dock.global::<IconTime>(), &now);
            }
            // Alarms ring whether or not Clock is open.
            if n % 5 == 0 {
                for a in kalpa_shell::clockdata::take_due() {
                    kalpa_shell::platform::spawn(&format!("kalpa-clock --ring {}", a.id));
                }
            }
            if let Some(w) = widgets.upgrade() {
                w.set_time(now.format("%-I:%M").to_string().into());
                let mut date = now.format("%A, %-d %B").to_string();
                if let Some(c) = &city {
                    date = format!("{date} · {c}");
                }
                w.set_date(date.into());
                kalpa_shell::apps::set_icon_time(&w.global::<IconTime>(), &now);
                let (name, first, days, today) = month(now);
                w.set_month(name.into());
                w.set_first_weekday(first);
                w.set_days(days);
                w.set_today(today);
                // A month of more or fewer weeks: the glass follows the card.
                let wk = (first + days + 6) / 7;
                if wk != weeks {
                    weeks = wk;
                    glass_actions.push(|state| state.refresh_glass("kalpa-widgets"));
                }
            }
            n = n.wrapping_add(1);
        }
    };
    let tick = Rc::new(RefCell::new(tick));
    (tick.borrow_mut())();
    let timer = Timer::default();
    {
        let tick = tick.clone();
        timer.start(TimerMode::Repeated, Duration::from_secs(1), move || (tick.borrow_mut())());
    }

    app.run()
}
