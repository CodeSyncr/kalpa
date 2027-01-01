//! Extensions that have code, as a window sees them. They run in a helper process (see `host`), which starts when the first
//! one is needed and ends with the window. Extensions that someone allowed to do what programs may have a second one. It hears what the window shows. Marks on the text, items in the status bar,
//! output and questions come back.
use crate::{buffer::{Buffer, Cut}, config::{self, Settings}, css, extensions::{self, Extension, Installed, Support}, host, icons::icon, lsp, output, palette::{self, Palette, Pic}, theme::{self, Ui, ui}, workspace::*};
use futures::{StreamExt, channel::{mpsc, oneshot}};
use gpui::{prelude::*, *};
use ropey::Rope;
use serde::Deserialize;
use serde_json::{Map, Value, json};
use std::{cell::Cell, collections::{BTreeSet, HashMap, HashSet}, io::{BufRead, BufReader, BufWriter, Write}, path::PathBuf, process::Stdio, rc::Rc, sync::{Mutex, mpsc::{Sender, channel}}, time::{Duration, Instant, SystemTime}};

// ---- marks on the text ----

/// How an extension marks text.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Look { pub back: Option<Hsla>, pub color: Option<Hsla>, /// The widths of the border at the top, the right, the bottom and the left.
    pub edge: Option<[f32; 4]>, pub edge_color: Option<Hsla>, pub dashed: bool, pub round: f32, pub bold: Option<bool>, pub italic: Option<bool>, pub under: bool, pub strike: bool, pub fade: Option<f32>, pub whole: bool,
    /// On the scrollbar: the colour, and the thirds of its width.
    pub bar: Option<(Hsla, u64)> }
impl Look {
    /// From what `createTextEditorDecorationType` was given, which is mostly CSS.
    fn read(css: &Value, dark: bool, named: &dyn Fn(&str) -> Option<Hsla>) -> Look {
        let own = &css[if dark { "dark" } else { "light" }];
        let get = |k: &str| own.get(k).or(css.get(k)).filter(|v| !v.is_null());
        let text = |k: &str| get(k).and_then(Value::as_str);
        // A colour of the theme comes with its name.
        let color = |k: &str| get(k).and_then(|v| hue(v, named));
        let mut l = Look { back: color("backgroundColor"), color: color("color"), whole: get("isWholeLine") == Some(&Value::Bool(true)), ..Default::default() };
        let (mut wide, mut style) = (None, "none".to_string());
        for k in ["outline", "border"] { if let Some(s) = text(k) { (wide, style, l.edge_color) = border(s); } }
        for k in ["outline", "border"] {
            wide = text(&format!("{k}Width")).and_then(sides).or(wide);
            style = text(&format!("{k}Style")).map_or(style, String::from);
            l.edge_color = color(&format!("{k}Color")).or(l.edge_color);
        }
        if !matches!(style.as_str(), "none" | "hidden") { l.edge = Some(wide.unwrap_or([3.; 4])); }
        l.dashed = matches!(style.as_str(), "dashed" | "dotted");
        l.round = text("borderRadius").and_then(sides).map_or(0., |s| s[0]);
        l.bold = text("fontWeight").map(|w| matches!(w, "bold" | "bolder") || w.parse::<u32>().is_ok_and(|w| w >= 600));
        l.italic = text("fontStyle").map(|s| s != "normal");
        let line = text("textDecoration").unwrap_or("");
        (l.under, l.strike) = (line.contains("underline"), line.contains("line-through"));
        l.fade = text("opacity").and_then(|s| s.parse().ok());
        l.bar = color("overviewRulerColor").map(|c| (c, get("overviewRulerLane").and_then(Value::as_u64).unwrap_or(2)));
        l
    }
    /// Whether the letters themselves change.
    pub fn letters(&self) -> bool { self.color.is_some() || self.bold.is_some() || self.italic.is_some() || self.under || self.strike || self.fade.is_some() }
    pub fn dress(&self, r: &mut TextRun) {
        if let Some(c) = self.color { r.color = c; }
        if let Some(f) = self.fade { r.color = r.color.opacity(f); }
        if let Some(b) = self.bold { r.font.weight = if b { FontWeight::BOLD } else { FontWeight::NORMAL }; }
        if let Some(i) = self.italic { r.font.style = if i { FontStyle::Italic } else { FontStyle::Normal }; }
        if self.under { r.underline = Some(UnderlineStyle { thickness: px(1.), color: Some(r.color), wavy: false }); }
        if self.strike { r.strikethrough = Some(StrikethroughStyle { thickness: px(1.), color: Some(r.color) }); }
    }
}
fn hue(v: &Value, named: &dyn Fn(&str) -> Option<Hsla>) -> Option<Hsla> { match v["id"].as_str() { Some(id) => named(id), None => v.as_str().and_then(css::color) } }
/// `1px`, `0 0 0 2px` or `thin`, for the top, the right, the bottom and the left.
fn sides(s: &str) -> Option<[f32; 4]> {
    let v: Option<Vec<f32>> = s.split_whitespace().map(|w| match w { "thin" => Some(1.), "medium" => Some(3.), "thick" => Some(5.), _ => w.trim_end_matches("px").parse().ok() }).collect();
    Some(match v?[..] { [a] => [a; 4], [a, b] => [a, b, a, b], [a, b, c] => [a, b, c, b], [a, b, c, d] => [a, b, c, d], _ => return None })
}
/// `1px solid rgb(1, 2, 3)`, in any order.
fn border(s: &str) -> (Option<[f32; 4]>, String, Option<Hsla>) {
    let (mut wide, mut style, mut color) = (None, "none".to_string(), None);
    // A colour that is a function can have spaces in it.
    let fun = s.find('(').and_then(|i| Some((s[..i].rfind(' ').map_or(0, |n| n + 1), i + s[i..].find(')')? + 1)));
    let rest = match fun { Some((a, z)) => { color = css::color(&s[a..z]); format!("{} {}", &s[..a], &s[z..]) } None => s.into() };
    for w in rest.split_whitespace() {
        if let Some(n) = sides(w) { wide = Some(n); } else if matches!(w, "none" | "hidden" | "solid" | "dashed" | "dotted" | "double" | "groove" | "ridge" | "inset" | "outset") { style = w.into(); } else { color = css::color(w).or(color); }
    }
    (wide, style, color)
}

type Looks = Rc<[Look; 2]>;
/// What was marked in one way in one editor: from where to where, in order, by character.
#[derive(Clone)]
pub struct Layer { pub editor: u64, pub style: u64, looks: Looks, pub at: Vec<(u32, u32)>, longest: u32 }
impl Layer {
    pub fn new(editor: u64, style: u64, looks: Looks, at: Vec<(u32, u32)>) -> Self { let longest = longest(&at); Layer { editor, style, looks, at, longest } }
    pub fn look(&self, dark: bool) -> &Look { &self.looks[dark as usize] }
    /// The text changed at `at`: `del` characters went, and `ins` came.
    pub fn moved(&mut self, at: usize, del: usize, ins: usize) { moved(&mut self.at, &mut self.longest, Cut { at, del, ins }); }
    /// Those that reach into a part of the text.
    pub fn within(&self, a: usize, z: usize) -> impl Iterator<Item = (usize, usize)> + '_ {
        let from = self.at.partition_point(|r| ((r.0 + self.longest) as usize) < a);
        self.at[from..].iter().map(|r| (r.0 as usize, r.1 as usize)).take_while(move |r| r.0 < z).filter(move |r| r.1 > a)
    }
}
fn longest(v: &[(u32, u32)]) -> u32 { v.iter().map(|r| r.1 - r.0).max().unwrap_or(0) }
/// Marks go along with their text. They don't grow at their ends, and end when all of their text is gone.
fn moved(v: &mut Vec<(u32, u32)>, longest: &mut u32, c: Cut) {
    let (at, end, ins) = (c.at as u32, (c.at + c.del) as u32, c.ins as u32);
    let from = v.partition_point(|r| r.0 + *longest < at);
    let mut gone = false;
    for r in &mut v[from..] {
        r.0 = if r.0 >= end { r.0 - (end - at) + ins } else if r.0 >= at { at + ins } else { r.0 };
        r.1 = if r.1 <= at { r.1 } else if r.1 <= end { at } else { r.1 - (end - at) + ins };
        if r.1 > r.0 { *longest = (*longest).max(r.1 - r.0); } else { gone = true; }
    }
    if gone { v.retain(|r| r.1 > r.0); }
}
#[derive(Deserialize)]
struct Marks { editor: u64, style: u64, version: u64, at: Vec<i64> }
/// Where marks are now, by character. The text they were made for may have changed since. Nothing if that is too long ago.
fn ranges(b: &Buffer, m: &Marks) -> Option<Vec<(u32, u32)>> {
    let mut at = 0;
    let mut v: Vec<(u32, u32)> = m.at.chunks_exact(2).map(|d| { at += d[0]; (at.max(0) as u32, (at + d[1]).max(0) as u32) }).filter(|r| r.0 < r.1).collect();
    if !v.is_sorted() { v.sort_unstable(); }
    let mut n = longest(&v);
    for c in b.cuts(m.version)? { moved(&mut v, &mut n, c); }
    let (units, all) = (b.rope.len_utf16_cu(), b.rope.len_chars());
    // Without emoji the two ways of counting are the same.
    let to = |u: u32| if units == all { u.min(all as u32) } else { b.rope.utf16_cu_to_char((u as usize).min(units)) as u32 };
    for r in &mut v { *r = (to(r.0), to(r.1)); }
    v.retain(|r| r.0 < r.1);
    Some(v)
}

// ---- the helper ----

enum Line { Json(Value), Text(Value, Rope), End }
enum News { Marks(Marks), Said(Value), End(Option<i32>) }
/// What the helper knows of a text.
struct Doc { version: u64, mtime: Option<SystemTime>, lang: String, units: usize, buf: usize }
struct Helper { out: Sender<Line>, run: u64, folders: Vec<PathBuf>, settings: Map<String, Value>, dark: bool, docs: HashMap<String, Doc>, editors: Value, sels: HashMap<u64, Value>, /// The trees that it knows to be in sight.
    shown: Vec<&'static str>, theme: String, /// Whether any extension listens to what happens to texts, and to the cursor.
    want: (bool, bool), /// The same for files that change on the disk.
    files: bool, _hear: Task<()> }
impl Drop for Helper { fn drop(&mut self) { let _ = self.out.send(Line::End); } }
/// An item in the status bar.
struct Shown { n: u64, by: String, left: bool, priority: f64, text: String, tip: String, command: Option<String>, args: Vec<Value>, color: Value }
/// What an extension wrote to an output channel of its own.
pub struct Channel { free: bool, pub name: String, pub text: String, pub rev: u64 }
#[derive(Default)]
pub struct Plugins { /// The usual helper, which can only read, and the one for extensions that are allowed more.
    helpers: [Option<Helper>; 2], runs: u64, /// The list of installed extensions that was looked at last, and those in it that have code.
    seen: usize, set: Vec<String>, stopped: HashSet<String>, /// Extensions that wait for leave, and what they were meant to do.
    asked: HashSet<String>, leave: Vec<(String, Option<(String, Vec<Value>)>)>, ends: Vec<Instant>, /// How marks look, and what that was made from.
    styles: HashMap<u64, (Value, Looks)>, /// The folder that extensions keep things for.
    home: Option<PathBuf>, /// What extensions add to the side bar and to menus, the trees there, and what they say for the conditions of menus.
    tidying: HashMap<u64, (bool, oneshot::Sender<Value>)>, asks: u64,
    pub offer: crate::views::Offer, pub views: HashMap<&'static str, crate::views::View>, pub facts: HashMap<String, Value>, status: Vec<Shown>, pub said: Vec<Channel> }

/// A question of an extension. If it is put away, no answer is the answer.
pub struct Answer { n: u64, to: To, done: Cell<bool> }
enum To { /// A helper that waits for it, and whether it is the one with more rights.
    Helper(Sender<Line>, bool), Here(Box<dyn Fn(Value)>) }
impl Answer {
    fn send(&self, m: Value) { if !self.done.replace(true) { match &self.to { To::Helper(out, _) => { let _ = out.send(Line::Json(m)); } To::Here(f) => f(m["value"].clone()) } } }
    fn of(&self, free: bool) -> bool { matches!(self.to, To::Helper(_, f) if f == free) }
    pub fn give(&self, v: Value) { self.send(json!({"t":"answer","n":self.n,"value":v})); }
    fn refuse(&self, why: String) { self.send(json!({"t":"answer","n":self.n,"error":why})); }
}
impl Drop for Answer { fn drop(&mut self) { self.give(Value::Null); } }

impl Helper {
    fn say(&self, m: Value) { let _ = self.out.send(Line::Json(m)); }
    /// Makes the helper's copy of a text the same as ours.
    fn text(&mut self, uri: &str, b: &Buffer, buf: usize) {
        let (lang, units) = (theme::lang_id(&b.lang), b.rope.len_utf16_cu());
        let now = Doc { version: b.version, mtime: b.mtime, lang: lang.into(), units, buf };
        match self.docs.get(uri) {
            Some(d) if d.buf == buf && d.lang == lang => {
                if d.version != b.version {
                    let c = b.cut(d.version).unwrap_or(Cut { at: 0, del: d.units, ins: units });
                    let text = b.rope.slice(b.rope.utf16_cu_to_char(c.at)..b.rope.utf16_cu_to_char(c.at + c.ins)).to_string();
                    self.say(json!({"t":"edit","uri":uri,"lang":lang,"version":b.version,"dirty":b.dirty(),"at":c.at,"del":c.del,"text":text}));
                }
                if d.mtime != b.mtime && !b.dirty() { self.say(json!({"t":"saved","uri":uri})); }
                if d.version == b.version && d.mtime == b.mtime { return; }
            }
            old => {
                if old.is_some() { self.say(json!({"t":"close","uri":uri})); }
                let _ = self.out.send(Line::Text(json!({"t":"open","uri":uri,"lang":lang,"version":b.version,"dirty":b.dirty()}), b.rope.clone()));
            }
        }
        self.docs.insert(uri.into(), now);
    }
}

fn uri_of(b: &Buffer, buf: usize) -> String { b.path.as_ref().map_or_else(|| format!("untitled:Untitled-{buf:x}"), |p| lsp::uri(p)) }

/// The installed extensions that have code which runs here.
pub fn running(set: &Installed) -> Vec<Rc<Extension>> { set.0.iter().filter(|e| !e.builtin && e.support() == Support::Runs && ![crate::tailwind::ID, crate::eslint::ID].contains(&&*e.id())).cloned().collect() }
/// Things that come from the helper with more rights have numbers from here on.
const FREE: u64 = 1 << 40;
pub fn name_by(id: &str, cx: &App) -> String { cx.global::<Installed>().0.iter().find(|e| e.id() == id).map_or(id.into(), |e| e.name()) }

/// Names from extensions that last as long as the app, each kept only once.
pub fn lasting(s: &str) -> &'static str {
    static NAMES: Mutex<BTreeSet<&'static str>> = Mutex::new(BTreeSet::new());
    let mut g = NAMES.lock().unwrap();
    match g.get(s) { Some(s) => *s, None => { let s: &'static str = Box::leak(s.into()); g.insert(s); s } }
}
/// Where an extension keeps its things, and what those for one set of folders are called.
fn store(id: &str) -> PathBuf { config::data_dir().join("extension-data").join(id.replace('/', "_")) }
fn here(roots: &[PathBuf]) -> String { let mut h = 0xcbf29ce484222325u64; for b in roots.iter().flat_map(|r| r.as_os_str().as_encoded_bytes().iter().chain(&[0])) { h = (h ^ *b as u64).wrapping_mul(0x100000001b3); } format!("here-{h:016x}") }

static COMMANDS: Mutex<Vec<(&'static str, &'static str)>> = Mutex::new(vec![]);
/// The commands that extensions add, with their names.
pub fn commands() -> Vec<(&'static str, &'static str)> { COMMANDS.lock().unwrap().clone() }
/// Looks for commands in what is installed. Says whether they are others than before.
pub fn learn(set: &Installed) -> bool {
    crate::kit::learn(set);
    let mut v = vec![];
    for e in running(set) { for c in e.contrib("commands") {
        let (Some(id), Some(t)) = (c["command"].as_str(), c["title"].as_str().or(c["title"]["value"].as_str())) else { continue };
        let up = c["category"].as_str().map_or(String::new(), |c| format!("{}: ", e.nls(c)));
        v.push((lasting(id), lasting(&format!("{up}{}", e.nls(t)))));
    } }
    let mut g = COMMANDS.lock().unwrap();
    let new = *g != v;
    *g = v;
    new
}
/// VS Code's names for languages, by the end of a file's name or by all of it.
fn languages(set: &Installed) -> Map<String, Value> {
    let mut m = Map::new();
    for l in set.0.iter().flat_map(|e| e.contrib("languages")) {
        for k in ["extensions", "filenames"] { for x in l[k].as_array().into_iter().flatten().filter_map(Value::as_str) { m.entry(x.to_lowercase()).or_insert(l["id"].clone()); } }
    }
    m
}
/// Changes to a text, counted in UTF-16, as changes by character. Nothing if two of them touch the same letters.
pub fn edits(t: &Rope, v: &Value) -> Option<Vec<(std::ops::Range<usize>, String)>> {
    let to = |n: u64| t.utf16_cu_to_char((n as usize).min(t.len_utf16_cu()));
    let mut v = v.as_array()?.iter().map(|e| { let (a, z) = (to(e[0].as_u64()?), to(e[1].as_u64()?)); (a <= z).then(|| (a..z, e[2].as_str().unwrap_or("").to_string())) }).collect::<Option<Vec<_>>>()?;
    v.sort_by_key(|e| (e.0.start, e.0.end));
    v.windows(2).all(|w| w[0].0.end <= w[1].0.start).then_some(v)
}
/// Text with icons in it, which are written `$(name)`.
fn pieces(s: &str) -> Vec<Result<&str, &str>> {
    let (mut v, mut s) = (vec![], s);
    while let Some(i) = s.find("$(") && let Some(n) = s[i..].find(')') {
        if !s[..i].trim().is_empty() { v.push(Err(s[..i].trim())); }
        v.push(Ok(s[i + 2..i + n].split('~').next().unwrap_or("")));
        s = &s[i + n + 1..];
    }
    if !s.trim().is_empty() { v.push(Err(s.trim())); }
    v
}

impl Workspace {
    /// Looks at what is installed, and starts or restarts the helper if other extensions with code are there now.
    pub fn plugins_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.wind_turned(cx);
        self.lint_turned(cx);
        self.kits_turned(cx);
        let all = cx.global::<Installed>();
        self.plugins.seen = all.0.as_ptr() as usize;
        let set: Vec<String> = running(all).iter().map(|e| format!("{} {} {}", e.id(), e.text("version"), extensions::needs_leave(&e.id()) && extensions::leave(&e.id()) == Some(true))).collect();
        // What they keep belongs to the first folder, so with another one they start again.
        let home = self.roots.first().cloned();
        if set == self.plugins.set && home == self.plugins.home { return; }
        (self.plugins.set, self.plugins.home) = (set, home);
        self.restart_plugins(window, cx);
    }
    pub fn restart_plugins(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for free in [false, true] { self.end_plugins(free, cx); }
        self.plugins.asked.clear();
        self.plugins.stopped.clear();
        self.plugins.ends.clear();
        self.look_at_offer(cx);
        self.start_plugins(window, cx);
    }
    fn look_at_offer(&mut self, cx: &App) { let o = crate::views::Offer::read(cx.global::<Installed>(), |id| self.plugins.stopped.contains(id)); self.plugins.offer = o; }
    /// Takes away a helper and all that came from it.
    fn end_plugins(&mut self, free: bool, cx: &mut Context<Self>) {
        let p = &mut self.plugins;
        p.helpers[free as usize] = None;
        p.tidying.retain(|_, t| t.0 != free);
        p.styles.retain(|n, _| (*n >= FREE) != free);
        p.status.retain(|s| (s.n >= FREE) != free);
        p.said.retain(|c| c.free != free);
        let gone: Vec<_> = p.views.keys().copied().filter(|v| p.offer.owner(v).is_none_or(|s| extensions::needs_leave(&s.by) == free)).collect();
        for v in gone { p.views.remove(v); }
        if free { p.facts.clear(); }
        self.toasts.retain(|t| t.ask.as_ref().is_none_or(|a| !a.answer.of(free)));
        for e in self.editors() { e.update(cx, |e, cx| { let mut b = e.buf.borrow_mut(); let n = b.layers.len(); b.layers.retain(|l| l.style >= crate::tailwind::TINT || (l.style >= FREE) != free); if b.layers.len() != n { cx.notify(); } }); }
        cx.notify();
    }
    /// Starts the extensions that want to run from the beginning. Others wait for their commands.
    fn start_plugins(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for free in [false, true] { self.start_some(free, window, cx); }
    }
    fn start_some(&mut self, free: bool, window: &mut Window, cx: &mut Context<Self>) {
        let due: Vec<(String, String)> = running(cx.global()).iter().filter(|e| extensions::needs_leave(&e.id()) == free).filter(|e| e.manifest["activationEvents"].as_array().is_some_and(|v| v.iter().any(|a| a == "*" || a == "onStartupFinished"))).map(|e| (e.id(), e.name())).filter(|(i, _)| !self.plugins.stopped.contains(i)).collect();
        // Those that need it ask first. The rest goes on meanwhile.
        let due: Vec<String> = due.into_iter().filter(|(id, name)| !free || match extensions::leave(id) { Some(y) => y, None => { self.ask_leave(id, name, None, cx); false } }).map(|d| d.0).collect();
        if due.is_empty() || !self.plugins_up(free, window, cx) { return; }
        self.tell_plugins(true, cx);
        if let Some(h) = &self.plugins.helpers[free as usize] { for id in due { h.say(json!({"t":"wake","id":id})); } }
    }
    /// Starts one that waited for something that is wanted now.
    pub fn wake_plugin(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let free = extensions::needs_leave(id);
        if self.plugins.stopped.contains(id) || !self.plugins_up(free, window, cx) { return; }
        self.tell_plugins(true, cx);
        self.plugins.say(free, json!({"t":"wake","id":id}));
    }
    /// Asks whether an extension may do what programs may, and then starts it, with the command it was wanted for if there is one.
    pub fn ask_leave(&mut self, id: &str, name: &str, then: Option<(String, Vec<Value>)>, cx: &mut Context<Self>) {
        // One question is enough. A command that was chosen asks again.
        if !self.plugins.asked.insert(id.into()) && then.is_none() { return; }
        let (this, id, by) = (cx.entity().downgrade(), id.to_string(), SharedString::from(name.to_string()));
        let app = cx.to_async();
        let answer = Answer { n: 0, done: Cell::new(false), to: To::Here(Box::new(move |v| {
            let Some(n) = v.as_u64() else { return };
            let (this, id, then) = (this.clone(), id.clone(), then.clone());
            app.spawn(async move |cx| { let _ = this.update(cx, |w, cx| {
                extensions::set_leave(&id, Some(n == 0));
                w.plugins.leave.push((id, then));
                cx.notify();
            }); }).detach();
        })) };
        self.toasts.retain(|t| t.ask.as_ref().is_none_or(|a| !(matches!(a.answer.to, To::Here(_)) && a.by == by)));
        self.put_toast(format!("Allow {name} to run? It can change your files, start programs and use the network, as in VS Code. Allow it only if you trust who made it"), false, Some(Ask { by, items: vec!["Allow".into(), "Don't allow".into()], answer: Rc::new(answer) }), cx);
    }
    /// Allows an extension to run, or no longer, in every window.
    pub fn change_leave(&mut self, id: &str, yes: bool, cx: &mut Context<Self>) {
        extensions::set_leave(id, Some(yes));
        // The question is answered with that.
        let by = name_by(id, cx);
        self.toasts.retain(|t| t.ask.as_ref().is_none_or(|a| !(matches!(a.answer.to, To::Here(_)) && a.by.as_ref() == by)));
        // Each window looks again once the list is a new one.
        let all = cx.global::<Installed>().0.clone();
        cx.set_global(Installed(all));
        cx.refresh_windows();
    }
    /// Does what was waiting for an answer, in this window and in others.
    pub fn leave_given(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for (id, then) in std::mem::take(&mut self.plugins.leave) {
            if extensions::leave(&id) != Some(true) { continue; }
            if id == crate::tailwind::ID { self.wind_turned(cx); continue; }
            if crate::kit::asks(&id) { self.kits_turned(cx); continue; }
            if id == crate::eslint::ID { self.lint_turned(cx); continue; }
            // The helper knows its extensions from its start.
            self.end_plugins(true, cx);
            self.look_at_offer(cx);
            self.start_some(true, window, cx);
            if let Some((c, args)) = then { self.run_plugin(Some(id), &c, args, window, cx); }
        }
    }
    /// Sees to it that a helper runs.
    fn plugins_up(&mut self, free: bool, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.plugins.helpers[free as usize].is_some() { return true; }
        let all = cx.global::<Installed>();
        let list: Vec<_> = running(all).into_iter().filter(|e| !self.plugins.stopped.contains(&e.id()) && extensions::needs_leave(&e.id()) == free && (!free || extensions::leave(&e.id()) == Some(true))).collect();
        let (langs, mut defaults): (_, Map<String, Value>) = (languages(all), serde_json::from_str(config::DEFAULTS).unwrap());
        for e in &list { defaults.extend(e.settings()); }
        let start = || -> std::io::Result<_> { let mut c = std::process::Command::new(std::env::current_exe()?); c.args([host::ARG, &host::version()]).env_clear().current_dir("/"); #[cfg(windows)] c.env("SystemRoot", std::env::var_os("SystemRoot").unwrap_or_default()); #[cfg(windows)] std::os::windows::process::CommandExt::creation_flags(&mut c, 0x0800_0000); if free { c.arg(host::OPEN).envs(config::shell_env()).current_dir(config::home()); } c.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn() };
        let mut child = match start() { Ok(c) => c, Err(e) => { self.toast(format!("Extensions can't run: {e}"), true, cx); return false; } };
        let (stdin, stdout, stderr) = (child.stdin.take().unwrap(), child.stdout.take().unwrap(), child.stderr.take().unwrap());
        std::thread::spawn(move || for l in BufReader::new(stderr).lines() { let Ok(l) = l else { break }; output::say("Extensions", &l); });
        let (out, rx) = channel::<Line>();
        std::thread::spawn(move || {
            let mut w = BufWriter::new(stdin);
            for l in rx {
                let m = match l { Line::Json(m) => m, Line::Text(mut m, t) => { m["text"] = t.to_string().into(); m } Line::End => break };
                if serde_json::to_writer(&mut w, &m).is_err() || w.write_all(b"\n").and_then(|_| w.flush()).is_err() { break; }
            }
        });
        let (tx, mut news) = mpsc::unbounded();
        std::thread::spawn(move || {
            for l in BufReader::new(stdout).lines() {
                let Ok(l) = l else { break };
                // There can be a hundred thousand numbers in one of these.
                let n = if l.starts_with(r#"{"t":"marks""#) { serde_json::from_str(&l).map(News::Marks) } else { serde_json::from_str(&l).map(News::Said) };
                match n { Ok(n) => if tx.unbounded_send(n).is_err() { break }, Err(e) => output::say("Extensions", &format!("A message couldn't be read: {e}")) }
            }
            let _ = tx.unbounded_send(News::End(child.wait().ok().and_then(|s| s.code())));
        });
        self.plugins.runs += 1;
        let run = self.plugins.runs;
        let _hear = cx.spawn_in(window, async move |this, cx| while let Some(n) = news.next().await {
            let mut v = vec![n];
            while let Ok(n) = news.try_recv() { v.push(n); }
            if this.update_in(cx, |w, window, cx| for n in v { if w.plugins.helpers[free as usize].as_ref().is_some_and(|h| h.run == run) { w.plugin_news(n, free, window, cx); } }).is_err() { return; }
        });
        let (folders, settings, dark) = (self.roots.clone(), Settings::get(cx).map.clone(), ui(cx).dark);
        let here = here(&self.roots);
        let h = Helper { out, run, folders, settings, dark, docs: Default::default(), editors: Value::Null, sels: Default::default(), shown: vec![], theme: ui(cx).name.clone(), want: (false, false), files: false, _hear };
        h.say(json!({"t":"start","from":if free { FREE } else { 0 },"defaults":defaults,"settings":h.settings,"dark":dark,"langs":langs,"folders":h.folders,"extensions":list.iter().map(|e| {
            // Only those that may write get a place for it, but all can have a few things kept.
            let (id, at) = (e.id(), store(&e.id()));
            if free { let _ = std::fs::create_dir_all(&at); }
            let kept = |n: &str| config::read_jsonc(&at.join(format!("{n}.json"))).unwrap_or_default();
            json!({"id":id,"dir":e.dir,"manifest":e.manifest,"kept":{"all":kept("all"),"here":kept(&here)},"here":here,"store":free.then_some(&at)})
        }).collect::<Vec<_>>(),"root":if free { crate::rg::root().map_err(|e| output::say("Extensions", &format!("The search can't be offered to extensions: {e}"))).ok() } else { None }}));
        self.plugins.helpers[free as usize] = Some(h);
        true
    }
    /// Tells the helper what is new in the window: everything, or what some extension listens to. This happens each time the
    /// window is drawn, so it only compares when there is nothing to say.
    pub fn tell_plugins(&mut self, all: bool, cx: &mut Context<Self>) { for free in [false, true] { self.tell_one(free, all, cx); } }
    fn tell_one(&mut self, free: bool, all: bool, cx: &mut Context<Self>) {
        let Some(h) = &mut self.plugins.helpers[free as usize] else { return };
        if h.folders != self.roots { h.folders = self.roots.clone(); h.say(json!({"t":"folders","folders":h.folders})); }
        let (now, dark) = (&Settings::get(cx).map, ui(cx).dark);
        if h.settings != *now { h.settings = now.clone(); h.say(json!({"t":"settings","settings":now})); }
        if h.dark != dark { h.dark = dark; h.say(json!({"t":"theme","dark":dark})); }
        // Colours of the theme are other ones now.
        let u = ui(cx);
        if h.theme != u.name {
            h.theme = u.name.clone();
            for (n, (css, looks)) in self.plugins.styles.iter_mut().filter(|(n, _)| (**n >= FREE) == free) {
                let new: Looks = Rc::new([false, true].map(|d| Look::read(css, d, &|c| u.color(c))));
                if new == *looks { continue; }
                *looks = new.clone();
                for g in &self.groups { for t in &g.tabs { if let Tab::Editor(e) = t { for l in e.read(cx).buf.borrow_mut().layers.iter_mut().filter(|l| l.style == *n) { l.looks = new.clone(); } } } }
            }
        }
        let seen = self.views_seen(free, cx);
        let Some(h) = &mut self.plugins.helpers[free as usize] else { return };
        if h.shown != seen {
            for v in h.shown.iter().filter(|v| !seen.contains(v)) { h.say(json!({"t":"seen","view":v,"on":false})); }
            for v in seen.iter().filter(|v| !h.shown.contains(v)) { h.say(json!({"t":"seen","view":v,"on":true})); }
            h.shown = seen;
        }
        if !all && !h.want.0 { return; }
        let (mut eds, mut on, mut sels, mut uris) = (vec![], Value::Null, vec![], HashSet::new());
        for (i, g) in self.groups.iter().enumerate() {
            let Some(Tab::Editor(e)) = g.tabs.get(g.at) else { continue };
            let (r, id) = (e.read(cx), e.entity_id().as_u64());
            let b = r.buf.borrow();
            if b.rope.len_bytes() > host::LARGEST { continue; }
            let buf = Rc::as_ptr(&r.buf) as usize;
            let uri = uri_of(&b, buf);
            h.text(&uri, &b, buf);
            eds.push(json!({"id":id,"uri":uri,"tab":r.tab,"spaces":r.spaces,"column":i + 1}));
            if i == self.group { on = json!(id); }
            if all || h.want.1 { sels.push((id, json!(r.sels.iter().flat_map(|s| [s.anchor, s.head]).map(|c| b.rope.char_to_utf16_cu(c)).collect::<Vec<_>>()))); }
            uris.insert(uri);
        }
        let eds = json!({"t":"editors","all":eds,"on":on});
        if h.editors != eds {
            h.say(eds.clone());
            h.editors = eds;
            let gone: Vec<String> = h.docs.keys().filter(|u| !uris.contains(*u)).cloned().collect();
            for u in gone { h.say(json!({"t":"close","uri":u})); h.docs.remove(&u); }
        }
        for (id, at) in sels { if h.sels.get(&id) != Some(&at) { h.say(json!({"t":"selection","editor":id,"at":at})); h.sels.insert(id, at); } }
        // Marks of an editor that was closed would only be carried along.
        let live: HashSet<u64> = self.groups.iter().flat_map(|g| &g.tabs).filter_map(|t| if let Tab::Editor(e) = t { Some(e.entity_id().as_u64()) } else { None }).collect();
        for g in &self.groups { if let Some(Tab::Editor(e)) = g.tabs.get(g.at) { let mut b = e.read(cx).buf.borrow_mut(); if b.layers.iter().any(|l| !live.contains(&l.editor)) { b.layers.retain(|l| live.contains(&l.editor)); } } }
    }
    /// Has an extension carry out one of its commands.
    pub fn run_plugin(&mut self, by: Option<String>, id: &str, args: Vec<Value>, window: &mut Window, cx: &mut Context<Self>) {
        let by = by.or_else(|| running(cx.global()).iter().find(|e| e.contrib("commands").iter().any(|c| c["command"] == id)).map(|e| e.id()));
        let Some(by) = by else { return self.toast(format!("No extension here has the command {id}"), true, cx) };
        if self.plugins.stopped.contains(&by) { return self.toast(format!("{} was stopped. To start it again, run Developer: Restart Extension Host", name_by(&by, cx)), true, cx); }
        let free = extensions::needs_leave(&by);
        if free && extensions::leave(&by) != Some(true) { let name = name_by(&by, cx); return self.ask_leave(&by, &name, Some((id.into(), args)), cx); }
        if !self.plugins_up(free, window, cx) { return; }
        self.tell_plugins(true, cx);
        if let Some(h) = &self.plugins.helpers[free as usize] { h.say(json!({"t":"run","n":0,"ext":by,"id":id,"args":args})); }
    }
    fn plugin_news(&mut self, n: News, free: bool, window: &mut Window, cx: &mut Context<Self>) {
        let m = match n { News::Said(m) => m, News::Marks(m) => return self.marked(m, cx), News::End(code) => return self.plugins_ended(code, free, window, cx) };
        let s = |k: &str| m[k].as_str().unwrap_or("").to_string();
        let by = || name_by(&s("id"), cx);
        match m["t"].as_str().unwrap_or("") {
            "log" => output::say("Extensions", &format!("[{}] {}", by(), s("text"))),
            "up" => output::say("Extensions", &format!("{} is running", by())),
            "failed" => {
                let (id, text) = (s("id"), format!("{} was stopped. {}", if s("id").is_empty() { "An extension".into() } else { by() }, s("text")));
                if !id.is_empty() { self.plugins.stopped.insert(id); self.look_at_offer(cx); }
                self.toast(text, true, cx);
            }
            "done" => if let Some(e) = m["error"].as_str() { self.toast(if s("id").is_empty() { e.into() } else { format!("{}: {e}", by()) }, true, cx) },
            "want" => { if let Some(h) = &mut self.plugins.helpers[free as usize] { h.want = (m["texts"] == true, m["selections"] == true); h.files = m["files"] == true; } self.tell_plugins(false, cx); }
            "style" => {
                let n = m["n"].as_u64().unwrap_or(0);
                if m["css"].is_object() { let u = ui(cx); let looks = [false, true].map(|d| Look::read(&m["css"], d, &|c| u.color(c))); self.plugins.styles.insert(n, (m["css"].clone(), Rc::new(looks))); return; }
                self.plugins.styles.remove(&n);
                for e in self.editors() { e.update(cx, |e, cx| { let mut b = e.buf.borrow_mut(); if b.layers.iter().any(|l| l.style == n) { b.layers.retain(|l| l.style != n); cx.notify(); } }); }
            }
            "status" => {
                let (all, n) = (&mut self.plugins.status, m["n"].as_u64().unwrap_or(0));
                all.retain(|i| i.n != n);
                if m["text"].is_string() {
                    all.push(Shown { n, by: s("id"), left: m["left"] == true, priority: m["priority"].as_f64().unwrap_or(0.), text: s("text"), tip: s("tip"), command: m["command"].as_str().map(Into::into), args: m["args"].as_array().cloned().unwrap_or_default(), color: m["color"].clone() });
                    all.sort_by(|a, b| b.priority.total_cmp(&a.priority).then(a.n.cmp(&b.n)));
                }
                cx.notify();
            }
            "out" => {
                let (all, name) = (&mut self.plugins.said, s("name"));
                let i = all.iter().position(|c| c.name == name && c.free == free);
                if m["op"] == "drop" { if let Some(i) = i { all.remove(i); } return cx.notify(); }
                let i = i.unwrap_or_else(|| { all.push(Channel { free, name, text: String::new(), rev: self.plugins.runs << 32 }); all.len() - 1 });
                let c = &mut all[i];
                match m["op"].as_str() { Some("add") => c.text += &s("text"), Some("clear") => c.text.clear(), _ => return self.show_said(i, window, cx) }
                c.rev += 1;
                // The oldest lines go when there are too many.
                const KEEP: usize = 1 << 20;
                if c.text.len() > 2 * KEEP { let at = c.text.ceil_char_boundary(c.text.len() - KEEP); let at = c.text[at..].find('\n').map_or(at, |n| at + n + 1); c.text.drain(..at); }
            }
            "formatted" => if let Some(r) = m["n"].as_u64().and_then(|n| self.plugins.tidying.remove(&n)) { let _ = r.1.send(m); },
            "tree" | "view" | "context" => self.view_news(&m, cx),
            // A tree that was just made doesn't know yet whether it is in sight.
            "grown" => { if let Some(h) = &mut self.plugins.helpers[free as usize] { h.shown.retain(|v| m["view"] != **v); } self.plugins.views.entry(lasting(&s("view"))).or_default().collapse = m["collapse"] == true; self.tell_plugins(false, cx); }
            "keep" => {
                let (dir, name) = (store(&s("id")), if m["where"] == "all" { "all".into() } else { here(&self.roots) });
                let at = dir.join(format!("{name}.json"));
                // Another window may have written there, so only the one thing changes.
                let mut now = config::read_jsonc(&at).filter(Value::is_object).unwrap_or_else(|| json!({}));
                match m.get("value") { Some(v) => now[s("key")] = v.clone(), None => { now.as_object_mut().unwrap().remove(&s("key")); } }
                if let Err(e) = std::fs::create_dir_all(&dir).and_then(|_| config::write_atomic(&at, now.to_string().as_bytes())) { output::say("Extensions", &format!("{} couldn't keep something: {e}", by())); }
            }
            "select" | "reveal" => if let Some(e) = self.editors().into_iter().find(|e| m["editor"].as_u64() == Some(e.entity_id().as_u64())) {
                e.update(cx, |e, cx| {
                    let (v, line) = {
                        let b = e.buf.borrow();
                        if m["version"].as_u64() != Some(b.version) { return; }
                        let to = |v: &Value| b.rope.utf16_cu_to_char((v.as_u64().unwrap_or(0) as usize).min(b.rope.len_utf16_cu()));
                        (m["at"].as_array().map(|v| v.chunks_exact(2).map(|p| crate::buffer::Sel::new(to(&p[0]), to(&p[1]))).collect::<Vec<_>>()), b.pos(to(&m["at"])).0)
                    };
                    match v { Some(v) if !v.is_empty() => e.select_all_of(v, cx), Some(_) => {} None => e.show_line(line, cx) }
                });
            },
            "ask" => self.plugin_asks(&m, free, window, cx),
            _ => {}
        }
    }
    fn marked(&mut self, m: Marks, cx: &mut Context<Self>) {
        let Some(looks) = self.plugins.styles.get(&m.style).map(|s| s.1.clone()) else { return };
        let Some(e) = self.editors().into_iter().find(|e| e.entity_id().as_u64() == m.editor) else { return };
        let buf = e.read(cx).buf.clone();
        let mut b = buf.borrow_mut();
        let Some(at) = ranges(&b, &m) else { return };
        // After most changes the marks are where they went by themselves, and nothing has to be drawn.
        match b.layers.binary_search_by_key(&(m.style, m.editor), |l| (l.style, l.editor)) {
            Ok(i) if b.layers[i].at == at => return,
            Ok(i) if at.is_empty() => { b.layers.remove(i); }
            Ok(i) => b.layers[i] = Layer::new(m.editor, m.style, looks, at),
            Err(_) if at.is_empty() => return,
            Err(i) => b.layers.insert(i, Layer::new(m.editor, m.style, looks, at)),
        }
        drop(b);
        e.update(cx, |_, cx| cx.notify());
    }
    fn plugins_ended(&mut self, code: Option<i32>, free: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.end_plugins(free, cx);
        if code == Some(host::OTHER) { return self.toast("Kalpa Code was updated. Restart it to run extensions", true, cx); }
        // One that was stopped stays out, so the others can go on at once. If the helper just ends, it gets a few more tries.
        if code != Some(host::ENDED) {
            output::say("Extensions", "The helper that runs extensions has ended");
            self.plugins.ends.retain(|t| t.elapsed() < Duration::from_secs(300));
            self.plugins.ends.push(Instant::now());
            if self.plugins.ends.len() > 3 { return self.toast("Extensions ended several times, so they are off in this window. To start them again, run Developer: Restart Extension Host", true, cx); }
        }
        self.start_some(free, window, cx);
    }
    fn plugin_asks(&mut self, m: &Value, free: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(h) = &self.plugins.helpers[free as usize] else { return };
        let a = Rc::new(Answer { n: m["n"].as_u64().unwrap_or(0), to: To::Helper(h.out.clone(), free), done: Cell::new(false) });
        let s = |k: &str| m[k].as_str().unwrap_or("").to_string();
        match m["what"].as_str().unwrap_or("") {
            "say" => { let items = m["items"].as_array().into_iter().flatten().filter_map(|i| i.as_str().map(SharedString::new)).collect(); self.put_toast(s("text"), m["kind"] == "error", Some(Ask { by: name_by(&s("id"), cx).into(), items, answer: a }), cx); }
            "input" => Palette::ask(self, &s("hint"), &s("value"), ("Use", "Return", true), Rc::new(move |t| { let a = a.clone(); Rc::new(move |_, _, _| a.give(json!(t))) }), window, cx),
            "pick" if m["many"] == true => {
                let items = m["items"].as_array().into_iter().flatten().map(|x| (x["label"].as_str().unwrap_or("").into(), x["detail"].as_str().unwrap_or("").into(), x["on"] == true)).collect();
                Palette::choose_some(self, &Some(s("hint")).filter(|h| !h.is_empty()).unwrap_or("Choose any".into()), items, move |v| a.give(json!(v)), window, cx);
            }
            "show" => {
                let back = window.focused(cx).filter(|_| m["keep"] == true);
                let e = if let Some(p) = m["path"].as_str().map(PathBuf::from) {
                    if m["beside"] == true { self.open_beside(&p, window, cx); self.editor() } else { self.open(&p, None, m["preview"] == true, window, cx) }
                } else {
                    let mut b = Buffer::new(m["text"].as_str().unwrap_or(""));
                    let hl = theme::lang(cx);
                    b.lang = hl.detect_language(&s("name")).filter(|_| m["lang"] == "plaintext").or_else(|| hl.languages().into_iter().find(|l| theme::lang_id(l) == s("lang"))).unwrap_or("text".into());
                    // Something to look at is called what the extension calls it. A new file is empty of a name.
                    let made = !s("uri").starts_with("untitled:");
                    if made { b.name = Some(s("name")); b.mark_saved(); }
                    let e = self.make_editor(Rc::new(std::cell::RefCell::new(b)), window, cx);
                    e.update(cx, |e, _| e.read_only = made);
                    self.show(Tab::Editor(e.clone()), window, cx);
                    Some(e)
                };
                if let (Some(e), Some(v)) = (&e, m["at"].as_array()) {
                    let r = json!({"start":{"line":v[0],"character":v[1]},"end":{"line":v[2],"character":v[3]}});
                    e.update(cx, |e, cx| { let at = crate::editor::lsp_range(&e.buf.borrow(), &r); e.go_to_range(at, cx); });
                }
                if let Some(f) = back { window.focus(&f, cx); }
                // The extension goes on with the editor as it is now.
                self.tell_plugins(true, cx);
                match e { Some(e) => a.give(json!(e.entity_id().as_u64())), None => a.refuse(format!("{} couldn't be opened", s("uri"))) }
            }
            "pick" => {
                let items = m["items"].as_array().into_iter().flatten().enumerate().map(|(i, x)| { let a = a.clone(); palette::Item::new(x["label"].as_str().unwrap_or("").into(), x["detail"].as_str().unwrap_or("").into(), Pic::None, Rc::new(move |_, _, _| a.give(json!(i)))) }).collect();
                Palette::choose(self, &Some(s("hint")).filter(|h| !h.is_empty()).unwrap_or("Choose one".into()), items, window, cx);
            }
            "set" => {
                let key = s("key");
                let known = serde_json::from_str::<Map<String, Value>>(config::DEFAULTS).unwrap().contains_key(&key) || running(cx.global()).iter().any(|e| e.settings().iter().any(|(k, _)| *k == key));
                if !known { return a.refuse(format!("{key} isn't a setting here")); }
                Settings::set(cx, &key, m["value"].clone());
                if key.starts_with("workbench.") { self.reload_settings(cx); } else { cx.refresh_windows(); }
                // The extension hears of the change before the answer.
                self.tell_plugins(false, cx);
                a.give(Value::Null);
            }
            "edit" => {
                let Some(e) = self.editors().into_iter().find(|e| m["editor"].as_u64() == Some(e.entity_id().as_u64())) else { return a.give(json!(false)) };
                // It was meant for the text the extension knew. If that has changed since, it has to look again.
                let done = e.update(cx, |e, cx| {
                    if e.read_only { return false; }
                    let edits = { let b = e.buf.borrow(); if m["version"].as_u64() != Some(b.version) { return false; } edits(&b.rope, &m["edits"]) };
                    let Some(edits) = edits else { return false };
                    if edits.is_empty() { return true; }
                    e.apply(edits, cx);
                    if m["joined"] == true { e.buf.borrow_mut().join_last(); }
                    true
                });
                self.tell_plugins(false, cx);
                a.give(json!(done));
            }
            "open" => { let u = s("url"); let ok = ["https://", "http://", "mailto:"].iter().any(|p| u.starts_with(p)); if ok { cx.open_url(&u); } a.give(json!(ok)); }
            "run" => match s("id").as_str() {
                "workbench.action.reloadWindow" | "workbench.action.restartExtensionHost" => self.restart_plugins(window, cx),
                "workbench.action.openSettings" | "workbench.action.openSettings2" => window.dispatch_action(Box::new(OpenSettings), cx),
                "workbench.action.openSettingsJson" => window.dispatch_action(Box::new(OpenSettingsFile), cx),
                id if commands().iter().any(|c| c.0 == id) => self.run_plugin(None, id, m["args"].as_array().cloned().unwrap_or_default(), window, cx),
                id if id.strip_suffix(".focus").or(id.strip_prefix("workbench.view.extension.")).is_some_and(|v| self.show_view(v, window, cx)) => {}
                // Those that are allowed to do what programs may can also use the app's own.
                id if free && let Some(c) = crate::keys::commands().into_iter().find(|c| c.id == id) => window.dispatch_action(c.act, cx),
                id => a.refuse(format!("There is no command {id} for extensions here")),
            },
            _ => {}
        }
    }
    /// The items that extensions have in the status bar, at one of its sides.
    pub fn plugin_items(&self, left: bool, u: &Ui, cx: &mut Context<Self>) -> Vec<Stateful<Div>> {
        self.plugins.status.iter().filter(|s| s.left == left).map(|s| {
            let c = hue(&s.color, &|c| u.color(c)).unwrap_or(u.status_fg);
            let hover = u.hover;
            div().id(("plugin", s.n)).flex().flex_none().items_center().gap(px(4.)).h_full().px(px(7.)).max_w(px(280.)).overflow_hidden().text_color(c)
                .children(pieces(&s.text).into_iter().map(|p| match p { Ok(i) => icon(i, 14., c), Err(t) => div().whitespace_nowrap().child(SharedString::new(t)) }))
                .when(!s.tip.is_empty(), |d| d.tooltip(tip(s.tip.clone())))
                .when_some(s.command.clone(), |d, id| { let (by, args) = (s.by.clone(), s.args.clone()); d.hover(move |s| s.bg(hover)).on_click(cx.listener(move |w, _, window, cx| w.run_plugin(Some(by.clone()), &id, args.clone(), window, cx))) })
        }).collect()
    }
    /// Whether someone answered an extension that asked for leave.
    pub fn plugins_wait(&self) -> bool { !self.plugins.leave.is_empty() }
    /// Whether another list of extensions is in use than the one that was looked at.
    pub fn plugins_stale(&self, cx: &App) -> bool { self.plugins.seen != 0 && (self.plugins.home.as_ref() != self.roots.first() || self.plugins.seen != cx.global::<Installed>().0.as_ptr() as usize) }
}
impl Plugins {
    /// Asks a helper to format a text. The answer says whether any extension there can.
    pub fn ask_format(&mut self, free: bool, b: &Buffer, buf: usize, mut m: Value) -> Option<oneshot::Receiver<Value>> {
        let h = self.helpers[free as usize].as_mut()?;
        let uri = uri_of(b, buf);
        h.text(&uri, b, buf);
        self.asks += 1;
        (m["t"], m["n"], m["uri"]) = ("format".into(), self.asks.into(), uri.into());
        h.say(m);
        let (tx, rx) = oneshot::channel();
        // Nobody waits any longer for those that took too long.
        self.tidying.retain(|_, t| !t.1.is_canceled());
        self.tidying.insert(self.asks, (free, tx));
        Some(rx)
    }
    /// Tells extensions what became of files.
    pub fn files(&self, v: &[(PathBuf, crate::watch::Fate)]) {
        for h in self.helpers.iter().flatten().filter(|h| h.files) { h.say(json!({"t":"files","all":v.iter().map(|(p, f)| json!([p, *f as u8])).collect::<Vec<_>>()})); }
    }
    /// Tells a helper something, if it runs.
    pub fn say(&self, free: bool, m: Value) { if let Some(h) = &self.helpers[free as usize] { h.say(m); } }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;
    #[test]
    fn marks_go_with_their_text() {
        let go = |cut: (usize, usize, usize)| { let (mut v, mut n) = (vec![(2, 4), (6, 9), (6, 7), (20, 21)], 3); moved(&mut v, &mut n, Cut { at: cut.0, del: cut.1, ins: cut.2 }); (v, n) };
        // Before, inside, at either end, over one end, over all of it, and after everything.
        assert_eq!(go((0, 0, 1)).0, [(3, 5), (7, 10), (7, 8), (21, 22)]);
        assert_eq!(go((3, 0, 5)), (vec![(2, 9), (11, 14), (11, 12), (25, 26)], 7));
        assert_eq!(go((6, 0, 2)).0, [(2, 4), (8, 11), (8, 9), (22, 23)]);
        assert_eq!(go((9, 0, 2)).0, [(2, 4), (6, 9), (6, 7), (22, 23)]);
        assert_eq!(go((3, 5, 1)).0, [(2, 3), (4, 5), (16, 17)]);
        assert_eq!(go((5, 5, 0)).0, [(2, 4), (15, 16)]);
        assert_eq!(go((30, 0, 9)).0, [(2, 4), (6, 9), (6, 7), (20, 21)]);
        let l = Layer::new(1, 1, Default::default(), vec![(0, 50), (2, 3), (4, 8), (60, 61)]);
        assert_eq!(l.within(5, 60).collect::<Vec<_>>(), [(0, 50), (4, 8)]);
    }
    #[test]
    fn marks_for_an_older_text_land_where_they_belong() {
        let mut b = Buffer::new("é🌍 one two\nthree 🌍 four");
        let v = b.version;
        // `one`, `two`, `three` and `four`, as JavaScript counts them.
        let m = |version, at| Marks { editor: 1, style: 1, version, at };
        let all = vec![4, 3, 4, 3, 4, 5, 9, 4];
        let words = |b: &Buffer, m: &Marks| ranges(b, m).map(|v| v.iter().map(|r| b.slice(r.0 as usize..r.1 as usize)).collect::<Vec<_>>());
        assert_eq!(words(&b, &m(v, all.clone())).unwrap(), ["one", "two", "three", "four"]);
        b.edit(&[(0..1, "🌍🌍 ".into()), (3..6, String::new()), (11..11, "x🌍".into())], &[], crate::buffer::Kind::Other);
        b.edit(&[(0..0, "\n".into())], &[], crate::buffer::Kind::Other);
        assert_eq!(b.rope.to_string(), "\n🌍🌍 🌍  two\nx🌍three 🌍 four");
        assert_eq!(words(&b, &m(v, all.clone())).unwrap(), ["two", "three", "four"]);
        // Sent as one change, the older text becomes the newer one.
        let c = b.cut(v).unwrap();
        let (old, new): (Vec<u16>, Vec<u16>) = ("é🌍 one two\nthree 🌍 four".encode_utf16().collect(), b.rope.to_string().encode_utf16().collect());
        assert_eq!([&old[..c.at], &new[c.at..c.at + c.ins], &old[c.at + c.del..]].concat(), new);
        b.undo();
        assert_eq!(words(&b, &m(v, all.clone())).unwrap(), ["two", "three", "four"]);
        // Out of order, past the end, and too long ago.
        assert_eq!(words(&b, &m(b.version, vec![9, 2, -5, 1, 900, 5])).unwrap(), [" ", "tw"]);
        for _ in 0..600 { b.edit(&[(0..0, "a".into())], &[], crate::buffer::Kind::Other); }
        assert!(ranges(&b, &m(v, all)).is_none() && b.cut(v).is_none() && b.cut(b.version) == Some(Cut::default()));
    }
    #[test]
    fn edits_of_an_extension_land_where_it_meant() {
        let t = Rope::from_str("é🌍<b>x</b>");
        // As JavaScript counts, and in any order.
        assert_eq!(edits(&t, &json!([[9, 10, "i"], [4, 5, "i"]])).unwrap(), [(3..4, "i".to_string()), (8..9, "i".to_string())]);
        assert_eq!(edits(&t, &json!([[900, 900, "end"]])).unwrap(), [(10..10, "end".to_string())]);
        // Two for the same place, one that ends before it starts, and no edits at all.
        for bad in [json!([[0, 3, "a"], [1, 4, "b"]]), json!([[4, 1, "a"]]), json!([["a", 1, "b"]]), json!(null)] { assert!(edits(&t, &bad).is_none(), "{bad}"); }
    }
    #[test]
    fn css_becomes_a_look() {
        let red = css::color("red");
        let l = Look::read(&json!({"backgroundColor":"#fff0","border":"1px solid rgba(255, 0, 0, 1)","borderRadius":"2px","fontWeight":"700","fontStyle":"italic","textDecoration":"underline line-through","opacity":"0.5","isWholeLine":true,"overviewRulerColor":"red","overviewRulerLane":4,"light":{"border":"none","color":"red"}}), true, &|_| None);
        assert_eq!((l.edge, l.edge_color, l.round, l.bold, l.italic, l.under, l.strike, l.fade, l.whole, l.bar, l.color), (Some([1.; 4]), red, 2., Some(true), Some(true), true, true, Some(0.5), true, Some((red.unwrap(), 4)), None));
        let l = Look::read(&json!({"border":"1px solid blue","light":{"border":"none","color":"red"}}), false, &|_| None);
        assert_eq!((l.edge, l.color), (None, red));
        let l = Look::read(&json!({"borderStyle":"dotted","borderWidth":"0 0 0 1px","borderColor":"red"}), true, &|_| None);
        assert_eq!((l.edge, l.edge_color, l.dashed, l.letters()), (Some([0., 0., 0., 1.]), red, true, false));
        let l = Look::read(&json!({"backgroundColor":{"id":"charts.red"},"color":{"id":"none"}}), true, &|c| (c == "charts.red").then(|| red.unwrap()));
        assert_eq!((l.back, l.color), (red, None));
        assert_eq!((border("rgb(255 0 0) dashed 2px"), border("red solid")), ((Some([2.; 4]), "dashed".into(), red), (None, "solid".into(), red)));
        assert_eq!(pieces("$(sync~spin) 3 $(zap)done"), [Ok("sync"), Err("3"), Ok("zap"), Err("done")]);
        assert_eq!((pieces("a $(b"), pieces("")), (vec![Err("a $(b")], vec![]));
    }
}
