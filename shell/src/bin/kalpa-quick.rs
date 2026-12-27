//! kalpa-quick: the Quick Access overlay (ADR-0040): the power limit, the
//! frame limit, brightness, the performance overlay, and the built-in
//! controls' buttons and gyro (ADR-0044), over a running game.
//! The handheld's quick-access button opens and closes it (kalpa-compositor).
//! `--hud` is the performance overlay itself.
//!
//! kalpa-hw's command line does the asking and the setting; without that
//! daemon the frame limit and the performance overlay are still here.

use kalpa_shell::{
    controls::{self, Controls},
    gamectl::{self, Status},
    pad::{self, Nav},
    platform::{App, LayerSpec},
    popup, PerformanceHud, QuickAccess, QuickRow,
};
use serde::Deserialize;
use slint::{ComponentHandle, ModelRc, VecModel};
use smithay_client_toolkit::{
    reexports::calloop::channel::{channel, Event as Got, Sender},
    shell::wlr_layer::{Anchor, KeyboardInteractivity, Layer},
};
use std::{
    cell::RefCell,
    collections::{BTreeMap, HashMap},
    io::{BufRead, BufReader},
    process::{Command, Stdio},
    rc::Rc,
    sync::mpsc,
    time::{Duration, Instant},
};

const HW: &str = "kalpa-hw";
const PAD: &str = "kalpa-pad";
const RATES: [u32; 9] = [30, 40, 45, 60, 72, 90, 120, 144, 165];
/// Lines a game may be asked to draw
const HEIGHTS: [u32; 7] = [480, 540, 720, 800, 900, 1080, 1200];
const FILTERS: [(&str, &str); 3] = [("smooth", "Smooth"), ("sharp", "Sharp (FSR)"), ("pixel", "Whole pixels")];
/// A setting just changed shows what the player chose, not what was read before it.
const SETTLING: Duration = Duration::from_millis(1500);

/// `kalpa-hw watch`'s line
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
struct Hardware {
    tdp: Option<u32>,
    tdp_range: Option<(u32, u32)>,
    brightness: Option<u8>,
    own_profile: bool,
    on_ac: bool,
    battery_percent: Option<i64>,
    battery_minutes: Option<i64>,
    apu_watts: Option<f64>,
    apu_celsius: Option<f64>,
    fan_rpm: Option<i64>,
}

enum Event {
    Pad(Nav),
    Hardware(Hardware),
    Controls(controls::Pad),
    /// kalpa-pad has gone.
    NoControls,
    Status(Status),
    Trouble(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Row {
    Tdp,
    Fps,
    Refresh,
    Height,
    Filter,
    Hdr,
    Brightness,
    Hud,
    Own,
    /// Opens the pages of controls.rs
    Controls,
}

/// What is set, and what may be.
#[derive(Default)]
struct Settings {
    hw: Option<Hardware>,
    now: Status,
    /// There are built-in controls to set up.
    controls: bool,
    touched: HashMap<Row, Instant>,
}

/// The limits below the screen's own rate, then none.
fn rates(hz: u32) -> Vec<u32> {
    RATES.into_iter().filter(|r| hz == 0 || *r < hz).chain([0]).collect()
}

/// One step from `now` in a list that ends in 0. A value set elsewhere may
/// be none of the list's: go from the nearest above.
fn next(all: &[u32], now: u32, by: i32) -> u32 {
    let at = match now {
        0 => all.len() - 1,
        n => all.iter().position(|v| *v == 0 || *v >= n).unwrap_or(0),
    };
    all[(at as i32 + by).clamp(0, all.len() as i32 - 1) as usize]
}

fn round(v: f32, lo: u32, hi: u32) -> u32 {
    lo + (v.clamp(0.0, 1.0) * (hi - lo) as f32).round() as u32
}

impl Settings {
    /// The screen's fastest rate, whichever it is at now
    fn hz(&self) -> u32 {
        self.now.rates.iter().copied().max().unwrap_or(self.now.hz)
    }

    /// Smaller than the screen, then the screen's own
    fn heights(&self) -> Vec<u32> {
        HEIGHTS.into_iter().filter(|h| self.now.game_mode && *h < self.now.lines).chain([0]).collect()
    }

    fn rows(&self) -> Vec<Row> {
        let hw = self.hw.as_ref();
        [
            (Row::Tdp, hw.is_some_and(|h| h.tdp.is_some() && h.tdp_range.is_some_and(|(a, b)| a < b))),
            (Row::Fps, true),
            (Row::Refresh, self.now.rates.len() > 1),
            (Row::Height, self.heights().len() > 1),
            (Row::Filter, self.now.game_mode && !self.now.filter.is_empty()),
            (Row::Hdr, self.now.game_mode && matches!(self.now.hdr.as_str(), "off" | "ready" | "on")),
            (Row::Brightness, hw.is_some_and(|h| h.brightness.is_some())),
            (Row::Hud, true),
            (Row::Own, hw.is_some() && !self.now.game.is_empty()),
            (Row::Controls, self.controls),
        ]
        .into_iter()
        .filter_map(|(r, is)| is.then_some(r))
        .collect()
    }

    fn show(&self, row: Row) -> QuickRow {
        let hw = self.hw.clone().unwrap_or_default();
        let (label, value, kind, at, on) = match row {
            Row::Tdp => {
                let (lo, hi) = hw.tdp_range.unwrap_or((0, 1));
                let w = hw.tdp.unwrap_or(lo);
                ("Power limit", format!("{w} W"), "slider", (w.clamp(lo, hi) - lo) as f32 / (hi - lo).max(1) as f32, false)
            }
            Row::Brightness => {
                let b = hw.brightness.unwrap_or(0);
                ("Brightness", format!("{b}%"), "slider", b as f32 / 100.0, false)
            }
            Row::Fps => {
                let v = if self.now.fps == 0 { "None".into() } else { format!("{} fps", self.now.fps) };
                ("Frame limit", v, "choice", 0.0, false)
            }
            Row::Refresh => {
                let v = if self.now.refresh == 0 { format!("Automatic, {} Hz", self.now.hz) } else { format!("{} Hz", self.now.refresh) };
                ("Refresh rate", v, "choice", 0.0, false)
            }
            Row::Height => {
                let v = if self.now.height == 0 { "Screen's".into() } else { format!("{}p", self.now.height) };
                ("Game resolution", v, "choice", 0.0, false)
            }
            Row::Filter => ("Upscaling", FILTERS[self.filter()].1.into(), "choice", 0.0, false),
            Row::Hdr => ("HDR", String::new(), "switch", 0.0, self.hdr()),
            Row::Hud => {
                let v = ["Off", "Frame rate", "Everything"][self.now.hud.min(2) as usize];
                ("Performance overlay", v.into(), "choice", 0.0, false)
            }
            Row::Own => ("Power and picture per game", String::new(), "switch", 0.0, hw.own_profile),
            Row::Controls => ("Buttons and gyro", String::new(), "page", 0.0, false),
        };
        QuickRow { label: label.into(), value: value.into(), kind: kind.into(), at, on }
    }

    /// One step of the D-pad. The setting to pass on, if it changed.
    fn step(&mut self, row: Row, by: i32) -> Option<String> {
        let hw = self.hw.clone().unwrap_or_default();
        let to = match row {
            Row::Tdp => hw.tdp?.saturating_add_signed(by),
            // To the next multiple of 5: 63 goes to 65.
            Row::Brightness => {
                let b = hw.brightness? as i32;
                (if by > 0 { (b / 5 + 1) * 5 } else { (b - 1).div_euclid(5) * 5 }).max(1) as u32
            }
            Row::Fps => {
                next(&rates(self.hz()), self.now.fps, by)
            }
            // Automatic comes before the rates themselves.
            Row::Refresh => {
                let mut all = vec![0];
                all.extend(&self.now.rates);
                let at = all.iter().position(|r| *r == self.now.refresh).unwrap_or(0) as i32;
                all[(at + by).clamp(0, all.len() as i32 - 1) as usize]
            }
            Row::Height => next(&self.heights(), self.now.height, by),
            Row::Filter => (self.filter() as i32 + by).clamp(0, 2) as u32,
            Row::Hud => (self.now.hud as i32 + by).clamp(0, 2) as u32,
            Row::Hdr => !self.hdr() as u32,
            Row::Own => !hw.own_profile as u32,
            Row::Controls => return None,
        };
        self.set(row, to)
    }

    /// The slider, dragged to `at`.
    fn slide(&mut self, row: Row, at: f32) -> Option<String> {
        match row {
            Row::Tdp => {
                let (lo, hi) = self.hw.as_ref()?.tdp_range?;
                self.set(row, round(at, lo, hi))
            }
            Row::Brightness => self.set(row, round(at, 1, 100)),
            _ => None,
        }
    }

    fn set(&mut self, row: Row, to: u32) -> Option<String> {
        let changed;
        match row {
            Row::Tdp => {
                let h = self.hw.as_mut()?;
                let (lo, hi) = h.tdp_range?;
                let to = to.clamp(lo, hi);
                changed = h.tdp.replace(to) != Some(to);
            }
            Row::Brightness => {
                let h = self.hw.as_mut()?;
                let to = to.clamp(1, 100) as u8;
                changed = h.brightness.replace(to) != Some(to);
            }
            Row::Fps => changed = std::mem::replace(&mut self.now.fps, to) != to,
            Row::Refresh => changed = std::mem::replace(&mut self.now.refresh, to) != to,
            Row::Height => changed = std::mem::replace(&mut self.now.height, to) != to,
            Row::Filter => {
                let to = FILTERS[to as usize].0;
                changed = std::mem::replace(&mut self.now.filter, to.into()) != to;
            }
            Row::Hdr => {
                changed = self.hdr() != (to == 1);
                self.now.hdr = if to == 1 { "ready" } else { "off" }.into();
            }
            Row::Hud => changed = std::mem::replace(&mut self.now.hud, to as u8) != to as u8,
            Row::Own => {
                let h = self.hw.as_mut()?;
                changed = std::mem::replace(&mut h.own_profile, to == 1) != (to == 1);
            }
            Row::Controls => return None,
        }
        self.touched.insert(row, Instant::now());
        changed.then(|| self.value(row))
    }

    fn value(&self, row: Row) -> String {
        let hw = self.hw.clone().unwrap_or_default();
        match row {
            Row::Tdp => hw.tdp.unwrap_or(0).to_string(),
            Row::Brightness => hw.brightness.unwrap_or(1).to_string(),
            Row::Fps => self.now.fps.to_string(),
            Row::Refresh => self.now.refresh.to_string(),
            Row::Height => self.now.height.to_string(),
            Row::Filter => self.now.filter.clone(),
            Row::Hdr => if self.hdr() { "on" } else { "off" }.into(),
            Row::Hud => self.now.hud.to_string(),
            Row::Own => if hw.own_profile { "on" } else { "off" }.into(),
            Row::Controls => String::new(),
        }
    }

    fn filter(&self) -> usize {
        FILTERS.iter().position(|f| f.0 == self.now.filter).unwrap_or(0)
    }

    fn hdr(&self) -> bool {
        self.now.hdr != "off"
    }

    fn settling(&self, row: Row) -> bool {
        self.touched.get(&row).is_some_and(|t| t.elapsed() < SETTLING)
    }

    fn read_hardware(&mut self, mut new: Hardware) {
        if let Some(old) = &self.hw {
            if self.settling(Row::Tdp) {
                new.tdp = old.tdp;
            }
            if self.settling(Row::Brightness) {
                new.brightness = old.brightness;
            }
            if self.settling(Row::Own) {
                new.own_profile = old.own_profile;
            }
        }
        self.hw = Some(new);
    }

    fn read_status(&mut self, mut new: Status) {
        // Dropping the game's own settings brings back the usual limit.
        if self.settling(Row::Fps) {
            new.fps = self.now.fps;
        }
        if self.settling(Row::Refresh) {
            new.refresh = self.now.refresh;
        }
        if self.settling(Row::Height) {
            new.height = self.now.height;
        }
        if self.settling(Row::Filter) {
            new.filter = std::mem::take(&mut self.now.filter);
        }
        if self.settling(Row::Hdr) {
            new.hdr = std::mem::take(&mut self.now.hdr);
        }
        if self.settling(Row::Hud) {
            new.hud = self.now.hud;
        }
        self.now = new;
    }
}

/// "81%, 1 h 40 min left"
fn battery(h: &Hardware) -> String {
    let Some(p) = h.battery_percent else { return String::new() };
    match h.battery_minutes {
        _ if h.on_ac => format!("{p}%, plugged in"),
        Some(m) if m >= 60 => format!("{p}%, {} h {} min left", m / 60, m % 60),
        Some(m) => format!("{p}%, {m} min left"),
        None => format!("{p}%"),
    }
}

fn readings(h: &Hardware) -> String {
    let mut v = Vec::new();
    v.extend(h.apu_watts.map(|w| format!("{w:.1} W")));
    v.extend(h.apu_celsius.map(|c| format!("{c:.0} °C")));
    v.extend(h.fan_rpm.map(|r| format!("{r} rpm")));
    v.join("   ")
}

/// Pass on what kalpa-hw says each second, for as long as it runs.
fn watch_hardware(tell: Sender<Event>) {
    std::thread::spawn(move || {
        let child = Command::new(HW).arg("watch").stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn();
        let Ok(mut child) = child else { return };
        let lines = BufReader::new(child.stdout.take().expect("piped")).lines();
        for line in lines.map_while(Result::ok) {
            let Ok(h) = serde_json::from_str(&line) else { continue };
            if tell.send(Event::Hardware(h)).is_err() {
                break;
            }
        }
        let _ = child.kill();
        let _ = child.wait();
    });
}

/// Likewise what kalpa-pad says. It gives every button its usual job for as
/// long as we hold its stdin, so that the player can find their way in here.
fn watch_controls(tell: Sender<Event>) {
    std::thread::spawn(move || {
        let child = Command::new(PAD).arg("watch").stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn();
        let Ok(mut child) = child else { return };
        let _held = child.stdin.take();
        let lines = BufReader::new(child.stdout.take().expect("piped")).lines();
        for line in lines.map_while(Result::ok) {
            let Ok(p) = serde_json::from_str(&line) else { continue };
            if tell.send(Event::Controls(p)).is_err() {
                return;
            }
        }
        let _ = tell.send(Event::NoControls);
        let _ = child.wait();
    });
}

/// `kalpa-pad set`, one after the other, and of the same thing only the last.
fn pad_setter(tell: Sender<Event>) -> mpsc::Sender<controls::Command> {
    let (to, from) = mpsc::channel::<controls::Command>();
    std::thread::spawn(move || {
        while let Ok(first) = from.recv() {
            let mut all: Vec<controls::Command> = Vec::new();
            for c in std::iter::once(first).chain(from.try_iter()) {
                all.retain(|o| o[..o.len() - 1] != c[..c.len() - 1]);
                all.push(c);
            }
            for c in all {
                let _ = tell.send(Event::Trouble(run(PAD, &c)));
            }
        }
    });
    to
}

/// `PROGRAM set ARGS`: what went wrong, if anything
fn run(program: &str, args: &[impl AsRef<std::ffi::OsStr>]) -> String {
    match Command::new(program).arg("set").args(args).stdin(Stdio::null()).output() {
        Ok(o) if o.status.success() => String::new(),
        Ok(o) => String::from_utf8_lossy(&o.stderr).trim().trim_start_matches(&format!("{program}: ")).to_string(),
        Err(e) => e.to_string(),
    }
}

fn watch_status(tell: Sender<Event>) {
    std::thread::spawn(move || loop {
        // A busy compositor may miss one: that says nothing about the game.
        // If it has gone, so has our connection to it, and we end.
        if gamectl::status().is_some_and(|s| tell.send(Event::Status(s)).is_err()) {
            return;
        }
        std::thread::sleep(Duration::from_secs(1));
    });
}

/// Set things one after the other. While one is being set a slider may have
/// moved ten times: only where it ended counts.
fn setter(tell: Sender<Event>) -> mpsc::Sender<(Row, String, bool)> {
    let (to, from) = mpsc::channel::<(Row, String, bool)>();
    std::thread::spawn(move || {
        while let Ok(first) = from.recv() {
            let mut last: BTreeMap<u8, (Row, String, bool)> = BTreeMap::new();
            for s in std::iter::once(first).chain(from.try_iter()) {
                last.insert(s.0 as u8, s);
            }
            for (row, value, hw) in last.into_values() {
                let what = match row {
                    Row::Hud => {
                        gamectl::send(&format!("hud {value}"));
                        continue;
                    }
                    // At once, and to the compositor even where there is no kalpa-hw.
                    Row::Fps | Row::Refresh | Row::Height | Row::Filter | Row::Hdr => {
                        let what = match row {
                            Row::Fps => "fps",
                            Row::Refresh => "refresh",
                            Row::Height => "height",
                            Row::Hdr => "hdr",
                            _ => "filter",
                        };
                        gamectl::send(&format!("{what} {value}"));
                        what
                    }
                    Row::Tdp => "tdp",
                    Row::Brightness => "brightness",
                    Row::Own => "own-profile",
                    Row::Controls => continue,
                };
                if !hw {
                    continue;
                }
                let _ = tell.send(Event::Trouble(run(HW, &[what, &value])));
            }
        }
    });
    to
}

struct Overlay {
    ui: QuickAccess,
    s: Settings,
    at: Row,
    /// The player has moved: until then the first row is selected, and
    /// kalpa-hw's come a moment after the others.
    moved: bool,
    set: mpsc::Sender<(Row, String, bool)>,
    controls: Controls,
    set_controls: mpsc::Sender<controls::Command>,
    rows: Rc<VecModel<QuickRow>>,
}

impl Overlay {
    fn draw(&mut self) {
        self.s.controls = self.controls.there();
        let rows = self.s.rows();
        if !self.moved || !rows.contains(&self.at) {
            self.at = rows[0];
        }
        let page = self.controls.is_open();
        let shown: Vec<QuickRow> = if page { self.controls.show() } else { rows.iter().map(|r| self.s.show(*r)).collect() };
        let selected = if page { self.controls.selected() } else { rows.iter().position(|r| *r == self.at).unwrap_or(0) };
        let height = |r: &QuickRow| if r.kind == "slider" { 72.0 } else { 46.0 };
        self.ui.set_selected_top(shown[..selected].iter().map(|r| height(r) + 5.0).sum());
        self.ui.set_selected_height(shown.get(selected).map_or(0.0, height));
        // Row by row, so that a slider being dragged stays the same one.
        if shown.len() == slint::Model::row_count(&*self.rows) {
            for (i, r) in shown.into_iter().enumerate() {
                if slint::Model::row_data(&*self.rows, i).as_ref() != Some(&r) {
                    slint::Model::set_row_data(&*self.rows, i, r);
                }
            }
        } else {
            self.rows.set_vec(shown);
        }
        self.ui.set_selected(selected as i32);
        self.ui.set_page(page);
        let title = &self.s.now.title;
        self.ui.set_heading(match title.as_str() {
            _ if page => self.controls.heading().into(),
            "" => "Quick Access".into(),
            t => t.into(),
        });
        self.ui.set_clock(chrono::Local::now().format("%H:%M").to_string().into());
        let hw = self.s.hw.clone().unwrap_or_default();
        self.ui.set_battery(battery(&hw).into());
        self.ui.set_battery_low(!hw.on_ac && hw.battery_percent.is_some_and(|p| p <= 15));
        let mut now = readings(&hw);
        if !self.s.now.game.is_empty() {
            now = format!("{:.0} fps   {now}", self.s.now.rate);
        }
        self.ui.set_readings(now.trim().into());
    }

    fn change(&mut self, row: Row, f: impl FnOnce(&mut Settings) -> Option<String>) {
        self.at = row;
        self.moved = true;
        if let Some(value) = f(&mut self.s) {
            let _ = self.set.send((row, value, self.s.hw.is_some()));
        }
        self.draw();
    }

    fn tell_pad(&mut self, all: Vec<controls::Command>) {
        for c in all {
            let _ = self.set_controls.send(c);
        }
        self.draw();
    }

    /// A finger on a row: `by` is -1 on a choice's left half.
    fn press(&mut self, i: usize, by: i32) {
        if self.controls.is_open() {
            let all = self.controls.press(i, by);
            return self.tell_pad(all);
        }
        match self.s.rows().get(i).copied() {
            Some(Row::Controls) => self.open_controls(),
            Some(row) => self.change(row, |s| s.step(row, by)),
            None => {}
        }
    }

    fn open_controls(&mut self) {
        self.at = Row::Controls;
        self.moved = true;
        self.controls.open();
        self.draw();
    }

    /// False: close it.
    fn nav(&mut self, n: Nav) -> bool {
        if self.controls.is_open() {
            let all = self.controls.nav(n);
            self.tell_pad(all);
            return true;
        }
        let rows = self.s.rows();
        let i = rows.iter().position(|r| *r == self.at).unwrap_or(0);
        let at = self.at;
        self.moved = true;
        match n {
            Nav::Back => return false,
            Nav::Up => self.at = rows[i.saturating_sub(1)],
            Nav::Down => self.at = rows[(i + 1).min(rows.len() - 1)],
            Nav::Left => self.change(at, |s| s.step(at, -1)),
            Nav::Right => self.change(at, |s| s.step(at, 1)),
            // A switch flips; a slider has nothing to press.
            Nav::Accept if matches!(at, Row::Hdr | Row::Own) => self.change(at, |s| s.step(at, 1)),
            Nav::Accept if at == Row::Controls => self.open_controls(),
            _ => {}
        }
        self.draw();
        true
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let r = match args.first().map(String::as_str) {
        Some("--version") => {
            println!("kalpa-quick {}", env!("CARGO_PKG_VERSION"));
            return;
        }
        // The compositor starts one when there is none.
        Some("--hud") => hud(),
        _ => {
            let Some(_guard) = popup::start("kalpa-quick") else { return };
            quick()
        }
    };
    if let Err(e) = r {
        eprintln!("kalpa-quick: {e}");
        std::process::exit(1);
    }
}

fn quick() -> Result<(), Box<dyn std::error::Error>> {
    let mut app = App::new()?;
    let quit = app.quit_flag();
    let ui = QuickAccess::new()?;
    app.add_slint_layer(LayerSpec {
        layer: Layer::Overlay,
        anchor: Anchor::TOP | Anchor::RIGHT | Anchor::BOTTOM,
        size: (420, 0),
        // Over everything, whatever keeps room at the edges.
        exclusive_zone: -1,
        margin: (0, 0, 0, 0),
        // The keys go here, not to the game.
        keyboard: KeyboardInteractivity::Exclusive,
        namespace: "kalpa-quick",
        input: None,
        glass: None,
    });
    let (tell, events) = channel();
    let rows = Rc::new(VecModel::default());
    ui.set_rows(ModelRc::from(rows.clone()));
    let it = Rc::new(RefCell::new(Overlay {
        ui: ui.clone_strong(),
        s: Settings { now: gamectl::status().unwrap_or_default(), ..Settings::default() },
        at: Row::Tdp,
        moved: false,
        set: setter(tell.clone()),
        controls: Controls::default(),
        set_controls: pad_setter(tell.clone()),
        rows,
    }));
    it.borrow_mut().draw();
    ui.show()?;

    watch_hardware(tell.clone());
    watch_controls(tell.clone());
    watch_status(tell.clone());
    pad::watch_alone(move |n| {
        let _ = tell.send(Event::Pad(n));
    });
    {
        let (it, quit) = (it.clone(), quit.clone());
        app.loop_handle()
            .insert_source(events, move |e, _, _| {
                let Got::Msg(e) = e else { return };
                let mut o = it.borrow_mut();
                match e {
                    Event::Pad(n) => {
                        if !o.nav(n) {
                            quit.set(true);
                        }
                    }
                    Event::Hardware(h) => o.s.read_hardware(h),
                    Event::Controls(p) => o.controls.read(p),
                    Event::NoControls => o.controls.lost(),
                    Event::Status(s) => o.s.read_status(s),
                    Event::Trouble(t) => o.ui.set_trouble(t.into()),
                }
                o.draw();
            })
            .map_err(|e| e.to_string())?;
    }
    {
        let it = it.clone();
        ui.on_nav(move |name| {
            let n = match name.as_str() {
                "up" => Nav::Up,
                "down" => Nav::Down,
                "left" => Nav::Left,
                "right" => Nav::Right,
                "accept" => Nav::Accept,
                _ => Nav::Back,
            };
            if !it.borrow_mut().nav(n) {
                quit.set(true);
            }
        });
    }
    {
        let it = it.clone();
        ui.on_moved(move |i, at| {
            let mut o = it.borrow_mut();
            if let Some(row) = o.s.rows().get(i as usize).copied() {
                o.change(row, |s| s.slide(row, at));
            }
        });
    }
    ui.on_step(move |i, by| {
        it.borrow_mut().press(i as usize, by);
    });
    app.run()
}

fn hud() -> Result<(), Box<dyn std::error::Error>> {
    let mut app = App::new()?;
    let quit = app.quit_flag();
    let ui = PerformanceHud::new()?;
    app.add_slint_layer(LayerSpec {
        layer: Layer::Overlay,
        anchor: Anchor::TOP | Anchor::LEFT,
        size: (520, 30),
        exclusive_zone: -1,
        margin: (8, 0, 0, 8),
        keyboard: KeyboardInteractivity::None,
        namespace: "kalpa-hud",
        // Clicks go through to the game.
        input: Some((0, 0, 0, 0)),
        glass: None,
    });
    ui.show()?;
    let (tell, events) = channel();
    watch_status(tell.clone());
    let mut watching = false;
    let mut hw = Hardware::default();
    app.loop_handle()
        .insert_source(events, move |e, _, _| match e {
            Got::Msg(Event::Status(s)) => {
                if !s.game_mode || s.hud == 0 {
                    quit.set(true);
                }
                // Reading the hardware costs a little: only for those who look at it.
                if s.hud == 2 && !watching {
                    watching = true;
                    watch_hardware(tell.clone());
                }
                ui.set_fps(if s.game.is_empty() { "–".into() } else { format!("{:.0} fps", s.rate).into() });
                let all = [readings(&hw), battery(&hw)].into_iter().filter(|t| s.hud == 2 && !t.is_empty()).collect::<Vec<_>>().join("   ");
                ui.set_rest(all.into());
            }
            Got::Msg(Event::Hardware(h)) => hw = h,
            _ => {}
        })
        .map_err(|e| e.to_string())?;
    app.run()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn deck() -> Settings {
        let line = r#"{"model":"steam-deck","capabilities":["tdp"],"tdp":12,"tdp_range":[3,15],"brightness":63,"fps":0,"game":"steam:620",
            "own_profile":false,"on_ac":false,"battery_percent":81,"battery_watts":18.5,"apu_watts":14.2,"apu_celsius":67.0,"fan_rpm":null,"battery_minutes":100}"#;
        let now = Status { game_mode: true, hz: 90, game: "steam:620".into(), ..Status::default() };
        Settings { hw: Some(serde_json::from_str(line).unwrap()), now, ..Settings::default() }
    }

    #[test]
    fn only_what_the_device_has() {
        assert_eq!(Settings::default().rows(), [Row::Fps, Row::Hud], "an ordinary PC");
        let mut ally = deck();
        ally.now = Status { rates: vec![60, 120], lines: 1080, filter: "smooth".into(), ..ally.now };
        assert_eq!(ally.rows(), [Row::Tdp, Row::Fps, Row::Refresh, Row::Height, Row::Filter, Row::Brightness, Row::Hud, Row::Own]);
        let mut s = deck();
        assert_eq!(s.rows(), [Row::Tdp, Row::Fps, Row::Brightness, Row::Hud, Row::Own]);
        s.controls = true;
        assert_eq!(s.rows().last(), Some(&Row::Controls));
        s.now.game.clear();
        assert!(!s.rows().contains(&Row::Own), "nothing to keep them for");
    }

    #[test]
    fn steps_and_their_ends() {
        let mut s = deck();
        assert_eq!(s.step(Row::Tdp, 1).as_deref(), Some("13"));
        for _ in 0..5 {
            s.step(Row::Tdp, 1);
        }
        assert_eq!((s.value(Row::Tdp).as_str(), s.step(Row::Tdp, 1)), ("15", None));
        assert_eq!(s.step(Row::Brightness, 1).as_deref(), Some("65"));
        assert_eq!(s.step(Row::Brightness, -1).as_deref(), Some("60"));
        s.set(Row::Brightness, 5);
        assert_eq!(s.step(Row::Brightness, -1).as_deref(), Some("1"), "never dark");
        assert_eq!(s.step(Row::Brightness, 1).as_deref(), Some("5"));
        assert_eq!((s.step(Row::Own, 1).as_deref(), s.step(Row::Own, 1).as_deref()), (Some("on"), Some("off")));
        assert_eq!((s.slide(Row::Tdp, 0.0).as_deref(), s.slide(Row::Tdp, 2.0).as_deref()), (Some("3"), Some("15")));
    }

    #[test]
    fn frame_limits_fit_the_screen() {
        assert_eq!(rates(90), [30, 40, 45, 60, 72, 0]);
        assert_eq!(rates(60), [30, 40, 45, 0]);
        let mut s = deck();
        assert_eq!(s.step(Row::Fps, 1), None, "no limit is the last");
        assert_eq!(s.step(Row::Fps, -1).as_deref(), Some("72"));
        s.now.fps = 50;
        assert_eq!(s.step(Row::Fps, -1).as_deref(), Some("45"));
        s.now.fps = 30;
        assert_eq!(s.step(Row::Fps, -1), None);
    }

    #[test]
    fn the_picture() {
        let mut s = deck();
        s.now = Status { rates: vec![60, 120], hz: 60, lines: 1080, filter: "smooth".into(), ..s.now };
        assert_eq!(s.heights(), [480, 540, 720, 800, 900, 0]);
        assert_eq!((s.step(Row::Height, 1), s.step(Row::Height, -1).as_deref()), (None, Some("900")));
        assert_eq!(s.show(Row::Refresh).value, "Automatic, 60 Hz");
        assert_eq!((s.step(Row::Refresh, -1), s.step(Row::Refresh, 1).as_deref()), (None, Some("60")));
        assert_eq!(s.step(Row::Filter, 1).as_deref(), Some("sharp"));
        assert_eq!(s.step(Row::Filter, 1).as_deref(), Some("pixel"));
        assert_eq!(s.step(Row::Filter, 1), None);
        assert!(!s.rows().contains(&Row::Hdr), "a screen without");
        s.now.hdr = "on".into();
        assert!(s.rows().contains(&Row::Hdr) && s.show(Row::Hdr).on);
        assert_eq!((s.step(Row::Hdr, 1).as_deref(), s.step(Row::Hdr, 1).as_deref()), (Some("off"), Some("on")));
        // At 60 Hz now, but it has 120: limits up to there.
        assert_eq!((s.step(Row::Fps, -1).as_deref(), s.step(Row::Fps, -1).as_deref()), (Some("90"), Some("72")));
    }

    #[test]
    fn a_reading_from_before_doesnt_undo_a_change() {
        let mut s = deck();
        let before = s.hw.clone().unwrap();
        s.step(Row::Tdp, -1);
        s.read_hardware(before.clone());
        assert_eq!(s.value(Row::Tdp), "11");
        s.touched.clear();
        s.read_hardware(before);
        assert_eq!(s.value(Row::Tdp), "12");
    }

    #[test]
    fn words() {
        let mut h = deck().hw.unwrap();
        assert_eq!((battery(&h).as_str(), readings(&h).as_str()), ("81%, 1 h 40 min left", "14.2 W   67 °C"));
        h.on_ac = true;
        assert_eq!(battery(&h), "81%, plugged in");
        assert_eq!(battery(&Hardware::default()), "");
    }
}
