//! Shortcuts (ADR-0024): a shortcut is a named list of actions run in order,
//! each one handing its result to the next, as in Apple's Shortcuts.
//!
//! Text fields may name values in braces: `{Result}` is the previous action's
//! result, `{Input}` the last answer to Ask for Input, `{Date}` and `{Time}`
//! the current ones, and `{Name}` anything Set Variable stored.
//!
//! Shortcuts live in `~/.local/share/kalpa/shortcuts.json`. The app edits
//! them; `kalpa-shortcuts --run ID` runs one (Kalpa Bar does this).

use crate::store;
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    io::Read,
    path::PathBuf,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Step {
    pub kind: String,
    #[serde(default)]
    pub a: String,
    #[serde(default)]
    pub b: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Shortcut {
    pub id: String,
    pub name: String,
    /// Index into `COLORS`.
    #[serde(default)]
    pub color: usize,
    /// One of `ICONS`.
    #[serde(default)]
    pub icon: String,
    /// Offered in Kalpa Bar's results.
    #[serde(default = "yes")]
    pub in_bar: bool,
    #[serde(default)]
    pub steps: Vec<Step>,
}

fn yes() -> bool {
    true
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Library {
    #[serde(default)]
    pub shortcuts: Vec<Shortcut>,
    /// The starter shortcuts were added once; deleting them is final.
    #[serde(default)]
    pub seeded: bool,
}

pub fn path() -> PathBuf {
    store::data_dir().join("shortcuts.json")
}

/// The saved shortcuts; on first use, a few starters to try.
pub fn load() -> Library {
    let mut lib: Library = store::load(&path());
    if !lib.seeded {
        lib.seeded = true;
        for i in [0, 1, 2, 3] {
            let s = starter(i);
            if !lib.shortcuts.iter().any(|x| x.id == s.id) {
                lib.shortcuts.push(s);
            }
        }
        let _ = save(&lib);
    }
    lib
}

pub fn save(lib: &Library) -> std::io::Result<()> {
    store::save(&path(), lib)
}

/// A new id: the time in milliseconds, in base 36.
pub fn new_id() -> String {
    let mut n = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
    let mut s = Vec::new();
    while n > 0 {
        s.push(b"0123456789abcdefghijklmnopqrstuvwxyz"[(n % 36) as usize]);
        n /= 36;
    }
    s.reverse();
    String::from_utf8(s).unwrap_or_default()
}

/// Tile colours: Dawn's green and clay, then blue, purple, amber, teal, rose
/// and graphite. White text reads on all of them.
pub const COLORS: &[u32] = &[0x2F6B4F, 0xB9603D, 0x3D6FB9, 0x7B57B5, 0xA87A22, 0x2E7D7D, 0xB5476B, 0x4A4740];

/// Glyphs a shortcut may wear (names in ui/icons.slint).
pub const ICONS: &[&str] = &[
    "sparkle", "globe", "terminal", "doc-text", "calculator", "clock", "calendar", "folder", "image", "music", "power", "moon",
    "bolt", "play", "keyboard", "search", "gear", "volume",
];

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Field {
    None,
    /// A line of text, with its placeholder.
    Text(&'static str, &'static str),
    /// One of a few words.
    Choice(&'static str, &'static [&'static str]),
}

pub struct ActionDef {
    pub kind: &'static str,
    pub title: &'static str,
    pub category: &'static str,
    pub icon: &'static str,
    pub summary: &'static str,
    pub a: Field,
    pub b: Field,
    /// What a new step of this kind starts with.
    pub a_default: &'static str,
    pub b_default: &'static str,
}

pub const CATEGORIES: &[(&str, u32)] =
    &[("Apps and web", 0x3D6FB9), ("Text and numbers", 0xA87A22), ("Scripting", 0x7B57B5), ("Files", 0x2E7D7D), ("System", 0x4A4740)];

const CASES: &[&str] = &["UPPERCASE", "lowercase", "Title Case"];
const COUNTS: &[&str] = &["Characters", "Words", "Lines"];
const DATES: &[&str] = &["Date", "Time", "Both", "ISO 8601"];
const CONDITIONS: &[&str] = &["contains", "is", "is not", "is empty", "isn't empty"];
const WRITE: &[&str] = &["Replace", "Append"];
const POWER: &[&str] = &["Restart", "Shut down"];

pub const ACTIONS: &[ActionDef] = &[
    ActionDef { kind: "open-app", title: "Open App", category: "Apps and web", icon: "grid", summary: "Starts an app by its name",
        a: Field::Text("App", "Files, Text, Calculator…"), b: Field::None, a_default: "", b_default: "" },
    ActionDef { kind: "open-url", title: "Open URL", category: "Apps and web", icon: "globe", summary: "Opens a page in Kalpa Browser",
        a: Field::Text("URL", "https://…"), b: Field::None, a_default: "{Result}", b_default: "" },
    ActionDef { kind: "search-web", title: "Search the Web", category: "Apps and web", icon: "search", summary: "Searches DuckDuckGo in Kalpa Browser",
        a: Field::Text("Search for", "What to search for"), b: Field::None, a_default: "{Result}", b_default: "" },
    ActionDef { kind: "text", title: "Text", category: "Text and numbers", icon: "doc-text", summary: "Passes on the text you write",
        a: Field::Text("Text", "Anything; {Result} and other values too"), b: Field::None, a_default: "", b_default: "" },
    ActionDef { kind: "calculate", title: "Calculate", category: "Text and numbers", icon: "calculator", summary: "Works out a sum: + − × ÷ ^ √ sin…",
        a: Field::Text("Sum", "{Result} × 2"), b: Field::None, a_default: "{Result}", b_default: "" },
    ActionDef { kind: "change-case", title: "Change Case", category: "Text and numbers", icon: "keyboard", summary: "Makes the result upper, lower or title case",
        a: Field::Choice("Case", CASES), b: Field::None, a_default: "UPPERCASE", b_default: "" },
    ActionDef { kind: "count", title: "Count", category: "Text and numbers", icon: "list", summary: "Counts the result's characters, words or lines",
        a: Field::Choice("Count", COUNTS), b: Field::None, a_default: "Words", b_default: "" },
    ActionDef { kind: "replace", title: "Replace Text", category: "Text and numbers", icon: "pencil", summary: "Replaces words in the result",
        a: Field::Text("Find", "Text to find"), b: Field::Text("Replace with", "Its replacement"), a_default: "", b_default: "" },
    ActionDef { kind: "date", title: "Current Date", category: "Text and numbers", icon: "calendar", summary: "Today's date, the time, or both",
        a: Field::Choice("Format", DATES), b: Field::None, a_default: "Both", b_default: "" },
    ActionDef { kind: "ask", title: "Ask for Input", category: "Scripting", icon: "keyboard", summary: "Asks a question when the shortcut runs",
        a: Field::Text("Question", "What should I ask?"), b: Field::Text("Default answer", "Optional"), a_default: "", b_default: "" },
    ActionDef { kind: "show", title: "Show Result", category: "Scripting", icon: "eye", summary: "Shows text in a window",
        a: Field::Text("Show", "{Result}"), b: Field::None, a_default: "{Result}", b_default: "" },
    ActionDef { kind: "set-var", title: "Set Variable", category: "Scripting", icon: "bolt", summary: "Keeps a value for later steps as {Name}",
        a: Field::Text("Name", "Name"), b: Field::Text("Value", "{Result}"), a_default: "", b_default: "{Result}" },
    ActionDef { kind: "if", title: "Continue If", category: "Scripting", icon: "forward", summary: "Stops the shortcut unless the result matches",
        a: Field::Choice("Result", CONDITIONS), b: Field::Text("Value", "Text to compare with"), a_default: "contains", b_default: "" },
    ActionDef { kind: "wait", title: "Wait", category: "Scripting", icon: "stopwatch", summary: "Pauses for a few seconds",
        a: Field::Text("Seconds", "1"), b: Field::None, a_default: "1", b_default: "" },
    ActionDef { kind: "run-command", title: "Run Command", category: "Scripting", icon: "terminal", summary: "Runs a command line; its output is the result",
        a: Field::Text("Command", "echo hello"), b: Field::None, a_default: "", b_default: "" },
    ActionDef { kind: "save-file", title: "Save to File", category: "Files", icon: "save", summary: "Writes the result to a text file",
        a: Field::Text("File", "~/Documents/Notes.txt"), b: Field::Choice("If it exists", WRITE), a_default: "~/Documents/Notes.txt", b_default: "Append" },
    ActionDef { kind: "read-file", title: "Read File", category: "Files", icon: "doc", summary: "Its text becomes the result",
        a: Field::Text("File", "~/Documents/Notes.txt"), b: Field::None, a_default: "", b_default: "" },
    ActionDef { kind: "open-file", title: "Open File or Folder", category: "Files", icon: "folder", summary: "Opens it in Files or Text",
        a: Field::Text("Path", "~/Downloads"), b: Field::None, a_default: "~", b_default: "" },
    ActionDef { kind: "screenshot", title: "Take Screenshot", category: "System", icon: "image", summary: "Saves the screen to Pictures",
        a: Field::None, b: Field::None, a_default: "", b_default: "" },
    ActionDef { kind: "volume", title: "Set Volume", category: "System", icon: "volume", summary: "Sets the sound volume, 0 to 100",
        a: Field::Text("Volume", "50"), b: Field::None, a_default: "50", b_default: "" },
    ActionDef { kind: "power", title: "Restart or Shut Down", category: "System", icon: "power", summary: "Restarts or turns off the computer",
        a: Field::Choice("Do", POWER), b: Field::None, a_default: "Restart", b_default: "" },
];

pub fn action(kind: &str) -> Option<&'static ActionDef> {
    ACTIONS.iter().find(|a| a.kind == kind)
}

pub fn category_color(category: &str) -> u32 {
    CATEGORIES.iter().find(|(c, _)| *c == category).map(|(_, c)| *c).unwrap_or(0x4A4740)
}

pub fn new_step(kind: &str) -> Step {
    let d = action(kind);
    Step { kind: kind.into(), a: d.map(|d| d.a_default).unwrap_or("").into(), b: d.map(|d| d.b_default).unwrap_or("").into() }
}

/// The starter shortcuts, shown in the gallery. `None` past the last.
pub fn starters() -> Vec<(Shortcut, &'static str)> {
    (0..).map_while(|i| (i < STARTERS).then(|| (starter(i), STARTER_NOTES[i]))).collect()
}

const STARTERS: usize = 7;
const STARTER_NOTES: [&str; STARTERS] = [
    "Asks what to look up, then searches the web for it.",
    "Asks for a thought and adds it, with the time, to Notes.txt in Documents.",
    "Saves the screen to Pictures and opens the folder.",
    "Asks for minutes, waits, then tells you time is up.",
    "Opens Files, Text and a terminal: ready to work.",
    "Asks for a sum and shows the answer.",
    "Shows how long the computer has been on.",
];

fn steps(v: &[(&str, &str, &str)]) -> Vec<Step> {
    v.iter().map(|(k, a, b)| Step { kind: (*k).into(), a: (*a).into(), b: (*b).into() }).collect()
}

pub fn starter(i: usize) -> Shortcut {
    let (id, name, color, icon, st): (&str, &str, usize, &str, Vec<Step>) = match i {
        0 => ("starter-search", "Search the Web", 2, "search", steps(&[("ask", "What should I search for?", ""), ("search-web", "{Input}", "")])),
        1 => (
            "starter-note",
            "Quick Note",
            4,
            "doc-text",
            steps(&[
                ("ask", "What's on your mind?", ""),
                ("date", "Both", ""),
                ("text", "{Result}: {Input}", ""),
                ("save-file", "~/Documents/Notes.txt", "Append"),
                ("show", "Saved to Notes.txt in Documents.", ""),
            ]),
        ),
        2 => ("starter-screenshot", "Screenshot", 3, "image", steps(&[("screenshot", "", ""), ("open-file", "~/Pictures", "")])),
        3 => (
            "starter-timer",
            "Timer",
            1,
            "clock",
            steps(&[
                ("ask", "How many minutes?", "5"),
                ("calculate", "{Input} × 60", ""),
                ("wait", "{Result}", ""),
                ("show", "Time's up: {Input} minutes have passed.", ""),
            ]),
        ),
        4 => ("starter-work", "Start Work", 0, "bolt", steps(&[("open-app", "Files", ""), ("open-app", "Text", ""), ("open-app", "Terminal", "")])),
        5 => ("starter-sum", "Quick Sum", 5, "calculator", steps(&[("ask", "Which sum?", "12 × 7 + 3"), ("calculate", "{Input}", ""), ("show", "{Input} = {Result}", "")])),
        _ => (
            "starter-uptime",
            "How Long Have I Been On?",
            7,
            "moon",
            steps(&[("read-file", "/proc/uptime", ""), ("run-command", "awk '{printf \"%d hours %d minutes\", $1/3600, ($1%3600)/60}' /proc/uptime", ""), ("show", "Up for {Result}.", "")]),
        ),
    };
    Shortcut { id: id.into(), name: name.into(), color, icon: icon.into(), in_bar: true, steps: st }
}

/// What a running shortcut needs from whoever runs it.
pub trait Host {
    /// Asks a question; `None` if the person cancelled.
    fn ask(&mut self, question: &str, default: &str) -> Option<String>;
    /// Shows text and waits until it is dismissed; `false` if they chose Stop.
    fn show(&mut self, title: &str, text: &str) -> bool;
    /// Starts a program (a shell command line) without waiting for it.
    fn spawn(&mut self, cmd: &str);
    /// The step about to run (0-based).
    fn step(&mut self, _i: usize) {}
    /// Whether the person asked to stop.
    fn stopped(&self) -> bool {
        false
    }
}

#[derive(Debug, PartialEq)]
pub enum Outcome {
    Done(String),
    /// Stopped by Continue If, a cancelled question or the Stop button.
    Stopped,
}

pub struct Run {
    pub result: String,
    pub input: String,
    pub vars: BTreeMap<String, String>,
}

impl Run {
    /// `{Result}`, `{Input}`, `{Date}`, `{Time}` and variables, filled in.
    /// Unknown names stay as they are, braces and all.
    pub fn fill(&self, s: &str) -> String {
        let mut out = String::new();
        let mut rest = s;
        while let Some(open) = rest.find('{') {
            out.push_str(&rest[..open]);
            let after = &rest[open + 1..];
            match after.find('}') {
                Some(close) if !after[..close].contains('{') => {
                    let name = after[..close].trim();
                    match self.value(name) {
                        Some(v) => out.push_str(&v),
                        None => out.push_str(&rest[open..open + close + 2]),
                    }
                    rest = &after[close + 1..];
                }
                _ => {
                    out.push('{');
                    rest = after;
                }
            }
        }
        out.push_str(rest);
        out
    }

    fn value(&self, name: &str) -> Option<String> {
        let now = chrono::Local::now();
        match name.to_lowercase().as_str() {
            "result" => Some(self.result.clone()),
            "input" => Some(self.input.clone()),
            "date" => Some(now.format("%-d %B %Y").to_string()),
            "time" => Some(now.format("%-I:%M %p").to_string()),
            _ => self.vars.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.clone()),
        }
    }
}

/// `~` and `~/…` as the home folder.
pub fn expand(p: &str) -> PathBuf {
    let p = p.trim();
    if p == "~" {
        store::home()
    } else if let Some(rest) = p.strip_prefix("~/") {
        store::home().join(rest)
    } else {
        PathBuf::from(p)
    }
}

/// Runs a shortcut's steps in order.
pub fn run(sc: &Shortcut, host: &mut dyn Host) -> Result<Outcome, String> {
    let mut r = Run { result: String::new(), input: String::new(), vars: BTreeMap::new() };
    for (i, st) in sc.steps.iter().enumerate() {
        if host.stopped() {
            return Ok(Outcome::Stopped);
        }
        host.step(i);
        let title = action(&st.kind).map(|d| d.title).unwrap_or("Unknown action");
        match step(st, &mut r, host) {
            Ok(true) => {}
            Ok(false) => return Ok(Outcome::Stopped),
            Err(e) => return Err(format!("Step {} ({title}): {e}", i + 1)),
        }
    }
    Ok(Outcome::Done(r.result))
}

/// One step; `Ok(false)` stops the shortcut quietly.
fn step(st: &Step, r: &mut Run, host: &mut dyn Host) -> Result<bool, String> {
    let a = r.fill(&st.a);
    let b = r.fill(&st.b);
    match st.kind.as_str() {
        "open-app" => {
            let apps = crate::apps::load();
            let want = a.trim().to_lowercase();
            let app = apps
                .iter()
                .find(|x| x.name.to_lowercase() == want || x.id.to_lowercase() == want)
                .or_else(|| apps.iter().find(|x| x.name.to_lowercase().starts_with(&want) || x.generic.to_lowercase() == want))
                .ok_or_else(|| format!("no app called “{}”", a.trim()))?;
            host.spawn(&crate::apps::command(app));
        }
        "open-url" => {
            let url = a.trim();
            if url.is_empty() {
                return Err("there is no URL".into());
            }
            let url = if url.contains("://") || url.starts_with("about:") { url.to_string() } else { format!("https://{url}") };
            host.spawn(&format!("kalpa-browser {}", crate::platform::quote(&url)));
        }
        "search-web" => {
            let q: String = a
                .trim()
                .bytes()
                .map(|c| match c {
                    b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (c as char).to_string(),
                    b' ' => "+".into(),
                    _ => format!("%{c:02X}"),
                })
                .collect();
            host.spawn(&format!("kalpa-browser {}", crate::platform::quote(&format!("https://duckduckgo.com/?q={q}"))));
        }
        "text" => r.result = a,
        "calculate" => {
            let v = crate::calc::eval(&a, crate::calc::Angle::Degrees).map_err(|_| format!("can't work out “{a}”"))?;
            r.result = crate::calc::format(v);
        }
        "change-case" => {
            r.result = match st.a.as_str() {
                "lowercase" => r.result.to_lowercase(),
                "Title Case" => title_case(&r.result),
                _ => r.result.to_uppercase(),
            }
        }
        "count" => {
            let n = match st.a.as_str() {
                "Characters" => r.result.chars().count(),
                "Lines" => r.result.lines().count(),
                _ => r.result.split_whitespace().count(),
            };
            r.result = n.to_string();
        }
        "replace" => {
            if !a.is_empty() {
                r.result = r.result.replace(&a, &b);
            }
        }
        "date" => {
            let now = chrono::Local::now();
            r.result = match st.a.as_str() {
                "Date" => now.format("%-d %B %Y").to_string(),
                "Time" => now.format("%-I:%M %p").to_string(),
                "ISO 8601" => now.format("%Y-%m-%dT%H:%M:%S%:z").to_string(),
                _ => now.format("%-d %B %Y, %-I:%M %p").to_string(),
            }
        }
        "ask" => match host.ask(if a.trim().is_empty() { "Your answer?" } else { &a }, &b) {
            Some(ans) => {
                r.input = ans.clone();
                r.result = ans;
            }
            None => return Ok(false),
        },
        "show" => {
            if !host.show("Shortcut", &a) {
                return Ok(false);
            }
        }
        "set-var" => {
            let name = st.a.trim();
            if name.is_empty() {
                return Err("the variable has no name".into());
            }
            r.vars.insert(name.into(), b);
        }
        "if" => {
            let res = r.result.trim();
            let ok = match st.a.as_str() {
                "is" => res.eq_ignore_ascii_case(b.trim()),
                "is not" => !res.eq_ignore_ascii_case(b.trim()),
                "is empty" => res.is_empty(),
                "isn't empty" => !res.is_empty(),
                _ => res.to_lowercase().contains(&b.trim().to_lowercase()),
            };
            if !ok {
                return Ok(false);
            }
        }
        "wait" => {
            let secs: f64 = a.trim().replace(',', ".").parse().map_err(|_| format!("“{a}” isn't a number of seconds"))?;
            let end = Instant::now() + Duration::from_secs_f64(secs.clamp(0.0, 24.0 * 3600.0));
            while Instant::now() < end {
                if host.stopped() {
                    return Ok(false);
                }
                std::thread::sleep((end - Instant::now()).min(Duration::from_millis(100)));
            }
        }
        "run-command" => r.result = command(&a)?,
        "save-file" => {
            let p = expand(&a);
            if let Some(d) = p.parent() {
                std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
            }
            let res = if st.b == "Replace" {
                std::fs::write(&p, format!("{}\n", r.result))
            } else {
                use std::io::Write;
                std::fs::OpenOptions::new().create(true).append(true).open(&p).and_then(|mut f| writeln!(f, "{}", r.result))
            };
            res.map_err(|e| format!("can't write {}: {e}", p.display()))?;
        }
        "read-file" => {
            let p = expand(&a);
            r.result = std::fs::read_to_string(&p).map_err(|e| format!("can't read {}: {e}", p.display()))?.trim_end().to_string();
        }
        "open-file" => {
            let p = expand(&a);
            if !p.exists() {
                return Err(format!("{} doesn't exist", p.display()));
            }
            let q = crate::platform::quote(&p.to_string_lossy());
            host.spawn(&if p.is_dir() { format!("kalpa-files {q}") } else { format!("kalpa-text {q}") });
        }
        "screenshot" => {
            let dir = store::home().join("Pictures");
            std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
            let p = dir.join(chrono::Local::now().format("Screenshot %Y-%m-%d at %H.%M.%S.png").to_string());
            let ok = Command::new("grim").arg(&p).status().map_err(|_| "taking screenshots needs grim, which isn't installed".to_string())?;
            if !ok.success() {
                return Err("the screen couldn't be captured".into());
            }
            r.result = p.to_string_lossy().into_owned();
        }
        "volume" => {
            let v: f32 = a.trim().trim_end_matches('%').parse().map_err(|_| format!("“{a}” isn't a volume from 0 to 100"))?;
            if crate::sysinfo::sound_cards() == 0 {
                return Err("this computer has no sound card".into());
            }
            crate::sysinfo::set_volume(v / 100.0);
        }
        "power" => crate::sysinfo::power(if st.a == "Shut down" { "poweroff" } else { "reboot" })?,
        other => return Err(format!("this version of Shortcuts doesn't know “{other}”")),
    }
    Ok(true)
}

fn title_case(s: &str) -> String {
    s.split(' ')
        .map(|w| {
            let mut c = w.chars();
            match c.next() {
                Some(f) => f.to_uppercase().collect::<String>() + &c.as_str().to_lowercase(),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Runs a command line for up to a minute; its output, trimmed.
fn command(cmd: &str) -> Result<String, String> {
    let mut child = Command::new("/bin/sh")
        .arg("-c")
        .arg(cmd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    let mut out = child.stdout.take().unwrap();
    let mut err = child.stderr.take().unwrap();
    let reader = std::thread::spawn(move || {
        let mut s = Vec::new();
        let _ = out.read_to_end(&mut s);
        s
    });
    let ereader = std::thread::spawn(move || {
        let mut s = Vec::new();
        let _ = err.read_to_end(&mut s);
        s
    });
    let end = Instant::now() + Duration::from_secs(60);
    let status = loop {
        if let Some(s) = child.try_wait().map_err(|e| e.to_string())? {
            break s;
        }
        if Instant::now() > end {
            let _ = child.kill();
            let _ = child.wait();
            return Err("the command took longer than a minute".into());
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    let out = String::from_utf8_lossy(&reader.join().unwrap_or_default()).trim_end().to_string();
    if !status.success() {
        let e = String::from_utf8_lossy(&ereader.join().unwrap_or_default()).trim().to_string();
        return Err(if e.is_empty() { format!("the command failed ({status})") } else { e.lines().last().unwrap_or("").to_string() });
    }
    Ok(out)
}

/// The path of one of `ICONS` (or of any icon in ui/icons.slint).
pub fn icon_path(icons: &crate::Icons, name: &str) -> slint::SharedString {
    match name {
        "globe" => icons.get_globe(),
        "terminal" => icons.get_terminal(),
        "doc-text" => icons.get_doc_text(),
        "doc" => icons.get_doc(),
        "calculator" => icons.get_calculator(),
        "clock" => icons.get_clock(),
        "calendar" => icons.get_calendar(),
        "folder" => icons.get_folder(),
        "image" => icons.get_image(),
        "music" => icons.get_music(),
        "power" => icons.get_power(),
        "moon" => icons.get_moon(),
        "bolt" => icons.get_bolt(),
        "play" => icons.get_play(),
        "keyboard" => icons.get_keyboard(),
        "search" => icons.get_search(),
        "gear" => icons.get_gear(),
        "volume" => icons.get_volume(),
        "grid" => icons.get_grid(),
        "list" => icons.get_list(),
        "pencil" => icons.get_pencil(),
        "eye" => icons.get_eye(),
        "forward" => icons.get_forward(),
        "stopwatch" => icons.get_stopwatch(),
        "save" => icons.get_save(),
        _ => icons.get_sparkle(),
    }
}

pub fn color(i: usize) -> slint::Color {
    let c = COLORS[i % COLORS.len()];
    slint::Color::from_rgb_u8((c >> 16) as u8, (c >> 8) as u8, c as u8)
}

/// A shortcut by id, or else by name (any case).
pub fn find<'a>(lib: &'a Library, key: &str) -> Option<&'a Shortcut> {
    lib.shortcuts.iter().find(|s| s.id == key).or_else(|| lib.shortcuts.iter().find(|s| s.name.eq_ignore_ascii_case(key)))
}

/// "3 actions", "1 action", "No actions".
pub fn count_text(n: usize) -> String {
    match n {
        0 => "No actions".into(),
        1 => "1 action".into(),
        n => format!("{n} actions"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Fake {
        answers: Vec<Option<String>>,
        shown: Vec<String>,
        spawned: Vec<String>,
    }

    impl Host for Fake {
        fn ask(&mut self, _: &str, _: &str) -> Option<String> {
            if self.answers.is_empty() {
                None
            } else {
                self.answers.remove(0)
            }
        }
        fn show(&mut self, _: &str, text: &str) -> bool {
            self.shown.push(text.into());
            true
        }
        fn spawn(&mut self, cmd: &str) {
            self.spawned.push(cmd.into());
        }
    }

    fn sc(v: &[(&str, &str, &str)]) -> Shortcut {
        Shortcut { id: "t".into(), name: "Test".into(), steps: steps(v), ..Default::default() }
    }

    #[test]
    fn results_flow_into_the_next_step() {
        let mut h = Fake { answers: vec![Some("4".into())], ..Default::default() };
        let s = sc(&[("ask", "n?", ""), ("calculate", "{Input} × 3 + 1", ""), ("show", "{Input} gives {Result}", "")]);
        assert_eq!(run(&s, &mut h), Ok(Outcome::Done("13".into())));
        assert_eq!(h.shown, vec!["4 gives 13"]);
    }

    #[test]
    fn variables_and_unknown_names() {
        let mut h = Fake::default();
        let s = sc(&[("text", "Kalpa", ""), ("set-var", "OS", "{Result}"), ("text", "{os} and {Nope} and {", "")]);
        assert_eq!(run(&s, &mut h), Ok(Outcome::Done("Kalpa and {Nope} and {".into())));
    }

    #[test]
    fn text_actions() {
        let mut h = Fake::default();
        let s = sc(&[("text", "the quick brown fox", ""), ("replace", "quick", "slow"), ("change-case", "Title Case", "")]);
        assert_eq!(run(&s, &mut h), Ok(Outcome::Done("The Slow Brown Fox".into())));
        let s = sc(&[("text", "the quick brown fox", ""), ("count", "Words", "")]);
        assert_eq!(run(&s, &mut h), Ok(Outcome::Done("4".into())));
    }

    #[test]
    fn continue_if_and_cancel_stop_quietly() {
        let mut h = Fake::default();
        let s = sc(&[("text", "hello", ""), ("if", "contains", "ELL"), ("text", "went on", "")]);
        assert_eq!(run(&s, &mut h), Ok(Outcome::Done("went on".into())));
        let s = sc(&[("text", "hello", ""), ("if", "is", "bye"), ("show", "never", "")]);
        assert_eq!(run(&s, &mut h), Ok(Outcome::Stopped));
        assert!(h.shown.is_empty());
        let s = sc(&[("ask", "?", ""), ("show", "never", "")]);
        assert_eq!(run(&s, &mut h), Ok(Outcome::Stopped));
    }

    #[test]
    fn errors_name_the_step() {
        let mut h = Fake::default();
        let s = sc(&[("text", "x", ""), ("calculate", "2 +", "")]);
        assert_eq!(run(&s, &mut h), Err("Step 2 (Calculate): can't work out “2 +”".into()));
    }

    #[test]
    fn commands_and_web() {
        let mut h = Fake::default();
        let s = sc(&[("run-command", "printf 'a b'", ""), ("search-web", "{Result} & c", "")]);
        assert_eq!(run(&s, &mut h), Ok(Outcome::Done("a b".into())));
        assert_eq!(h.spawned, vec!["kalpa-browser 'https://duckduckgo.com/?q=a+b+%26+c'"]);
        let s = sc(&[("run-command", "echo oops >&2; exit 3", "")]);
        assert_eq!(run(&s, &mut h), Err("Step 1 (Run Command): oops".into()));
    }

    #[test]
    fn files() {
        let dir = std::env::temp_dir().join(format!("kalpa-sc-{}", std::process::id()));
        let f = dir.join("n.txt");
        let fs = f.to_string_lossy().into_owned();
        let mut h = Fake::default();
        let s = sc(&[("text", "one", ""), ("save-file", &fs, "Append"), ("text", "two", ""), ("save-file", &fs, "Append"), ("read-file", &fs, "")]);
        assert_eq!(run(&s, &mut h), Ok(Outcome::Done("one\ntwo".into())));
        let s = sc(&[("text", "three", ""), ("save-file", &fs, "Replace"), ("read-file", &fs, "")]);
        assert_eq!(run(&s, &mut h), Ok(Outcome::Done("three".into())));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn starters_use_known_actions() {
        for (s, _) in starters() {
            for st in &s.steps {
                assert!(action(&st.kind).is_some(), "{}: {}", s.name, st.kind);
            }
            assert!(ICONS.contains(&s.icon.as_str()), "{}", s.icon);
            assert!(s.color < COLORS.len());
        }
        for a in ACTIONS {
            assert!(CATEGORIES.iter().any(|(c, _)| *c == a.category), "{}", a.kind);
            for f in [a.a, a.b] {
                if let Field::Choice(_, items) = f {
                    assert!(items.contains(&a.a_default) || items.contains(&a.b_default), "{}", a.kind);
                }
            }
        }
    }
}
