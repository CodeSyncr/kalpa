//! Tasks from .vscode/tasks.json, and those a project has without one. They run in the terminal, and what a compiler says becomes problems.
use crate::{config::{self, Settings}, dap, lsp::Diag, palette::{Item, Palette, Pic}, terminal::{Exited, Terminal}, workspace::*};
use futures::{FutureExt, channel::oneshot, future::LocalBoxFuture};
use gpui::*;
use regex::Regex;
use serde_json::{Value, json};
use std::{cell::RefCell, collections::HashMap, path::{Path, PathBuf}, rc::Rc, sync::Arc, time::Duration};

/// `found` is for one that was worked out from the project, not written down.
#[derive(Clone, Debug, PartialEq)]
pub struct Job { pub label: String, pub root: PathBuf, raw: Value, found: bool }
impl Job {
    /// Its group, and whether it is that group's default.
    fn group(&self) -> (&str, bool) { match &self.raw["group"] { Value::String(s) => (s, false), g => (g["kind"].as_str().unwrap_or(""), g["isDefault"] == true || g["isDefault"].is_string()) } }
    fn about(&self) -> String { let c = &self.raw["command"]; let s = c.as_str().or(c["value"].as_str()).or(self.raw["script"].as_str()).unwrap_or(""); if self.found { "found in the project".into() } else if s.is_empty() { "runs other tasks".into() } else { [s.to_string()].into_iter().chain(self.raw["args"].as_array().into_iter().flatten().filter_map(|a| a.as_str().or(a["value"].as_str())).map(String::from)).collect::<Vec<_>>().join(" ") } }
}
/// Told how a task went: whether it worked, or nothing if it was called off.
pub type Then = Rc<dyn Fn(&mut Workspace, Option<bool>, &mut Window, &mut Context<Workspace>)>;
struct Live { label: String, root: PathBuf, term: WeakEntity<Terminal> }
#[derive(Default)]
pub struct Tasks { live: Vec<Live>, last: Option<(PathBuf, String)> }

// ---- reading ----

fn over(a: &mut Value, b: &Value) { match (a, b) { (Value::Object(a), Value::Object(b)) => for (k, v) in b { over(a.entry(k.clone()).or_insert(Value::Null), v); }, (a, b) => *a = b.clone() } }
/// A task with what the file says for all of them beneath it, and what it says for macOS on top.
fn read(doc: &Value, root: &Path) -> Vec<Job> {
    let mut base = json!({});
    for k in ["options", "presentation", "problemMatcher"] { for d in [doc, &doc["osx"]] { if !d[k].is_null() { over(&mut base[k], &d[k]); } } }
    if let Value::Object(m) = &mut base { m.retain(|_, v| !v.is_null()); }
    doc["tasks"].as_array().into_iter().flatten().map(|t| {
        let mut raw = base.clone();
        over(&mut raw, t);
        if t["osx"].is_object() { over(&mut raw, &t["osx"]); }
        let words = |k: &str| t[k].as_str().or(t[k]["value"].as_str()).map(String::from);
        let label = words("label").or(words("taskName")).or_else(|| words("script").map(|s| format!("npm: {s}"))).or(words("command")).unwrap_or("Unnamed".into());
        Job { label, root: root.into(), raw, found: false }
    }).collect()
}
fn made(root: &Path, label: String, raw: Value) -> Job { Job { label, root: root.into(), raw, found: true } }
fn find(root: &Path) -> Vec<Job> {
    let mut v = vec![];
    if root.join("Cargo.toml").is_file() { for (c, g) in [("build", "build"), ("test", "test"), ("run", ""), ("check", "build"), ("clippy", "build")] { v.push(made(root, format!("cargo {c}"), json!({"type": "cargo", "command": c, "group": g}))); } }
    if root.join("go.mod").is_file() { for (c, g) in [("build", "build"), ("test", "test"), ("vet", "build")] { v.push(made(root, format!("go {c}"), json!({"type": "go", "command": c, "args": ["./..."], "group": g}))); } }
    if root.join("Package.swift").is_file() { for c in ["build", "test"] { v.push(made(root, format!("swift {c}"), json!({"type": "process", "command": "swift", "args": [c], "group": c, "problemMatcher": "$gcc"}))); } }
    if let Some(p) = config::read_jsonc(&root.join("package.json")) { for s in p["scripts"].as_object().into_iter().flatten().map(|s| s.0) { v.push(made(root, format!("npm: {s}"), json!({"type": "npm", "script": s, "group": if s == "build" { "build" } else if s == "test" { "test" } else { "" }}))); } }
    if ["Makefile", "makefile", "GNUmakefile"].iter().any(|f| root.join(f).is_file()) { v.push(made(root, "make".into(), json!({"type": "process", "command": "make", "group": "build", "problemMatcher": "$gcc"}))); }
    v
}
pub fn all(roots: &[PathBuf], file: Option<&Path>) -> Vec<Job> {
    let mut v: Vec<Job> = roots.iter().flat_map(|r| config::read_jsonc(&r.join(".vscode/tasks.json")).map(|d| read(&d, r)).unwrap_or_default()).collect();
    if let (Some(f), Some(r)) = (file, roots.first()) && let Some(d) = config::read_jsonc(f) { v.extend(read(&d["tasks"], r)); }
    let own = v.len();
    for j in roots.iter().flat_map(|r| find(r)) { if !v[..own].iter().any(|o| o.root == j.root && o.label == j.label) { v.push(j); } }
    v
}

// ---- the command ----

fn has(v: &Value, what: &str, out: &mut Vec<String>) {
    match v {
        Value::String(s) => { let mut r = s.as_str(); while let Some(i) = r.find(what) { r = &r[i + what.len()..]; let n = r[..r.find('}').unwrap_or(r.len())].to_string(); if !out.contains(&n) { out.push(n); } } }
        Value::Array(a) => a.iter().for_each(|x| has(x, what, out)),
        Value::Object(m) => m.values().for_each(|x| has(x, what, out)),
        _ => {}
    }
}
fn fill(v: &mut Value, with: &HashMap<String, String>) {
    match v {
        Value::String(s) => for (k, x) in with { if s.contains(k) { *s = s.replace(k, x); } },
        Value::Array(a) => a.iter_mut().for_each(|x| fill(x, with)),
        Value::Object(m) => m.values_mut().for_each(|x| fill(x, with)),
        _ => {}
    }
}
/// A word for the shell. Plain words with spaces are quoted, as VS Code does; anything else is left for the shell to read.
fn word(v: &Value) -> String {
    let strong = |s: &str| format!("'{}'", s.replace('\'', "'\\''"));
    match v {
        Value::String(s) => { let done = s.len() > 1 && ["'", "\""].iter().any(|q| s.starts_with(q) && s.ends_with(q)); if s.contains(char::is_whitespace) && !done { strong(s) } else { s.clone() } }
        Value::Object(_) => { let s = v["value"].as_str().unwrap_or(""); match v["quoting"].as_str() {
            Some("escape") => s.chars().flat_map(|c| (!c.is_alphanumeric() && !"_-./:=@%+,".contains(c)).then_some('\\').into_iter().chain([c])).collect(),
            Some("weak") => format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\"")),
            _ => strong(s) } }
        v => v.to_string(),
    }
}
#[derive(Debug, PartialEq)]
struct Line { program: String, args: Vec<String>, cwd: PathBuf, show: String }
/// What to run for a task whose variables are filled in. Nothing if it only runs others.
fn line(raw: &Value, root: &Path) -> Result<Option<Line>, String> {
    let text = |v: &Value| v.as_str().or(v["value"].as_str()).unwrap_or("").to_string();
    let args: Vec<Value> = raw["args"].as_array().cloned().unwrap_or_default();
    let plain = || args.iter().map(text).collect::<Vec<_>>();
    let cwd = raw["options"]["cwd"].as_str().filter(|s| !s.is_empty()).map_or(root.to_path_buf(), |c| root.join(c));
    let kind = raw["type"].as_str().unwrap_or("shell");
    let (program, args, show) = match kind {
        "cargo" | "go" => { let a: Vec<String> = [text(&raw["command"])].into_iter().chain(plain()).filter(|s| !s.is_empty()).collect(); let s = format!("{kind} {}", a.join(" ")); (kind.to_string(), a, s) }
        "npm" => { let mut a = vec!["run".to_string(), text(&raw["script"])]; if let Some(p) = raw["path"].as_str().filter(|p| !p.is_empty()) { a.splice(0..0, ["--prefix".into(), p.into()]); } let s = format!("npm {}", a.join(" ")); ("npm".into(), a, s) }
        "shell" | "process" => {
            let c = text(&raw["command"]);
            if c.is_empty() { return if raw["dependsOn"].is_null() { Err("it has no command".into()) } else { Ok(None) }; }
            if kind == "process" { let a = plain(); let s = [c.clone()].into_iter().chain(a.clone()).collect::<Vec<_>>().join(" "); (c, a, s) }
            else {
                let l = if args.is_empty() { c } else { [&raw["command"]].into_iter().chain(&args).map(word).collect::<Vec<_>>().join(" ") };
                let sh = &raw["options"]["shell"];
                let mut a: Vec<String> = sh["args"].as_array().map_or(vec!["-c".into()], |a| a.iter().map(text).collect());
                a.push(l.clone());
                (sh["executable"].as_str().map(String::from).or_else(|| config::shell_env().get("SHELL").cloned()).unwrap_or("/bin/zsh".into()), a, l)
            }
        }
        k => return Err(format!("tasks of type “{k}” come from an extension, which can't run here")),
    };
    // `env` sets what the task asks for, and finds the program on the PATH that leaves.
    let mut a: Vec<String> = raw["options"]["env"].as_object().into_iter().flatten().map(|(k, v)| format!("{k}={}", v.as_str().map_or_else(|| v.to_string(), String::from))).collect();
    a.push(program);
    a.extend(args);
    Ok(Some(Line { program: "/usr/bin/env".into(), args: a, cwd, show }))
}

// ---- what compilers say ----

#[derive(Clone, Default)]
struct Pat { re: Option<Regex>, file: usize, line: usize, col: usize, place: usize, end_line: usize, end_col: usize, level: usize, message: usize, again: bool }
/// Finds problems in output, one line pattern after another. `begins` and `ends` tell when a watching task is busy.
#[derive(Clone, Default)]
pub struct Matcher { pats: Vec<Pat>, base: Option<PathBuf>, level: u64, begins: Option<Regex>, ends: Option<Regex> }
#[derive(Clone, Debug, PartialEq)]
pub struct Finding { path: PathBuf, start: (usize, usize), end: (usize, usize), level: u64, message: String }

fn level(s: &str, or: u64) -> u64 { let s = s.to_lowercase(); if s.contains("error") || s == "e" { 1 } else if s.starts_with("warn") || s == "w" { 2 } else if s.starts_with("info") || s == "note" || s == "i" { 3 } else { or } }
fn pattern(v: &Value) -> Result<Pat, String> {
    let n = |k: &str, or: usize| v[k].as_u64().map_or(or, |n| n as usize);
    let t = v["regexp"].as_str().unwrap_or("");
    let place = n("location", 0);
    let plain = ["file", "line", "message", "location", "column", "severity"].iter().all(|k| v[k].is_null());
    Ok(Pat { re: Some(Regex::new(t).map_err(|_| format!("the pattern {t} can't be read"))?), file: n("file", if plain { 1 } else { 0 }), line: n("line", if plain { 2 } else { 0 }), col: n("column", if plain { 3 } else { 0 }), place, end_line: n("endLine", 0), end_col: n("endColumn", 0), level: n("severity", 0), message: n("message", if plain { 4 } else { 0 }), again: v["loop"] == true })
}
fn known(name: &str) -> Option<Value> {
    Some(match name.trim_start_matches('$') {
        "rustc" | "rustc-json" | "cargo" => json!([{"regexp": r"^(warning|error)(?:\[\w+\])?: (.*)$", "severity": 1, "message": 2}, {"regexp": r"^\s*-->\s*(.*?):(\d+):(\d+)\s*$", "file": 1, "line": 2, "column": 3}]),
        "rustc-watch" => json!({"pattern": known("rustc")?, "background": {"beginsPattern": r"^\[Running\b", "endsPattern": r"^\[Finished running\b"}}),
        "gcc" | "clang" => json!({"regexp": r"^(.*?):(\d+):(\d*):?\s+(?:fatal\s+)?(warning|error):\s+(.*)$", "file": 1, "line": 2, "column": 3, "severity": 4, "message": 5}),
        "go" => json!({"regexp": r"^(?:vet: )?([^:\s][^:]*\.go):(\d+)(?::(\d+))?: (.*)$", "file": 1, "line": 2, "column": 3, "message": 4}),
        "tsc" => json!({"regexp": r"^(\S.*?)[(:](\d+)[,:](\d+)(?:\):\s+|\s+-\s+)(error|warning|info)\s+(TS\d+\s*:\s*.*)$", "file": 1, "line": 2, "column": 3, "severity": 4, "message": 5}),
        "tsc-watch" => json!({"pattern": known("tsc")?, "background": {"activeOnStart": true, "beginsPattern": r"Starting (?:incremental )?compilation", "endsPattern": r"(?:Compilation complete\.|Found \d+ errors?\.) Watching for file changes"}}),
        "eslint-stylish" => json!([{"regexp": r"^((?:\.{0,2}/).*)$", "file": 1}, {"regexp": r"^\s+(\d+):(\d+)\s+(error|warning|info)\s+(.+?)(?:\s\s+.*)?$", "line": 1, "column": 2, "severity": 3, "message": 4, "loop": true}]),
        "eslint-compact" => json!({"regexp": r"^(.+):\sline\s(\d+),\scol\s(\d+),\s(Error|Warning|Info)\s-\s(.+)$", "file": 1, "line": 2, "column": 3, "severity": 4, "message": 5}),
        "msCompile" => json!({"regexp": r"^\s*(\S.*?)\(([\d,]+)\)\s*:\s+(?:\S+\s+)?((?:fatal +)?error|warning|info)\s+(\w+\d+\s*:\s*.*)$", "file": 1, "location": 2, "severity": 3, "message": 4}),
        _ => return None,
    })
}
/// Reads `problemMatcher`, or picks one that suits the command if there is none. The second list is what couldn't be read.
fn matchers(raw: &Value, show: &str, root: &Path, cwd: &Path) -> (Vec<Matcher>, Vec<String>) {
    let (mut out, mut bad) = (vec![], vec![]);
    let list = match &raw["problemMatcher"] {
        Value::Array(a) => a.clone(),
        Value::Null => { let first = show.split_whitespace().next().unwrap_or("").rsplit('/').next().unwrap_or(""); match first { "cargo" | "rustc" => vec![json!("$rustc")], "go" => vec![json!("$go")], "gcc" | "g++" | "cc" | "c++" | "clang" | "clang++" | "swiftc" => vec![json!("$gcc")], "tsc" => vec![json!("$tsc")], _ => vec![] } }
        v => vec![v.clone()],
    };
    for v in list {
        let r = (|| -> Result<Matcher, String> {
            let none = |n: &str| format!("there is no problem matcher called {n} here");
            let mut m = match &v { Value::String(s) => { let k = known(s).ok_or_else(|| none(s))?; if k["pattern"].is_null() { json!({"pattern": k}) } else { k } } v => v.clone() };
            if let Some(b) = m["base"].as_str().map(String::from) { let k = known(&b).ok_or_else(|| none(&b))?; let mut under = if k["pattern"].is_null() { json!({"pattern": k}) } else { k }; over(&mut under, &m); m = under; }
            let p = match &m["pattern"] { Value::String(s) => { let k = known(s).ok_or_else(|| none(s))?; if k["pattern"].is_null() { k } else { k["pattern"].clone() } } p => p.clone() };
            let pats = match &p { Value::Array(a) => a.iter().map(pattern).collect::<Result<Vec<_>, _>>()?, Value::Null => return Err("it has no pattern".into()), p => vec![pattern(p)?] };
            let (how, base) = match &m["fileLocation"] { Value::Array(a) => (a[0].as_str().unwrap_or(""), a.get(1).and_then(Value::as_str)), Value::String(s) => (s.as_str(), None), _ => ("", None) };
            let base = match how { "absolute" => None, _ => Some(match base { Some(b) => root.join(b), None => if how == "relative" { root } else { cwd }.to_path_buf() }) };
            let bg = |k: &str| { let v = &m["background"][k]; v.as_str().or(v["regexp"].as_str()).and_then(|r| Regex::new(r).ok()) };
            Ok(Matcher { pats, base, level: level(m["severity"].as_str().unwrap_or(""), 1), begins: bg("beginsPattern"), ends: bg("endsPattern") })
        })();
        match r { Ok(m) => out.push(m), Err(e) => bad.push(e) }
    }
    (out, bad)
}
impl Matcher {
    fn scan(&self, all: &[String]) -> Vec<Finding> {
        // A task that watches starts over with each round.
        let from = self.begins.as_ref().and_then(|b| all.iter().rposition(|l| b.is_match(l))).unwrap_or(0);
        let lines = &all[from..];
        let (mut out, mut i): (Vec<Finding>, usize) = (vec![], 0);
        while i < lines.len() {
            let (mut got, mut at): (HashMap<&str, String>, usize) = (HashMap::new(), i);
            let mut whole = !self.pats.is_empty();
            for p in &self.pats {
                let mut any = false;
                while let Some(c) = lines.get(at).and_then(|l| p.re.as_ref()?.captures(l)) {
                    for (k, n) in [("file", p.file), ("line", p.line), ("col", p.col), ("place", p.place), ("endLine", p.end_line), ("endCol", p.end_col), ("level", p.level), ("message", p.message)] { if n > 0 && let Some(m) = c.get(n) { got.insert(k, m.as_str().trim().into()); } }
                    (any, at) = (true, at + 1);
                    if !p.again { break; }
                    if let Some(f) = self.finding(&got) && !out.contains(&f) { out.push(f); }
                }
                if !any { whole = false; break; }
            }
            if whole { if !self.pats.last().is_some_and(|p| p.again) && let Some(f) = self.finding(&got) && !out.contains(&f) { out.push(f); } i = at.max(i + 1); } else { i += 1; }
        }
        out
    }
    fn finding(&self, g: &HashMap<&str, String>) -> Option<Finding> {
        let f = Path::new(g.get("file")?);
        let path = match &self.base { Some(b) => b.join(f), None => f.into() };
        let path = std::fs::canonicalize(&path).unwrap_or(path);
        let n = |k: &str| g.get(k).and_then(|s| s.parse::<usize>().ok());
        let place: Vec<usize> = g.get("place").map(|p| p.split(',').filter_map(|n| n.trim().parse().ok()).collect()).unwrap_or_default();
        let line = n("line").or(place.first().copied())?.max(1) - 1;
        let col = n("col").or(place.get(1).copied()).map(|c| c.max(1) - 1);
        // With no column the whole line is meant.
        let start = (line, col.unwrap_or(0));
        let end = match (n("endLine").or(place.get(2).copied()), n("endCol").or(place.get(3).copied())) { (l, Some(c)) => (l.map_or(line, |l| l.max(1) - 1), c.max(1) - 1), _ => (line, col.map_or(100_000, |c| c + 1)) };
        Some(Finding { path, start, end: end.max(start), level: g.get("level").map_or(self.level, |l| level(l, self.level)), message: g.get("message").cloned().unwrap_or("Problem".into()) })
    }
}

// ---- running ----

type Done = oneshot::Receiver<Option<i32>>;
impl Workspace {
    fn jobs(&self) -> Vec<Job> { all(&self.roots, self.file.as_deref()) }
    /// Says so if a tasks.json can't be read, since its tasks would only be missing.
    fn tasks_broken(&mut self, cx: &mut Context<Self>) -> bool {
        let bad = self.roots.iter().map(|r| r.join(".vscode/tasks.json")).find(|p| p.is_file() && config::read_jsonc(p).is_none());
        if let Some(p) = &bad { self.toast(format!("{} has a mistake in it, so its tasks can't be read", self.relative(p)), true, cx); }
        bad.is_some()
    }
    fn choose_task(&mut self, hint: &str, v: Vec<Job>, window: &mut Window, cx: &mut Context<Self>) {
        let many = self.roots.len() > 1;
        let mut items: Vec<Item> = v.into_iter().filter(|j| j.raw["hide"] != true).map(|j| { let d = if many { format!("{}: {}", name_of(&j.root), j.about()) } else { j.about() }; Item::new(j.label.clone(), d, Pic::Icon(if j.found { "wand" } else { "tools" }), Rc::new(move |w, window, cx| w.run_task(j.clone(), None, window, cx))) }).collect();
        let have = self.roots.iter().any(|r| r.join(".vscode/tasks.json").is_file());
        items.push(Item::new(if have { "Edit tasks.json" } else { "Create a tasks.json file" }.into(), "for your own commands".into(), Pic::Icon("settings-gear"), Rc::new(|w, window, cx| w.edit_tasks(window, cx))));
        Palette::choose(self, hint, items, window, cx);
    }
    pub fn pick_task(&mut self, name: Option<&str>, window: &mut Window, cx: &mut Context<Self>) {
        if self.roots.is_empty() { return self.toast("Open a folder to run its tasks", false, cx); }
        self.tasks_broken(cx);
        let v = self.jobs();
        match name { None => self.choose_task("Run a task", v, window, cx), Some(n) => match v.into_iter().find(|j| j.label == n) { Some(j) => self.run_task(j, None, window, cx), None => self.toast(format!("There is no task called {n}"), true, cx) } }
    }
    /// The build or test task: the default one, the only one, or whichever is chosen.
    pub fn group_task(&mut self, kind: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        if self.roots.is_empty() { return self.toast("Open a folder to run its tasks", false, cx); }
        if self.tasks_broken(cx) { return; }
        let v: Vec<Job> = self.jobs().into_iter().filter(|j| j.group().0 == kind).collect();
        let main: Vec<&Job> = v.iter().filter(|j| j.group().1).collect();
        let own: Vec<&Job> = v.iter().filter(|j| !j.found).collect();
        let one = match (&main[..], &own[..], &v[..]) { ([j], ..) => Some((*j).clone()), ([], [j], _) => Some((*j).clone()), ([], [], [j]) => Some(j.clone()), _ => None };
        match one { Some(j) => self.run_task(j, None, window, cx), None => self.choose_task(if kind == "test" { "Choose a test task" } else { "Choose a build task" }, v, window, cx) }
    }
    pub fn rerun_task(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let j = self.task_state.last.clone().and_then(|(r, l)| self.jobs().into_iter().find(|j| j.root == r && j.label == l));
        match j { Some(j) => self.run_task(j, None, window, cx), None => self.pick_task(None, window, cx) }
    }
    pub fn stop_task(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let on: Vec<(String, WeakEntity<Terminal>)> = self.task_state.live.iter().map(|l| (l.label.clone(), l.term.clone())).collect();
        match &on[..] {
            [] => self.toast("No task is running", false, cx),
            [(_, t)] => { let t = t.clone(); self.end_task(&t, window, cx) }
            _ => { let v = on.into_iter().map(|(l, t)| Item::new(l, "running".into(), Pic::Icon("debug-stop"), Rc::new(move |w, window, cx| w.end_task(&t, window, cx)))).collect(); Palette::choose(self, "Which task to stop", v, window, cx) }
        }
    }
    fn end_task(&mut self, t: &WeakEntity<Terminal>, window: &mut Window, cx: &mut Context<Self>) {
        self.task_state.live.retain(|l| l.term != *t);
        if let Some(t) = t.upgrade() { self.close_term(&t, window, cx); }
    }
    pub fn edit_tasks(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = self.roots.iter().find(|r| r.join(".vscode/tasks.json").is_file()).or(self.roots.first()).cloned() else { return self.toast("Open a folder first", false, cx) };
        let p = root.join(".vscode/tasks.json");
        if !p.is_file() {
            let mut first = true;
            let mut v: Vec<Value> = find(&root).into_iter().filter(|j| ["build", "test"].contains(&j.group().0) && !["check", "clippy", "vet"].iter().any(|n| j.label.ends_with(n))).map(|j| {
                let mut t = json!({"label": j.label});
                over(&mut t, &j.raw);
                if j.group().0 == "build" && std::mem::take(&mut first) { t["group"] = json!({"kind": "build", "isDefault": true}); }
                t
            }).collect();
            if v.is_empty() { v.push(json!({"label": "hello", "type": "shell", "command": "echo Hello", "group": {"kind": "build", "isDefault": true}, "problemMatcher": []})); }
            let t = serde_json::to_string_pretty(&json!({"version": "2.0.0", "tasks": v})).unwrap() + "\n";
            if let Err(e) = config::write_atomic(&p, t.as_bytes()) { return self.toast(format!("tasks.json wasn't made: {e}"), true, cx); }
        }
        self.open(&p, None, false, window, cx);
    }
    /// Runs a task and what it depends on, then says how it went.
    pub fn run_task(&mut self, j: Job, then: Option<Then>, window: &mut Window, cx: &mut Context<Self>) {
        if Settings::get(cx).str("task.saveBeforeRun", "always") != "never" { self.save_open(window, cx); }
        self.task_state.last = Some((j.root.clone(), j.label.clone()));
        cx.spawn_in(window, async move |this, cx| {
            let label = j.label.clone();
            let r = run(this.clone(), j, vec![], cx.clone()).await;
            let _ = this.update_in(cx, |w, window, cx| {
                if let Err(Some(e)) = &r { w.toast(format!("The task {label} didn't run: {e}"), true, cx); }
                if let Some(t) = then { t(w, if let Err(None) = r { None } else { Some(matches!(r, Ok(Some(0)))) }, window, cx) }
            });
        }).detach();
    }
    /// The task named in launch.json, run before the program starts or after it ends.
    pub fn run_named(&mut self, root: &Path, name: &str, then: Option<Then>, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let v = self.jobs();
        let j = if name == "${defaultBuildTask}" { v.iter().find(|j| j.root == root && j.group() == ("build", true)) } else { v.iter().find(|j| j.root == root && j.label == name).or(v.iter().find(|j| j.label == name)) };
        let Some(j) = j.cloned() else { return false };
        self.run_task(j, then, window, cx);
        true
    }
    /// Starts a task's command in the terminal. Gives what tells when it ends.
    fn start_task(&mut self, j: &Job, mut raw: Value, with: &HashMap<String, String>, window: &mut Window, cx: &mut Context<Self>) -> Result<Option<Done>, String> {
        fill(&mut raw, with);
        let (file, more) = match self.editor() {
            Some(e) => { let e = e.read(cx); (e.buf.borrow().path.clone(), HashMap::from([("${lineNumber}".to_string(), (e.cursor().0 + 1).to_string()), ("${selectedText}".into(), e.selected())])) }
            None => (self.tab().and_then(|t| self.tab_path(t, cx)), HashMap::new()),
        };
        fill(&mut raw, &more);
        let mut names = vec![];
        has(&raw, "${config:", &mut names);
        let set = names.into_iter().map(|n| { let v = Settings::get(cx).map.get(&n).map_or(String::new(), |v| v.as_str().map_or_else(|| v.to_string(), String::from)); (format!("${{config:{n}}}"), v) }).collect();
        fill(&mut raw, &set);
        let mut cant = vec![];
        has(&raw, "${command:", &mut cant);
        if let Some(c) = cant.first() { return Err(format!("it uses ${{command:{c}}}, which comes from an extension")); }
        let mut wants = vec![];
        for n in ["${file", "${relativeFile"] { has(&raw, n, &mut wants); }
        if !wants.is_empty() && file.is_none() { return Err("it needs an open file".into()); }
        let raw = dap::expand(&raw, &j.root, file.as_deref());
        let Some(l) = line(&raw, &j.root)? else { return Ok(None) };
        if !l.cwd.is_dir() { return Err(format!("the folder {} isn't there", l.cwd.display())); }
        let (find, bad) = matchers(&raw, &l.show, &j.root, &l.cwd);
        for b in bad { self.toast(format!("Problems from {} may be missing: {b}", j.label), true, cx); }
        let say = &raw["presentation"];
        // Finished tasks give up their terminal, unless they were asked to keep it.
        let old: Vec<Entity<Terminal>> = self.terms_where(|t| t.task.as_ref().is_some_and(|(n, keep)| t.done && (*n == j.label || !keep)), cx);
        if say["panel"] != "new" { for t in old { self.close_term(&t, window, cx); } }
        let t = Terminal::open(&l.cwd, Some((l.program, l.args)), cx).map_err(|e| e.to_string())?;
        let quiet = matches!(say["reveal"].as_str(), Some("never" | "silent"));
        t.update(cx, |t, _| { t.title = j.label.clone(); t.task = Some((j.label.clone(), matches!(say["panel"].as_str(), Some("dedicated" | "new")))); if say["echo"] != false { t.tell(&format!("\x1b[2m> {}\x1b[0m\r\n", l.show.replace('\n', "\r\n  "))); } });
        self.add_term(t.clone(), !quiet, say["focus"] == true, window, cx);
        self.task_problems(&j.label, vec![], cx);
        self.task_state.live.push(Live { label: j.label.clone(), root: j.root.clone(), term: t.downgrade() });
        let (tx, rx) = oneshot::channel();
        let tx = Rc::new(RefCell::new(Some(tx)));
        // Closing the terminal lets go of this, and whoever waits learns that it was called off.
        t.update(cx, |t, _| t.ending = Some(tx.clone()));
        let tx = Rc::downgrade(&tx);
        let tell_end = move |code: Option<i32>| if let Some(tx) = tx.upgrade() && let Some(tx) = tx.borrow_mut().take() { let _ = tx.send(code); };
        // A task that goes on forever counts as done when its matcher says a round has ended, or at once if nothing can tell.
        let watch = raw["isBackground"] == true;
        let tell = watch && find.iter().any(|m| m.ends.is_some());
        if watch && !tell { tell_end(Some(0)); }
        if !find.is_empty() {
            let (label, find, tx) = (j.label.clone(), find.clone(), tell_end.clone());
            let wait: Rc<RefCell<Option<Task<()>>>> = Default::default();
            cx.observe(&t, move |_, t, cx| {
                if wait.borrow().is_some() || t.read(cx).done { return; }
                let (label, find, tx, weak, w2) = (label.clone(), find.clone(), tx.clone(), t.downgrade(), Rc::downgrade(&wait));
                *wait.borrow_mut() = Some(cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(Duration::from_millis(400)).await;
                    if let Some(w) = w2.upgrade() { if let Some(t) = w.borrow_mut().take() { t.detach(); } }
                    let _ = this.update(cx, |w, cx| {
                        let Some(t) = weak.upgrade().filter(|t| !t.read(cx).done) else { return };
                        let lines = t.read(cx).lines();
                        w.task_problems(&label, find.iter().flat_map(|m| m.scan(&lines)).collect(), cx);
                        let last = |r: &Option<Regex>| r.as_ref().and_then(|r| lines.iter().rposition(|l| r.is_match(l)));
                        if tell && find.iter().any(|m| last(&m.ends).is_some_and(|e| last(&m.begins).is_none_or(|b| b <= e))) { tx(Some(0)); }
                    });
                }));
            }).detach();
        }
        let label = j.label.clone();
        cx.subscribe_in(&t, window, move |w, t, Exited(code): &Exited, window, cx| {
            let code = *code;
            w.task_state.live.retain(|l| l.term != t.downgrade());
            let lines = t.read(cx).lines();
            w.task_problems(&label, find.iter().flat_map(|m| m.scan(&lines)).collect(), cx);
            let (paint, text) = match code { Some(0) => ("32", "Done.".to_string()), Some(c) => ("31", format!("Ended with code {c}.")), None => ("31", "Stopped.".into()) };
            t.update(cx, |t, cx| { t.tell(&format!("\r\n\x1b[{paint}m{text}\x1b[0m")); cx.notify(); });
            if code != Some(0) && quiet { w.reveal_term(t, cx); }
            if code == Some(0) && w.wants_close(t, cx) { w.close_term(t, window, cx); }
            w.redo_hunks(cx);
            tell_end(code);
        }).detach();
        if say["close"] == true { t.update(cx, |t, _| t.shut = true); }
        Ok(Some(rx))
    }
    fn wants_close(&self, t: &Entity<Terminal>, cx: &App) -> bool { t.read(cx).shut }
    /// A task's terminal was closed, whether or not it had finished.
    pub fn task_ended(&mut self, t: &Entity<Terminal>, cx: &mut Context<Self>) {
        self.task_state.live.retain(|l| l.term != t.downgrade());
        t.update(cx, |t, _| t.ending = None);
    }
    /// Puts a task's problems among the others, in place of those it had.
    fn task_problems(&mut self, label: &str, new: Vec<Finding>, cx: &mut Context<Self>) {
        let ours = |d: &Diag| d.by == "task" && d.raw["task"] == label;
        let had: HashMap<PathBuf, Vec<((usize, usize), String)>> = self.diags.iter().filter_map(|(p, v)| { let v: Vec<_> = v.iter().filter(|d| ours(d)).map(|d| (d.start, d.message.clone())).collect(); (!v.is_empty()).then(|| (p.clone(), v)) }).collect();
        let mut now: HashMap<PathBuf, Vec<((usize, usize), String)>> = HashMap::new();
        for f in &new { now.entry(f.path.clone()).or_default().push((f.start, f.message.clone())); }
        if had == now { return; }
        let mut touched: Vec<PathBuf> = had.into_keys().collect();
        for v in self.diags.values_mut() { v.retain(|d| !ours(d)); }
        for f in new {
            let v = self.diags.entry(f.path.clone()).or_default();
            if !touched.contains(&f.path) { touched.push(f.path); }
            // A language server that already says so says it better.
            if v.iter().any(|d| d.by != "task" && d.start.0 == f.start.0 && d.severity == f.level) { continue; }
            v.push(Diag { start: f.start, end: f.end, severity: f.level, message: f.message, source: label.into(), by: "task", raw: Arc::new(json!({"task": label})) });
        }
        self.diags.retain(|_, v| !v.is_empty());
        for e in self.editors() { let p = e.read(cx).buf.borrow().path.clone(); if let Some(p) = p.filter(|p| touched.contains(p)) { let v = self.diags.get(&p).cloned().unwrap_or_default(); e.update(cx, |e, cx| { e.diags = v; cx.notify(); }); } }
        cx.notify();
    }
}

/// Leaves out what a task found where a language server says the same: it knows better, and keeps up as the file changes.
pub fn once(v: Vec<Diag>) -> Vec<Diag> {
    let known: Vec<(usize, u64)> = v.iter().filter(|d| d.by != "task").map(|d| (d.start.0, d.severity)).collect();
    v.into_iter().filter(|d| d.by != "task" || !known.contains(&(d.start.0, d.severity))).collect()
}

/// How it ended: the exit code, or no code if it was stopped. An error with no words means it was called off.
type Ran = Result<Option<i32>, Option<String>>;
fn run(this: WeakEntity<Workspace>, j: Job, above: Vec<String>, mut cx: AsyncWindowContext) -> LocalBoxFuture<'static, Ran> {
    async move {
        if above.contains(&j.label) { return Err(Some(format!("{} depends on itself", j.label))); }
        let mut path = above;
        path.push(j.label.clone());
        let deps = match &j.raw["dependsOn"] { Value::Array(a) => a.clone(), Value::Null => vec![], v => vec![v.clone()] };
        if !deps.is_empty() {
            let all = this.update(&mut cx, |w, _| w.jobs()).map_err(|_| None)?;
            let mut v = vec![];
            for d in &deps {
                let hit = match d { Value::String(s) => all.iter().find(|x| x.root == j.root && x.label == *s).cloned(), d => Some(d).filter(|d| d["type"].is_string()).and_then(|d| read(&json!({"tasks": [d]}), &j.root).pop()) };
                v.push(hit.ok_or_else(|| Some(format!("there is no task called {}", d.as_str().map_or(d.to_string(), String::from))))?);
            }
            let runs = v.into_iter().map(|d| run(this.clone(), d, path.clone(), cx.clone()));
            let ends: Vec<Ran> = if j.raw["dependsOrder"] == "sequence" { let mut o = vec![]; for r in runs { let e = r.await; let ok = matches!(e, Ok(Some(0))); o.push(e); if !ok { break; } } o } else { futures::future::join_all(runs).await };
            for e in ends { if !matches!(e, Ok(Some(0))) { return e; } }
        }
        // Ask for what it wants to know.
        let mut names = vec![];
        has(&j.raw, "${input:", &mut names);
        let mut with = HashMap::new();
        for n in names {
            let rx = this.update_in(&mut cx, |w, window, cx| w.ask_input(&j.root, &n, window, cx)).map_err(|_| None)?.map_err(Some)?;
            with.insert(format!("${{input:{n}}}"), rx.await.map_err(|_| None)?);
        }
        // One already running makes way, if that is wanted.
        let (label, root) = (j.label.clone(), j.root.clone());
        let busy = this.update_in(&mut cx, |w, window, cx| {
            let t = w.task_state.live.iter().find(|l| l.label == label && l.root == root && l.term.upgrade().is_some())?.term.clone();
            Some((window.prompt(PromptLevel::Info, &format!("{label} is already running"), None, &["Restart", "Cancel"], cx), t))
        }).map_err(|_| None)?;
        if let Some((ask, t)) = busy { if ask.await != Ok(0) { return Err(None); } this.update_in(&mut cx, |w, window, cx| w.end_task(&t, window, cx)).map_err(|_| None)?; }
        let rx = this.update_in(&mut cx, |w, window, cx| { let raw = j.raw.clone(); w.start_task(&j, raw, &with, window, cx) }).map_err(|_| None)?.map_err(Some)?;
        match rx { Some(rx) => rx.await.map_err(|_| None), None => Ok(Some(0)) }
    }.boxed_local()
}

impl Workspace {
    fn ask_input(&mut self, root: &Path, name: &str, window: &mut Window, cx: &mut Context<Self>) -> Result<oneshot::Receiver<String>, String> {
        let doc = config::read_jsonc(&root.join(".vscode/tasks.json")).unwrap_or_default();
        let more = self.file.as_ref().and_then(|f| config::read_jsonc(f)).unwrap_or_default();
        let i = doc["inputs"].as_array().into_iter().chain(more["tasks"]["inputs"].as_array()).flatten().find(|i| i["id"] == name).cloned().ok_or_else(|| format!("nothing in tasks.json says what ${{input:{name}}} is"))?;
        let (tx, rx) = oneshot::channel::<String>();
        let tx = Rc::new(RefCell::new(Some(tx)));
        let send = move |t: String| -> Act { let tx = tx.clone(); Rc::new(move |_, _, _| if let Some(tx) = tx.borrow_mut().take() { let _ = tx.send(t.clone()); }) };
        let hint = i["description"].as_str().unwrap_or(name).to_string();
        let first = i["default"].as_str().unwrap_or("").to_string();
        match i["type"].as_str() {
            Some("promptString") => Palette::ask(self, &hint, &first, ("Use", "", true), Rc::new(send), window, cx),
            Some("pickString") => {
                let mut v: Vec<(String, String)> = i["options"].as_array().into_iter().flatten().filter_map(|o| match o { Value::String(s) => Some((s.clone(), s.clone())), o => { let x = o["value"].as_str()?.to_string(); Some((o["label"].as_str().unwrap_or(&x).into(), x)) } }).collect();
                v.sort_by_key(|o| o.1 != first);
                Palette::choose(self, &hint, v.into_iter().map(|(l, x)| Item::new(l, if x == first { "default".into() } else { String::new() }, Pic::None, send(x))).collect(), window, cx)
            }
            t => return Err(format!("it asks through {}, which can't run here", t.unwrap_or("something unnamed"))),
        }
        Ok(rx)
    }
}

#[cfg(test)]
mod tests {
    use super::{Finding, line, matchers, read};
    use serde_json::{Value, json};
    use std::path::{Path, PathBuf};
    fn show(v: Value) -> String { line(&v, Path::new("/w")).unwrap().unwrap().show }
    #[test]
    fn reads_what_vs_code_writes() {
        let v = read(&json!({"options": {"cwd": "a"}, "osx": {"options": {"env": {"X": "1"}}}, "tasks": [{"label": "one", "command": "c", "options": {"env": {"Y": "2"}}, "osx": {"command": "mac"}, "group": {"kind": "build", "isDefault": true}}, {"type": "npm", "script": "lint"}]}), Path::new("/w"));
        assert_eq!(v[0].raw["options"], json!({"cwd": "a", "env": {"X": "1", "Y": "2"}}));
        assert_eq!((v[0].raw["command"].as_str(), v[0].group(), &*v[1].label), (Some("mac"), ("build", true), "npm: lint"));
    }
    #[test]
    fn lines_are_quoted() {
        assert_eq!(show(json!({"command": "echo $A && ls"})), "echo $A && ls");
        assert_eq!(show(json!({"command": "echo", "args": ["a b", "$X", "\"c d\"", {"value": "it's", "quoting": "strong"}, {"value": "a b$", "quoting": "escape"}]})), "echo 'a b' $X \"c d\" 'it'\\''s' a\\ b\\$");
        let l = line(&json!({"type": "process", "command": "p", "args": ["a b"], "options": {"cwd": "sub", "env": {"K": "v"}}}), Path::new("/w")).unwrap().unwrap();
        assert_eq!((l.args, l.cwd), (vec!["K=v".to_string(), "p".into(), "a b".into()], PathBuf::from("/w/sub")));
        assert!(line(&json!({"dependsOn": "x"}), Path::new("/w")) == Ok(None) && line(&json!({"type": "gulp"}), Path::new("/w")).is_err());
    }
    fn found(m: Value, cmd: &str, text: &str) -> Vec<(String, (usize, usize), u64, String)> {
        let (v, bad) = matchers(&json!({"problemMatcher": m}), cmd, Path::new("/w"), Path::new("/w/c"));
        assert!(bad.is_empty(), "{bad:?}");
        let lines: Vec<String> = text.lines().map(String::from).collect();
        v.iter().flat_map(|m| m.scan(&lines)).map(|Finding { path, start, level, message, .. }| (path.display().to_string(), start, level, message)).collect()
    }
    #[test]
    fn a_server_comes_first() {
        let d = |by, line| crate::lsp::Diag { start: (line, 0), end: (line, 1), severity: 1, message: "m".into(), source: "s".into(), by, raw: std::sync::Arc::new(Value::Null) };
        assert_eq!(super::once(vec![d("task", 1), d("rust-analyzer", 1), d("task", 2)]).iter().map(|d| (d.by, d.start.0)).collect::<Vec<_>>(), [("rust-analyzer", 1), ("task", 2)]);
    }
    #[test]
    fn finds_problems() {
        assert_eq!(found(Value::Null, "cargo build", "   Compiling x\nerror[E0425]: cannot find value `y`\n --> src/main.rs:2:5\n  |\nwarning: unused\n  --> src/lib.rs:1:1\nerror: could not compile"), [("/w/c/src/main.rs".into(), (1, 4), 1, "cannot find value `y`".into()), ("/w/c/src/lib.rs".into(), (0, 0), 2, "unused".into())]);
        assert_eq!(found(json!("$gcc"), "", "a.c:3:9: warning: hm\na.c:3:9: note: no"), [("/w/c/a.c".into(), (2, 8), 2, "hm".into())]);
        assert_eq!(found(json!(["$go"]), "", "# demo\n./main.go:5:2: undefined: x"), [("/w/c/./main.go".into(), (4, 1), 1, "undefined: x".into())]);
        assert_eq!(found(json!("$tsc"), "", "src/a.ts(1,7): error TS2322: Type\nb.ts:2:3 - error TS1: Two").len(), 2);
        assert_eq!(found(json!("$eslint-stylish"), "", "/w/a.js\n  1:2  error  Bad  rule\n  3:4  warning  Meh  other\n\n2 problems").iter().map(|f| (f.1, f.2, &*f.3)).collect::<Vec<_>>(), [((0, 1), 1, "Bad"), ((2, 3), 2, "Meh")]);
        assert_eq!(found(json!({"fileLocation": ["relative", "x"], "severity": "info", "pattern": {"regexp": "^(\\S+) (\\d+) (.*)$", "file": 1, "line": 2, "message": 3}}), "", "f 7 odd"), [("/w/x/f".into(), (6, 0), 3, "odd".into())]);
        // Only the newest round of a task that watches counts.
        assert_eq!(found(json!("$tsc-watch"), "", "Starting compilation in watch mode\na.ts(1,1): error TS1: Old\nFound 1 error. Watching for file changes.\nStarting incremental compilation\nFound 0 errors. Watching for file changes.").len(), 0);
        assert_eq!(matchers(&json!({"problemMatcher": ["$nope", {"pattern": {"regexp": "("}}]}), "", Path::new("/"), Path::new("/")).1.len(), 2);
    }
}
