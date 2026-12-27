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

// Must match LauncherMetrics in ui/main.slint and kalpa-launcher.rs.
const LAUNCHER: (u32, u32, i32, u32) = (768, 450, 24, 120);
// The pinned tiles; the dock's divider comes after them.
const PINNED: i32 = 9;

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
    t.set_weekday("Thu".into());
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

/// The middle of tile i at rest, in the dock's surface.
fn tile_at(dock: &Dock, i: i32) -> (f32, f32) {
    let t = dock.get_tile();
    let mut x = dock.get_base_x() + dock.get_pad() + i as f32 * (t + dock.get_gap()) + t / 2.0;
    if i >= PINNED {
        x += dock.get_sep();
    }
    (x, dock.get_pill_y() + dock.get_pad() + t / 2.0)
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
    widgets.set_weekday("Thursday".into());
    widgets.set_date("24 December · Kolkata".into());
    widgets.set_month("December 2026".into());
    widgets.set_first_weekday(1);
    widgets.set_days(31);
    widgets.set_today(24);
    widgets.show().unwrap();
    let ww = widgets.get_wanted_width().ceil() as u32;
    let wh = widgets.get_wanted_height().ceil() as u32;
    let widgets_s = Surface::take(ww, wh, scale);

    let dock = Dock::new().unwrap();
    set_time(&dock.global::<IconTime>());
    dock.set_split(PINNED);
    dock.set_items(Rc::new(VecModel::from(dock_items())).into());
    let (dw, dh) = (dock.get_wanted_width().ceil() as u32, dock.get_wanted_height().ceil() as u32);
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
        widgets_at: ((sw() - ww - 8) as i32, (BAR_H + 8) as i32),
    }
}

impl Desktop {
    /// The wallpaper with the glass of the widgets, menu bar and dock.
    /// None of them overlap, so their glass only ever has Dawn under it.
    fn backdrop(&self, scale: f32) -> Canvas {
        self.glass_on(Canvas::wallpaper((sw() as f32 * scale) as u32, (sh() as f32 * scale) as u32), scale)
    }

    fn glass_on(&self, mut c: Canvas, scale: f32) -> Canvas {
        let s = |v: i32| (v as f32 * scale) as i32;
        for (x, y, w, h) in widget_glass(&self.widgets) {
            c.glass(s(self.widgets_at.0 + x), s(self.widgets_at.1 + y), s(w), s(h), 22.0, scale);
        }
        c.glass(0, 0, s(sw() as i32), s(BAR_H as i32), 22.0, scale);
        let (x, y, w, h) = self.dock_pill();
        c.glass(s(x), s(y), s(w), s(h), 20.0, scale);
        c
    }

    /// The dock's pill at rest, on the screen: its glass.
    fn dock_pill(&self) -> (i32, i32, i32, i32) {
        let d = &self.dock;
        let r = |v: f32| v.round() as i32;
        (self.dock_at.0 + r(d.get_pill_x()), self.dock_at.1 + r(d.get_pill_y()), r(d.get_pill_w()), r(d.get_pill_height()))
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
        (x, w.get_ask_y().round() as i32, cw, w.get_ask_h().round() as i32),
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
    ui.set_section("Apps".into());
    ui.set_selected(1);
    ui.show().unwrap();
    let (lw, lh, m, top) = LAUNCHER;
    let s = Surface::take(lw, lh, scale);
    settle(600);
    let mut c = d.compose(scale);
    let sc = |v: i32| (v as f32 * scale) as i32;
    let (x, y) = (((sw() - lw) / 2) as i32, (BAR_H + top) as i32);
    c.glass(sc(x + m), sc(y + 8), sc(lw as i32 - 2 * m), sc(lh as i32 - 16 - m), 20.0, scale);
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
/// Desktop & Dock pane, the pointer resting on a sidebar item.
fn settings(scale: f32, d: &Desktop) -> Canvas {
    let ui = SettingsWindow::new().unwrap();
    let icons = ui.global::<Icons>();
    let sections = [
        ("About", icons.get_info(), 0x8E8E93),
        ("Network", icons.get_wired(), 0x3D8BF5),
        ("Display", icons.get_display(), 0x3D8BF5),
        ("Desktop & Dock", icons.get_dock(), 0x1D1D1F),
        ("Keyboard", icons.get_keyboard(), 0x8E8E93),
        ("Date & Time", icons.get_clock(), 0x8E8E93),
        ("Storage", icons.get_drive(), 0x8E8E93),
        ("Power", icons.get_power(), 0x2FA36B),
    ];
    let sections: Vec<Section> =
        sections.into_iter().map(|(n, i, t)| Section { name: n.into(), icon: i, tile: hex(t), hidden: false }).collect();
    ui.set_sections(Rc::new(VecModel::from(sections)).into());
    ui.set_current(3);
    let switch = |l: &str, on: bool, hint: &str| SettingRow { label: l.into(), kind: "switch".into(), on, hint: hint.into(), ..Default::default() };
    let slider = |l: &str, v: f32, off: bool| SettingRow {
        label: l.into(),
        kind: "slider".into(),
        level: v,
        low: "Small".into(),
        high: "Large".into(),
        disabled: off,
        ..Default::default()
    };
    let group = |t: &str, rows: Vec<SettingRow>, note: &str| SettingGroup {
        title: t.into(),
        note: note.into(),
        rows: Rc::new(VecModel::from(rows)).into(),
        actions: Rc::new(VecModel::<SettingAction>::default()).into(),
    };
    ui.set_heading("Desktop & Dock".into());
    ui.set_groups(
        Rc::new(VecModel::from(vec![
            group(
                "Dock",
                vec![
                    slider("Size", 0.36, false),
                    switch("Magnification", true, "Tiles grow as the pointer passes over them"),
                    slider("Magnified size", 0.43, false),
                    switch("Hide the dock until it's needed", false, ""),
                    switch("Animate opening apps", true, ""),
                    switch("Show indicators for open apps", true, ""),
                ],
                "Right-clicking the dock opens these settings",
            ),
            group("Desktop", vec![switch("Show widgets", true, "The clock, this month and Ask Kalpa")], ""),
        ]))
        .into(),
    );
    ui.show().unwrap();
    let (w, h) = (880u32, 620u32);
    let s = Surface::take(w, h, scale);
    s.hover(110.0, 52.0 + 38.0 + 5.0 * 30.0 + 15.0);
    settle(400);
    let mut c = d.compose(scale);
    let sc = |v: u32| (v as f32 * scale) as i32;
    c.surface(&s, sc((sw() - w) / 2 - 120), sc(BAR_H + 70));
    c
}

/// Two of Kalpa's apps side by side: Files, in its grid, and Text.
fn apps(scale: f32, d: &Desktop) -> Canvas {
    let files = FilesWindow::new().unwrap();
    let icons = files.global::<Icons>();
    let place = |n: &str, i: SharedString| Place { name: n.into(), icon: i };
    files.set_favourites(
        Rc::new(VecModel::from(vec![
            place("Home", icons.get_home()),
            place("Documents", icons.get_doc_text()),
            place("Downloads", icons.get_download()),
            place("Pictures", icons.get_image()),
            place("Music", icons.get_music()),
            place("Videos", icons.get_video()),
        ]))
        .into(),
    );
    files.set_locations(Rc::new(VecModel::from(vec![place("Trash", icons.get_trash())])).into());
    files.set_current_place(1);
    files.set_folder_name("Documents".into());
    files.set_can_back(true);
    let folder = |n: &str, items: &str, tile: u32| FileRow {
        name: n.into(),
        kind: "Folder".into(),
        size: items.into(),
        modified: "Today, 9:12 AM".into(),
        icon: icons.get_folder(),
        tint: hex(tile),
        filled: true,
        tile: hex(tile),
        folder: true,
        ..Default::default()
    };
    let doc = |n: &str, badge: &str, size: &str, tint: u32| FileRow {
        name: n.into(),
        kind: "Document".into(),
        size: size.into(),
        modified: "Yesterday, 6:40 PM".into(),
        icon: icons.get_doc_text(),
        tint: hex(tint),
        tile: hex(tint),
        badge: badge.into(),
        ..Default::default()
    };
    files.set_rows(
        Rc::new(VecModel::from(vec![
            folder("Projects", "12 items", 0xDDAE78),
            folder("Taxes 2026", "4 items", 0xDDAE78),
            folder("Recipes", "31 items", 0xDDAE78),
            doc("Notes.txt", "TXT", "2 KB", 0x3D8BF5),
            doc("Itinerary.pdf", "PDF", "412 KB", 0xEE5852),
            doc("Budget.csv", "CSV", "18 KB", 0x2FA36B),
            doc("Letter.md", "MD", "6 KB", 0x8E8E93),
        ]))
        .into(),
    );
    files.set_selected(3);
    files.set_status("7 items, 41.2 GB available".into());
    files.show().unwrap();
    let (fw, fh) = (900u32, 560u32);
    let fs = Surface::take(fw, fh, scale);

    let text = TextWindow::new().unwrap();
    text.set_file_name("Notes.txt".into());
    text.set_folder("~/Documents".into());
    text.set_modified(true);
    text.set_text("Kalpa, the second look\n\nGeist for every word on the screen. The dock grows under the pointer and parts to let a tile through. Window lights at the left of every window, in the same place.\n\nThings to try:\n- Settings ▸ Desktop & Dock\n- Right-click the dock\n".into());
    text.set_status("Plain text · UTF-8".into());
    text.set_message("Saved 9:40 AM".into());
    text.show().unwrap();
    let (tw, th) = (620u32, 440u32);
    let ts = Surface::take(tw, th, scale);
    settle(400);

    let mut c = d.compose(scale);
    let sc = |v: u32| (v as f32 * scale) as i32;
    c.surface(&fs, sc(110), sc(BAR_H + 60));
    c.surface(&ts, sc(sw() - tw - 400), sc(BAR_H + 300));
    c
}

/// The desktop with the characters at an hour of the day, `ms` after Kalpa
/// said hello.
fn friends_at(scale: f32, d: &Desktop, hour: f32, ms: u64) -> Canvas {
    let (wf, hf) = (sw() as f32, sh() as f32);
    let sky = friends::sky(hour);
    let s = |v: i32| (v as f32 * scale) as i32;
    let (pw, ph) = (s(sw() as i32) as u32, s(sh() as i32) as u32);
    let mut c = Canvas::sky(pw, ph, sky);

    let up = SkyFriend::new().unwrap();
    let side = friends::sky_side(wf) as u32;
    let at = friends::sky_at(hour, wf, hf);
    let z = s(side as i32) as u32;
    let px = wallpaper::hills_at(sky, pw, ph, (s(at.0), s(at.1), z, z));
    up.set_hills(slint::Image::from_rgba8_premultiplied(slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(&px, z, z)));
    up.set_night(friends::is_night(hour));
    up.set_tired(friends::is_tired(hour));
    up.show().unwrap();
    let up_s = Surface::take(side, side, scale);

    let kalpa = KalpaFriend::new().unwrap();
    kalpa.set_night(friends::is_night(hour));
    kalpa.set_greeting(friends::greeting(hour).into());
    kalpa.show().unwrap();
    let k_s = Surface::take(friends::KALPA.0, friends::KALPA.1, scale);
    settle(100);
    if ms > 0 {
        kalpa.invoke_greet();
        settle(ms);
    }
    let k = friends::kalpa_at(wf, hf, kalpa.get_feet());
    c.surface(&up_s, s(at.0), s(at.1));
    c.surface(&k_s, s(k.0), s(k.1));
    c = d.glass_on(c, scale);
    c.surface(&d.widgets_s, s(d.widgets_at.0), s(d.widgets_at.1));
    c.surface(&d.bar_s, 0, 0);
    c.surface(&d.dock_s, s(d.dock_at.0), s(d.dock_at.1));
    c
}

/// Each character through its motions, a frame at a time.
fn character_strip(scale: f32) -> Canvas {
    let ground = [0.93, 0.90, 0.86];
    let snap = |s: &Surface| {
        let mut c = Canvas::new(s.pw(), s.ph(), ground);
        c.surface(s, 0, 0);
        c
    };
    let kalpa = KalpaFriend::new().unwrap();
    kalpa.set_greeting("Namaste!".into());
    kalpa.show().unwrap();
    let s = Surface::take(friends::KALPA.0, friends::KALPA.1, scale);
    settle(100);
    let mut a = vec![snap(&s)];
    kalpa.set_look_x(-1.0);
    kalpa.set_look_y(-0.6);
    settle(300);
    a.push(snap(&s));
    kalpa.set_look_x(0.3);
    kalpa.set_look_y(0.0);
    kalpa.invoke_greet();
    for ms in [130u64, 230, 200] {
        settle(ms);
        a.push(snap(&s));
    }
    kalpa.set_night(true);
    settle(3600);
    a.push(snap(&s));
    let mut rows = vec![Canvas::strip(&a, 8, ground)];
    let mut sky = |night: bool, tired: bool| {
        let ui = SkyFriend::new().unwrap();
        ui.set_night(night);
        ui.set_tired(tired);
        ui.show().unwrap();
        let s = Surface::take(220, 220, scale);
        settle(100);
        let mut f = vec![snap(&s)];
        s.hover(110.0, 110.0);
        ui.set_look_x(0.8);
        for ms in [400u64, 1400] {
            settle(ms);
            f.push(snap(&s));
        }
        s.leave();
        ui.set_look_x(0.0);
        // Just into the next yawn, or the next breath.
        let mut t = 0;
        while t < (if night { 4000 } else { 7900 }) {
            settle(160);
            t += 160;
        }
        f.push(snap(&s));
        settle(500);
        f.push(snap(&s));
        rows.push(Canvas::strip(&f, 8, ground));
    };
    sky(false, false);
    sky(false, true);
    sky(true, false);
    Canvas::stack(&rows, ground)
}

/// Calendar on a month with a few events, to check its grid of days.
fn calendar(scale: f32, d: &Desktop) -> Canvas {
    let ui = CalendarWindow::new().unwrap();
    let chip = |t: &str, time: &str, paint: u32| EventChip { title: t.into(), time: time.into(), paint: hex(paint), index: 0, notes: "".into() };
    let events = |day: u32| -> Vec<EventChip> {
        match day {
            3 => vec![chip("Design review", "10:00", 0x3D8BF5)],
            11 => vec![chip("Dentist", "16:30", 0xEE5852)],
            18 => vec![chip("Ship 0.2", "", 0x2FA36B), chip("Team lunch", "13:00", 0xF2A33A)],
            24 => vec![chip("Christmas Eve", "", 0x7B57B5)],
            26 => vec![chip("Walk", "08:00", 0x2FA36B), chip("Call home", "19:00", 0x3D8BF5)],
            _ => vec![],
        }
    };
    // December 2026 starts on a Tuesday: the grid starts on Monday 30 November.
    let mut weeks = Vec::new();
    for w in 0..6u32 {
        let mut days = Vec::new();
        for k in 0..7u32 {
            let n = w * 7 + k;
            let (day, in_month) = if n == 0 { (30, false) } else if n <= 31 { (n, true) } else { (n - 31, false) };
            let ev = if in_month { events(day) } else { vec![] };
            days.push(DayCell {
                day: day.to_string().into(),
                key: format!("{n}").into(),
                in_month,
                today: in_month && day == 26,
                selected: in_month && day == 26,
                events: Rc::new(VecModel::from(ev)).into(),
                more: 0,
            });
        }
        weeks.push(WeekRow { days: Rc::new(VecModel::from(days)).into() });
    }
    ui.set_month_title("December 2026".into());
    ui.set_weeks(Rc::new(VecModel::from(weeks)).into());
    ui.set_day_name("Today".into());
    ui.set_day_date("26 December".into());
    ui.set_day_events(Rc::new(VecModel::from(events(26))).into());
    ui.show().unwrap();
    let (w, h) = (1040u32, 680u32);
    let s = Surface::take(w, h, scale);
    settle(400);
    let mut c = d.compose(scale);
    let sc = |v: u32| (v as f32 * scale) as i32;
    c.surface(&s, sc((sw() - w) / 2), sc(BAR_H + 50));
    c
}

/// The dock while the pointer sweeps along it, then clicks a tile.
fn dock_strip(scale: f32, d: &Desktop) -> Canvas {
    let dock = &d.dock;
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
    // Onto a tile, then along the dock: the tiles grow and part around the
    // pointer, and the tag follows.
    let (x2, y) = tile_at(dock, 2);
    d.dock_s.hover(x2, y);
    shot(240, &mut frames);
    let (x3, _) = tile_at(dock, 3);
    d.dock_s.hover((x2 + x3) / 2.0, y);
    shot(40, &mut frames);
    d.dock_s.hover(x3, y);
    shot(40, &mut frames);
    // A press dims the tile; a launch hops it, with the tag out of the way.
    let (x4, _) = tile_at(dock, 4);
    d.dock_s.hover(x4, y);
    settle(200);
    d.dock_s.press(x4, y);
    shot(30, &mut frames);
    d.dock_s.release(x4, y);
    for ms in [100u64, 120, 160, 400] {
        shot(ms, &mut frames);
    }
    let (x10, _) = tile_at(dock, 10);
    d.dock_s.hover(x10, y);
    shot(200, &mut frames);
    d.dock_s.leave();
    shot(400, &mut frames);
    let rows: Vec<Canvas> = frames.iter().map(|f| Canvas::strip(std::slice::from_ref(f), (6.0 * scale) as u32, [0.12, 0.12, 0.11])).collect();
    Canvas::stack(&rows, [0.12, 0.12, 0.11])
}

/// Text dragged two places left, a frame at a time, and let go.
fn drag_strip(scale: f32, d: &Desktop) -> Canvas {
    let dock = &d.dock;
    let model = dock.get_items();
    dock.on_reordered(move |a, b| {
        let mut v: Vec<DockItem> = slint::Model::iter(&model).collect();
        let it = v.remove(a as usize);
        v.insert(b as usize, it);
        v.into_iter().enumerate().for_each(|(i, it)| slint::Model::set_row_data(&model, i, it));
    });
    let sc = |v: u32| (v as f32 * scale) as u32;
    let mut frames = Vec::new();
    let mut shot = || {
        let c = d.compose(scale);
        frames.push(c.crop(sc(d.dock_at.0 as u32), sc(d.dock_at.1 as u32), sc(d.dock_s.w), sc(d.dock_s.h)));
    };
    let ((x4, y), (x2, _)) = (tile_at(dock, 4), tile_at(dock, 2));
    d.dock_s.hover(x4, y);
    settle(300);
    d.dock_s.press(x4, y);
    settle(60);
    shot();
    for i in 1..=30 {
        advance(16);
        let t = i as f32 / 30.0;
        d.dock_s.hover(x4 + (x2 - x4) * t, y - 14.0 * t);
        if i % 8 == 0 {
            shot();
        }
    }
    settle(200);
    shot();
    d.dock_s.release(x2, y - 14.0);
    d.dock_s.leave();
    for ms in [60, 120, 600] {
        settle(ms);
        shot();
    }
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
    if want("apps") {
        apps(scale, &d).save(&out.join("apps.png"));
    }
    if want("characters") {
        character_strip(scale).save(&out.join("characters.png"));
        for (name, hour, ms) in [("dawn", 6.7f32, 0u64), ("noon", 11.0, 420), ("dusk", 17.7, 0), ("night", 22.0, 0)] {
            friends_at(scale, &d, hour, ms).save(&out.join(format!("desktop-{name}.png")));
        }
    }
    if want("calendar") {
        calendar(scale, &d).save(&out.join("calendar.png"));
    }
    if want("dock-drag") {
        drag_strip(scale, &d).save(&out.join("dock-drag.png"));
    }
    let _ = (&d.bar, &d.dock);
}
