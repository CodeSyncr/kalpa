// The preview's scenes: the shell's surfaces placed as kalpa-shell,
// kalpa-launcher and kalpa-control place them (anchors, margins, glass).

thread_local! {
    /// The screen, in logical pixels: 1680x1050 for the scenes, or what
    /// fits the Mac's screen in the live window.
    static SCREEN: Cell<(u32, u32)> = const { Cell::new((1680, 1050)) };
}
fn sw() -> u32 {
    SCREEN.with(|s| s.get().0)
}
fn sh() -> u32 {
    SCREEN.with(|s| s.get().1)
}
const BAR_H: u32 = 32;

// Must match DockMetrics in ui/main.slint and kalpa-shell.rs.
const TILE: u32 = 56;
const GAP: u32 = 8;
const PAD: u32 = 7;
const ABOVE: u32 = 50;
const MARGIN: u32 = 16;
const PILL_H: u32 = TILE + 2 * PAD + 4;
const WIDGETS_W: u32 = 336 + 32;

/// Kalpa's own apps, by icon kind and name.
const APPS: &[(&str, &str)] = &[
    ("files", "Files"),
    ("assistant", "Ask Kalpa"),
    ("browser", "Browser"),
    ("terminal", "Terminal"),
    ("text", "Text"),
    ("store", "Store"),
    ("games", "Games"),
    ("setu", "Setu"),
    ("settings", "Settings"),
    ("calculator", "Calculator"),
    ("clock", "Clock"),
    ("calendar", "Calendar"),
    ("activity", "Activity"),
    ("sysinfo", "System Info"),
    ("disks", "Disks"),
    ("shortcuts", "Shortcuts"),
];

fn set_time(t: &IconTime) {
    t.set_hour(9);
    t.set_minute(41);
    t.set_second(18);
    t.set_day(24);
    t.set_weekday("THU".into());
}

fn dock_items() -> Vec<DockItem> {
    let pin = |kind: &str, name: &str, running: bool, installed: bool| DockItem {
        name: name.into(),
        hint: "not installed yet".into(),
        kind: kind.into(),
        tile: hex(0x5B8EC4),
        glyph: hex(0xFFFFFF),
        icon: SharedString::new(),
        filled: false,
        letter: SharedString::new(),
        running,
        installed,
        pinned: true,
    };
    let mut v = vec![
        pin("files", "Files", true, true),
        pin("assistant", "Ask Kalpa", false, true),
        pin("browser", "Browser", true, true),
        pin("terminal", "Terminal", false, true),
        pin("text", "Text", false, true),
        pin("store", "Store", false, false),
        pin("games", "Games", false, true),
        pin("setu", "Setu", false, false),
        pin("settings", "Settings", false, true),
    ];
    // Open windows of apps that are not pinned: one of Kalpa's, one other.
    v.push(DockItem { kind: "calendar".into(), name: "Calendar".into(), running: true, pinned: false, ..pin("", "", true, true) });
    v.push(DockItem {
        kind: SharedString::new(),
        name: "GIMP".into(),
        tile: hex(0x6F8C6B),
        letter: "G".into(),
        running: true,
        pinned: false,
        ..pin("", "", true, true)
    });
    v
}

fn dock_size(n: usize) -> (u32, u32) {
    let n = n.max(1) as u32;
    (n * TILE + (n - 1) * GAP + 2 * PAD + 2 * MARGIN, ABOVE + PILL_H + MARGIN)
}

struct Desktop {
    bar: MenuBar,
    bar_s: Surface,
    widgets: Widgets,
    widgets_s: Surface,
    dock: Dock,
    dock_s: Surface,
    dock_at: (i32, i32),
    widgets_at: (i32, i32),
}

fn desktop(scale: f32) -> Desktop {
    let bar = MenuBar::new().unwrap();
    bar.set_app_name("Desktop".into());
    bar.set_clock("Thu 24 Dec  9:41 AM".into());
    bar.set_network("wifi".into());
    bar.set_battery("82%".into());
    bar.set_battery_level(82);
    bar.show().unwrap();
    let bar_s = Surface::take(sw(), BAR_H, scale);

    let widgets = Widgets::new().unwrap();
    set_time(&widgets.global::<IconTime>());
    widgets.set_time("9:41".into());
    widgets.set_date("Thursday, 24 December · Kolkata".into());
    widgets.set_month("December 2026".into());
    widgets.set_first_weekday(1);
    widgets.set_days(31);
    widgets.set_today(24);
    widgets.show().unwrap();
    let wh = widgets.get_wanted_height().ceil() as u32;
    let widgets_s = Surface::take(WIDGETS_W, wh, scale);

    let dock = Dock::new().unwrap();
    set_time(&dock.global::<IconTime>());
    let items = dock_items();
    let (dw, dh) = dock_size(items.len());
    dock.set_items(Rc::new(VecModel::from(items)).into());
    dock.show().unwrap();
    let dock_s = Surface::take(dw, dh, scale);
    settle(400);

    Desktop {
        bar,
        bar_s,
        widgets,
        widgets_s,
        dock,
        dock_s,
        dock_at: (((sw() - dw) / 2) as i32, (sh() - dh) as i32),
        widgets_at: ((sw() - WIDGETS_W - 8) as i32, (BAR_H + 8) as i32),
    }
}

impl Desktop {
    /// The wallpaper with the glass of the widgets, menu bar and dock.
    /// None of them overlap, so their glass only ever has Dawn under it.
    fn backdrop(&self, scale: f32) -> Canvas {
        let s = |v: i32| (v as f32 * scale) as i32;
        let mut c = Canvas::wallpaper((sw() as f32 * scale) as u32, (sh() as f32 * scale) as u32);
        for (x, y, w, h) in widget_glass(&self.widgets) {
            c.glass(s(self.widgets_at.0 + x), s(self.widgets_at.1 + y), s(w), s(h), 22.0, scale);
        }
        c.glass(0, 0, s(sw() as i32), s(BAR_H as i32), 22.0, scale);
        let (x, y, w, h) = self.dock_pill();
        c.glass(s(x), s(y), s(w), s(h), 24.0, scale);
        c
    }

    /// The dock's pill, on the screen: its glass and its input region.
    fn dock_pill(&self) -> (i32, i32, i32, i32) {
        let dw = self.dock_s.w as i32;
        (self.dock_at.0 + MARGIN as i32, self.dock_at.1 + ABOVE as i32, dw - 2 * MARGIN as i32, PILL_H as i32)
    }

    fn compose(&self, scale: f32) -> Canvas {
        let s = |v: i32| (v as f32 * scale) as i32;
        let mut c = self.backdrop(scale);
        c.surface(&self.widgets_s, s(self.widgets_at.0), s(self.widgets_at.1));
        c.surface(&self.bar_s, 0, 0);
        c.surface(&self.dock_s, s(self.dock_at.0), s(self.dock_at.1));
        c
    }
}

/// The widgets' glass rectangles, in the surface, as kalpa-shell asks for them.
fn widget_glass(w: &Widgets) -> Vec<(i32, i32, i32, i32)> {
    let (x, cw) = (w.get_card_x().round() as i32, w.get_card_w().round() as i32);
    vec![
        (x, w.get_clock_y().round() as i32, cw, w.get_clock_h().round() as i32),
        (x, w.get_month_y().round() as i32, cw, w.get_month_h().round() as i32),
    ]
}

fn launcher(scale: f32, d: &Desktop) -> Canvas {
    let ui = Launcher::new().unwrap();
    set_time(&ui.global::<IconTime>());
    let row = |title: &str, sub: &str, kind: &str| LaunchResult {
        title: title.into(),
        subtitle: sub.into(),
        kind: kind.into(),
        tile: hex(0x6F8C6B),
        glyph: hex(0xFFFFFF),
        icon: SharedString::new(),
        letter: "G".into(),
    };
    let rows = vec![
        row("Calculator", "Sums, and a tape of them", "calculator"),
        row("Calendar", "Days, weeks and events", "calendar"),
        row("Clock", "World clock, alarms, stopwatch", "clock"),
        row("Files", "File manager", "files"),
        row("GIMP", "Image editor", ""),
        row("Kalpa Browser", "Web browser", "browser"),
        row("Settings", "Kalpa's settings", "settings"),
    ];
    ui.set_results(Rc::new(VecModel::from(rows)).into());
    ui.set_section("APPS".into());
    ui.set_selected(1);
    ui.show().unwrap();
    let s = Surface::take(880, 560, scale);
    settle(600);
    let mut c = d.compose(scale);
    let sc = |v: i32| (v as f32 * scale) as i32;
    let (x, y) = (((sw() - 880) / 2) as i32, (BAR_H + 96) as i32);
    c.glass(sc(x + 24), sc(y + 8), sc(880 - 48), sc(560 - 16 - 24), 22.0, scale);
    c.surface(&s, sc(x), sc(y));
    c
}

fn control(scale: f32, d: &Desktop) -> Canvas {
    let ui = ControlCentre::new().unwrap();
    ui.set_network_kind("wifi".into());
    ui.set_network_title("Wi-Fi".into());
    ui.set_network_detail("Dawn Home · 5 GHz".into());
    ui.set_network_on(true);
    ui.set_bluetooth_detail("Off".into());
    ui.set_bluetooth_on(false);
    ui.set_has_sound(true);
    ui.set_volume(0.62);
    ui.set_host("kalpa".into());
    ui.set_uptime("up 2 h 14 min".into());
    ui.set_armed("poweroff".into());
    ui.show().unwrap();
    let m = ui.global::<ControlMetrics>();
    let (w, h, margin) = (m.get_width() as u32, m.get_height() as u32, m.get_margin() as i32);
    let s = Surface::take(w, h, scale);
    settle(600);
    let mut c = d.compose(scale);
    let sc = |v: i32| (v as f32 * scale) as i32;
    let (x, y) = ((sw() - w) as i32, (BAR_H + 6) as i32);
    let ph = ui.get_panel_height().ceil() as i32;
    c.glass(sc(x + margin), sc(y), sc(w as i32 - 2 * margin), sc(ph), 22.0, scale);
    c.surface(&s, sc(x), sc(y));
    c
}

/// An app window, to see the shared controls in common.slint: Settings'
/// About page, the pointer resting on a sidebar item.
fn settings(scale: f32, d: &Desktop) -> Canvas {
    let ui = SettingsWindow::new().unwrap();
    let icons = ui.global::<Icons>();
    let names = ["About", "Network", "Display", "Keyboard", "Date & Time", "Storage", "Power"];
    let glyphs = [
        icons.get_info(),
        icons.get_wired(),
        icons.get_display(),
        icons.get_keyboard(),
        icons.get_clock(),
        icons.get_drive(),
        icons.get_power(),
    ];
    let sections: Vec<Section> = names.iter().zip(glyphs).map(|(n, i)| Section { name: (*n).into(), icon: i }).collect();
    ui.set_sections(Rc::new(VecModel::from(sections)).into());
    let row = |l: &str, v: &str| SettingRow { label: l.into(), value: v.into() };
    let act = |id: &str, l: &str, i: slint::SharedString, primary: bool| SettingAction { id: id.into(), label: l.into(), icon: i, primary, danger: false };
    let group = |t: &str, rows: Vec<SettingRow>, actions: Vec<SettingAction>, note: &str| SettingGroup {
        title: t.into(),
        note: note.into(),
        rows: Rc::new(VecModel::from(rows)).into(),
        actions: Rc::new(VecModel::from(actions)).into(),
    };
    ui.set_heading("About".into());
    ui.set_hero(true);
    ui.set_hero_title("Kalpa OS".into());
    ui.set_hero_subtitle("Preview · 24 December 2026".into());
    ui.set_groups(
        Rc::new(VecModel::from(vec![
            group(
                "THIS COMPUTER",
                vec![row("Name", "kalpa"), row("Processor", "Apple M2 (8 cores)"), row("Memory", "8 GB"), row("Built-in display", "2560 × 1600")],
                vec![],
                "",
            ),
            group(
                "SOFTWARE",
                vec![row("Version", "Preview 2026.12"), row("Build", "20261224.094100")],
                vec![act("update", "Check for updates", icons.get_restart(), true), act("files", "Open Home in Files", icons.get_folder(), false)],
                "Kalpa's own files are signed and read-only. Updates replace them whole, and if one fails, Kalpa goes back to the version before.",
            ),
        ]))
        .into(),
    );
    ui.show().unwrap();
    let (w, h) = (900u32, 620u32);
    let s = Surface::take(w, h, scale);
    s.hover(110.0, 52.0 + 3.0 * 36.0);
    settle(400);
    let mut c = d.compose(scale);
    let sc = |v: u32| (v as f32 * scale) as i32;
    c.surface(&s, sc((sw() - w) / 2 - 120), sc(BAR_H + 70));
    c
}

/// The dock while the pointer moves onto a tile and clicks it.
fn dock_strip(scale: f32, d: &Desktop) -> Canvas {
    let tile_x = |i: u32| (MARGIN + PAD + i * (TILE + GAP) + TILE / 2) as f32;
    let y = (ABOVE + PAD + TILE / 2) as f32;
    let sc = |v: u32| (v as f32 * scale) as u32;
    let crop = |c: &Canvas| {
        let (x0, y0) = (d.dock_at.0 as u32, d.dock_at.1 as u32);
        c.crop(sc(x0), sc(y0), sc(d.dock_s.w), sc(d.dock_s.h))
    };
    let mut frames = vec![crop(&d.compose(scale))];
    let shot = |ms: u64, frames: &mut Vec<Canvas>| {
        settle(ms);
        frames.push(crop(&d.compose(scale)));
    };
    // Onto a tile, across the gap to the next, and onto it: the tag stays up.
    d.dock_s.hover(tile_x(2), y);
    shot(120, &mut frames);
    d.dock_s.hover(tile_x(2) + (TILE / 2 + GAP / 2) as f32, y);
    shot(40, &mut frames);
    d.dock_s.hover(tile_x(3), y);
    shot(40, &mut frames);
    // A press dims the tile; a launch hops it, with the tag out of the way.
    d.dock_s.hover(tile_x(4), y);
    settle(200);
    d.dock_s.press(tile_x(4), y);
    shot(30, &mut frames);
    d.dock_s.release(tile_x(4), y);
    for ms in [100u64, 100, 140, 160, 400] {
        shot(ms, &mut frames);
    }
    d.dock_s.hover(tile_x(8), y);
    shot(200, &mut frames);
    d.dock_s.leave();
    shot(400, &mut frames);
    let rows: Vec<Canvas> = frames.iter().map(|f| Canvas::strip(std::slice::from_ref(f), (6.0 * scale) as u32, [0.12, 0.12, 0.11])).collect();
    Canvas::stack(&rows, [0.12, 0.12, 0.11])
}

fn sheet(size: f32, columns: i32, labels: bool, scale: f32) -> (IconSheet, Surface) {
    let ui = IconSheet::new().unwrap();
    set_time(&ui.global::<IconTime>());
    let icons: Vec<SheetIcon> = APPS
        .iter()
        .map(|(k, n)| SheetIcon { kind: (*k).into(), name: (*n).into() })
        .chain(std::iter::once(SheetIcon { kind: SharedString::new(), name: "Other app".into() }))
        .collect();
    let n = icons.len() as i32;
    ui.set_icons(Rc::new(VecModel::from(icons)).into());
    ui.set_size(size);
    ui.set_columns(columns);
    ui.set_labels(labels);
    ui.show().unwrap();
    let cell = size * 1.36;
    let rows = (n + columns - 1) / columns;
    let w = (cell * columns as f32).ceil() as u32;
    let h = ((cell + if labels { 22.0 } else { 0.0 }) * rows as f32).ceil() as u32;
    let s = Surface::take(w, h, scale);
    settle(100);
    (ui, s)
}

fn snapshot(s: &Surface) -> Canvas {
    let buf = s.render();
    let mut c = Canvas::new(s.pw(), s.ph(), [0.0; 3]);
    c.over(&buf, s.pw(), s.ph(), 0, 0);
    c
}

fn run_scenes(out: &std::path::Path, scale: f32, only: Option<&str>) {
    let want = |n: &str| only.map_or(true, |o| o == n);
    if want("icons") {
        // The icons large, then at dock and Kalpa Bar sizes.
        let (_a, big) = sheet(128.0, 6, true, scale);
        let (_b, dock) = sheet(56.0, 17, false, scale);
        let (_c, bar) = sheet(36.0, 17, false, scale);
        Canvas::stack(&[snapshot(&big), snapshot(&dock), snapshot(&bar)], [0.953, 0.937, 0.91]).save(&out.join("icons.png"));
    }
    if want("icons-hover") {
        // Every icon's hover motion: a row per moment.
        let (ui, s) = sheet(96.0, 17, false, scale);
        let mut rows = vec![snapshot(&s)];
        ui.set_hover(true);
        for ms in [120u64, 180, 300, 500] {
            settle(ms);
            rows.push(snapshot(&s));
        }
        ui.set_hover(false);
        settle(600);
        rows.push(snapshot(&s));
        Canvas::stack(&rows, [0.953, 0.937, 0.91]).save(&out.join("icons-hover.png"));
    }
    let d = desktop(scale);
    if want("desktop") {
        d.compose(scale).save(&out.join("desktop.png"));
    }
    if want("launcher") {
        launcher(scale, &d).save(&out.join("launcher.png"));
    }
    if want("control") {
        control(scale, &d).save(&out.join("control.png"));
    }
    if want("dock") {
        dock_strip(scale, &d).save(&out.join("dock-hover.png"));
    }
    if want("settings") {
        settings(scale, &d).save(&out.join("settings.png"));
    }
    let _ = (&d.bar, &d.dock);
}
