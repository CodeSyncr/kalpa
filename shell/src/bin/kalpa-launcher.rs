//! kalpa-launcher, the Kalpa Bar: find and open apps, run shortcuts, or work
//! out a sum.
//! The compositor starts it on Super+Space and closes it on a click outside;
//! Esc closes it too. Only one runs at a time.

use kalpa_shell::{
    apps::{self, DesktopApp},
    platform::{quote, spawn, App, LayerSpec},
    popup, shortcuts,
    IconTime, Icons, LaunchResult, Launcher,
};
use slint::{Color, ComponentHandle, Model, SharedString, VecModel};
use smithay_client_toolkit::shell::wlr_layer::{Anchor, KeyboardInteractivity, Layer};
use std::{cell::RefCell, rc::Rc};

// Must match LauncherMetrics in ui/main.slint.
const WIDTH: u32 = 768;
const HEIGHT: u32 = 450;
const MARGIN: i32 = 24;
const ROWS: usize = 7;

fn hex(c: u32) -> Color {
    Color::from_rgb_u8((c >> 16) as u8, (c >> 8) as u8, c as u8)
}

const LETTER_TILES: [u32; 6] = [0x5B8EC4, 0x2F6B4F, 0x2E5E8C, 0xB9603D, 0x3B2F52, 0x6F8C6B];

enum Choice {
    Run(String),
    Nothing,
}

fn score(app: &DesktopApp, q: &str) -> Option<u32> {
    let name = app.name.to_lowercase();
    if name.starts_with(q) {
        Some(0)
    } else if name.split(|c: char| !c.is_alphanumeric()).any(|w| w.starts_with(q)) {
        Some(1)
    } else if name.contains(q) {
        Some(2)
    } else if [&app.generic, &app.keywords, &app.id].iter().any(|s| s.to_lowercase().contains(q)) {
        Some(3)
    } else if app.comment.to_lowercase().contains(q) {
        Some(4)
    } else {
        None
    }
}

fn app_result(icons: &Icons, app: &DesktopApp) -> LaunchResult {
    let subtitle = if !app.generic.is_empty() { app.generic.clone() } else { app.comment.clone() };
    let own = apps::own_tile(icons, &app.id);
    if let Some((kind, tile, glyph, icon)) = own {
        return LaunchResult {
            title: app.name.clone().into(),
            subtitle: subtitle.into(),
            kind: kind.into(),
            tile: hex(tile),
            glyph: hex(glyph),
            icon,
            letter: SharedString::new(),
        };
    }
    let h = app.name.bytes().fold(7u32, |h, b| h.wrapping_mul(31).wrapping_add(b as u32));
    LaunchResult {
        title: app.name.clone().into(),
        subtitle: subtitle.into(),
        kind: SharedString::new(),
        tile: hex(LETTER_TILES[(h as usize) % LETTER_TILES.len()]),
        glyph: hex(0xFFFFFF),
        icon: SharedString::new(),
        letter: app.name.chars().next().map(|c| c.to_uppercase().collect::<String>()).unwrap_or_default().into(),
    }
}

// ------------------------------------------------------------------ calculator

struct Calc<'a> {
    s: &'a [u8],
    i: usize,
}

impl Calc<'_> {
    fn ws(&mut self) {
        while self.i < self.s.len() && self.s[self.i] == b' ' {
            self.i += 1;
        }
    }
    fn peek(&mut self) -> Option<u8> {
        self.ws();
        self.s.get(self.i).copied()
    }
    fn expr(&mut self) -> Option<f64> {
        let mut v = self.term()?;
        while let Some(c) = self.peek() {
            match c {
                b'+' => {
                    self.i += 1;
                    v += self.term()?
                }
                b'-' => {
                    self.i += 1;
                    v -= self.term()?
                }
                _ => break,
            }
        }
        Some(v)
    }
    fn term(&mut self) -> Option<f64> {
        let mut v = self.power()?;
        while let Some(c) = self.peek() {
            match c {
                b'*' | b'x' => {
                    self.i += 1;
                    v *= self.power()?
                }
                b'/' => {
                    self.i += 1;
                    v /= self.power()?
                }
                b'%' => {
                    self.i += 1;
                    v %= self.power()?
                }
                _ => break,
            }
        }
        Some(v)
    }
    fn power(&mut self) -> Option<f64> {
        let base = self.unary()?;
        if self.peek() == Some(b'^') {
            self.i += 1;
            return Some(base.powf(self.power()?));
        }
        Some(base)
    }
    fn unary(&mut self) -> Option<f64> {
        match self.peek()? {
            b'-' => {
                self.i += 1;
                Some(-self.unary()?)
            }
            b'+' => {
                self.i += 1;
                self.unary()
            }
            b'(' => {
                self.i += 1;
                let v = self.expr()?;
                if self.peek() != Some(b')') {
                    return None;
                }
                self.i += 1;
                Some(v)
            }
            _ => {
                let start = self.i;
                while self.i < self.s.len() && (self.s[self.i].is_ascii_digit() || self.s[self.i] == b'.' || self.s[self.i] == b',') {
                    self.i += 1;
                }
                let t: String = std::str::from_utf8(&self.s[start..self.i]).ok()?.replace(',', "");
                t.parse().ok()
            }
        }
    }
}

/// The value of `q` if it is a sum (it has at least one operator), else None.
fn calculate(q: &str) -> Option<f64> {
    let q = q.trim().trim_end_matches('=').replace('×', "*").replace('÷', "/").replace('−', "-");
    if !q.bytes().any(|c| b"+-*/%^x".contains(&c)) || !q.bytes().any(|c| c.is_ascii_digit()) {
        return None;
    }
    let mut c = Calc { s: q.as_bytes(), i: 0 };
    let v = c.expr()?;
    (c.peek().is_none() && v.is_finite()).then_some(v)
}

fn format_number(v: f64) -> String {
    if v.fract() == 0.0 && v.abs() < 1e15 {
        return format!("{v:.0}");
    }
    let s = format!("{v:.10}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

// ------------------------------------------------------------------ main

fn main() {
    if std::env::args().any(|a| a == "--version") {
        println!("kalpa-launcher {}", env!("CARGO_PKG_VERSION"));
        return;
    }
    let Some(_guard) = popup::start("kalpa-launcher") else { return };
    if let Err(e) = run() {
        eprintln!("kalpa-launcher: {e}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let mut app = App::new()?;
    let quit = app.quit_flag();
    let ui = Launcher::new()?;
    ui.global::<kalpa_shell::Motion>().set_reduced(kalpa_shell::prefs::load().desktop.reduce_motion);
    apps::set_icon_time(&ui.global::<IconTime>(), &chrono::Local::now());
    app.add_slint_layer(LayerSpec {
        layer: Layer::Overlay,
        anchor: Anchor::TOP,
        size: (WIDTH, HEIGHT),
        exclusive_zone: 0,
        margin: (120, 0, 0, 0),
        keyboard: KeyboardInteractivity::Exclusive,
        namespace: "kalpa-launcher",
        input: Some((MARGIN, 0, WIDTH as i32 - 2 * MARGIN, HEIGHT as i32 - MARGIN)),
        // The panel: LauncherMetrics in ui/main.slint.
        glass: Some(Box::new(|(w, h)| vec![(MARGIN, 8, w as i32 - 2 * MARGIN, h as i32 - 16 - MARGIN)])),
    });
    ui.show()?;

    let apps = Rc::new(apps::load());
    // Shortcuts that asked to be here (the Shortcuts app's "In Kalpa Bar").
    let shortcuts: Rc<Vec<shortcuts::Shortcut>> =
        Rc::new(shortcuts::load().shortcuts.into_iter().filter(|s| s.in_bar && !s.steps.is_empty()).collect());
    let model = Rc::new(VecModel::<LaunchResult>::default());
    ui.set_results(model.clone().into());
    let choices: Rc<RefCell<Vec<Choice>>> = Rc::default();

    let update = {
        let ui = ui.as_weak();
        let choices = choices.clone();
        move |q: &str| {
            let Some(ui) = ui.upgrade() else { return };
            let icons = ui.global::<Icons>();
            let q = q.trim().to_lowercase();
            let mut rows = Vec::new();
            let mut ch = Vec::new();
            if let Some(v) = calculate(&q) {
                rows.push(LaunchResult {
                    title: format!("= {}", format_number(v)).into(),
                    subtitle: "Calculator".into(),
                    kind: "calculator".into(),
                    tile: hex(0xECE6DA),
                    glyph: hex(0x2F6B4F),
                    icon: icons.get_calculator(),
                    letter: SharedString::new(),
                });
                ch.push(Choice::Nothing);
            }
            // Shortcuts by name; ones that start with the query come first.
            let mut sc_hits: Vec<(u32, &shortcuts::Shortcut)> = if q.is_empty() {
                Vec::new()
            } else {
                shortcuts
                    .iter()
                    .filter_map(|s| {
                        let n = s.name.to_lowercase();
                        if n.starts_with(&q) {
                            Some((0, s))
                        } else if n.split(|c: char| !c.is_alphanumeric()).any(|w| w.starts_with(&q)) {
                            Some((1, s))
                        } else {
                            n.contains(&q).then_some((2, s))
                        }
                    })
                    .collect()
            };
            sc_hits.sort_by_key(|(s, x)| (*s, x.name.to_lowercase()));
            sc_hits.truncate(3);
            let shortcut_row = |s: &shortcuts::Shortcut| LaunchResult {
                title: s.name.clone().into(),
                subtitle: "Shortcut".into(),
                // A shortcut keeps its own colour and icon.
                kind: SharedString::new(),
                tile: shortcuts::color(s.color),
                glyph: hex(0xFFFFFF),
                icon: shortcuts::icon_path(&icons, &s.icon),
                letter: SharedString::new(),
            };
            let shortcut_choice = |s: &shortcuts::Shortcut| Choice::Run(format!("kalpa-shortcuts --run {}", quote(&s.id)));
            for (_, s) in sc_hits.iter().filter(|(k, _)| *k == 0) {
                rows.push(shortcut_row(s));
                ch.push(shortcut_choice(s));
            }
            let mut hits: Vec<(u32, &DesktopApp)> = if q.is_empty() {
                apps.iter().map(|a| (0, a)).collect()
            } else {
                apps.iter().filter_map(|a| score(a, &q).map(|s| (s, a))).collect()
            };
            hits.sort_by_key(|(s, a)| (*s, a.name.to_lowercase()));
            let later = sc_hits.iter().filter(|(k, _)| *k > 0).count();
            for (_, a) in hits.into_iter().take(ROWS.saturating_sub(rows.len() + later)) {
                rows.push(app_result(&icons, a));
                ch.push(Choice::Run(apps::command(a)));
            }
            for (_, s) in sc_hits.iter().filter(|(k, _)| *k > 0) {
                rows.push(shortcut_row(s));
                ch.push(shortcut_choice(s));
            }
            let section = if q.is_empty() {
                "Apps"
            } else if matches!(ch.first(), Some(Choice::Nothing)) {
                "Result"
            } else {
                "Top Hits"
            };
            ui.set_section(section.into());
            model.set_vec(rows);
            if ui.get_selected() as usize >= model.row_count() {
                ui.set_selected(0);
            }
            *choices.borrow_mut() = ch;
        }
    };
    update("");
    let update = Rc::new(update);
    {
        let update = update.clone();
        ui.on_edited(move |t| update(&t));
    }
    {
        let quit = quit.clone();
        ui.on_run(move |i| {
            if let Some(Choice::Run(cmd)) = choices.borrow().get(i.max(0) as usize) {
                spawn(cmd);
                quit.set(true);
            }
        });
    }
    ui.on_dismiss(move || quit.set(true));

    app.run()
}
