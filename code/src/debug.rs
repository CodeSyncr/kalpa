//! Running a program under a debugger: breakpoints, stepping, what is in its variables, and the Debug Console.
use crate::{buffer::Break, config, dap::{self, Building, Client, No, Said}, editor::{Editor, Event as EdEvent, Mode, Peek}, icons::icon, menu::Items, palette::{Item, Palette, Pic}, theme::Ui, workspace::*};
use futures::{StreamExt, channel::{mpsc, oneshot}};
use gpui::{prelude::*, *};
use serde_json::{Value, json};
use std::{collections::{BTreeMap, HashMap, HashSet}, path::{Path, PathBuf}, rc::Rc, sync::Arc, time::Duration};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum State { Starting, Running, Paused }
#[derive(Clone, Debug, PartialEq)]
pub struct Var { pub name: String, pub value: String, pub ty: String, /// Where to ask for what is inside, or 0.
    pub inside: i64, /// What to evaluate to get it again.
    pub path: String }
#[derive(Clone, Debug)]
struct Frame { id: i64, name: String, path: Option<PathBuf>, line: usize }
pub struct Session { id: u64, client: Arc<Client>, name: String, pub state: State, caps: Value, thread: i64, threads: Vec<(i64, String)>, frames: Vec<Frame>, frame: usize, scopes: Vec<(String, i64)>, vars: HashMap<i64, Vec<Var>>, reason: String, ids: HashMap<i64, (PathBuf, usize)>, /// The lines each file's breakpoints were last said to be on.
    sent: HashMap<PathBuf, Vec<usize>>, kind: dap::Kind, temp: Option<PathBuf>, /// Goes up each time the program stops or goes on, so late answers can be told apart.
    turn: u64, ended: bool, shown: bool }
#[derive(Clone)]
struct Watch { text: String, now: Option<Result<Var, String>> }

pub struct Debug {
    pub session: Option<Session>, starting: Option<String>, building: Building, job: u64, /// A task to run once the program has ended.
    post: Option<(PathBuf, String, AnyWindowHandle)>,
    pub breaks: BTreeMap<PathBuf, Vec<Break>>, watches: Vec<Watch>, open: HashSet<String>, /// How much of a long list to show, once more was asked for.
    more: HashMap<String, usize>, shut: HashSet<&'static str>,
    choice: Option<String>, last: Option<Value>,
    pub console: Entity<Editor>, pub line: Entity<Editor>, said: bool, waiting: String, flush: Option<Task<()>>, past: Vec<String>, at: usize, _subs: Vec<Subscription>, /// What a save has set off, a moment later.
    pub soon: Task<()>,
}

const AUTO: &str = "Automatic";
fn real(p: &Path) -> PathBuf { std::fs::canonicalize(p).unwrap_or(p.into()) }
fn var(v: &Value) -> Var {
    let s = |k: &str| v[k].as_str().unwrap_or("").to_string();
    Var { name: s("name"), value: plain_value(if v["value"].is_string() { s("value") } else { s("result") }), ty: s("type"), inside: v["variablesReference"].as_i64().unwrap_or(0), path: s("evaluateName") }
}
/// Swift's plain numbers come with an empty list of parts.
fn plain_value(mut s: String) -> String { if let Some(t) = s.strip_suffix(" {}").filter(|t| t.parse::<f64>().is_ok() || matches!(*t, "true" | "false")) { s = t.into(); } s }
/// The value on one line, short enough for a row.
fn brief(s: &str) -> String { let mut t: String = s.chars().take(300).map(|c| if c.is_whitespace() { ' ' } else { c }).collect(); if s.chars().nth(300).is_some() { t.push('…'); } t }

impl Debug {
    pub fn new(window: &mut Window, cx: &mut Context<Workspace>) -> Self {
        let console = cx.new(|cx| { let mut e = Editor::new(Mode::Full, Rc::new(std::cell::RefCell::new(crate::buffer::Buffer::new(""))), window, cx); e.read_only = true; e.wrap = true; e.sheet = Some(Default::default()); e });
        let line = cx.new(|cx| Editor::field(Mode::Line, "Type a name or an expression to see its value", window, cx));
        let sub = cx.subscribe_in(&line, window, |w, f, e, _, cx| match e {
            EdEvent::Submit => { let t = f.read(cx).text().trim().to_string(); if !t.is_empty() { f.update(cx, |f, cx| f.set_text("", cx)); w.console_ask(t, cx); } }
            EdEvent::Up | EdEvent::Down => { let d = &mut w.debug; if d.past.is_empty() { return; } d.at = if matches!(e, EdEvent::Up) { d.at.saturating_sub(1) } else { (d.at + 1).min(d.past.len()) }; let t = d.past.get(d.at).cloned().unwrap_or_default(); f.update(cx, |f, cx| { f.set_text(&t, cx); let n = t.chars().count(); f.go_to_range(n..n, cx); }); }
            _ => {}
        });
        Debug { session: None, starting: None, building: Default::default(), job: 0, post: None, breaks: Default::default(), watches: vec![], open: Default::default(), more: Default::default(), shut: Default::default(), choice: None, last: None, console, line, said: false, waiting: String::new(), flush: None, past: vec![], at: 0, _subs: vec![sub], soon: Task::ready(()) }
    }
    pub fn paused(&self) -> bool { self.session.as_ref().is_some_and(|s| s.state == State::Paused) }
    /// The type of the running debugger, if it came from one of Kalpa's own extensions.
    pub fn kit(&self) -> Option<&'static str> { self.session.as_ref().and_then(|s| if let dap::Kind::Kit(t) = s.kind { Some(t) } else { None }) }
    pub fn ask_kit(&self, what: &str, v: Value) -> Option<impl Future<Output = Result<Value, String>> + use<>> { let s = self.session.as_ref().filter(|s| s.state != State::Starting && !s.ended)?; Some(s.client.ask(what, v)) }
    pub fn active(&self) -> bool { self.session.is_some() || self.starting.is_some() }
    pub fn save(&self) -> Value {
        json!({"breaks": self.breaks.iter().filter(|b| !b.1.is_empty()).map(|(p, v)| json!({"path": p, "at": v.iter().map(|b| json!({"line": b.line, "on": b.on, "cond": b.cond, "log": b.log})).collect::<Vec<_>>()})).collect::<Vec<_>>(),
            "watch": self.watches.iter().map(|w| &w.text).collect::<Vec<_>>(), "choice": self.choice})
    }
    pub fn load(&mut self, v: &Value) {
        let s = |v: &Value| v.as_str().unwrap_or("").to_string();
        for f in v["breaks"].as_array().into_iter().flatten() { self.breaks.insert(PathBuf::from(s(&f["path"])), f["at"].as_array().into_iter().flatten().map(|b| Break { line: b["line"].as_u64().unwrap_or(0) as usize, on: b["on"] != false, cond: s(&b["cond"]), log: s(&b["log"]), known: true }).collect()); }
        self.watches = v["watch"].as_array().into_iter().flatten().map(|t| Watch { text: s(t), now: None }).collect();
        self.choice = v["choice"].as_str().map(String::from);
    }
}

impl Workspace {
    // ---- breakpoints ----

    pub fn toggle_break(&mut self, e: &Entity<Editor>, line: usize, cx: &mut Context<Self>) { self.change_breaks(e, cx, |v| match v.iter().position(|b| b.line == line) { Some(i) => { v.remove(i); } None => { let i = v.partition_point(|b| b.line < line); v.insert(i, Break::new(line)); } }) }
    fn change_breaks(&mut self, e: &Entity<Editor>, cx: &mut Context<Self>, f: impl FnOnce(&mut Vec<Break>)) {
        let buf = e.read(cx).buf.clone();
        if buf.borrow().path.is_none() { return self.toast("Save the file first, so the debugger can find it", false, cx); }
        f(&mut buf.borrow_mut().breaks);
        self.keep_breaks(e, cx);
        let p = buf.borrow().path.clone().unwrap();
        self.send_breaks(&p, false, cx).detach();
        for e in self.editors() { e.update(cx, |_, cx| cx.notify()); }
        cx.notify();
    }
    /// The files that aren't open still have theirs, so a copy is kept here.
    pub fn keep_breaks(&mut self, e: &Entity<Editor>, cx: &App) {
        let b = e.read(cx).buf.borrow();
        if let Some(p) = &b.path && (!b.breaks.is_empty() || self.debug.breaks.contains_key(p)) { if b.breaks.is_empty() { self.debug.breaks.remove(p); } else { self.debug.breaks.insert(p.clone(), b.breaks.clone()); } }
    }
    /// Changes one that may be in a file that isn't open.
    fn change_break(&mut self, p: &Path, line: usize, cx: &mut Context<Self>, f: impl FnOnce(&mut Vec<Break>, usize)) {
        let g = move |v: &mut Vec<Break>| if let Some(i) = v.iter().position(|b| b.line == line) { f(v, i) };
        if let Some(e) = self.editors().into_iter().find(|e| e.read(cx).buf.borrow().path.as_deref() == Some(p)) { return self.change_breaks(&e, cx, g); }
        if let Some(v) = self.debug.breaks.get_mut(p) { g(v); if v.is_empty() { self.debug.breaks.remove(p); } }
        self.send_breaks(p, false, cx).detach();
        cx.notify();
    }
    pub fn break_menu(&mut self, e: &Entity<Editor>, line: usize, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let (now, path) = { let b = e.read(cx).buf.borrow(); (b.breaks.iter().find(|b| b.line == line).cloned(), b.path.clone()) };
        let (a, b, c) = (e.clone(), e.clone(), e.clone());
        let m = match (now, path) {
            (Some(k), Some(p)) => self.break_items(&p, &k),
            _ => Items::default().add("Add Breakpoint", move |w, _, cx| w.toggle_break(&a, line, cx))
                .add("Add Conditional Breakpoint…", move |w, window, cx| w.ask_break(b.clone(), line, false, window, cx)).add("Add Logpoint…", move |w, window, cx| w.ask_break(c.clone(), line, true, window, cx)),
        };
        self.open_menu(at, m, window, cx);
    }
    fn break_items(&self, p: &Path, k: &Break) -> Items {
        let (line, on) = (k.line, k.on);
        let [a, b, c, d] = std::array::from_fn(|_| p.to_path_buf());
        let edit = |p: PathBuf, log: bool| move |w: &mut Self, window: &mut Window, cx: &mut Context<Self>| if let Some(e) = w.open(&p, Some((line, 0)), true, window, cx) { w.ask_break(e, line, log, window, cx) };
        Items::default().add("Remove Breakpoint", move |w, _, cx| w.change_break(&a, line, cx, |v, i| { v.remove(i); }))
            .add(if on { "Disable Breakpoint" } else { "Enable Breakpoint" }, move |w, _, cx| w.change_break(&b, line, cx, |v, i| v[i].on = !v[i].on)).line()
            .add("Edit Condition…", edit(c, false)).add("Edit Log Message…", edit(d, true))
    }
    fn ask_break(&mut self, e: Entity<Editor>, line: usize, log: bool, window: &mut Window, cx: &mut Context<Self>) {
        let old = e.read(cx).buf.borrow().breaks.iter().find(|b| b.line == line).map(|b| if log { b.log.clone() } else { b.cond.clone() }).unwrap_or_default();
        let (hint, verb) = if log { ("What to print each time, with values in braces, such as: count is {n}", "Print") } else { ("Stop only when this is true, such as: i == 3", "Stop when") };
        Palette::ask(self, hint, &old, (verb, "", false), Rc::new(move |t: String| { let e = e.clone(); Rc::new(move |w, _, cx| { let t = t.clone(); w.change_breaks(&e, cx, |v| {
            let i = v.iter().position(|b| b.line == line).unwrap_or_else(|| { let i = v.partition_point(|b| b.line < line); v.insert(i, Break::new(line)); i });
            if log { v[i].log = t; } else { v[i].cond = t; }
        }) }) }), window, cx);
    }
    fn clear_breaks(&mut self, cx: &mut Context<Self>) {
        let all: Vec<PathBuf> = std::mem::take(&mut self.debug.breaks).into_keys().collect();
        for e in self.editors() { e.read(cx).buf.borrow_mut().breaks.clear(); e.update(cx, |_, cx| cx.notify()); }
        for p in all { self.send_breaks(&p, false, cx).detach(); }
        cx.notify();
    }
    /// Tells the debugger about a file's breakpoints, and learns which of them it can use.
    fn send_breaks(&mut self, p: &Path, moved: bool, cx: &mut Context<Self>) -> Task<()> {
        let v = self.breaks_on(p);
        let Some(s) = &mut self.debug.session else { return Task::ready(()) };
        let (id, p) = (s.id, p.to_path_buf());
        s.sent.insert(p.clone(), v.iter().map(|b| b.line).collect());
        let list: Vec<Value> = v.iter().map(|b| { let mut o = json!({"line": b.line + 1}); if !b.cond.is_empty() { o["condition"] = json!(b.cond); } if !b.log.is_empty() { o["logMessage"] = json!(b.log); } o }).collect();
        let ask = s.client.ask("setBreakpoints", json!({"source": {"path": p, "name": name_of(&p)}, "breakpoints": list, "lines": v.iter().map(|b| b.line + 1).collect::<Vec<_>>(), "sourceModified": moved}));
        cx.spawn(async move |this, cx| {
            let Ok(r) = ask.await else { return };
            let _ = this.update(cx, |w, cx| {
                let Some(s) = w.debug.session.as_mut().filter(|s| s.id == id) else { return };
                let got = r["breakpoints"].as_array().cloned().unwrap_or_default();
                let mut known = vec![];
                for (b, g) in v.iter().zip(&got) { if let Some(i) = g["id"].as_i64() { s.ids.insert(i, (p.clone(), b.line)); } known.push((b.line, g["verified"] != false)); }
                w.mark_known(&p, &known, cx);
            });
        })
    }
    fn breaks_on(&self, p: &Path) -> Vec<Break> { self.debug.breaks.get(p).into_iter().flatten().filter(|b| b.on).cloned().collect() }
    /// A program that loads the file again while it runs should stop where the breakpoints are by now.
    /// What was compiled, or loaded once as in Python, stays as it is.
    pub fn moved_breaks(&mut self, e: &Entity<Editor>, cx: &mut Context<Self>) {
        self.keep_breaks(e, cx);
        let Some(p) = e.read(cx).buf.borrow().path.clone() else { return };
        let now: Vec<usize> = self.breaks_on(&p).iter().map(|b| b.line).collect();
        if self.debug.session.as_ref().is_some_and(|s| matches!(s.kind, dap::Kind::Js) && s.sent.get(&p).is_some_and(|l| *l != now)) { self.send_breaks(&p, true, cx).detach(); }
    }
    fn mark_known(&mut self, p: &Path, known: &[(usize, bool)], cx: &mut Context<Self>) {
        let set = |v: &mut Vec<Break>| for b in v { if let Some(k) = known.iter().find(|k| k.0 == b.line) { b.known = k.1; } };
        if let Some(v) = self.debug.breaks.get_mut(p) { set(v); }
        for e in self.editors() { if e.read(cx).buf.borrow().path.as_deref() == Some(p) { set(&mut e.read(cx).buf.borrow_mut().breaks); e.update(cx, |_, cx| cx.notify()); } }
        cx.notify();
    }

    // ---- starting and stopping ----

    /// Every configuration in the folders' launch.json files, with the folder it belongs to.
    fn launches(&self) -> Vec<(PathBuf, Value)> { self.roots.iter().flat_map(|r| config::read_jsonc(&r.join(".vscode/launch.json")).and_then(|v| v["configurations"].as_array().cloned()).unwrap_or_default().into_iter().map(|c| (r.clone(), c))).collect() }
    fn chosen(&self) -> Option<(PathBuf, Value)> {
        let all = self.launches();
        match &self.debug.choice { Some(c) if c == AUTO => None, Some(c) => all.iter().find(|x| x.1["name"] == **c).cloned().or_else(|| all.into_iter().next()), None => all.into_iter().next() }
    }
    pub fn pick_launch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let pick = |c: String| -> Act { Rc::new(move |w, window, cx| { w.debug.choice = Some(c.clone()); w.debug_start(window, cx) }) };
        let mut v = vec![Item::new("The open file or folder".into(), "worked out automatically".into(), Pic::Icon("debug-alt"), pick(AUTO.into()))];
        let all = self.launches();
        for (r, c) in &all { let n = c["name"].as_str().unwrap_or("Unnamed").to_string(); let d = match dap::kind(c["type"].as_str().unwrap_or("")) { Ok(_) => name_of(r), Err(_) => "can't be debugged here".into() }; v.push(Item::new(n.clone(), d, Pic::Icon("debug-start"), pick(n))); }
        v.push(Item::new(if all.is_empty() { "Create a launch.json file" } else { "Edit launch.json" }.into(), "for arguments, environment and more".into(), Pic::Icon("settings-gear"), Rc::new(|w, window, cx| w.edit_launch(window, cx))));
        Palette::choose(self, "What to debug", v, window, cx);
    }
    pub fn edit_launch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = self.roots.iter().find(|r| r.join(".vscode/launch.json").is_file()).or(self.roots.first()).cloned() else { return self.toast("Open a folder first", false, cx) };
        let p = root.join(".vscode/launch.json");
        if p.is_file() { self.open(&p, None, false, window, cx); return; }
        let (file, lang, roots) = self.debug_file(cx);
        let work = cx.background_spawn(async move {
            let c = dap::guess(file.as_deref(), &lang, &roots).unwrap_or_else(|_| json!({"name": "Debug", "type": "lldb", "request": "launch", "program": "${workspaceFolder}/program", "args": []}));
            let mut c = c;
            if c["args"].is_null() { c["args"] = json!([]); }
            let t = serde_json::to_string_pretty(&json!({"version": "0.2.0", "configurations": [c]})).unwrap().replace(&root.display().to_string(), "${workspaceFolder}") + "\n";
            std::fs::create_dir_all(p.parent().unwrap()).and_then(|_| config::write_atomic(&p, t.as_bytes())).map(|_| p)
        });
        cx.spawn_in(window, async move |this, cx| { let r = work.await; let _ = this.update_in(cx, |w, window, cx| match r { Ok(p) => { w.open(&p, None, false, window, cx); w.debug.choice = None; } Err(e) => w.toast(format!("launch.json wasn't made: {e}"), true, cx) }); }).detach();
    }
    fn debug_file(&self, cx: &App) -> (Option<PathBuf>, String, Vec<PathBuf>) {
        let (f, l) = match self.tab() { Some(Tab::Editor(e)) => { let b = e.read(cx).buf.borrow(); (b.path.clone(), b.lang.clone()) } _ => (None, String::new()) };
        (f, l, self.roots.clone())
    }
    /// F5: goes on if the program is stopped, and starts it if there is none.
    pub fn debug_go(&mut self, window: &mut Window, cx: &mut Context<Self>) { if self.debug.paused() { self.debug_step("continue", cx) } else if !self.debug.active() { self.debug_start(window, cx) } }
    pub fn debug_start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.debug.active() { return self.debug_restart(window, cx); }
        let c = self.chosen();
        self.debug_run(c, window, cx);
    }
    pub fn debug_restart(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let last = self.debug.last.clone();
        self.debug.post = None;
        self.debug_stop(cx);
        let root = last.as_ref().and_then(|v| v["root"].as_str()).map(PathBuf::from);
        let c = last.and_then(|v| Some((root?, v["config"].clone()))).or_else(|| self.chosen());
        self.debug_run(c, window, cx);
    }
    /// Runs the task the configuration asks for first, and then the program.
    fn debug_run(&mut self, c: Option<(PathBuf, Value)>, window: &mut Window, cx: &mut Context<Self>) {
        // Kalpa's own extensions may know the project, and may need something chosen first.
        let c = c.or_else(|| {
            let (f, l, roots) = self.debug_file(cx);
            let v = crate::kit::guess(f.as_deref().map(|f| (f, crate::theme::lang_id(&l))), &roots)?;
            Some((roots.iter().find(|r| f.as_ref().is_some_and(|f| f.starts_with(r))).or(roots.first()).cloned().unwrap_or_else(|| v["cwd"].as_str().unwrap_or("/").into()), v))
        });
        if let Some(x) = &c {
            let again = c.clone();
            if self.kit_first(&x.1, Rc::new(move |w, window, cx| w.debug_run(again.clone(), window, cx)), window, cx) { return; }
        }
        let want = c.as_ref().and_then(|c| Some((c.0.clone(), c.1["preLaunchTask"].as_str().filter(|t| !t.is_empty())?.to_string())));
        let Some((root, task)) = want else { return self.debug_launch(c, window, cx) };
        self.debug.job += 1;
        let job = self.debug.job;
        self.debug.starting = Some(task.clone());
        cx.notify();
        let again = |w: &mut Self, why: String, c: Option<(PathBuf, Value)>, window: &mut Window, cx: &mut Context<Self>| {
            let ask = window.prompt(PromptLevel::Warning, &why, None, &["Debug Anyway", "Cancel"], cx);
            let job = w.debug.job;
            cx.spawn_in(window, async move |this, cx| { let go = ask.await == Ok(0); let _ = this.update_in(cx, |w, window, cx| { if w.debug.job != job { return; } w.debug.starting = None; if go { w.debug_launch(c, window, cx) } else { cx.notify() } }); }).detach();
        };
        let (c2, t2) = (c.clone(), task.clone());
        let then = Rc::new(move |w: &mut Self, ok: Option<bool>, window: &mut Window, cx: &mut Context<Self>| {
            // Stop was pressed while it ran.
            if w.debug.job != job { return; }
            match ok { Some(true) => w.debug_launch(c2.clone(), window, cx), Some(false) => again(w, format!("The task {t2} didn't work"), c2.clone(), window, cx), None => { w.debug.starting = None; cx.notify() } }
        });
        if !self.run_named(&root, &task, Some(then), window, cx) { again(self, format!("There is no task called {task}"), c, window, cx); }
    }
    /// The task for afterwards, once the program is gone.
    fn debug_post(&mut self, cx: &mut Context<Self>) {
        let Some((root, task, window)) = self.debug.post.take() else { return };
        let me = cx.weak_entity();
        cx.defer(move |cx| { let _ = window.update(cx, |_, window, cx| me.update(cx, |w, cx| if !w.run_named(&root, &task, None, window, cx) { w.toast(format!("There is no task called {task}"), true, cx) })); });
    }
    fn debug_launch(&mut self, c: Option<(PathBuf, Value)>, window: &mut Window, cx: &mut Context<Self>) {
        // The debugger reads files from the disk.
        self.save_open(window, cx);
        for v in self.debug.breaks.values_mut() { for b in v { b.known = true; } }
        self.debug.job += 1;
        let job = self.debug.job;
        self.debug.starting = Some(c.as_ref().and_then(|c| c.1["name"].as_str()).unwrap_or("").into());
        self.debug.said = false;
        self.debug.waiting.clear();
        self.debug.console.update(cx, |e, cx| { e.read_only = false; e.set_text("", cx); e.buf.borrow_mut().forget(); e.read_only = true; });
        self.show_pane(Pane::Debug, window, cx);
        self.debug.post = c.as_ref().and_then(|c| Some((c.0.clone(), c.1["postDebugTask"].as_str().filter(|t| !t.is_empty())?.to_string(), window.window_handle())));
        let (file, lang, roots) = self.debug_file(cx);
        let (tx, mut rx) = mpsc::unbounded::<Said>();
        let building: Building = Default::default();
        self.debug.building = building.clone();
        let t2 = tx.clone();
        let work = cx.background_spawn(async move {
            let root = c.as_ref().map(|c| c.0.clone()).or_else(|| file.as_ref().and_then(|f| roots.iter().find(|r| f.starts_with(r)).cloned().or_else(|| f.parent().map(Path::to_path_buf)))).or_else(|| roots.first().cloned()).unwrap_or_else(config::home);
            let cfg = match c { Some(c) => dap::expand(&c.1, &root, file.as_deref()), None => dap::guess(file.as_deref(), &lang, &roots)? };
            let r = dap::prepare(&cfg, &root, &building, &|t| { let _ = t2.unbounded_send(Said::Text(t)); })?;
            let t3 = t2.clone();
            let client = Client::start(r.how, move |s| { let _ = t3.unbounded_send(s); })?;
            Ok::<_, No>((root, cfg, client, r.kind, r.attach, r.args, r.temp))
        });
        drop(tx);
        // What the program and the debugger say, for as long as they run.
        cx.spawn_in(window, async move |this, cx| while let Some(s) = rx.next().await { if this.update_in(cx, |w, window, cx| w.debug_said(job, s, window, cx)).is_err() { return; } }).detach();
        cx.spawn_in(window, async move |this, cx| {
            let r = work.await;
            let made = this.update_in(cx, |w, window, cx| {
                // It was called off meanwhile.
                if w.debug.job != job { return None; }
                w.debug.starting = None;
                match r {
                    Err(No::Need(t)) => { w.need_debugger(t, window, cx); None }
                    Err(No::Because(e)) => { w.debug_say(&format!("{e}\n"), cx); w.toast(e, true, cx); None }
                    Ok((root, cfg, client, kind, attach, args, temp)) => {
                        let name = cfg["name"].as_str().unwrap_or("Program").to_string();
                        w.debug.last = Some(json!({"root": root, "config": cfg}));
                        let client = Arc::new(client);
                        let init = client.ask("initialize", json!({"clientID": "kalpa-code", "clientName": "Kalpa Code", "adapterID": match kind { dap::Kind::Native => "lldb-dap", dap::Kind::Go => "go", dap::Kind::Python => "debugpy", dap::Kind::Js => "node", dap::Kind::Kit(t) => t }, "locale": "en", "linesStartAt1": true, "columnsStartAt1": true, "pathFormat": "path", "supportsVariableType": true, "supportsRunInTerminalRequest": true}));
                        w.debug.session = Some(Session { id: job, client: client.clone(), name, state: State::Starting, caps: Value::Null, thread: 0, threads: vec![], frames: vec![], frame: 0, scopes: vec![], vars: Default::default(), reason: String::new(), ids: Default::default(), sent: Default::default(), kind, temp, turn: 0, ended: false, shown: false });
                        cx.notify();
                        Some((client, init, attach, args, kind))
                    }
                }
            });
            if let Ok(None) = made { let _ = this.update(cx, |_, cx| cx.notify()); }
            let Ok(Some((client, init, attach, args, kind))) = made else { return };
            let caps = init.await;
            let ask = client.ask(if attach { "attach" } else { "launch" }, args);
            let _ = this.update(cx, |w, _| if let (Some(s), Ok(c)) = (w.debug.session.as_mut().filter(|s| s.id == job), &caps) { s.caps = c.clone(); });
            drop(client);
            if matches!(kind, dap::Kind::Native | dap::Kind::Go) {
                let _ = this.update(cx, |_, cx| cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(Duration::from_secs(6)).await;
                    let _ = this.update(cx, |w, cx| if w.debug.session.as_ref().is_some_and(|s| s.id == job && s.state == State::Starting) { w.debug_say("Still starting. If macOS is asking for your password, that is to allow debugging. It asks less often after running this in the Terminal: sudo DevToolsSecurity -enable\n", cx) });
                }).detach());
            }
            if let Err(e) = ask.await { let _ = this.update(cx, |w, cx| if w.debug.session.as_ref().is_some_and(|s| s.id == job && !s.ended) { w.debug_say(&format!("{e}\n"), cx); w.toast(format!("The program didn't start: {e}"), true, cx); w.debug_stop(cx); }); }
        }).detach();
        cx.notify();
    }
    fn need_debugger(&mut self, t: &'static crate::tools::Tool, window: &mut Window, cx: &mut Context<Self>) {
        let lang = t.about.split(':').next().unwrap_or("");
        let ask = window.prompt(PromptLevel::Info, &format!("Install the debugger for {lang}?"), Some(&format!("{} is about {} MB to download. It doesn't use Node.", if t.name == "dlv" { "Delve" } else { t.name }, t.mb)), &["Install and Debug", "Cancel"], cx);
        cx.spawn_in(window, async move |this, cx| {
            if ask.await != Ok(0) { return; }
            let job = this.update(cx, |w, cx| { w.debug.job += 1; w.debug.starting = Some(String::new()); w.debug_say(&format!("Installing {}…\n", t.name), cx); w.debug.job }).unwrap_or(0);
            let r = cx.background_spawn(async move { crate::tools::install(t, &Default::default()) }).await;
            let _ = this.update_in(cx, |w, window, cx| { if w.debug.job != job { return; } w.debug.starting = None; match r { Ok(()) => w.debug_start(window, cx), Err(e) => { w.toast(format!("{} wasn't installed: {e}", t.name), true, cx); cx.notify(); } } });
        }).detach();
    }
    pub fn debug_stop(&mut self, cx: &mut Context<Self>) {
        self.debug.job += 1;
        self.debug.starting = None;
        if let Some(c) = self.debug.building.lock().unwrap().as_mut() { let _ = c.kill(); }
        if self.debug.session.is_some() { self.debug_post(cx); }
        if let Some(s) = self.debug.session.take() {
            self.debug_say("Stopped.\n", cx);
            let (c, t) = (s.client, s.temp);
            // An app on a phone is only closed by the adapter that opened it.
            let ends = (matches!(s.kind, dap::Kind::Kit(_)) && s.caps["supportsTerminateRequest"] == true).then(|| c.ask("terminate", json!({})));
            let late = cx.background_executor().timer(Duration::from_secs(4));
            // Waits for the debugger to go, then clears up what was built.
            cx.background_spawn(async move { if let Some(e) = ends { futures::future::select(Box::pin(e), Box::pin(late)).await; } drop(c); if let Some(t) = t { let _ = std::fs::remove_dir_all(t); } }).detach();
        }
        for w in &mut self.debug.watches { w.now = None; }
        self.mark_here(cx);
        cx.notify();
    }
    /// The app is quitting, so the program goes too.
    pub fn debug_quit(&mut self) { if let Some(s) = self.debug.session.take() { s.client.quick.store(true, std::sync::atomic::Ordering::Relaxed); drop(s.client); if let Some(t) = s.temp { let _ = std::fs::remove_dir_all(t); } } }

    // ---- while it runs ----

    fn debug_said(&mut self, job: u64, s: Said, window: &mut Window, cx: &mut Context<Self>) {
        if self.debug.job != job { return; }
        match s {
            Said::Text(t) => self.debug_say(&t, cx),
            Said::Gone => if let Some(s) = &self.debug.session { if !s.ended { self.debug_say("The debugger stopped.\n", cx); } self.debug_stop_quietly(cx); },
            Said::Ask(seq, what, a) => {
                let mut ok = false;
                if what == "runInTerminal" {
                    let mut args = vec!["-c".to_string(), "\"$@\"; printf '\\nPress Enter to close '; read _".into(), "sh".into(), "/usr/bin/env".into()];
                    // `env` takes what to unset before what to set.
                    let (unset, set): (Vec<String>, Vec<String>) = a["env"].as_object().into_iter().flatten().fold((vec![], vec![]), |(mut u, mut s), (k, v)| { match v.as_str() { Some(v) => s.push(format!("{k}={v}")), None => u.extend(["-u".into(), k.clone()]) } (u, s) });
                    args.extend(unset); args.extend(set);
                    args.extend(a["args"].as_array().into_iter().flatten().filter_map(Value::as_str).map(String::from));
                    let cwd = a["cwd"].as_str().filter(|s| !s.is_empty()).map(PathBuf::from).unwrap_or_else(|| self.roots.first().cloned().unwrap_or_else(config::home));
                    self.start_terminal(&cwd, Some(("/bin/sh".into(), args)), window, cx);
                    ok = true;
                }
                if let Some(s) = &self.debug.session { s.client.answer(seq, &what, ok); }
            }
            Said::Event(e, b) => self.debug_event(&e, b, window, cx),
        }
    }
    fn debug_stop_quietly(&mut self, cx: &mut Context<Self>) { self.debug.said = true; if self.debug.session.is_some() { self.debug_post(cx); } if let Some(s) = self.debug.session.take() { let (c, t) = (s.client, s.temp); cx.background_spawn(async move { drop(c); if let Some(t) = t { let _ = std::fs::remove_dir_all(t); } }).detach(); } for w in &mut self.debug.watches { w.now = None; } self.mark_here(cx); cx.notify(); }
    fn debug_event(&mut self, e: &str, b: Value, window: &mut Window, cx: &mut Context<Self>) {
        let Some(s) = self.debug.session.as_mut() else { return };
        match e {
            "initialized" => {
                let (client, caps, id) = (s.client.clone(), s.caps.clone(), s.id);
                let files: Vec<PathBuf> = self.debug.breaks.keys().cloned().collect();
                let sent: Vec<Task<()>> = files.iter().map(|p| self.send_breaks(p, false, cx)).collect();
                let on: Vec<Value> = caps["exceptionBreakpointFilters"].as_array().into_iter().flatten().filter(|f| f["default"] == true).map(|f| f["filter"].clone()).collect();
                let throws = caps["exceptionBreakpointFilters"].is_array().then(|| client.ask("setExceptionBreakpoints", json!({"filters": on})));
                cx.spawn(async move |this, cx| {
                    futures::future::join_all(sent).await;
                    if let Some(t) = throws { let _ = t.await; }
                    if caps["supportsConfigurationDoneRequest"] == true { let _ = client.ask("configurationDone", json!({})).await; }
                    let _ = this.update(cx, |w, cx| if let Some(s) = w.debug.session.as_mut().filter(|s| s.id == id && s.state == State::Starting) { s.state = State::Running; cx.notify(); });
                }).detach();
            }
            "output" => { let t = b["output"].as_str().unwrap_or(""); if b["category"] != "telemetry" && !chatter(t) { self.debug_say(t, cx); } }
            "stopped" => {
                let first = !std::mem::replace(&mut s.shown, true);
                s.state = State::Paused;
                s.turn += 1;
                if let Some(t) = b["threadId"].as_i64() { s.thread = t; }
                let why = b["reason"].as_str().unwrap_or("");
                s.reason = match why { "breakpoint" => "Paused at a breakpoint", "step" => "Paused after a step", "exception" => "Paused on an error", "entry" => "Paused at the start", "pause" => "Paused", _ => "Paused" }.into();
                if why == "exception" { let t = b["text"].as_str().filter(|t| !t.is_empty()).or(b["description"].as_str()).unwrap_or("").to_string(); if !t.is_empty() { s.reason = format!("Paused on an error: {}", brief(&t)); let t = format!("{t}\n"); self.debug_say(&t, cx); } }
                if why == "exception" { self.ask_error(cx); }
                if first && !(self.side_open && self.side == Side::Debug) { self.show_side(Side::Debug, window, cx); }
                self.load_stack(true, window, cx);
            }
            "continued" => self.debug_running(cx),
            "breakpoint" => { let k = &b["breakpoint"]; if k["verified"] == true && let Some((p, l)) = k["id"].as_i64().and_then(|i| s.ids.get(&i)).cloned() { self.mark_known(&p, &[(l, true)], cx); } }
            "exited" => { s.ended = true; let c = b["exitCode"].as_i64().unwrap_or(0); self.debug_say(&format!("The program ended with code {c}.\n"), cx); }
            "terminated" => { s.ended = true; self.debug_flush(cx); self.debug_stop_quietly(cx); }
            // Flutter's tests end, and their adapter then waits for us.
            e if let dap::Kind::Kit(t) = s.kind && crate::kit::over(t, e, &b) => {
                let id = s.id;
                cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(std::time::Duration::from_secs(1)).await;
                    let _ = this.update(cx, |w, cx| if w.debug.session.as_ref().is_some_and(|s| s.id == id && s.state != State::Paused) { w.debug_say("The tests have ended.\n", cx); w.debug_flush(cx); w.debug_stop_quietly(cx); cx.notify(); });
                }).detach();
            }
            _ => {}
        }
        cx.notify();
    }
    /// Python names the error when it stops, and says what was wrong only when asked.
    fn ask_error(&mut self, cx: &mut Context<Self>) {
        let Some(s) = self.debug.session.as_ref().filter(|s| s.caps["supportsExceptionInfoRequest"] == true) else { return };
        let (id, turn, ask) = (s.id, s.turn, s.client.ask("exceptionInfo", json!({"threadId": s.thread})));
        cx.spawn(async move |this, cx| {
            let Ok(v) = ask.await else { return };
            let Some(t) = v["description"].as_str().map(str::trim).filter(|t| !t.is_empty()).map(String::from) else { return };
            let _ = this.update(cx, |w, cx| {
                let Some(s) = w.debug.session.as_mut().filter(|s| s.id == id && s.turn == turn && !s.reason.contains(&t)) else { return };
                s.reason = format!("{}: {}", s.reason, brief(&t));
                w.debug_say(&format!("{t}\n"), cx);
                cx.notify();
            });
        }).detach();
    }
    /// The program goes on. What it held stays in sight for a moment, so stepping doesn't flicker.
    fn debug_running(&mut self, cx: &mut Context<Self>) {
        let Some(s) = self.debug.session.as_mut().filter(|s| s.state != State::Running) else { return };
        s.state = State::Running;
        s.turn += 1;
        let (id, turn) = (s.id, s.turn);
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(220)).await;
            let _ = this.update(cx, |w, cx| {
                let Some(s) = w.debug.session.as_mut().filter(|s| s.id == id && s.turn == turn) else { return };
                (s.frames, s.scopes, s.vars, s.threads) = Default::default();
                for x in &mut w.debug.watches { x.now = None; }
                w.mark_here(cx);
                cx.notify();
            });
        }).detach();
        cx.notify();
    }
    pub fn debug_step(&mut self, how: &'static str, cx: &mut Context<Self>) {
        let Some(s) = self.debug.session.as_ref() else { return };
        if (how == "pause") != (s.state == State::Running) || s.state == State::Starting { return; }
        let ask = s.client.ask(how, json!({"threadId": s.thread}));
        if how != "pause" { self.debug_running(cx); }
        let id = s_id(&self.debug);
        cx.spawn(async move |this, cx| if let Err(e) = ask.await { let _ = this.update(cx, |w, cx| if s_id(&w.debug) == id { w.debug_say(&format!("{e}\n"), cx) }); }).detach();
    }
    fn load_stack(&mut self, go: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(s) = &self.debug.session else { return };
        let (id, turn, thread, client) = (s.id, s.turn, s.thread, s.client.clone());
        let threads = client.ask("threads", json!({}));
        cx.spawn_in(window, async move |this, cx| {
            let threads = threads.await.unwrap_or_default();
            let threads: Vec<(i64, String)> = threads["threads"].as_array().into_iter().flatten().map(|t| (t["id"].as_i64().unwrap_or(0), t["name"].as_str().unwrap_or("").into())).collect();
            // Paused by hand, some adapters don't say which thread.
            let thread = if threads.iter().any(|t| t.0 == thread) { thread } else { threads.first().map_or(thread, |t| t.0) };
            let r = client.ask("stackTrace", json!({"threadId": thread, "startFrame": 0, "levels": 60})).await.unwrap_or_default();
            drop(client);
            let _ = this.update_in(cx, |w, window, cx| {
                let roots = w.roots.clone();
                let Some(s) = w.debug.session.as_mut().filter(|s| s.id == id && s.turn == turn) else { return };
                (s.thread, s.threads) = (thread, threads);
                s.frames = r["stackFrames"].as_array().into_iter().flatten().map(|f| Frame { id: f["id"].as_i64().unwrap_or(0), name: f["name"].as_str().unwrap_or("").into(), line: f["line"].as_u64().unwrap_or(1).max(1) as usize - 1, path: f["source"]["path"].as_str().map(PathBuf::from).filter(|p| p.is_file()).map(|p| real(&p)) }).collect();
                let mine = |f: &Frame| f.path.as_ref().is_some_and(|p| roots.iter().any(|r| p.starts_with(r)));
                // An error is often raised deep in a library; the reader's own code is where to look.
                let at = if s.frames.first().is_some_and(|f| f.path.is_some()) && !s.reason.contains("error") { 0 } else { s.frames.iter().position(mine).or_else(|| s.frames.iter().position(|f| f.path.is_some())).unwrap_or(0) };
                w.pick_frame(at, go, window, cx);
            });
        }).detach();
    }
    fn pick_frame(&mut self, i: usize, go: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(s) = self.debug.session.as_mut() else { return };
        s.frame = i;
        let Some(f) = s.frames.get(i).cloned() else { self.mark_here(cx); return cx.notify() };
        s.vars.clear();
        let (id, turn, ask) = (s.id, s.turn, s.client.ask("scopes", json!({"frameId": f.id})));
        if go && let Some(p) = &f.path { self.open(p, Some((f.line, 0)), true, window, cx); }
        self.mark_here(cx);
        cx.spawn(async move |this, cx| {
            let r = ask.await.unwrap_or_default();
            let _ = this.update(cx, |w, cx| {
                let Some(s) = w.debug.session.as_mut().filter(|s| s.id == id && s.turn == turn && s.frame == i) else { return };
                s.scopes = r["scopes"].as_array().into_iter().flatten().filter(|c| c["name"] != "Registers").map(|c| (c["name"].as_str().unwrap_or("").to_string(), c["variablesReference"].as_i64().unwrap_or(0))).collect();
                if let Some((n, _)) = s.scopes.first() { let n = n.clone(); w.debug.open.insert(n); }
                w.load_open(cx);
                cx.notify();
            });
        }).detach();
        self.redo_watches(cx);
        cx.notify();
    }
    /// Asks for everything that is unfolded and isn't here yet.
    fn load_open(&mut self, cx: &mut Context<Self>) {
        let Some(s) = &self.debug.session else { return };
        let mut want = vec![];
        fn walk(s: &Session, open: &HashSet<String>, key: &str, at: i64, depth: usize, want: &mut Vec<i64>) {
            if at == 0 || depth > 12 || !open.contains(key) { return; }
            match s.vars.get(&at) { None => want.push(at), Some(v) => for x in v { walk(s, open, &format!("{key}/{}", x.name), x.inside, depth + 1, want); } }
        }
        for (n, at) in &s.scopes { walk(s, &self.debug.open, n, *at, 0, &mut want); }
        for x in &self.debug.watches { if let Some(Ok(v)) = &x.now { walk(s, &self.debug.open, &format!("watch/{}", x.text), v.inside, 0, &mut want); } }
        want.sort(); want.dedup();
        for at in want { self.load_vars(at, cx); }
    }
    fn load_vars(&mut self, at: i64, cx: &mut Context<Self>) {
        let Some(s) = &self.debug.session else { return };
        let (id, turn, frame, ask) = (s.id, s.turn, s.frame, s.client.ask("variables", json!({"variablesReference": at})));
        cx.spawn(async move |this, cx| {
            let r = ask.await;
            let _ = this.update(cx, |w, cx| {
                let Some(s) = w.debug.session.as_mut().filter(|s| s.id == id && s.turn == turn && s.frame == frame) else { return };
                let v = match r { Ok(r) => r["variables"].as_array().into_iter().flatten().map(var).collect(), Err(e) => vec![Var { name: String::new(), value: e, ty: String::new(), inside: 0, path: String::new() }] };
                s.vars.insert(at, v);
                w.load_open(cx);
                cx.notify();
            });
        }).detach();
    }
    fn evaluate(&self, text: &str, context: &str) -> Option<impl Future<Output = Result<Value, String>> + use<>> {
        let s = self.debug.session.as_ref().filter(|s| s.state != State::Starting)?;
        let mut a = json!({"expression": text, "context": context});
        if let Some(f) = s.frames.get(s.frame) { a["frameId"] = json!(f.id); }
        Some(s.client.ask("evaluate", a))
    }
    fn redo_watches(&mut self, cx: &mut Context<Self>) {
        let Some(turn) = self.debug.session.as_ref().filter(|s| s.state == State::Paused).map(|s| (s.id, s.turn, s.frame)) else { return };
        for x in self.debug.watches.clone() {
            let Some(ask) = self.evaluate(&x.text, "watch") else { continue };
            cx.spawn(async move |this, cx| {
                let r = ask.await;
                let _ = this.update(cx, |w, cx| {
                    if w.debug.session.as_ref().is_none_or(|s| (s.id, s.turn, s.frame) != turn) { return; }
                    if let Some(y) = w.debug.watches.iter_mut().find(|y| y.text == x.text) { y.now = Some(r.map(|v| Var { name: x.text.clone(), path: x.text, ..var(&v) })); }
                    w.load_open(cx);
                    cx.notify();
                });
            }).detach();
        }
    }
    fn add_watch(&mut self, t: String, cx: &mut Context<Self>) { if !t.is_empty() && !self.debug.watches.iter().any(|w| w.text == t) { self.debug.watches.push(Watch { text: t, now: None }); } self.redo_watches(cx); cx.notify(); }
    fn ask_watch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let t = self.editor().map(|e| { let r = e.read(cx); let s = r.selected(); if s.is_empty() || s.contains('\n') { r.expression(r.head()) } else { s } }).unwrap_or_default();
        Palette::ask(self, "A name or an expression to keep an eye on", &t, ("Watch", "", false), Rc::new(|t: String| Rc::new(move |w, _, cx| w.add_watch(t.clone(), cx))), window, cx);
    }
    /// Shows every editor where the program is, and lets it ask for values.
    pub fn mark_here(&mut self, cx: &mut Context<Self>) {
        let s = self.debug.session.as_ref().filter(|s| !s.frames.is_empty());
        let here = s.and_then(|s| { let f = s.frames.get(s.frame)?; Some((f.path.clone()?, f.line, s.frame == 0)) });
        let peek: Option<Peek> = s.map(|s| { let (c, f) = (s.client.clone(), s.frames.get(s.frame).map(|f| f.id)); let c = Arc::downgrade(&c); let p: Peek = Rc::new(move |t| {
            let (tx, rx) = oneshot::channel();
            if let Some(c) = c.upgrade() { let mut a = json!({"expression": t, "context": "hover"}); if let Some(f) = f { a["frameId"] = json!(f); } let ask = c.ask("evaluate", a); std::thread::spawn(move || { let r = futures::executor::block_on(ask); let _ = tx.send(r.ok().and_then(|v| v["result"].as_str().map(String::from)).filter(|s| !s.is_empty())); }); }
            rx
        }); p });
        for e in self.editors() {
            let p = e.read(cx).buf.borrow().path.clone();
            let h = here.as_ref().filter(|h| Some(&h.0) == p.as_ref()).map(|h| (h.1, h.2));
            e.update(cx, |e, cx| { if e.here != h { e.here = h; cx.notify(); } e.peek = peek.clone(); });
        }
    }

    // ---- the console ----

    /// Text for the console. A program can print faster than the window draws, so it goes in a batch at a time.
    pub fn debug_say(&mut self, t: &str, cx: &mut Context<Self>) {
        self.debug.waiting += &dap::plain(t);
        const MOST: usize = 1 << 20;
        if self.debug.waiting.len() > MOST { let mut i = self.debug.waiting.len() - MOST / 2; while !self.debug.waiting.is_char_boundary(i) { i += 1; } self.debug.waiting.drain(..i); }
        if self.debug.flush.is_none() { self.debug.flush = Some(cx.spawn(async move |this, cx| { cx.background_executor().timer(Duration::from_millis(50)).await; let _ = this.update(cx, |w, cx| w.debug_flush(cx)); })); }
    }
    fn debug_flush(&mut self, cx: &mut Context<Self>) {
        self.debug.flush = None;
        let t = std::mem::take(&mut self.debug.waiting);
        if t.is_empty() { return; }
        self.debug.said = true;
        self.debug.console.update(cx, |e, cx| e.append(&t, 5000, cx));
        cx.notify();
    }
    fn console_ask(&mut self, t: String, cx: &mut Context<Self>) {
        self.debug.past.retain(|p| *p != t);
        self.debug.past.push(t.clone());
        self.debug.at = self.debug.past.len();
        self.debug_say(&format!("> {t}\n"), cx);
        let Some(ask) = self.evaluate(&t, "repl") else { return self.debug_say("Nothing is being debugged.\n", cx) };
        cx.spawn(async move |this, cx| {
            let r = ask.await;
            let _ = this.update(cx, |w, cx| { let t = match r { Ok(v) => v["result"].as_str().unwrap_or("").to_string(), Err(e) => e }; if !t.is_empty() { w.debug_say(&format!("{}\n", t.trim_end()), cx); } w.redo_watches(cx); });
        }).detach();
    }
    pub fn debug_clear(&mut self, cx: &mut Context<Self>) { self.debug.waiting.clear(); self.debug.console.update(cx, |e, cx| { e.read_only = false; e.set_text("", cx); e.buf.borrow_mut().forget(); e.read_only = true; }); self.debug.said = self.debug.active(); cx.notify(); }
    pub fn debug_pane(&self, u: &Ui, cx: &mut Context<Self>) -> AnyElement {
        if !self.debug.said && !self.debug.active() {
            return div().size_full().p(px(16.)).flex().flex_col().gap(px(4.)).text_size(px(12.5)).child("Nothing is being debugged.").child(div().text_color(u.dim).child("Press F5 to start the open file or folder. What it prints shows here, and you can type names to see their values while it is paused.")).into_any_element();
        }
        div().size_full().flex().flex_col().bg(u.bg).child(div().flex_1().min_h_0().child(self.debug.console.clone()))
            .child(div().flex().flex_none().items_center().gap(px(6.)).h(px(30.)).px(px(12.)).border_t_1().border_color(u.border).font_family("Geist Mono").text_size(px(12.)).child(icon("chevron-right", 13., if self.debug.paused() { u.accent } else { u.dim })).child(div().flex_1().min_w_0().child(self.debug.line.clone())))
            .on_mouse_down(MouseButton::Right, cx.listener(|w, e: &MouseDownEvent, window, cx| { let t = w.debug.console.read(cx).text(); w.open_menu(e.position, Items::default().copy("Copy All", t).add("Clear", |w, _, cx| w.debug_clear(cx)), window, cx) }))
            .into_any_element()
    }

    // ---- what it looks like ----

    /// The buttons that float over the editor while a program runs.
    pub fn debug_bar(&self, u: &Ui, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.debug.active() { return None; }
        let state = self.debug.session.as_ref().map(|s| s.state).unwrap_or(State::Starting);
        let (paused, going) = (state == State::Paused, state == State::Running);
        let b = |id: &'static str, ic: &'static str, t: &'static str, c: Hsla, on: bool| { let h = u.hover; div().id(id).p(px(6.)).rounded(px(6.)).child(icon(ic, 16., if on { c } else { u.dim.opacity(0.45) })).tooltip(tip(t)).when(on, |d| d.hover(move |s| s.bg(h)).cursor_pointer()) };
        let (blue, green, red) = (u.info, u.added, u.error);
        let step = |id, ic, t, how: &'static str, cx: &mut Context<Self>| b(id, ic, t, blue, paused).on_click(cx.listener(move |w, _, _, cx| w.debug_step(how, cx)));
        Some(div().absolute().top(px(42.)).left_0().right_0().flex().justify_center().child(div().id("dbar").occlude().flex().items_center().gap(px(1.)).px(px(4.)).py(px(2.)).rounded(px(9.)).bg(u.widget).border_1().border_color(u.widget_border).shadow_lg()
            .child(if going { b("dp", "debug-pause", "Pause (F6)", blue, true).on_click(cx.listener(|w, _, _, cx| w.debug_step("pause", cx))) } else { b("dc", "debug-continue", "Continue (F5)", blue, paused).on_click(cx.listener(|w, _, _, cx| w.debug_step("continue", cx))) })
            .child(step("dn", "debug-step-over", "Step over (F10)", "next", cx)).child(step("di", "debug-step-into", "Step into (F11)", "stepIn", cx)).child(step("du", "debug-step-out", "Step out (⇧F11)", "stepOut", cx))
            .child(b("dr", "debug-restart", "Restart (⇧⌘F5)", green, true).on_click(cx.listener(|w, _, window, cx| w.debug_restart(window, cx))))
            .child(b("ds", "debug-stop", "Stop (⇧F5)", red, true).on_click(cx.listener(|w, _, _, cx| w.debug_stop(cx))))
            .when(state == State::Starting, |d| d.child(div().px(px(7.)).text_size(px(12.)).text_color(u.dim).child("Starting…")))).into_any_element())
    }
    pub fn debug_side(&self, u: &Rc<Ui>, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let d = &self.debug;
        let name = match (&d.session, self.chosen()) { (Some(s), _) => s.name.clone(), (_, Some((_, c))) => c["name"].as_str().unwrap_or("Unnamed").into(), _ => match self.tab().and_then(|t| if let Tab::Editor(e) = t { e.read(cx).buf.borrow().path.clone() } else { None }) { Some(p) => name_of(&p), None => self.roots.first().map(|r| name_of(r)).unwrap_or("Nothing open".into()) } };
        let say = |t: String| div().px(px(16.)).py(px(3.)).text_size(px(12.)).text_color(u.dim).child(SharedString::from(t));
        let mut rows: Vec<AnyElement> = vec![];
        let paused = d.paused();

        if !d.shut.contains("Variables") { match &d.session {
            Some(s) if !s.scopes.is_empty() => for (n, at) in &s.scopes { self.var_rows(s, &Var { name: n.clone(), value: String::new(), ty: String::new(), inside: *at, path: String::new() }, n, 0, false, u, &mut rows, cx); },
            Some(s) if s.state == State::Running => rows.push(say("Running. Values show when it pauses.".into()).into_any_element()),
            _ => rows.push(say("Values show when the program pauses.".into()).into_any_element()),
        } }
        let vars = std::mem::take(&mut rows);
        rows.push(self.debug_head("Watch", u, cx).child(crate::workspace::button("aw", "add", "Watch an expression", u).on_click(cx.listener(|w, _, window, cx| { cx.stop_propagation(); w.ask_watch(window, cx) }))).into_any_element());
        if !d.shut.contains("Watch") {
            if d.watches.is_empty() { rows.push(say("Nothing is being watched".into()).into_any_element()); }
            for x in &d.watches {
                let v = match &x.now { Some(Ok(v)) => v.clone(), Some(Err(_)) => Var { name: x.text.clone(), value: "not available here".into(), ty: String::new(), inside: 0, path: x.text.clone() }, None => Var { name: x.text.clone(), value: String::new(), ty: String::new(), inside: 0, path: x.text.clone() } };
                match &d.session { Some(s) => self.var_rows(s, &v, &format!("watch/{}", x.text), 0, true, u, &mut rows, cx), None => rows.push(self.var_row(&v, &format!("watch/{}", x.text), 0, false, true, u, cx).into_any_element()) }
            }
        }
        rows.push(self.debug_head("Call stack", u, cx).into_any_element());
        if !d.shut.contains("Call stack") { match &d.session {
            Some(s) if paused => {
                rows.push(div().px(px(16.)).py(px(3.)).text_size(px(12.)).text_color(u.warn).child(SharedString::from(s.reason.clone())).into_any_element());
                let many = s.threads.len() > 1;
                for (id, n) in s.threads.iter().take(100) {
                    let (id, on) = (*id, *id == s.thread);
                    if many { let h = u.hover; rows.push(div().id(("thread", id as u64)).flex().items_center().gap(px(5.)).h(px(23.)).mx(px(5.)).px(px(9.)).rounded(px(5.)).text_size(px(12.5)).hover(move |s| s.bg(h)).child(icon(if on { "chevron-down" } else { "chevron-right" }, 12., u.dim)).child(div().min_w_0().truncate().child(SharedString::from(if n.is_empty() { format!("Thread {id}") } else { n.clone() }))).on_click(cx.listener(move |w, _, window, cx| { if let Some(s) = &mut w.debug.session { s.thread = id; } w.load_stack(true, window, cx) })).into_any_element()); }
                    if !on { continue; }
                    for (i, f) in s.frames.iter().enumerate() {
                        let (here, h, bg) = (i == s.frame, u.hover, u.active);
                        rows.push(div().id(("frame", i)).flex().items_center().gap(px(8.)).h(px(23.)).mx(px(5.)).pl(px(if many { 26. } else { 11. })).pr(px(9.)).rounded(px(5.)).text_size(px(12.5)).when(here, |d| d.bg(bg)).hover(move |s| s.bg(h)).text_color(if f.path.is_some() { u.side_fg } else { u.dim })
                            .child(div().flex_1().min_w_0().truncate().child(SharedString::from(f.name.clone()))).child(div().flex_none().max_w(px(130.)).truncate().text_size(px(11.5)).text_color(u.dim).child(SharedString::from(f.path.as_ref().map(|p| format!("{}:{}", name_of(p), f.line + 1)).unwrap_or_default())))
                            .on_click(cx.listener(move |w, _, window, cx| w.pick_frame(i, true, window, cx))).into_any_element());
                    }
                }
            }
            Some(_) => rows.push(say("Running".into()).into_any_element()),
            None => rows.push(say("Nothing is running".into()).into_any_element()),
        } }
        rows.push(self.debug_head("Breakpoints", u, cx).when(!d.breaks.is_empty(), |x| x.child(crate::workspace::button("cb", "close-all", "Remove all breakpoints", u).on_click(cx.listener(|w, _, _, cx| { cx.stop_propagation(); w.clear_breaks(cx) })))).into_any_element());
        if !d.shut.contains("Breakpoints") {
            if d.breaks.values().all(|v| v.is_empty()) { rows.push(say("Click to the left of a line number to add one".into()).into_any_element()); }
            for (n, (p, k)) in d.breaks.iter().flat_map(|(p, v)| v.iter().map(move |k| (p, k))).enumerate().take(300) {
                let (p1, p2, k2, line, h) = (p.clone(), p.clone(), k.clone(), k.line, u.hover);
                let p3 = p.clone();
                let what = if !k.log.is_empty() { format!("prints “{}”", brief(&k.log)) } else if !k.cond.is_empty() { format!("when {}", brief(&k.cond)) } else { self.relative(p.parent().unwrap_or(p)) };
                rows.push(div().id(("bp", n)).flex().items_center().gap(px(7.)).h(px(23.)).mx(px(5.)).px(px(9.)).rounded(px(5.)).text_size(px(12.5)).hover(move |s| s.bg(h))
                    .child(div().id("on").child(icon(if k.on { "debug-breakpoint" } else { "debug-breakpoint-disabled" }, 14., if k.on && k.known { u.error } else { u.dim })).tooltip(tip(if k.on { "Turn off" } else { "Turn on" })).on_click(cx.listener(move |w, _, _, cx| { cx.stop_propagation(); w.change_break(&p3, line, cx, |v, i| v[i].on = !v[i].on) })))
                    .child(div().flex_none().child(SharedString::from(name_of(p)))).child(div().flex_1().min_w_0().truncate().text_size(px(11.5)).text_color(u.dim).child(SharedString::from(what))).child(div().flex_none().text_size(px(11.5)).text_color(u.dim).child((line + 1).to_string()))
                    .on_mouse_down(MouseButton::Right, cx.listener(move |w, e: &MouseDownEvent, window, cx| { let m = w.break_items(&p2, &k2); w.open_menu(e.position, m, window, cx) }))
                    .on_click(cx.listener(move |w, _, window, cx| { w.open(&p1, Some((line, 0)), true, window, cx); })).into_any_element());
            }
        }
        let (h, bh) = (u.hover, u.button_hover);
        // A long list of variables scrolls by itself, so that the rest stays in sight.
        let room = f32::from(window.viewport_size().height) - 180.;
        let most = (room - rows.len() as f32 * 23. - 40.).max(room * 0.45);
        div().size_full().flex().flex_col().child(self.head("Run and debug", u).child(crate::workspace::button("lj", "settings-gear", "Edit launch.json", u).on_click(cx.listener(|w, _, window, cx| w.edit_launch(window, cx)))))
            .child(div().flex().flex_none().items_center().gap(px(6.)).px(px(12.)).pb(px(10.))
                .child(div().id("run").flex().flex_none().items_center().gap(px(6.)).h(px(28.)).px(px(11.)).rounded(px(7.)).bg(u.button).text_color(u.button_fg).text_size(px(12.5)).hover(move |s| s.bg(bh)).child(icon("debug-start", 14., u.button_fg)).child(if d.active() { "Restart" } else { "Debug" }).tooltip(tip("Start debugging (F5)")).on_click(cx.listener(|w, _, window, cx| w.debug_start(window, cx))))
                .child(div().id("what").flex().flex_1().min_w_0().items_center().gap(px(5.)).h(px(28.)).px(px(9.)).rounded(px(7.)).border_1().border_color(u.input_border).bg(u.input_bg).text_size(px(12.5)).hover(move |s| s.bg(h)).child(div().flex_1().min_w_0().truncate().child(SharedString::from(name))).child(icon("chevron-down", 13., u.dim)).tooltip(tip("Choose what to debug")).on_click(cx.listener(|w, _, window, cx| w.pick_launch(window, cx)))))
            .child(self.debug_head("Variables", u, cx)).when(!vars.is_empty(), |d| d.child(div().id("vars").flex_none().max_h(px(most)).overflow_y_scroll().children(vars)))
            .child(div().id("dbg").flex_1().min_h_0().overflow_y_scroll().pb(px(12.)).children(rows))
    }
    fn debug_head(&self, t: &'static str, u: &Ui, cx: &mut Context<Self>) -> Stateful<Div> {
        let h = u.hover;
        div().id(t).flex().flex_none().items_center().gap(px(4.)).h(px(26.)).mx(px(5.)).pl(px(5.)).pr(px(4.)).mt(px(4.)).rounded(px(5.)).text_size(px(12.5)).font_weight(FontWeight::MEDIUM).hover(move |s| s.bg(h)).child(icon(if self.debug.shut.contains(t) { "chevron-right" } else { "chevron-down" }, 13., u.dim)).child(div().flex_1().child(t))
            .on_click(cx.listener(move |w, _, _, cx| { if !w.debug.shut.remove(t) { w.debug.shut.insert(t); } cx.notify(); }))
    }
    #[allow(clippy::too_many_arguments)]
    fn var_rows(&self, s: &Session, v: &Var, key: &str, depth: usize, watch: bool, u: &Rc<Ui>, rows: &mut Vec<AnyElement>, cx: &mut Context<Self>) {
        let open = v.inside != 0 && self.debug.open.contains(key);
        rows.push(self.var_row(v, key, depth, open, watch, u, cx).into_any_element());
        if !open || depth > 12 || rows.len() > 1500 { return; }
        let note = |t: String| div().pl(px(30. + depth as f32 * 12.)).py(px(2.)).text_size(px(12.)).text_color(u.dim).child(SharedString::from(t)).into_any_element();
        match s.vars.get(&v.inside) {
            None => rows.push(note("Loading…".into())),
            Some(list) if list.is_empty() => rows.push(note("Nothing here".into())),
            Some(list) => {
                let show = self.debug.more.get(key).copied().unwrap_or(SHOW);
                for x in list.iter().take(show) { self.var_rows(s, x, &format!("{key}/{}", x.name), depth + 1, false, u, rows, cx); }
                if list.len() > show {
                    let (k, left, h) = (key.to_string(), list.len() - show, u.hover);
                    rows.push(div().id(ElementId::Name(format!("more/{key}").into())).flex().items_center().h(px(22.)).mx(px(5.)).pl(px(22. + (depth + 1) as f32 * 12.)).rounded(px(5.)).text_size(px(12.)).text_color(u.link).hover(move |s| s.bg(h)).child(SharedString::from(if left > SHOW { format!("Show {SHOW} more of {left}") } else { format!("Show {left} more") }))
                        .on_click(cx.listener(move |w, _, _, cx| { w.debug.more.insert(k.clone(), show + SHOW); cx.notify(); })).into_any_element());
                }
            }
        }
    }
    #[allow(clippy::too_many_arguments)]
    fn var_row(&self, v: &Var, key: &str, depth: usize, open: bool, watch: bool, u: &Rc<Ui>, cx: &mut Context<Self>) -> Stateful<Div> {
        let (k, m, h) = (key.to_string(), v.clone(), u.hover);
        let scope = v.value.is_empty() && v.path.is_empty() && depth == 0;
        let color = if v.value.starts_with(['"', '\'']) { u.ansi[2] } else if v.value.starts_with(|c: char| c.is_ascii_digit() || c == '-') { u.ansi[4] } else { u.text };
        div().id(ElementId::Name(format!("v/{key}").into())).flex().items_center().gap(px(4.)).h(px(22.)).mx(px(5.)).pl(px(5. + depth as f32 * 12.)).pr(px(8.)).rounded(px(5.)).text_size(px(12.)).hover(move |s| s.bg(h))
            .child(div().flex_none().w(px(13.)).when(v.inside != 0, |d| d.child(icon(if open { "chevron-down" } else { "chevron-right" }, 12., u.dim))))
            .child(div().truncate().map(|d| if v.value.is_empty() { d.flex_1().min_w_0() } else { d.flex_none().max_w(px(150.)) }).when(!scope, |d| d.font_family("Geist Mono").text_color(u.ansi[5])).child(SharedString::from(v.name.clone())))
            .when(!v.value.is_empty(), |d| d.child(div().flex_1().min_w_0().truncate().font_family("Geist Mono").text_color(color).child(SharedString::from(brief(&v.value)))))
            .when(!v.ty.is_empty(), |d| d.tooltip(tip(format!("{}: {}", v.name, brief(&v.ty)))))
            .when(!scope, |d| d.on_mouse_down(MouseButton::Right, cx.listener(move |w, e: &MouseDownEvent, window, cx| {
                let (path, name) = (m.path.clone(), m.name.clone());
                let i = Items::default().copy("Copy Value", m.value.clone()).copy("Copy Name", if path.is_empty() { name.clone() } else { path.clone() })
                    .when(!watch && !path.is_empty(), |i| i.add("Add to Watch", move |w, _, cx| w.add_watch(path.clone(), cx))).when(watch, |i| i.add("Stop Watching", move |w, _, cx| { w.debug.watches.retain(|x| x.text != name); cx.notify(); }));
                w.open_menu(e.position, i, window, cx);
            })))
            .on_click(cx.listener(move |w, _, _, cx| { if !w.debug.open.remove(&k) { w.debug.open.insert(k.clone()); } w.load_open(cx); cx.notify(); }))
    }
}
/// What the debuggers say about themselves each time.
fn chatter(t: &str) -> bool { ["Running preRunCommands", "(lldb) command script import", "warning: This version of LLDB has no plugin", "WARNING: undefined behavior - Go version", "Type 'dlv help'", "Detaching"].iter().any(|s| t.starts_with(s)) || t.starts_with("Process ") && t.contains("exited with status") }
const SHOW: usize = 100;
fn s_id(d: &Debug) -> Option<u64> { d.session.as_ref().map(|s| s.id) }

#[cfg(test)]
mod tests {
    use super::{brief, var};
    use serde_json::json;
    #[test]
    fn reads_values() {
        let v = var(&json!({"name": "s", "value": "{a:1}", "type": "S", "variablesReference": 7, "evaluateName": "x.s"}));
        assert_eq!((v.name.as_str(), v.value.as_str(), v.inside, v.path.as_str()), ("s", "{a:1}", 7, "x.s"));
        assert_eq!(var(&json!({"result": "3"})).value, "3");
        assert_eq!(var(&json!({"value": "42 {}"})).value, "42");
        assert_eq!(var(&json!({"value": "main.T {}"})).value, "main.T {}");
        assert_eq!(brief("a\nb"), "a b");
        assert_eq!(brief(&"é".repeat(400)).chars().count(), 301);
    }
}
