// The preview as a live window (--live): the shell's surfaces composited over
// Dawn with the compositor's glass, running in real time. The pointer and the
// keyboard go to the surface under them, as the compositor sends them, and
// the Kalpa Bar and the control centre open and close as they do in Kalpa.

use slint::Model as _;
use std::num::NonZeroU32;
use std::time::Instant;
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{ElementState, MouseButton, MouseScrollDelta};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{Key as WKey, KeyCode, NamedKey, PhysicalKey};
use winit::window::{Window as WWindow, WindowId};

/// Rows the Kalpa Bar shows, as kalpa-launcher's ROWS.
const LIVE_ROWS: usize = 7;

/// The apps the Kalpa Bar finds here, standing in for .desktop files.
const LIVE_APPS: &[(&str, &str, &str)] = &[
    ("activity", "Activity", "What is running, and how hard"),
    ("browser", "Kalpa Browser", "Web browser"),
    ("calculator", "Calculator", "Sums, and a tape of them"),
    ("calendar", "Calendar", "Days, weeks and events"),
    ("clock", "Clock", "World clock, alarms, stopwatch"),
    ("disks", "Disks", "Drives and partitions"),
    ("files", "Files", "File manager"),
    ("games", "Games", "Your games, and Chess"),
    ("", "GIMP", "Image editor"),
    ("settings", "Settings", "Kalpa's settings"),
    ("shortcuts", "Shortcuts", "Steps that run with one click"),
    ("sysinfo", "System Info", "This computer"),
    ("terminal", "Terminal", "Command line"),
    ("text", "Text", "Plain-text editor"),
];

/// What a callback asks for, done once the event that caused it is over.
enum Ask {
    Launcher,
    Control,
    CloseLauncher,
    CloseControl,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Hit {
    Bar,
    Widgets,
    Dock,
    Launcher,
    Control,
}

/// A surface on the screen, with its last drawing.
struct Layer {
    s: Surface,
    at: (i32, i32),
    buf: Vec<Bgra>,
}

impl Layer {
    fn new(s: Surface, at: (i32, i32)) -> Layer {
        let buf = vec![Bgra::default(); (s.pw() * s.ph()) as usize];
        s.win.request_redraw();
        Layer { s, at, buf }
    }

    /// Draws the surface again if Slint says something in it changed.
    fn draw(&mut self) -> bool {
        let pw = self.s.pw() as usize;
        let buf = &mut self.buf;
        self.s.win.draw_if_needed(|r| {
            buf.fill(Bgra::default());
            r.render(buf, pw);
        })
    }

    fn send(&self, e: WindowEvent) {
        self.s.win.dispatch_event(e);
    }

    fn local(&self, p: (f32, f32)) -> LogicalPosition {
        LogicalPosition::new(p.0 - self.at.0 as f32, p.1 - self.at.1 as f32)
    }
}

/// Glass made over what was under it, ready to copy onto each frame: the
/// compositor redoes the blur only when what is under it changes.
struct Patch {
    x: i32,
    y: i32,
    w: i32,
    px: Vec<Option<u32>>,
}

impl Patch {
    fn new(under: &Canvas, x: i32, y: i32, w: i32, h: i32, radius: f32, scale: f32) -> Patch {
        let mut c = under.clone();
        c.glass(x, y, w, h, radius, scale);
        let mut px = Vec::with_capacity((w * h).max(0) as usize);
        for yy in y..y + h {
            for xx in x..x + w {
                if xx < 0 || yy < 0 || xx >= c.w as i32 || yy >= c.h as i32 {
                    px.push(None);
                    continue;
                }
                let i = (yy as u32 * c.w + xx as u32) as usize;
                px.push((c.px[i] != under.px[i]).then(|| rgb(c.px[i])));
            }
        }
        Patch { x, y, w, px }
    }

    fn apply(&self, frame: &mut [u32], fw: i32, fh: i32) {
        for (i, p) in self.px.iter().enumerate() {
            let Some(v) = p else { continue };
            let (x, y) = (self.x + i as i32 % self.w, self.y + i as i32 / self.w);
            if x < fw && y < fh {
                frame[(y * fw + x) as usize] = *v;
            }
        }
    }
}

fn rgb(p: [f32; 3]) -> u32 {
    let q = p.map(|v| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u32);
    (q[0] << 16) | (q[1] << 8) | q[2]
}

/// A layer's drawing over the frame, premultiplied.
fn blend(frame: &mut [u32], fw: i32, fh: i32, l: &Layer, scale: f32) {
    let (bw, bh) = (l.s.pw() as i32, l.s.ph() as i32);
    let (x0, y0) = ((l.at.0 as f32 * scale) as i32, (l.at.1 as f32 * scale) as i32);
    for yy in 0..bh {
        let ty = y0 + yy;
        if ty < 0 || ty >= fh {
            continue;
        }
        let row = &l.buf[(yy * bw) as usize..((yy + 1) * bw) as usize];
        for (xx, s) in row.iter().enumerate() {
            let tx = x0 + xx as i32;
            if tx < 0 || tx >= fw || (s.a == 0 && s.r == 0 && s.g == 0 && s.b == 0) {
                continue;
            }
            let d = &mut frame[(ty * fw + tx) as usize];
            let ia = 255 - s.a as u32;
            let mix = |src: u8, dst: u32| (src as u32 + dst * ia / 255).min(255);
            *d = (mix(s.r, (*d >> 16) & 255) << 16) | (mix(s.g, (*d >> 8) & 255) << 8) | mix(s.b, *d & 255);
        }
    }
}

fn city() -> String {
    std::fs::read_link("/etc/localtime")
        .ok()
        .and_then(|p| p.file_name().map(|n| n.to_string_lossy().replace('_', " ")))
        .unwrap_or_default()
}

/// The Mac's battery, from pmset: level, and whether it is charging.
fn battery() -> Option<(i32, bool)> {
    let out = std::process::Command::new("pmset").args(["-g", "batt"]).output().ok()?;
    let s = String::from_utf8_lossy(&out.stdout);
    let pct = s.find('%')?;
    let digits: String = s[..pct].chars().rev().take_while(|c| c.is_ascii_digit()).collect();
    let level: i32 = digits.chars().rev().collect::<String>().parse().ok()?;
    Some((level, s.contains("; charging") || s.contains("finishing charge")))
}

fn live_time(t: &IconTime, now: &chrono::DateTime<chrono::Local>) {
    use chrono::{Datelike, Timelike};
    t.set_hour(now.hour() as i32);
    t.set_minute(now.minute() as i32);
    t.set_second(now.second() as i32);
    t.set_day(now.day() as i32);
    t.set_weekday(now.format("%a").to_string().into());
}

/// The Kalpa Bar's rows for a query, as kalpa-launcher finds them.
fn live_results(q: &str) -> (Vec<LaunchResult>, &'static str) {
    let q = q.trim().to_lowercase();
    let mut rows = Vec::new();
    let sum = q.bytes().any(|c| b"+-*/%^x".contains(&c)) && q.bytes().any(|c| c.is_ascii_digit());
    if let Some(v) = sum.then(|| calc::eval(&q, calc::Angle::Degrees).ok()).flatten() {
        rows.push(LaunchResult {
            title: format!("= {}", calc::format(v)).into(),
            subtitle: "Calculator".into(),
            kind: "calculator".into(),
            tile: hex(0xECE6DA),
            glyph: hex(0x2F6B4F),
            icon: SharedString::new(),
            letter: SharedString::new(),
        });
    }
    let found = !rows.is_empty();
    let mut hits: Vec<(u32, &(&str, &str, &str))> = LIVE_APPS
        .iter()
        .filter_map(|a| {
            let n = a.1.to_lowercase();
            if q.is_empty() || n.starts_with(&q) {
                Some((0, a))
            } else if n.split(' ').any(|w| w.starts_with(&q)) {
                Some((1, a))
            } else {
                n.contains(&q).then_some((2, a))
            }
        })
        .collect();
    hits.sort_by_key(|(s, a)| (*s, a.1));
    for (_, (kind, name, sub)) in hits.into_iter().take(LIVE_ROWS.saturating_sub(rows.len())) {
        rows.push(LaunchResult {
            title: (*name).into(),
            subtitle: (*sub).into(),
            kind: (*kind).into(),
            tile: hex(0x6F8C6B),
            glyph: hex(0xFFFFFF),
            icon: SharedString::new(),
            letter: name[..1].into(),
        });
    }
    let section = if q.is_empty() {
        "Apps"
    } else if found {
        "Result"
    } else {
        "Top Hits"
    };
    (rows, section)
}

struct Live {
    scale: f32,
    bar: MenuBar,
    widgets: Widgets,
    dock: Dock,
    l_bar: Layer,
    l_widgets: Layer,
    l_dock: Layer,
    backdrop: Canvas,
    base: Vec<u32>,
    launcher: Option<(Launcher, Layer)>,
    launcher_patch: Patch,
    control: Option<(ControlCentre, Layer, Patch)>,
    asks: Rc<RefCell<Vec<Ask>>>,
    pointer: (f32, f32),
    over: Option<Hit>,
    alt: bool,
    second: u32,
    battery_at: Instant,
    changed: bool,
}

impl Live {
    fn new(scale: f32) -> Live {
        let d = desktop(scale);
        let backdrop = d.backdrop(scale);
        let Desktop { bar, bar_s, widgets, widgets_s, dock, dock_s, dock_at, widgets_at } = d;
        let base: Vec<u32> = backdrop.px.iter().map(|p| rgb(*p)).collect();
        // The Kalpa Bar's glass, as kalpa-launcher asks for it: only Dawn is
        // under it, so it is made once.
        let sc = |v: i32| (v as f32 * scale) as i32;
        let (lw, lh, m, top) = LAUNCHER;
        let (lx, ly) = (((sw() - lw) / 2) as i32, (BAR_H + top) as i32);
        let launcher_patch = Patch::new(&backdrop, sc(lx + m), sc(ly + 8), sc(lw as i32 - 2 * m), sc(lh as i32 - 16 - m), 20.0, scale);
        let asks: Rc<RefCell<Vec<Ask>>> = Rc::default();
        {
            let a = asks.clone();
            bar.on_search(move || a.borrow_mut().push(Ask::Launcher));
            let a = asks.clone();
            bar.on_control(move || a.borrow_mut().push(Ask::Control));
            let a = asks.clone();
            widgets.on_ask(move || a.borrow_mut().push(Ask::Launcher));
            let a = asks.clone();
            let weak = dock.as_weak();
            let model = dock.get_items();
            dock.on_reordered(move |a, b| {
                let mut v: Vec<DockItem> = slint::Model::iter(&model).collect();
                let it = v.remove(a as usize);
                v.insert(b as usize, it);
                v.into_iter().enumerate().for_each(|(i, it)| slint::Model::set_row_data(&model, i, it));
            });
            dock.on_activate(move |i| {
                let Some(dock) = weak.upgrade() else { return };
                let items = dock.get_items();
                let Some(mut it) = items.row_data(i as usize) else { return };
                if it.kind == "assistant" {
                    a.borrow_mut().push(Ask::Launcher);
                } else if it.installed && !it.running {
                    it.running = true;
                    items.set_row_data(i as usize, it);
                }
            });
        }
        let mut live = Live {
            scale,
            bar,
            widgets,
            dock,
            l_bar: Layer::new(bar_s, (0, 0)),
            l_widgets: Layer::new(widgets_s, widgets_at),
            l_dock: Layer::new(dock_s, dock_at),
            backdrop,
            base,
            launcher: None,
            launcher_patch,
            control: None,
            asks,
            pointer: (-1.0, -1.0),
            over: None,
            alt: false,
            second: u32::MAX,
            battery_at: Instant::now(),
            changed: true,
        };
        live.update_battery();
        live.tick_clock();
        live
    }

    fn update_battery(&mut self) {
        self.battery_at = Instant::now();
        match battery() {
            Some((level, charging)) => {
                self.bar.set_battery(format!("{level}%").into());
                self.bar.set_battery_level(level);
                self.bar.set_charging(charging);
            }
            None => self.bar.set_battery("".into()),
        }
    }

    /// The menu bar's clock, the widgets and the live icons, once a second.
    fn tick_clock(&mut self) {
        use chrono::{Datelike, NaiveDate, Timelike};
        let now = chrono::Local::now();
        if now.second() == self.second {
            return;
        }
        self.second = now.second();
        self.bar.set_clock(now.format("%a %-d %b  %-I:%M %p").to_string().into());
        self.widgets.set_time(now.format("%-I:%M").to_string().into());
        let c = city();
        self.widgets.set_weekday(now.format("%A").to_string().into());
        let date = now.format("%-d %B").to_string();
        self.widgets.set_date(if c.is_empty() { date } else { format!("{date} · {c}") }.into());
        let first = now.date_naive().with_day(1).unwrap_or(now.date_naive());
        let next = if first.month() == 12 {
            NaiveDate::from_ymd_opt(first.year() + 1, 1, 1)
        } else {
            NaiveDate::from_ymd_opt(first.year(), first.month() + 1, 1)
        };
        self.widgets.set_month(first.format("%B %Y").to_string().into());
        self.widgets.set_first_weekday(first.weekday().num_days_from_monday() as i32);
        self.widgets.set_days(next.map(|n| (n - first).num_days() as i32).unwrap_or(30));
        self.widgets.set_today(now.day() as i32);
        live_time(&self.widgets.global::<IconTime>(), &now);
        live_time(&self.dock.global::<IconTime>(), &now);
        if let Some((ui, _)) = &self.launcher {
            live_time(&ui.global::<IconTime>(), &now);
        }
        if self.battery_at.elapsed() > Duration::from_secs(60) {
            self.update_battery();
        }
    }

    fn open_launcher(&mut self) {
        if self.launcher.is_some() {
            return;
        }
        self.close_control();
        let ui = Launcher::new().unwrap();
        live_time(&ui.global::<IconTime>(), &chrono::Local::now());
        let model = Rc::new(VecModel::<LaunchResult>::default());
        ui.set_results(model.clone().into());
        let update = {
            let weak = ui.as_weak();
            move |q: &str| {
                let Some(ui) = weak.upgrade() else { return };
                let (rows, section) = live_results(q);
                ui.set_section(section.into());
                model.set_vec(rows);
                if ui.get_selected() as usize >= model.row_count() {
                    ui.set_selected(0);
                }
            }
        };
        update("");
        ui.on_edited(move |q| update(&q));
        let a = self.asks.clone();
        ui.on_run(move |_| a.borrow_mut().push(Ask::CloseLauncher));
        let a = self.asks.clone();
        ui.on_dismiss(move || a.borrow_mut().push(Ask::CloseLauncher));
        ui.show().unwrap();
        let (lw, lh, _, top) = LAUNCHER;
        let s = Surface::take(lw, lh, self.scale);
        s.win.dispatch_event(WindowEvent::WindowActiveChanged(true));
        let at = (((sw() - lw) / 2) as i32, (BAR_H + top) as i32);
        self.launcher = Some((ui, Layer::new(s, at)));
        self.changed = true;
    }

    fn close_launcher(&mut self) {
        if let Some((ui, _)) = self.launcher.take() {
            ui.hide().ok();
            if self.over == Some(Hit::Launcher) {
                self.over = None;
            }
            self.changed = true;
        }
    }

    fn toggle_control(&mut self) {
        if self.control.is_some() {
            self.close_control();
            return;
        }
        self.close_launcher();
        let ui = ControlCentre::new().unwrap();
        ui.set_network_kind("wifi".into());
        ui.set_network_title("Wi-Fi".into());
        ui.set_network_detail("Dawn Home · 5 GHz".into());
        ui.set_network_on(true);
        ui.set_bluetooth_detail("Off".into());
        ui.set_has_sound(true);
        ui.set_volume(0.62);
        ui.set_host("kalpa".into());
        ui.set_uptime("up 2 h 14 min".into());
        {
            let weak = ui.as_weak();
            ui.on_arm(move |what| {
                let Some(ui) = weak.upgrade() else { return };
                ui.set_armed(what.clone());
                ui.set_note(if what == "reboot" { "Click Restart again to restart." } else { "Click Shut down again to shut down." }.into());
                let weak = weak.clone();
                slint::Timer::single_shot(Duration::from_secs(4), move || {
                    if let Some(ui) = weak.upgrade() {
                        ui.set_armed("".into());
                        ui.set_note("".into());
                    }
                });
            });
            let weak = ui.as_weak();
            ui.on_power(move |_| {
                if let Some(ui) = weak.upgrade() {
                    ui.set_armed("".into());
                    ui.set_note("This is the preview: nothing restarts.".into());
                }
            });
            let a = self.asks.clone();
            ui.on_dismiss(move || a.borrow_mut().push(Ask::CloseControl));
            let a = self.asks.clone();
            ui.on_settings(move |_| a.borrow_mut().push(Ask::CloseControl));
        }
        ui.show().unwrap();
        let m = ui.global::<ControlMetrics>();
        let (w, h, margin) = (m.get_width() as u32, m.get_height() as u32, m.get_margin() as i32);
        let s = Surface::take(w, h, self.scale);
        let at = ((sw() - w) as i32, (BAR_H + 6) as i32);
        // Its glass has the widgets under it, as they are now.
        let mut under = self.backdrop.clone();
        let l = &self.l_widgets;
        let sc = |v: i32| (v as f32 * self.scale) as i32;
        under.over(&l.buf, l.s.pw(), l.s.ph(), sc(l.at.0), sc(l.at.1));
        let ph = ui.get_panel_height().ceil() as i32;
        let patch = Patch::new(&under, sc(at.0 + margin), sc(at.1), sc(w as i32 - 2 * margin), sc(ph), 22.0, self.scale);
        self.control = Some((ui, Layer::new(s, at), patch));
        self.changed = true;
    }

    fn close_control(&mut self) {
        if let Some((ui, ..)) = self.control.take() {
            ui.hide().ok();
            if self.over == Some(Hit::Control) {
                self.over = None;
            }
            self.changed = true;
        }
    }

    fn do_asks(&mut self) {
        loop {
            let asks: Vec<Ask> = std::mem::take(&mut *self.asks.borrow_mut());
            if asks.is_empty() {
                break;
            }
            for a in asks {
                match a {
                    Ask::Launcher => self.open_launcher(),
                    Ask::CloseLauncher => self.close_launcher(),
                    Ask::Control => self.toggle_control(),
                    Ask::CloseControl => self.close_control(),
                }
            }
        }
    }

    fn layer(&self, t: Hit) -> Option<&Layer> {
        match t {
            Hit::Bar => Some(&self.l_bar),
            Hit::Widgets => Some(&self.l_widgets),
            Hit::Dock => Some(&self.l_dock),
            Hit::Launcher => self.launcher.as_ref().map(|(_, l)| l),
            Hit::Control => self.control.as_ref().map(|(_, l, _)| l),
        }
    }

    /// The surface under a point, by each one's input region.
    fn target_at(&self, (x, y): (f32, f32)) -> Option<Hit> {
        let inside = |r: (i32, i32, i32, i32)| x >= r.0 as f32 && y >= r.1 as f32 && x < (r.0 + r.2) as f32 && y < (r.1 + r.3) as f32;
        if let Some((_, l)) = &self.launcher {
            let (lw, lh, m, _) = LAUNCHER;
            if inside((l.at.0 + m, l.at.1, lw as i32 - 2 * m, lh as i32 - m)) {
                return Some(Hit::Launcher);
            }
        }
        if let Some((ui, l, _)) = &self.control {
            let m = ui.global::<ControlMetrics>().get_margin() as i32;
            if inside((l.at.0 + m, l.at.1, l.s.w as i32 - 2 * m, ui.get_panel_height().ceil() as i32)) {
                return Some(Hit::Control);
            }
        }
        let d = &self.dock;
        let r = |v: f32| v.round() as i32;
        let at = self.l_dock.at;
        if inside((at.0 + r(d.get_input_x()), at.1 + r(d.get_input_y()), r(d.get_input_w()), r(d.get_input_h()))) {
            return Some(Hit::Dock);
        }
        if y < BAR_H as f32 {
            return Some(Hit::Bar);
        }
        let l = &self.l_widgets;
        if inside((l.at.0, l.at.1, l.s.w as i32, l.s.h as i32)) {
            return Some(Hit::Widgets);
        }
        None
    }

    fn pointer_moved(&mut self, p: (f32, f32)) {
        self.pointer = p;
        let t = self.target_at(p);
        if t != self.over {
            if let Some(l) = self.over.and_then(|o| self.layer(o)) {
                l.send(WindowEvent::PointerExited);
            }
            self.over = t;
        }
        if let Some(l) = t.and_then(|t| self.layer(t)) {
            l.send(WindowEvent::PointerMoved { position: l.local(p) });
        }
    }

    fn pointer_left(&mut self) {
        if let Some(l) = self.over.and_then(|o| self.layer(o)) {
            l.send(WindowEvent::PointerExited);
        }
        self.over = None;
    }

    fn button(&mut self, pressed: bool) {
        let t = self.target_at(self.pointer);
        if pressed {
            // A click outside the Kalpa Bar or the control centre closes it.
            // The menu bar keeps its click, so its button can close its pop-up.
            if self.launcher.is_some() && t != Some(Hit::Launcher) {
                self.close_launcher();
                return;
            }
            if self.control.is_some() && t != Some(Hit::Control) && t != Some(Hit::Bar) {
                self.close_control();
                return;
            }
        }
        if let Some(l) = self.over.and_then(|o| self.layer(o)) {
            let position = l.local(self.pointer);
            l.send(if pressed {
                WindowEvent::PointerPressed { position, button: PointerEventButton::Left }
            } else {
                WindowEvent::PointerReleased { position, button: PointerEventButton::Left }
            });
        }
        self.do_asks();
    }

    fn scroll(&mut self, dx: f32, dy: f32) {
        if let Some(l) = self.over.and_then(|o| self.layer(o)) {
            l.send(WindowEvent::PointerScrolled { position: l.local(self.pointer), delta_x: dx, delta_y: dy });
        }
    }

    fn key(&mut self, e: &winit::event::KeyEvent) {
        let pressed = e.state == ElementState::Pressed;
        // Option+Space opens and closes the Kalpa Bar, as in the VM.
        if pressed && self.alt && e.physical_key == PhysicalKey::Code(KeyCode::Space) {
            if self.launcher.is_some() {
                self.close_launcher();
            } else {
                self.open_launcher();
            }
            return;
        }
        if self.launcher.is_none() && self.control.is_some() && pressed && e.logical_key == WKey::Named(NamedKey::Escape) {
            self.close_control();
            return;
        }
        let Some(text) = slint_key(e) else { return };
        if let Some((_, l)) = &self.launcher {
            l.send(if pressed { WindowEvent::KeyPressed { text } } else { WindowEvent::KeyReleased { text } });
        }
        self.do_asks();
    }

    /// Lets time run up to now; true if anything needs drawing.
    fn tick(&mut self) -> bool {
        slint::platform::update_timers_and_animations();
        self.do_asks();
        self.tick_clock();
        let mut drew = std::mem::take(&mut self.changed);
        drew |= self.l_widgets.draw();
        drew |= self.l_bar.draw();
        drew |= self.l_dock.draw();
        if let Some((_, l)) = &mut self.launcher {
            drew |= l.draw();
        }
        if let Some((_, l, _)) = &mut self.control {
            drew |= l.draw();
        }
        drew
    }

    /// The screen, in the window's pixels (0RGB).
    fn compose(&self, frame: &mut [u32], fw: i32, fh: i32) {
        let bw = self.backdrop.w as i32;
        if bw == fw && self.base.len() == frame.len() {
            frame.copy_from_slice(&self.base);
        } else {
            frame.fill(0);
            for y in 0..fh.min(self.backdrop.h as i32) {
                let n = fw.min(bw) as usize;
                frame[(y * fw) as usize..(y * fw) as usize + n].copy_from_slice(&self.base[(y * bw) as usize..(y * bw) as usize + n]);
            }
        }
        blend(frame, fw, fh, &self.l_widgets, self.scale);
        blend(frame, fw, fh, &self.l_bar, self.scale);
        blend(frame, fw, fh, &self.l_dock, self.scale);
        if let Some((_, l, patch)) = &self.control {
            patch.apply(frame, fw, fh);
            blend(frame, fw, fh, l, self.scale);
        }
        if let Some((_, l)) = &self.launcher {
            self.launcher_patch.apply(frame, fw, fh);
            blend(frame, fw, fh, l, self.scale);
        }
    }
}

/// A winit key as Slint's key text.
fn slint_key(e: &winit::event::KeyEvent) -> Option<SharedString> {
    use slint::platform::Key as K;
    let k: K = match &e.logical_key {
        WKey::Named(n) => match n {
            NamedKey::ArrowUp => K::UpArrow,
            NamedKey::ArrowDown => K::DownArrow,
            NamedKey::ArrowLeft => K::LeftArrow,
            NamedKey::ArrowRight => K::RightArrow,
            NamedKey::Enter => K::Return,
            NamedKey::Escape => K::Escape,
            NamedKey::Backspace => K::Backspace,
            NamedKey::Delete => K::Delete,
            NamedKey::Tab => K::Tab,
            NamedKey::Home => K::Home,
            NamedKey::End => K::End,
            NamedKey::Shift => K::Shift,
            NamedKey::Control => K::Control,
            NamedKey::Alt => K::Alt,
            NamedKey::Super => K::Meta,
            NamedKey::Space => return Some(" ".into()),
            _ => return None,
        },
        WKey::Character(s) => return Some(s.as_str().into()),
        _ => return None,
    };
    Some(k.into())
}

struct LiveApp {
    win: Option<Rc<WWindow>>,
    surf: Option<softbuffer::Surface<Rc<WWindow>, Rc<WWindow>>>,
    live: Option<Live>,
    start: Instant,
    t0: Duration,
    /// LIVE_SELFTEST: steps already taken of a scripted tour.
    step: usize,
}

impl LiveApp {
    /// Slint's clock follows the real one, and never goes back: building the
    /// desktop lets it run ahead a little, to settle the first frame.
    fn set_clock(&self) {
        let t = self.t0 + self.start.elapsed();
        NOW.with(|n| {
            if t > n.get() {
                n.set(t)
            }
        });
    }
}

impl ApplicationHandler for LiveApp {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.win.is_some() {
            return;
        }
        // As big as Kalpa's 1680x1050 scenes, or what fits the screen.
        let (mw, mh) = el
            .primary_monitor()
            .map(|m| {
                let s = m.scale_factor();
                (m.size().width as f64 / s, m.size().height as f64 / s)
            })
            .unwrap_or((1680.0, 1050.0));
        let (w, h) = ((mw - 80.0).clamp(1100.0, 1680.0) as u32, (mh - 130.0).clamp(700.0, 1050.0) as u32);
        SCREEN.with(|s| s.set((w, h)));
        let attrs = WWindow::default_attributes()
            .with_title("Kalpa shell, live preview")
            .with_inner_size(LogicalSize::new(w, h))
            .with_resizable(false);
        let win = Rc::new(el.create_window(attrs).expect("window"));
        let ctx = softbuffer::Context::new(win.clone()).expect("softbuffer");
        self.surf = Some(softbuffer::Surface::new(&ctx, win.clone()).expect("softbuffer surface"));
        self.set_clock();
        self.live = Some(Live::new(win.scale_factor() as f32));
        win.request_redraw();
        self.win = Some(win);
    }

    fn window_event(&mut self, el: &ActiveEventLoop, _: WindowId, event: winit::event::WindowEvent) {
        use winit::event::WindowEvent as E;
        let (Some(win), Some(live)) = (self.win.clone(), self.live.as_mut()) else { return };
        let scale = live.scale;
        match event {
            E::CloseRequested => el.exit(),
            E::ScaleFactorChanged { scale_factor, .. } => {
                // Moved to a screen of another density: start again at it.
                self.live = None;
                self.live = Some(Live::new(scale_factor as f32));
                win.request_redraw();
            }
            E::CursorMoved { position, .. } => live.pointer_moved((position.x as f32 / scale, position.y as f32 / scale)),
            E::CursorLeft { .. } => live.pointer_left(),
            E::MouseInput { state, button: MouseButton::Left, .. } => live.button(state == ElementState::Pressed),
            E::MouseWheel { delta, .. } => {
                let (dx, dy) = match delta {
                    MouseScrollDelta::LineDelta(x, y) => (x * 20.0, y * 20.0),
                    MouseScrollDelta::PixelDelta(p) => (p.x as f32 / scale, p.y as f32 / scale),
                };
                live.scroll(dx, dy);
            }
            E::ModifiersChanged(m) => live.alt = m.state().alt_key(),
            E::KeyboardInput { event, .. } => live.key(&event),
            E::RedrawRequested => {
                let size = win.inner_size();
                let (Some(w), Some(h)) = (NonZeroU32::new(size.width), NonZeroU32::new(size.height)) else { return };
                let Some(surf) = self.surf.as_mut() else { return };
                surf.resize(w, h).expect("resize");
                let mut buf = surf.buffer_mut().expect("buffer");
                live.compose(&mut buf, size.width as i32, size.height as i32);
                buf.present().expect("present");
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        self.set_clock();
        if std::env::var_os("LIVE_SELFTEST").is_some() {
            self.selftest(el);
        }
        if let (Some(win), Some(live)) = (&self.win, self.live.as_mut()) {
            if live.tick() {
                win.request_redraw();
            }
        }
        el.set_control_flow(ControlFlow::WaitUntil(Instant::now() + Duration::from_millis(8)));
    }
}

impl LiveApp {
    /// A scripted tour of the interactive parts, one step a second or so,
    /// printing what it did, for checking the live window without a person.
    fn selftest(&mut self, el: &ActiveEventLoop) {
        let Some(live) = self.live.as_mut() else { return };
        let t = self.start.elapsed().as_secs_f32();
        let at = live.l_dock.at;
        let tile = {
            let dock = live.dock.clone_strong();
            move |i: i32| {
                let (x, y) = tile_at(&dock, i);
                (at.0 as f32 + x, at.1 as f32 + y)
            }
        };
        let steps: &[f32] = &[2.0, 3.0, 5.0, 6.0, 8.0, 9.0, 9.2, 11.0, 13.0];
        if self.step >= steps.len() || t < steps[self.step] {
            return;
        }
        let key = |live: &mut Live, s: &str| {
            if let Some((_, l)) = &live.launcher {
                l.send(WindowEvent::KeyPressed { text: s.into() });
                l.send(WindowEvent::KeyReleased { text: s.into() });
            }
            live.do_asks();
        };
        match self.step {
            0 => live.open_launcher(),
            1 => "12*3.5+0.5".chars().for_each(|c| key(live, &c.to_string())),
            2 => {
                for _ in 0..10 {
                    key(live, &SharedString::from(slint::platform::Key::Backspace));
                }
                "se".chars().for_each(|c| key(live, &c.to_string()));
            }
            3 => key(live, &SharedString::from(slint::platform::Key::Escape)),
            4 => live.toggle_control(),
            5 => {
                live.pointer_moved((5.0, 400.0));
                live.button(true);
                live.button(false);
                live.pointer_moved(tile(2));
            }
            6 => {
                live.button(true);
                live.button(false);
            }
            7 => live.pointer_moved(tile(8)),
            _ => el.exit(),
        }
        eprintln!("selftest step {} at {t:.1}s: launcher={} control={} over={:?}", self.step, live.launcher.is_some(), live.control.is_some(), live.over);
        self.step += 1;
    }
}

fn run_live() {
    let el = EventLoop::new().expect("event loop");
    let mut app = LiveApp { win: None, surf: None, live: None, start: Instant::now(), t0: NOW.with(|n| n.get()), step: 0 };
    el.run_app(&mut app).expect("run");
}
