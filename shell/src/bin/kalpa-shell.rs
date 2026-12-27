//! kalpa-shell: the Dawn wallpaper, the menu bar, the dock and the desktop
//! widgets, each on its own layer surface. Started by the compositor.

use kalpa_shell::{
    apps::{self, DesktopApp},
    platform::{spawn, App, AppState, LayerSpec, Shape},
    prefs::{self, ShellPrefs},
    toplevels::Toplevel,
    dockorder, friends, wallpaper, wallpaper::Sky, Dock, DockItem, IconTime, Icons, KalpaFriend, MenuBar, Motion, SkyFriend, Widgets,
};
use slint::{Color, ComponentHandle, Model, SharedString, Timer, TimerMode, VecModel};
use smithay_client_toolkit::shell::wlr_layer::{Anchor, KeyboardInteractivity, Layer};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::Duration,
};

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

/// A tile's key in the saved order.
fn order_key(item: &DockItem, target: &Target) -> String {
    match target {
        Target::Pin { .. } => item.kind.to_string(),
        Target::Window(id) => id.clone(),
    }
}

/// Shows `items`, keeping the tiles that are there, so one that is hopping or
/// pressed carries on.
fn show_items(model: &VecModel<DockItem>, items: Vec<DockItem>) {
    if model.row_count() != items.len() {
        model.set_vec(items);
        return;
    }
    for (i, item) in items.into_iter().enumerate() {
        if model.row_data(i).as_ref() != Some(&item) {
            model.set_row_data(i, item);
        }
    }
}

fn build_dock(icons: &Icons, list: &[Toplevel], apps: &[DesktopApp], order: &[String]) -> (Vec<DockItem>, Vec<Target>) {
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
    // Each side of the divider in the order it was dragged into.
    let mut tiles: Vec<(DockItem, Target)> = items.into_iter().zip(targets).collect();
    let (pinned, open) = tiles.split_at_mut(PINS.len());
    for side in [pinned, open] {
        dockorder::sort(side, order, |(i, t)| order_key(i, t));
    }
    tiles.into_iter().unzip()
}

/// The size the dock's surface needs for its tiles and settings.
fn dock_size(dock: &Dock) -> (u32, u32) {
    (dock.get_wanted_width().ceil().max(1.0) as u32, dock.get_wanted_height().ceil().max(1.0) as u32)
}

/// Settings ▸ Desktop & Dock, applied.
fn apply_prefs(p: &ShellPrefs, dock: &Dock, widgets: &Widgets) {
    dock.set_tile(p.dock.size as f32);
    dock.set_magnify(p.dock.magnify);
    dock.set_magnified(p.dock.magnified_size as f32);
    dock.set_autohide(p.dock.autohide);
    dock.set_animate_launch(p.dock.animate);
    dock.set_indicators(p.dock.indicators);
    widgets.set_shown(p.desktop.widgets);
    dock.global::<Motion>().set_reduced(p.desktop.reduce_motion);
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

// -------------------------------------------------------------- characters

fn hour_now() -> f32 {
    use chrono::Timelike;
    let n = chrono::Local::now();
    n.hour() as f32 + n.minute() as f32 / 60.0
}

fn sky_now(characters: bool) -> Sky {
    if characters {
        friends::sky(hour_now())
    } else {
        Sky::PLAIN
    }
}

/// Kalpa on the hills, and Surya or Chandra in the sky (ADR-0041).
struct Friends {
    kalpa: KalpaFriend,
    sky_friend: SkyFriend,
    sky: Rc<Cell<Sky>>,
    shown: Cell<bool>,
    greeted: Cell<bool>,
    working: Cell<bool>,
    /// Settings ▸ Desktop & Dock ▸ Reduce motion.
    still: Cell<bool>,
    /// The top left of the two surfaces, Kalpa's first.
    at: Cell<[(i32, i32); 2]>,
    /// What the hills in front of the sky's character were last drawn for.
    drawn: Cell<Option<((i32, i32), (u32, u32), i32, Sky)>>,
}

impl Friends {
    fn add(app: &mut App, sky: Rc<Cell<Sky>>, shown: bool, still: bool) -> Result<Rc<Friends>, Box<dyn std::error::Error>> {
        let spec = |namespace, size, input| LayerSpec {
            layer: Layer::Bottom,
            anchor: Anchor::TOP | Anchor::LEFT,
            size,
            exclusive_zone: -1,
            margin: (0, 0, 0, 0),
            keyboard: KeyboardInteractivity::None,
            namespace,
            input,
            glass: None,
        };
        let sky_friend = SkyFriend::new()?;
        app.add_slint_layer(spec("kalpa-sky", (200, 200), None));
        sky_friend.set_shown(false);
        sky_friend.show()?;
        let kalpa = KalpaFriend::new()?;
        app.add_slint_layer(spec("kalpa-friend", friends::KALPA, None));
        kalpa.set_shown(false);
        kalpa.show()?;
        let f = Rc::new(Friends {
            kalpa,
            sky_friend,
            sky,
            shown: Cell::new(shown),
            greeted: Cell::new(false),
            working: Cell::new(false),
            still: Cell::new(still),
            at: Cell::new([(0, 0); 2]),
            drawn: Cell::new(None),
        });
        for ns in ["kalpa-sky", "kalpa-friend"] {
            // Put away, they take no clicks.
            let f = f.clone();
            app.state.set_shape(ns, Box::new(move |_| Shape { input: if f.shown.get() { None } else { Some((0, 0, 0, 0)) }, exclusive_zone: -1 }));
        }
        {
            let f = f.clone();
            app.state.on_pointer(Box::new(move |ns, at| f.look(ns, at)));
        }
        Ok(f)
    }

    /// Someone is working, or wants less motion: only blinks are left.
    fn calm(&self, working: bool) {
        self.working.set(working);
        let calm = working || self.still.get();
        self.kalpa.set_calm(calm);
        self.sky_friend.set_calm(calm);
    }

    /// Their eyes follow the pointer over the desktop.
    fn look(&self, ns: &str, pointer: Option<(f32, f32)>) {
        let at = self.at.get();
        let origin = match ns {
            "kalpa-wallpaper" => (0, 0),
            "kalpa-friend" => at[0],
            "kalpa-sky" => at[1],
            _ => return,
        };
        let p = pointer.map(|(x, y)| (x + origin.0 as f32, y + origin.1 as f32));
        let to = |(x, y): (i32, i32), half: (f32, f32)| p.map_or((0.0, 0.0), |p| friends::look((x as f32 + half.0, y as f32 + half.1), p));
        let (x, y) = to(at[0], (100.0, 110.0));
        self.kalpa.set_look_x(x);
        self.kalpa.set_look_y(y);
        let (x, y) = to(at[1], (110.0, 110.0));
        self.sky_friend.set_look_x(x);
        self.sky_friend.set_look_y(y);
    }

    /// Once a second: the light, the places and the greeting for the time.
    fn follow(&self, state: &mut AppState) {
        let Some(((w, h), scale)) = state.layer_size("kalpa-wallpaper") else { return };
        let shown = self.shown.get();
        let sky = sky_now(shown);
        if self.sky.replace(sky) != sky {
            state.repaint("kalpa-wallpaper");
        }
        if shown {
            let hour = hour_now();
            let (wf, hf) = (w as f32, h as f32);
            let (k, s) = (friends::kalpa_at(wf, hf, self.kalpa.get_feet()), friends::sky_at(hour, wf, hf));
            let side = friends::sky_side(wf) as u32;
            state.resize_layer("kalpa-sky", (side, side), None);
            state.move_layer("kalpa-friend", (k.1, 0, 0, k.0));
            state.move_layer("kalpa-sky", (s.1, 0, 0, s.0));
            self.at.set([k, s]);
            if self.drawn.replace(Some((s, (w, h), scale, sky))) != Some((s, (w, h), scale, sky)) {
                let z = scale as u32;
                let px = wallpaper::hills_at(sky, w * z, h * z, (s.0 * scale, s.1 * scale, side * z, side * z));
                let buf = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(&px, side * z, side * z);
                self.sky_friend.set_hills(slint::Image::from_rgba8_premultiplied(buf));
            }
            let night = friends::is_night(hour);
            self.kalpa.set_night(night);
            self.kalpa.set_greeting(friends::greeting(hour).into());
            self.sky_friend.set_night(night);
            self.sky_friend.set_tired(friends::is_tired(hour));
        }
        self.kalpa.set_shown(shown);
        self.sky_friend.set_shown(shown);
        if shown && !self.greeted.replace(true) && !self.still.get() {
            self.kalpa.invoke_greet();
        }
    }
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

    let mut shell_prefs = prefs::load();
    let mut prefs_stamp = prefs::stamp();

    // The wallpaper's light, which follows the time with the characters on.
    let sky = Rc::new(Cell::new(sky_now(shell_prefs.desktop.characters)));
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
        {
            let sky = sky.clone();
            Box::new(move |px, w, h| wallpaper::paint(px, w, h, sky.get()))
        },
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

    let friends = Friends::add(&mut app, sky, shell_prefs.desktop.characters, shell_prefs.desktop.reduce_motion)?;

    // Desktop widgets: the clock, the month and Ask Kalpa are glass
    // (ADR-0034, ADR-0035).
    let widgets = Widgets::new()?;
    widgets.set_shown(shell_prefs.desktop.widgets);
    let ww = widgets.get_wanted_width().ceil() as u32;
    let wh = widgets.get_wanted_height().ceil() as u32;
    app.add_slint_layer(LayerSpec {
        layer: Layer::Bottom,
        anchor: Anchor::TOP | Anchor::RIGHT,
        size: (ww, wh.max(200)),
        exclusive_zone: 0,
        margin: (8, 8, 0, 0),
        keyboard: KeyboardInteractivity::None,
        namespace: "kalpa-widgets",
        input: None,
        glass: {
            let w = widgets.as_weak();
            Some(Box::new(move |_| {
                let Some(w) = w.upgrade() else { return Vec::new() };
                if !w.get_shown() {
                    return Vec::new();
                }
                let r = |v: f32| v.round() as i32;
                let (x, cw) = (r(w.get_card_x()), r(w.get_card_w()));
                vec![
                    (x, r(w.get_clock_y()), cw, r(w.get_clock_h())),
                    (x, r(w.get_month_y()), cw, r(w.get_month_h())),
                    (x, r(w.get_ask_y()), cw, r(w.get_ask_h())),
                ]
            }))
        },
    });
    widgets.show()?;
    widgets.on_ask(|| spawn("kalpa-launcher"));
    {
        // Put away, the widgets take no clicks.
        let w = widgets.as_weak();
        app.state.set_shape(
            "kalpa-widgets",
            Box::new(move |_| {
                let shown = w.upgrade().is_some_and(|w| w.get_shown());
                Shape { input: if shown { None } else { Some((0, 0, 0, 0)) }, exclusive_zone: 0 }
            }),
        );
    }

    // Dock.
    let dock = Dock::new()?;
    kalpa_shell::apps::set_icon_time(&dock.global::<IconTime>(), &chrono::Local::now());
    apply_prefs(&shell_prefs, &dock, &widgets);
    dock.set_split(PINS.len() as i32);
    let (items, targets) = build_dock(&dock.global::<Icons>(), &[], &apps, &shell_prefs.dock.order);
    let dock_model = Rc::new(VecModel::from(items));
    dock.set_items(dock_model.clone().into());
    let size = dock_size(&dock);
    app.add_slint_layer(LayerSpec {
        layer: Layer::Top,
        anchor: Anchor::BOTTOM,
        size,
        exclusive_zone: dock.get_reserve().round() as i32,
        margin: (0, 0, 0, 0),
        keyboard: KeyboardInteractivity::None,
        namespace: "kalpa-dock",
        input: None,
        // The pill, wherever magnifying or hiding has taken it.
        glass: {
            let d = dock.as_weak();
            Some(Box::new(move |_| {
                let Some(d) = d.upgrade() else { return Vec::new() };
                let r = |v: f32| v.round() as i32;
                vec![(r(d.get_pill_x()), r(d.get_pill_y()), r(d.get_pill_w()), r(d.get_pill_height()))]
            }))
        },
    });
    {
        let d = dock.as_weak();
        app.state.set_shape(
            "kalpa-dock",
            Box::new(move |_| {
                let Some(d) = d.upgrade() else { return Shape { input: None, exclusive_zone: 0 } };
                let r = |v: f32| v.round() as i32;
                Shape {
                    input: Some((r(d.get_input_x()), r(d.get_input_y()), r(d.get_input_w()), r(d.get_input_h()))),
                    exclusive_zone: r(d.get_reserve()),
                }
            }),
        );
    }
    dock.show()?;
    dock.on_settings(|| spawn("kalpa-settings --section dock"));
    let targets = Rc::new(RefCell::new(targets));
    {
        let targets = targets.clone();
        dock.on_activate(move |i| {
            let Some(t) = targets.borrow().get(i as usize).cloned() else { return };
            actions.push(move |state| click(state, &t));
        });
    }
    // The open windows and the tiles' order, for building the tiles again.
    // While one is dragged they wait: the drop builds them.
    let windows: Rc<RefCell<Vec<Toplevel>>> = Rc::default();
    let order = Rc::new(RefCell::new(shell_prefs.dock.order.clone()));
    let rebuild = {
        let (dock, windows, order) = (dock.as_weak(), windows.clone(), order.clone());
        let (apps, targets, model) = (apps.clone(), targets.clone(), dock_model.clone());
        Rc::new(move || {
            let Some(dock) = dock.upgrade() else { return };
            let (items, new) = build_dock(&dock.global::<Icons>(), &windows.borrow(), &apps, &order.borrow());
            *targets.borrow_mut() = new;
            show_items(&model, items);
        })
    };
    {
        let (targets, model, order, rebuild) = (targets.clone(), dock_model.clone(), order.clone(), rebuild.clone());
        let d = dock.as_weak();
        let actions = app.actions();
        dock.on_reordered(move |from, to| {
            if from != to {
                let keys: Vec<String> = model.iter().zip(targets.borrow().iter()).map(|(i, t)| order_key(&i, t)).collect();
                let new = dockorder::moved(&keys, &order.borrow(), from as usize, to as usize);
                *order.borrow_mut() = new.clone();
                let mut p = prefs::load();
                p.dock.order = new;
                if let Err(e) = prefs::save(&p) {
                    eprintln!("kalpa-shell: saving the dock's order: {e}");
                }
            }
            rebuild();
            // A window may have opened or closed meanwhile.
            let d = d.clone();
            actions.push(move |state| {
                if let Some(d) = d.upgrade() {
                    state.resize_layer("kalpa-dock", dock_size(&d), None);
                }
            });
        });
    }

    // Windows opening, closing and taking focus.
    {
        let bar = bar.as_weak();
        let dock = dock.as_weak();
        let apps = apps.clone();
        let friends_calm = friends.clone();
        app.on_toplevels(Box::new(move |state, list| {
            let active = list.iter().find(|t| t.activated && !t.minimized);
            // Someone is working: the characters only blink.
            friends_calm.calm(active.is_some());
            if let Some(bar) = bar.upgrade() {
                let name = active.map(|t| apps::display_name(&t.app_id, &apps)).filter(|n| !n.is_empty());
                bar.set_app_name(name.unwrap_or_else(|| "Desktop".into()).into());
            }
            if let Some(dock) = dock.upgrade() {
                *windows.borrow_mut() = list.to_vec();
                if !dock.get_dragging() {
                    rebuild();
                    state.resize_layer("kalpa-dock", dock_size(&dock), None);
                }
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
            // Settings ▸ Desktop & Dock changed something.
            {
                let stamp = prefs::stamp();
                if stamp != prefs_stamp {
                    prefs_stamp = stamp;
                    let p = prefs::load();
                    if p != shell_prefs {
                        shell_prefs = p;
                        friends.shown.set(shell_prefs.desktop.characters);
                        friends.still.set(shell_prefs.desktop.reduce_motion);
                        friends.calm(friends.working.get());
                        if let (Some(d), Some(w)) = (dock.upgrade(), widgets.upgrade()) {
                            apply_prefs(&shell_prefs, &d, &w);
                            let size = dock_size(&d);
                            glass_actions.push(move |state| {
                                state.resize_layer("kalpa-dock", size, None);
                                state.refresh_glass("kalpa-widgets");
                            });
                        }
                    }
                }
            }
            {
                let friends = friends.clone();
                glass_actions.push(move |state| friends.follow(state));
            }
            if let Some(w) = widgets.upgrade() {
                w.set_time(now.format("%-I:%M").to_string().into());
                w.set_weekday(now.format("%A").to_string().into());
                let mut date = now.format("%-d %B").to_string();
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
