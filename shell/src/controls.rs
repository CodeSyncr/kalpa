//! The Quick Access overlay's pages for the built-in controls: what each
//! button does, and the gyro (ADR-0044). kalpa-pad keeps the settings; this
//! shows them and says what to change, as arguments for `kalpa-pad set`.

use crate::{pad::Nav, QuickRow};
use serde::Deserialize;
use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};

/// Percent of the usual speed
const SPEEDS: [u32; 10] = [25, 50, 75, 100, 125, 150, 200, 300, 400, 600];
const GYRO: [(&str, &str); 3] = [("off", "Off"), ("mouse", "Mouse"), ("stick", "Right stick")];
/// A setting just changed shows what the player chose, not what was read before it.
const SETTLING: Duration = Duration::from_millis(1500);

/// The buttons every gamepad has, as kalpa-pad calls them
const COMMON: [(&str, &str); 14] = [
    ("a", "A"), ("b", "B"), ("x", "X"), ("y", "Y"), ("lb", "LB"), ("rb", "RB"),
    ("up", "D-pad up"), ("down", "D-pad down"), ("left", "D-pad left"), ("right", "D-pad right"),
    ("ls", "Left stick press"), ("rs", "Right stick press"), ("view", "View"), ("menu", "Menu"),
];

/// What a button can do instead, by group: kalpa-pad's names (its settings.rs) and ours
const TARGETS: [(&str, &[(&str, &str)]); 4] = [
    ("", &[("none", "Nothing")]),
    ("Gamepad", &[
        ("a", "A"), ("b", "B"), ("x", "X"), ("y", "Y"), ("lb", "LB"), ("rb", "RB"), ("lt", "LT"), ("rt", "RT"),
        ("ls", "Left stick press"), ("rs", "Right stick press"), ("up", "D-pad up"), ("down", "D-pad down"),
        ("left", "D-pad left"), ("right", "D-pad right"), ("view", "View"), ("menu", "Menu"), ("guide", "Xbox button"),
        ("l4", "L4, on the back"), ("r4", "R4, on the back"), ("l5", "L5, on the back"), ("r5", "R5, on the back"),
    ]),
    ("Mouse", &[("mouse-left", "Left click"), ("mouse-right", "Right click"), ("mouse-middle", "Middle click")]),
    ("Keyboard", &[
        ("space", "Space"), ("enter", "Enter"), ("esc", "Escape"), ("tab", "Tab"), ("shift", "Shift"), ("ctrl", "Ctrl"), ("alt", "Alt"),
        ("super", "Super"), ("backspace", "Backspace"),
        ("key-up", "Arrow up"), ("key-down", "Arrow down"), ("key-left", "Arrow left"), ("key-right", "Arrow right"),
        ("page-up", "Page Up"), ("page-down", "Page Down"), ("home-key", "Home"), ("end", "End"), ("insert", "Insert"), ("delete", "Delete"),
        ("key-a", "A key"), ("key-b", "B key"), ("key-c", "C key"), ("key-d", "D key"), ("key-e", "E key"), ("key-f", "F key"), ("key-g", "G key"),
        ("key-h", "H key"), ("key-i", "I key"), ("key-j", "J key"), ("key-k", "K key"), ("key-l", "L key"), ("key-m", "M key"), ("key-n", "N key"),
        ("key-o", "O key"), ("key-p", "P key"), ("key-q", "Q key"), ("key-r", "R key"), ("key-s", "S key"), ("key-t", "T key"), ("key-u", "U key"),
        ("key-v", "V key"), ("key-w", "W key"), ("key-x", "X key"), ("key-y", "Y key"), ("key-z", "Z key"),
        ("key-1", "1 key"), ("key-2", "2 key"), ("key-3", "3 key"), ("key-4", "4 key"), ("key-5", "5 key"),
        ("key-6", "6 key"), ("key-7", "7 key"), ("key-8", "8 key"), ("key-9", "9 key"), ("key-0", "0 key"),
        ("f1", "F1"), ("f2", "F2"), ("f3", "F3"), ("f4", "F4"), ("f5", "F5"), ("f6", "F6"),
        ("f7", "F7"), ("f8", "F8"), ("f9", "F9"), ("f10", "F10"), ("f11", "F11"), ("f12", "F12"),
    ]),
];

/// `kalpa-pad watch`'s line
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Pad {
    connected: bool,
    game: String,
    own_profile: bool,
    gyro: Gyro,
    extra: Vec<String>,
    buttons: BTreeMap<String, String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
struct Gyro {
    #[serde(rename = "as")]
    mode: String,
    hold: String,
    sensitivity: f64,
    invert_x: bool,
    invert_y: bool,
}

#[derive(Clone, Debug, PartialEq)]
enum Page {
    Controls,
    Buttons,
    /// What this button does
    Pick(String),
}

#[derive(Clone, Debug, PartialEq)]
enum Row {
    Gyro,
    Hold,
    Speed,
    InvertY,
    InvertX,
    Button(String),
    More,
    Usual,
    Own,
    /// Its group, if it is the first there
    Target(&'static str, &'static str, &'static str),
}

/// Arguments for `kalpa-pad set`
pub type Command = Vec<String>;

fn command(words: &[&str]) -> Vec<Command> {
    vec![words.iter().map(|w| w.to_string()).collect()]
}

fn on_off(on: bool) -> &'static str {
    if on { "on" } else { "off" }
}

fn targets() -> Vec<Row> {
    TARGETS
        .iter()
        .flat_map(|(group, all)| all.iter().enumerate().map(move |(i, (name, label))| Row::Target(if i == 0 { group } else { "" }, name, label)))
        .collect()
}

fn target_label(name: &str) -> &str {
    TARGETS.iter().flat_map(|(_, all)| all.iter()).find(|(n, _)| *n == name).map_or(name, |(_, l)| l)
}

/// What it does if nobody changed it
fn usual(button: &str) -> &str {
    match button {
        "rpad" => "mouse-left",
        "lpad" | "r6" => "none",
        b => b,
    }
}

#[derive(Default)]
pub struct Controls {
    pad: Option<Pad>,
    /// The open page last, each with its selected row
    pages: Vec<(Page, usize)>,
    /// The last change, and whether it was the game's own settings, which change the rest
    touched: Option<(Instant, bool)>,
}

impl Controls {
    /// There are built-in controls to set up.
    pub fn there(&self) -> bool {
        self.pad.as_ref().is_some_and(|p| p.connected)
    }

    pub fn is_open(&self) -> bool {
        !self.pages.is_empty()
    }

    pub fn open(&mut self) {
        if self.there() {
            self.pages = vec![(Page::Controls, 0)];
        }
    }

    pub fn selected(&self) -> usize {
        self.pages.last().map_or(0, |p| p.1)
    }

    pub fn heading(&self) -> String {
        match self.pages.last() {
            Some((Page::Buttons, _)) => "All buttons".into(),
            Some((Page::Pick(b), _)) => self.label(b),
            _ => "Buttons and gyro".into(),
        }
    }

    pub fn read(&mut self, mut new: Pad) {
        if let (Some(old), Some((when, own))) = (&self.pad, self.touched) {
            if old.game == new.game && when.elapsed() < SETTLING {
                new.own_profile = old.own_profile;
                if !own {
                    (new.gyro, new.buttons) = (old.gyro.clone(), old.buttons.clone());
                }
            }
        }
        self.pad = Some(new);
        if !self.there() {
            self.pages.clear();
        }
        let len = self.rows().len();
        if let Some((_, at)) = self.pages.last_mut() {
            *at = (*at).min(len.saturating_sub(1));
        }
    }

    /// kalpa-pad has gone.
    pub fn lost(&mut self) {
        self.pad = None;
        self.pages.clear();
    }

    fn label(&self, button: &str) -> String {
        if let Some((_, l)) = COMMON.iter().find(|(n, _)| *n == button) {
            return l.to_string();
        }
        let two = self.pad.as_ref().is_some_and(|p| p.extra.iter().any(|b| b == "l5"));
        match button {
            "l4" if two => "Back upper left (L4)",
            "r4" if two => "Back upper right (R4)",
            "l4" => "Back left (L4)",
            "r4" => "Back right (R4)",
            "l5" => "Back lower left (L5)",
            "r5" => "Back lower right (R5)",
            "r6" => "Back third right",
            "lpad" => "Left trackpad press",
            "rpad" => "Right trackpad press",
            b => b,
        }
        .into()
    }

    /// The buttons to hold for the gyro, "always" first
    fn holds(&self) -> Vec<String> {
        let extra = self.pad.iter().flat_map(|p| &p.extra).filter(|b| !b.ends_with("pad")).cloned();
        ["always", "lt", "rt", "lb", "rb", "ls", "rs"].iter().map(|s| s.to_string()).chain(extra).collect()
    }

    fn rows(&self) -> Vec<Row> {
        let (Some(p), Some((page, _))) = (&self.pad, self.pages.last()) else { return Vec::new() };
        match page {
            Page::Controls => {
                let mut v = vec![Row::Gyro];
                if p.gyro.mode != "off" {
                    v.extend([Row::Hold, Row::Speed, Row::InvertY, Row::InvertX]);
                }
                v.extend(p.extra.iter().cloned().map(Row::Button));
                v.push(Row::More);
                if p.buttons.iter().any(|(b, t)| t != usual(b)) {
                    v.push(Row::Usual);
                }
                if !p.game.is_empty() {
                    v.push(Row::Own);
                }
                v
            }
            Page::Buttons => COMMON.iter().map(|(b, _)| Row::Button(b.to_string())).collect(),
            Page::Pick(_) => targets(),
        }
    }

    pub fn show(&self) -> Vec<QuickRow> {
        let p = self.pad.clone().unwrap_or_default();
        let g = &p.gyro;
        let row = |label: &str, value: &str, kind: &str, on: bool| QuickRow { label: label.into(), value: value.into(), kind: kind.into(), at: 0.0, on };
        self.rows()
            .iter()
            .map(|r| match r {
                Row::Gyro => row("Gyro", GYRO.iter().find(|m| m.0 == g.mode).map_or("Off", |m| m.1), "choice", false),
                Row::Hold => {
                    let v = if g.hold == "always" { "Always".into() } else { format!("Holding {}", self.hold_label(&g.hold)) };
                    row("Gyro works", &v, "choice", false)
                }
                Row::Speed => row("Gyro speed", &format!("{:.0}%", g.sensitivity * 100.0), "choice", false),
                Row::InvertY => row("Invert gyro up and down", "", "switch", g.invert_y),
                Row::InvertX => row("Invert gyro left and right", "", "switch", g.invert_x),
                Row::Button(b) => {
                    let to = p.buttons.get(b).map_or(usual(b), String::as_str);
                    // Its own name again says nothing.
                    let v = if to == b { "Usual" } else { target_label(to) };
                    row(&self.label(b), v, "page", to != usual(b))
                }
                Row::More => row("All buttons", "", "page", false),
                Row::Usual => row("Make every button usual again", "", "action", false),
                Row::Own => row("Buttons and gyro per game", "", "switch", p.own_profile),
                Row::Target(group, name, label) => {
                    let now = match self.pages.last() {
                        Some((Page::Pick(b), _)) => p.buttons.get(b).is_some_and(|t| t == name),
                        _ => false,
                    };
                    row(label, group, "pick", now)
                }
            })
            .collect()
    }

    fn hold_label(&self, b: &str) -> String {
        match b {
            "lt" => "LT".into(),
            "rt" => "RT".into(),
            "l4" | "r4" | "l5" | "r5" | "r6" => b.to_uppercase(),
            "ls" => "left stick".into(),
            "rs" => "right stick".into(),
            b => self.label(b),
        }
    }

    /// A finger, or the pad's A, on row `i`. `by` is -1 on a choice's left half.
    pub fn press(&mut self, i: usize, by: i32) -> Vec<Command> {
        let Some(row) = self.rows().get(i).cloned() else { return Vec::new() };
        if let Some(p) = self.pages.last_mut() {
            p.1 = i;
        }
        match row {
            Row::Button(b) => {
                let now = self.pad.as_ref().and_then(|p| p.buttons.get(&b)).cloned().unwrap_or_default();
                let at = targets().iter().position(|t| matches!(t, Row::Target(_, n, _) if *n == now)).unwrap_or(0);
                self.pages.push((Page::Pick(b), at));
                Vec::new()
            }
            Row::More => {
                self.pages.push((Page::Buttons, 0));
                Vec::new()
            }
            Row::Usual => {
                self.touched = Some((Instant::now(), false));
                for (b, t) in self.pad.iter_mut().flat_map(|p| p.buttons.iter_mut()) {
                    *t = usual(b).into();
                }
                // Its row has gone from under the selection.
                self.select(i as i32);
                self.make_usual()
            }
            Row::Target(_, name, _) => {
                let Some((Page::Pick(b), _)) = self.pages.pop() else { return Vec::new() };
                self.touched = Some((Instant::now(), false));
                if let Some(p) = &mut self.pad {
                    p.buttons.insert(b.clone(), name.into());
                }
                command(&["button", &b, name])
            }
            _ => self.step(row, by),
        }
    }

    /// In a game with settings of its own, "usual" must undo the default's
    /// changes too, and forgetting the game's wouldn't.
    fn make_usual(&self) -> Vec<Command> {
        let Some(p) = &self.pad else { return Vec::new() };
        if !p.own_profile {
            return command(&["buttons", "usual"]);
        }
        p.buttons.keys().map(|b| vec!["button".into(), b.clone(), usual(b).into()]).collect()
    }

    fn select(&mut self, to: i32) {
        let last = self.rows().len() as i32 - 1;
        if let Some(p) = self.pages.last_mut() {
            p.1 = to.clamp(0, last.max(0)) as usize;
        }
    }

    fn step(&mut self, row: Row, by: i32) -> Vec<Command> {
        let holds = self.holds();
        let Some(p) = &mut self.pad else { return Vec::new() };
        let g = &mut p.gyro;
        let along = |at: usize, len: usize| (at as i32 + by).clamp(0, len as i32 - 1) as usize;
        let words: Vec<String> = match row {
            Row::Gyro => {
                let at = GYRO.iter().position(|m| m.0 == g.mode).unwrap_or(0);
                let to = along(at, GYRO.len());
                if to == at {
                    return Vec::new();
                }
                g.mode = GYRO[to].0.into();
                vec!["gyro".into(), g.mode.clone()]
            }
            Row::Hold => {
                let at = holds.iter().position(|h| *h == g.hold);
                let to = along(at.unwrap_or(0), holds.len());
                if at == Some(to) {
                    return Vec::new();
                }
                g.hold = holds[to].clone();
                vec!["gyro-hold".into(), g.hold.clone()]
            }
            Row::Speed => {
                // Set by hand it may be none of ours: go to the next one that way.
                let now = (g.sensitivity * 100.0).round() as u32;
                let to = if by > 0 { SPEEDS.into_iter().find(|s| *s > now) } else { SPEEDS.into_iter().rev().find(|s| *s < now) };
                let Some(to) = to else { return Vec::new() };
                g.sensitivity = to as f64 / 100.0;
                vec!["gyro-speed".into(), g.sensitivity.to_string()]
            }
            Row::InvertY => {
                g.invert_y = !g.invert_y;
                vec!["gyro-invert-y".into(), on_off(g.invert_y).into()]
            }
            Row::InvertX => {
                g.invert_x = !g.invert_x;
                vec!["gyro-invert-x".into(), on_off(g.invert_x).into()]
            }
            Row::Own => {
                p.own_profile = !p.own_profile;
                vec!["own-profile".into(), on_off(p.own_profile).into()]
            }
            _ => return Vec::new(),
        };
        self.touched = Some((Instant::now(), row == Row::Own));
        vec![words]
    }

    pub fn nav(&mut self, n: Nav) -> Vec<Command> {
        let rows = self.rows();
        let at = self.selected();
        match n {
            Nav::Back => {
                self.pages.pop();
            }
            Nav::Up => self.select(at as i32 - 1),
            Nav::Down => self.select(at as i32 + 1),
            // Through a long list a group at a time
            Nav::Left | Nav::Prev if matches!(rows.get(at), Some(Row::Target(..))) => {
                let to = rows[..at].iter().rposition(|r| matches!(r, Row::Target(g, ..) if !g.is_empty()));
                self.select(to.unwrap_or(0) as i32);
            }
            Nav::Right | Nav::Next if matches!(rows.get(at), Some(Row::Target(..))) => {
                let to = rows[at + 1..].iter().position(|r| matches!(r, Row::Target(g, ..) if !g.is_empty()));
                self.select(to.map_or(rows.len() - 1, |i| at + 1 + i) as i32);
            }
            Nav::Left | Nav::Right => {
                if let Some(row) = rows.get(at) {
                    return self.step(row.clone(), if n == Nav::Left { -1 } else { 1 });
                }
            }
            // A switch flips, a page opens; a choice has nothing to press.
            Nav::Accept if !matches!(rows.get(at), Some(Row::Gyro | Row::Hold | Row::Speed)) => return self.press(at, 1),
            _ => {}
        }
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn deck() -> Controls {
        let mut buttons: BTreeMap<String, String> = COMMON.iter().map(|(b, _)| (b.to_string(), b.to_string())).collect();
        buttons.extend(["l4", "r4", "l5", "r5", "lpad", "rpad"].map(|b| (b.into(), usual(b).into())));
        let line = serde_json::json!({"model": "steam-deck", "connected": true, "game": "steam:620", "own_profile": false,
            "gyro": {"as": "off", "hold": "lt", "sensitivity": 1.0, "invert_x": false, "invert_y": false},
            "extra": ["l4", "r4", "l5", "r5", "lpad", "rpad"], "buttons": buttons});
        let mut c = Controls::default();
        c.read(serde_json::from_value(line).unwrap());
        c
    }

    fn labels(c: &Controls) -> Vec<String> {
        c.show().iter().map(|r| r.label.to_string()).collect()
    }

    fn words(v: Vec<Command>) -> String {
        v.iter().map(|c| c.join(" ")).collect::<Vec<_>>().join("; ")
    }

    #[test]
    fn only_with_built_in_controls() {
        let mut c = Controls::default();
        c.open();
        assert!(!c.is_open(), "no kalpa-pad");
        c.read(Pad::default());
        c.open();
        assert!(!c.is_open(), "an ordinary PC");
        let mut c = deck();
        c.open();
        assert!(c.is_open());
        c.read(Pad::default());
        assert!(!c.is_open() && c.show().is_empty(), "they went away");
    }

    #[test]
    fn the_gyro() {
        let mut c = deck();
        c.open();
        assert!(!labels(&c).contains(&"Gyro speed".to_string()), "off: nothing more to set");
        assert_eq!(words(c.nav(Nav::Left)), "");
        assert_eq!(words(c.nav(Nav::Right)), "gyro mouse");
        c.nav(Nav::Down);
        assert_eq!(c.show()[1].value, "Holding LT");
        assert_eq!(words(c.nav(Nav::Left)), "gyro-hold always");
        assert_eq!(words(c.nav(Nav::Left)), "");
        c.nav(Nav::Down);
        assert_eq!(words(c.nav(Nav::Right)), "gyro-speed 1.25");
        c.pad.as_mut().unwrap().gyro.sensitivity = 0.6;
        assert_eq!(words(c.nav(Nav::Left)), "gyro-speed 0.5");
        c.pad.as_mut().unwrap().gyro.sensitivity = 10.0;
        assert_eq!((words(c.nav(Nav::Right)), words(c.nav(Nav::Left))), (String::new(), "gyro-speed 6".into()));
        c.nav(Nav::Down);
        assert_eq!((words(c.nav(Nav::Accept)), c.show()[3].on), ("gyro-invert-y on".into(), true));
    }

    #[test]
    fn a_back_button() {
        let mut c = deck();
        c.open();
        c.nav(Nav::Down);
        assert_eq!((c.show()[1].label.as_str(), c.show()[1].value.as_str()), ("Back upper left (L4)", "Usual"));
        assert_eq!(words(c.nav(Nav::Accept)), "");
        assert_eq!(c.heading(), "Back upper left (L4)");
        assert_eq!(c.show()[c.selected()].label, "L4, on the back", "starts at what it does now");
        c.nav(Nav::Right);
        assert_eq!(c.show()[c.selected()].label, "Left click");
        c.nav(Nav::Right);
        assert_eq!((c.show()[c.selected()].label.as_str(), c.show()[c.selected()].value.as_str()), ("Space", "Keyboard"));
        assert_eq!(words(c.nav(Nav::Accept)), "button l4 space");
        assert_eq!((c.selected(), c.show()[1].value.as_str(), c.show()[1].on), (1, "Space", true), "back where it was opened");
        assert!(labels(&c).contains(&"Make every button usual again".to_string()));
        // B leaves without a change.
        c.nav(Nav::Accept);
        c.nav(Nav::Back);
        assert!(c.is_open());
        c.nav(Nav::Back);
        assert!(!c.is_open());
    }

    #[test]
    fn all_of_them_and_back_to_usual() {
        let mut c = deck();
        c.open();
        let more = labels(&c).iter().position(|l| l == "All buttons").unwrap();
        c.press(more, 1);
        assert_eq!(labels(&c).len(), 14);
        c.press(1, 1);
        c.nav(Nav::Left);
        c.nav(Nav::Left);
        assert_eq!(words(c.nav(Nav::Accept)), "button b none");
        c.nav(Nav::Back);
        let i = labels(&c).iter().position(|l| l.starts_with("Make every")).unwrap();
        assert_eq!(words(c.press(i, 1)), "buttons usual");
        assert!(c.show().iter().all(|r| !r.label.starts_with("Make every")));
        // A game's own settings lie over the default's: each must be said.
        let mut c = deck();
        c.pad.as_mut().unwrap().own_profile = true;
        c.pad.as_mut().unwrap().buttons.insert("a".into(), "b".into());
        c.open();
        let i = labels(&c).iter().position(|l| l.starts_with("Make every")).unwrap();
        let said = words(c.press(i, 1));
        assert!(said.contains("button a a") && said.contains("button rpad mouse-left") && said.contains("button lpad none"), "{said}");
    }

    #[test]
    fn a_reading_from_before_doesnt_undo_a_change() {
        let mut c = deck();
        let before = c.pad.clone().unwrap();
        c.open();
        c.nav(Nav::Right);
        c.read(before.clone());
        assert_eq!(c.show()[0].value, "Mouse");
        c.touched = None;
        c.read(before.clone());
        assert_eq!(c.show()[0].value, "Off");
        // The game's own settings are other settings: show those at once.
        let own = c.show().len() - 1;
        assert_eq!(words(c.press(own, 1)), "own-profile on");
        let mut now = before;
        now.gyro.mode = "stick".into();
        c.read(now);
        assert_eq!((c.show()[0].value.as_str(), c.show().last().unwrap().on), ("Right stick", true));
    }

    /// Every name must be one kalpa-pad knows.
    #[test]
    fn the_names_are_kalpa_pads() {
        let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../gamemode/kalpa-pad/src/");
        let Ok(settings) = std::fs::read_to_string(format!("{root}settings.rs")) else { return };
        let known = settings + &std::fs::read_to_string(format!("{root}pad.rs")).unwrap();
        for (name, _) in TARGETS.iter().flat_map(|(_, all)| all.iter()).chain(&COMMON) {
            assert!(known.contains(&format!("\"{name}\"")), "{name}");
        }
    }
}
