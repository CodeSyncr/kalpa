//! Debugging JavaScript and TypeScript. Node and Deno have a debugger built in, which speaks the Chrome DevTools
//! Protocol; this stands between it and the app as a debug adapter would, without needing Node for that.
use crate::{config, dap::{Pending, Said, plain, pour}, srcmap::{END, Map, names, tag, tidy, unescape}};
use serde_json::{Value, json};
use std::{collections::{BTreeMap, HashMap, HashSet, VecDeque}, io::{BufRead, BufReader, Read, Write}, net::{Shutdown, TcpStream}, path::{Path, PathBuf}, process::{Child, Command, Stdio}, sync::{Arc, mpsc::{Receiver, RecvTimeoutError, Sender, channel}}, time::{Duration, Instant}};

pub const BOOT: &str = include_str!("../assets/debug-boot.cjs");
type Tell = Arc<dyn Fn(Said) + Send + Sync>;

/// What to run, and how to reach its debugger: programs in Node say so in `dir`, others listen on `port`.
#[derive(Default)]
pub struct Plan { pub cmd: Option<Command>, pub terminal: Option<Value>, pub dir: Option<PathBuf>, pub port: Option<(String, u16)>, /// Stop at the first line of this.
    pub entry: Option<PathBuf>, pub skip: Vec<String>, pub root: PathBuf, pub maps: bool, /// Never look back across `await`.
    pub plain: bool }

pub enum In { Ask(Value), Cdp(i64, Value), Shut(i64), Found(Result<String, String>) }

/// The source map of a script: none, one that is read when it matters, or read.
enum Mapped { No, Later { /// Where it is, unless that is in the script itself.
    at: Option<String>, /// What it is about, once that was looked at.
    names: Option<Vec<u32>> }, Read(Arc<Map>) }
struct Script { url: String, path: Option<PathBuf>, module: bool, map: Mapped, /// It is what a bundler made, and runs modules that have maps of their own.
    made: bool }
impl Script {
    /// Whether it goes by the name of what it was made from, or by one that is no file at all.
    fn own(&self) -> bool { self.path.as_ref().is_none_or(|p| match &self.map { Mapped::Later { names: Some(n), .. } => n.contains(&tag(&p.display().to_string())), Mapped::Read(m) => m.has(p), _ => false }) }
}
/// Whether a function begins on a line and nothing else.
fn declares(line: &str) -> bool { line.split_whitespace().find(|w| !matches!(*w, "export" | "default" | "async")).is_some_and(|w| w.split(['(', '*', '<']).next() == Some("function")) }

/// What Node and Deno do themselves, and the tools that turn TypeScript into JavaScript as it is loaded.
fn inner(url: &str) -> bool {
    ["node:", "ext:", "internal/"].iter().any(|i| url.starts_with(i)) || ["/node_modules/tsx/", "/node_modules/ts-node/", "/node_modules/@swc-node/"].iter().any(|i| url.contains(i))
}
const OVER: &str = "Debugger.stepOver";
const INTO: &str = "Debugger.stepInto";
const OUT: &str = "Debugger.stepOut";
const BOOT_NAME: &str = "/kalpa-debug-boot.cjs";
struct Step { how: &'static str, depth: usize, /// Where it began, unless that is in code a tool made.
    at: Option<(PathBuf, u32)>, /// The function it began in.
    from: Value, since: Instant, /// How often it stopped on that line again, and in nobody's code since.
    same: usize, lost: usize }
struct Target { begun: bool, /// When it was last told to go.
    told: Instant, tx: Sender<Vec<u8>>, sock: TcpStream, name: String, pid: Option<i32>, context: Option<i64>, scripts: HashMap<String, Script>, paused: Option<Value>, step: Option<Step>, /// The stop at the start of each file with breakpoints, and where it was made already.
    gates: HashMap<PathBuf, String>, passed: HashSet<(String, String)>, /// Whether it stops before anything that has a source map, what that goes by, and when to begin with it again.
    watch: bool, watch_id: String, rest: Duration, again: Option<Instant>, /// V8 still has a list of places to skip.
    skips: bool, /// It remembers who called what across `await`.
    trail: bool }
impl Drop for Target { fn drop(&mut self) { let _ = self.sock.shutdown(Shutdown::Both); } }
struct Break { id: i64, line: u32, cond: String, /// Where it was put in each script of each program, and what it goes by there.
    set: HashMap<(i64, String), (u32, u32, String)>, at: Vec<(i64, Value)>, ok: bool, once: bool }
#[derive(Clone)]
enum Ref { /// What a function or a file sees, and the file it is in.
    Scope(i64, Vec<String>, Vec<Value>, Option<PathBuf>), /// Any object, and whether code of the program's own answers for it.
    Thing(i64, String, String, bool), Part(i64, String, String, usize, usize), /// Some of the names in a scope, or in the object at a path.
    Names(i64, String, Option<String>, Vec<String>) }
/// With more names than this in one place, only some are shown at first. All of a bundle's modules can be in one scope.
const MANY: usize = 90;

struct Js { tries: u8, plan: Plan, tell: Tell, rx: Receiver<In>, tx: Sender<In>, pending: Pending, later: VecDeque<In>, targets: BTreeMap<i64, Target>, next: i64, ids: i64, breaks: HashMap<PathBuf, Vec<Break>>, throws: &'static str,
    refs: HashMap<i64, Ref>, frames: HashMap<i64, (i64, usize)>, maps: HashMap<u64, Option<Arc<Map>>>, /// Files that differ from what runs under their name, as when TypeScript is turned into JavaScript on the way.
    changed: HashSet<PathBuf>, /// Taken away, though the program may have stopped at one just before.
    dead: HashSet<(i64, String)>, child: Option<Child>, pours: Vec<Receiver<()>>, ready: bool, over: bool, had: bool, quiet: Option<Instant>, pids: Vec<i32>, seen: HashSet<PathBuf> }

/// Runs until the program ends or the app has had enough of it.
pub fn run(plan: Plan, tx: Sender<In>, rx: Receiver<In>, pending: Pending, tell: Tell) {
    let mut j = Js { tries: 0, plan, tell, rx, tx, pending, later: Default::default(), targets: Default::default(), next: 1, ids: 0, breaks: Default::default(), throws: "uncaught", refs: Default::default(), frames: Default::default(), maps: Default::default(), changed: Default::default(), dead: Default::default(), child: None, pours: vec![], ready: false, over: false, had: false, quiet: None, pids: vec![], seen: Default::default() };
    while !j.over {
        let m = match j.later.pop_front() { Some(m) => Some(m), None => {
            let watch = j.child.is_some() || j.plan.dir.is_some() || j.targets.values().any(|x| x.again.is_some());
            match if watch { j.rx.recv_timeout(Duration::from_millis(25)) } else { j.rx.recv().map_err(|_| RecvTimeoutError::Disconnected) } { Ok(m) => Some(m), Err(RecvTimeoutError::Timeout) => None, Err(_) => break }
        } };
        match m { Some(In::Ask(v)) => j.asked(v), Some(In::Cdp(t, v)) => j.heard(t, v), Some(In::Shut(t)) => j.shut(t), Some(In::Found(r)) => j.found(r), None => {} }
        j.look();
    }
    j.end();
}

impl Js {
    fn event(&self, e: &str, body: Value) { (self.tell)(Said::Event(e.into(), body)); }
    fn say(&self, t: String) { (self.tell)(Said::Text(t)); }
    fn id(&mut self) -> i64 { self.ids += 1; self.ids }

    // ---- the programs ----

    fn send(&mut self, t: i64, method: &str, params: Value) -> i64 {
        let id = self.id();
        if let Some(x) = self.targets.get(&t) { let _ = x.tx.send(json!({"id": id, "method": method, "params": params}).to_string().into_bytes()); }
        id
    }
    /// Asks and waits. What else comes in the meantime is kept for afterwards.
    fn call(&mut self, t: i64, method: &str, params: Value) -> Result<Value, String> {
        if self.over || !self.targets.contains_key(&t) { return Err("the program has ended".into()); }
        let id = self.send(t, method, params);
        let until = Instant::now() + Duration::from_secs(15);
        loop {
            match self.rx.recv_timeout(until.saturating_duration_since(Instant::now())) {
                Ok(In::Cdp(x, mut v)) if x == t && v["id"] == id => return if v["error"].is_object() { Err(v["error"]["message"].as_str().unwrap_or("it didn't say why").into()) } else { Ok(v["result"].take()) },
                Ok(In::Shut(x)) if x == t => { self.later.push_back(In::Shut(x)); return Err("the program has ended".into()); }
                // Stop is never kept waiting.
                Ok(In::Ask(v)) if v["command"] == "disconnect" => { self.over = true; self.answer(&v, Ok(json!({}))); return Err("the program was stopped".into()); }
                Ok(m) => self.later.push_back(m),
                Err(_) => return Err("the program doesn't answer".into()),
            }
        }
    }
    /// New programs, and whether the one that was started has ended.
    fn look(&mut self) {
        if self.over { return; }
        for t in self.targets.iter().filter(|x| x.1.again.is_some_and(|a| a <= Instant::now())).map(|x| *x.0).collect::<Vec<_>>() { self.watch(t); }
        // Deno waits to be told once it has loaded everything, and forgets that it was told before.
        if self.plan.port.is_some() && self.child.is_some() {
            let late: Vec<i64> = self.targets.iter().filter(|x| !x.1.begun && x.1.told.elapsed() > Duration::from_millis(100)).map(|x| *x.0).collect();
            for t in late { self.targets.get_mut(&t).unwrap().told = Instant::now(); self.send(t, "Runtime.runIfWaitingForDebugger", json!({})); }
        }
        if self.ready && let Some(d) = &self.plan.dir {
            let new: Vec<PathBuf> = std::fs::read_dir(d).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "json") && !self.seen.contains(p)).collect();
            for p in new {
                self.seen.insert(p.clone());
                let v: Value = std::fs::read(&p).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
                let name = v["argv"][1].as_str().map(|s| Path::new(s).file_name().map_or(s.into(), |n| n.to_string_lossy().into_owned())).unwrap_or("node".into());
                let pid = v["pid"].as_i64().map(|p| p as i32);
                self.pids.extend(pid);
                if let Some(u) = v["url"].as_str() && let Err(e) = self.join(u, name, pid) { self.say(format!("A program couldn't be debugged: {e}\n")); }
            }
        }
        if let Some(c) = &mut self.child && let Ok(Some(s)) = c.try_wait() {
            self.child = None;
            // Its last words come first. A program it left behind may hold on to them, so not for long.
            for p in std::mem::take(&mut self.pours) { let _ = p.recv_timeout(Duration::from_millis(300)); }
            #[cfg(unix)]
            let how = s.code().unwrap_or_else(|| 128 + std::os::unix::process::ExitStatusExt::signal(&s).unwrap_or(0));
            #[cfg(not(unix))]
            let how = s.code().unwrap_or(1);
            self.event("exited", json!({"exitCode": how}));
            self.finish();
        } else if self.plan.terminal.is_some() && self.had && self.targets.is_empty() {
            // One program often starts the next.
            if self.quiet.get_or_insert_with(Instant::now).elapsed() > Duration::from_millis(800) { self.finish(); }
        } else { self.quiet = None; }
    }
    fn finish(&mut self) { self.over = true; self.event("terminated", json!({})); }
    fn end(&mut self) {
        self.targets.clear();
        if let Some(mut c) = self.child.take() {
            let group = c.id() as i32;
            // All it started goes too: first asked nicely, then not.
            config::stop(group, true, false);
            for _ in 0..15 { if !matches!(c.try_wait(), Ok(None)) { break; } std::thread::sleep(Duration::from_millis(20)); }
            config::stop(group, true, true);
            let _ = c.wait();
        } else if self.plan.terminal.is_some() { for p in &self.pids { config::stop(*p, false, false); } }
        self.pending.lock().unwrap().clear();
    }
    fn launch(&mut self) -> Result<Value, String> {
        self.event("initialized", json!({}));
        if let Some(v) = self.plan.terminal.clone() { let id = self.id(); (self.tell)(Said::Ask(id, "runInTerminal".into(), v)); return Ok(json!({})); }
        let Some(mut c) = self.plan.cmd.take() else { return Ok(json!({})) };
        #[cfg(unix)]
        std::os::unix::process::CommandExt::process_group(&mut c, 0);
        let mut c = c.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|e| e.to_string())?;
        let (o, e) = (c.stdout.take().unwrap(), c.stderr.take().unwrap());
        let (a, b) = (self.tell.clone(), self.tell.clone());
        let ((d1, r1), (d2, r2)) = (channel(), channel());
        std::thread::spawn(move || { pour(o, |t| a(Said::Text(t))); let _ = d1.send(()); });
        std::thread::spawn(move || { pour(e, |t| { let t = own_words(&t); if !t.is_empty() { b(Said::Text(t)); } }); let _ = d2.send(()); });
        self.pours = vec![r1, r2];
        self.child = Some(c);
        Ok(json!({}))
    }
    /// Connects to one that listens where it was told to, as soon as it does.
    fn reach(&mut self) {
        let Some((host, port)) = self.plan.port.clone() else { return };
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let until = Instant::now() + Duration::from_secs(20);
            loop {
                if let Some(u) = listed(&host, port) { let _ = tx.send(In::Found(Ok(u))); return; }
                if Instant::now() > until || tx.send(In::Cdp(-1, Value::Null)).is_err() { let _ = tx.send(In::Found(Err(format!("nothing to debug was found at {host}:{port}")))); return; }
                std::thread::sleep(Duration::from_millis(60));
            }
        });
    }
    fn found(&mut self, r: Result<String, String>) {
        let had = self.targets.len();
        let r = r.map(|u| self.join(&u, "program".into(), None).map_err(|e| e.to_string()));
        // It may have been asked too early.
        if let Ok(Err(_)) = r && self.targets.len() == had && !self.over && self.tries < 3 { self.tries += 1; self.reach(); return; }
        if let Err(e) = r.and_then(|r| r) { self.say(format!("The program can't be debugged: {e}\n")); if self.child.is_none() { self.finish(); } }
    }
    fn join(&mut self, url: &str, name: String, pid: Option<i32>) -> anyhow::Result<()> {
        let (sock, r) = open(url)?;
        let t = self.next;
        self.next += 1;
        let (tx, out) = channel::<Vec<u8>>();
        let mut w = sock.try_clone()?;
        std::thread::spawn(move || for b in out { if w.write_all(&framed(1, &b)).is_err() { break; } });
        let say = self.tx.clone();
        std::thread::spawn(move || {
            let mut r = r;
            while let Some(b) = message(&mut r) { if let Ok(v) = serde_json::from_slice(&b) && say.send(In::Cdp(t, v)).is_err() { return; } }
            let _ = say.send(In::Shut(t));
        });
        self.targets.insert(t, Target { begun: false, told: Instant::now(), tx, sock, name, pid, context: None, scripts: Default::default(), paused: None, step: None, gates: Default::default(), passed: Default::default(), watch: false, watch_id: String::new(), rest: Duration::ZERO, again: None, skips: false, trail: false });
        self.had = true;
        self.call(t, "Runtime.enable", json!({})).map_err(anyhow::Error::msg)?;
        self.call(t, "Debugger.enable", json!({})).map_err(anyhow::Error::msg)?;
        let mut skip = vec!["^node:".to_string(), "^ext:".into(), "^internal/".into(), "/node_modules/(tsx|ts-node|@swc-node)/".into()];
        skip.extend(self.plan.skip.iter().cloned());
        self.trail(t, false);
        self.send(t, "Debugger.setBlackboxPatterns", json!({"patterns": skip}));
        self.send(t, "Debugger.setPauseOnExceptions", json!({"state": self.throws}));
        self.watch(t);
        let files: Vec<PathBuf> = self.breaks.keys().cloned().collect();
        for f in files { self.gate(t, &f); self.set_plain(t, &f); }
        self.call(t, "Runtime.runIfWaitingForDebugger", json!({})).map_err(anyhow::Error::msg)?;
        Ok(())
    }
    fn shut(&mut self, t: i64) {
        let Some(x) = self.targets.remove(&t) else { return };
        for b in self.breaks.values_mut().flatten() { b.set.retain(|k, _| k.0 != t); b.at.retain(|a| a.0 != t); }
        if x.paused.is_some() { self.event("continued", json!({"threadId": t})); }
        if self.targets.is_empty() && self.child.is_none() && self.plan.terminal.is_none() { self.finish(); } else { self.other_stop(); }
    }

    // ---- breakpoints ----

    /// Has a program remember who called what across `await`, for the call stack. That makes each `await` some twenty
    /// times slower, so it doesn't while there is nowhere to stop.
    fn trail(&mut self, t: i64, stopped: bool) {
        let on = !self.plan.plain && (stopped || self.throws == "all" || self.breaks.values().any(|b| !b.is_empty()));
        if self.targets.get_mut(&t).is_some_and(|x| std::mem::replace(&mut x.trail, on) != on) { self.send(t, "Debugger.setAsyncCallStackDepth", json!({"maxDepth": if on { 8 } else { 0 }})); }
    }
    fn set_breaks(&mut self, a: &Value) -> Value {
        let file = tidy(Path::new(a["source"]["path"].as_str().unwrap_or("")));
        let mut old = self.breaks.remove(&file).unwrap_or_default();
        let asked = a["breakpoints"].as_array().map_or(0, Vec::len);
        if a["sourceModified"] == true && old.iter().filter(|b| !b.once).count() == asked {
            // The file was saved, and they moved along. What runs already was made from the file as it was, so there they stay
            // in their places. What is loaded from now on gets them where they are by now.
            for (b, n) in old.iter_mut().filter(|b| !b.once).zip(a["breakpoints"].as_array().into_iter().flatten()) { b.line = n["line"].as_u64().unwrap_or(1).max(1) as u32 - 1; }
            self.breaks.insert(file.clone(), old);
            return self.said(&file);
        }
        let mut v: Vec<Break> = vec![];
        for b in old { if b.once { v.push(b); } else { for ((t, _), (_, _, id)) in b.set { self.unset(t, id); } } }
        for b in a["breakpoints"].as_array().into_iter().flatten() {
            let id = self.id();
            v.push(Break { id, line: b["line"].as_u64().unwrap_or(1).max(1) as u32 - 1, cond: condition(b["condition"].as_str().unwrap_or(""), b["logMessage"].as_str().unwrap_or("")), set: Default::default(), at: vec![], ok: false, once: false });
        }
        self.breaks.insert(file.clone(), v);
        self.list();
        let what = tag(&file.display().to_string());
        for t in self.targets.keys().copied().collect::<Vec<_>>() {
            let paused = self.targets[&t].paused.is_some();
            self.trail(t, paused);
            self.watch(t);
            self.gate(t, &file);
            self.set_plain(t, &file);
            // What is running already may have been made from it.
            let mut in_these = vec![];
            for (id, s) in &mut self.targets.get_mut(&t).unwrap().scripts {
                if let Mapped::Later { at: Some(at), names: n @ None } = &mut s.map { *n = Some(s.path.as_ref().map_or(vec![], |p| names(at, p))); }
                if match &s.map { Mapped::Later { names: Some(n), .. } => n.contains(&what), Mapped::Read(m) => m.has(&file), _ => false } { in_these.push((id.clone(), s.url.clone())); }
            }
            for (id, url) in in_these { if let Some(m) = self.read(t, &id) { self.set_mapped(t, &url, &m, Some(&file)); } }
        }
        self.said(&file)
    }
    fn said(&self, file: &Path) -> Value { json!({"breakpoints": self.breaks[file].iter().filter(|b| !b.once).map(|b| json!({"id": b.id, "verified": b.ok, "line": b.line + 1})).collect::<Vec<_>>()}) }
    fn unset(&mut self, t: i64, id: String) { if !id.is_empty() { self.send(t, "Debugger.removeBreakpoint", json!({"breakpointId": id})); self.dead.insert((t, id)); } }
    fn wanted(&self) -> bool { self.plan.maps && self.breaks.values().flatten().any(|b| !b.once) }
    /// Tells the programs which files have breakpoints, so that they only wait for what was made from those.
    fn list(&self) {
        let Some(d) = &self.plan.dir else { return };
        let all: Vec<&PathBuf> = self.breaks.iter().filter(|(_, b)| self.plan.maps && b.iter().any(|b| !b.once)).map(|x| x.0).collect();
        if std::fs::write(d.join("breaks.part"), json!(all).to_string()).is_ok() { let _ = std::fs::rename(d.join("breaks.part"), d.join("breaks")); }
    }
    /// Stops before any script that has a source map runs, as long as there are breakpoints that may be in one.
    fn watch(&mut self, t: i64) {
        let want = self.wanted();
        let Some(x) = self.targets.get_mut(&t) else { return };
        if want == x.watch { return; }
        (x.watch, x.again) = (want, None);
        let (id, how) = (x.watch_id.clone(), json!({"instrumentation": "beforeScriptWithSourceMapExecution"}));
        if !want { self.send(t, "Debugger.removeBreakpoint", json!({"breakpointId": id})); }
        else if !id.is_empty() { self.send(t, "Debugger.setInstrumentationBreakpoint", how); }
        else if let Ok(r) = self.call(t, "Debugger.setInstrumentationBreakpoint", how) && let Some(x) = self.targets.get_mut(&t) { x.watch_id = r["breakpointId"].as_str().unwrap_or("").into(); }
    }
    /// All that was loaded up to such a stop is known by now, so none of it needs to stop as well.
    fn relax(&mut self, t: i64, script: &str) {
        let Some(x) = self.targets.get_mut(&t).filter(|x| x.watch) else { return };
        x.watch = false;
        // What is loaded piece by piece would stop at each, and each stop is dear when much is running. Those are found in other ways.
        if x.scripts.get(script).is_some_and(|s| !s.module && s.own()) { x.rest = (x.rest * 2).clamp(Duration::from_millis(100), Duration::from_secs(3)); x.again = Some(Instant::now() + x.rest); }
        let (id, wait) = (x.watch_id.clone(), x.again.is_some());
        self.send(t, "Debugger.removeBreakpoint", json!({"breakpointId": id}));
        if !wait { self.watch(t); }
    }
    /// A stop before anything in a file runs, so that its breakpoints are there in time if it was turned into something else on the way.
    fn gate(&mut self, t: i64, file: &Path) {
        let want = self.plan.maps && self.breaks.get(file).is_some_and(|b| b.iter().any(|b| !b.once));
        let have = self.targets.get(&t).and_then(|x| x.gates.get(file)).cloned();
        match (want, have) {
            // The end changes nothing but its name, which mustn't be that of a breakpoint on the first line.
            (true, None) => if let Ok(r) = self.call(t, "Debugger.setBreakpointByUrl", json!({"urlRegex": url_pattern(file) + "(?:)", "lineNumber": 0, "columnNumber": 0})) && let Some(x) = self.targets.get_mut(&t) { x.gates.insert(file.into(), r["breakpointId"].as_str().unwrap_or("").into()); },
            (false, Some(id)) => { self.targets.get_mut(&t).unwrap().gates.remove(file); self.unset(t, id); }
            _ => {}
        }
    }
    /// Those in a file that runs as it is, whether it has been loaded yet or not.
    fn set_plain(&mut self, t: i64, file: &Path) {
        if self.changed.contains(file) { return; }
        let re = url_pattern(file);
        for i in 0..self.breaks.get(file).map_or(0, Vec::len) {
            let line = self.breaks[file][i].line;
            self.set_one(t, file, i, json!({"urlRegex": re, "lineNumber": line, "columnNumber": 0}), String::new(), (line, 0));
        }
    }
    /// Those in the files a script was made from.
    fn set_mapped(&mut self, t: i64, url: &str, map: &Map, only: Option<&Path>) {
        // Node calls the same module by its path at one time and by its address at another.
        let path = to_path(url).filter(|_| !url.contains('?'));
        let (key, name) = path.as_ref().map_or((url.to_string(), json!({"url": url})), |p| (p.display().to_string(), json!({"urlRegex": url_pattern(p)})));
        let files: Vec<PathBuf> = self.breaks.keys().filter(|f| only.is_none_or(|o| o == *f) && map.has(f)).cloned().collect();
        for f in files {
            if to_path(url).is_some_and(|p| p == f) && self.changed.insert(f.clone()) {
                // The lines of the file aren't those that run, so what was set by them is wrong.
                let gone: Vec<_> = self.breaks.get_mut(&f).into_iter().flatten().flat_map(|b| { b.ok = false; b.at.clear(); std::mem::take(&mut b.set) }).collect();
                for ((t, _), (_, _, id)) in gone { let _ = self.call(t, "Debugger.removeBreakpoint", json!({"breakpointId": id})); self.dead.insert((t, id)); }
            }
            let text = std::fs::read_to_string(&f).unwrap_or_default();
            for i in 0..self.breaks[&f].len() {
                let line = self.breaks[&f][i].line;
                let Some((l, c)) = map.there(&f, line, text.lines().nth(line as usize).is_some_and(declares)) else { continue };
                let mut at = name.clone();
                (at["lineNumber"], at["columnNumber"]) = (json!(l), json!(c));
                self.set_one(t, &f, i, at, key.clone(), (l, c));
            }
        }
    }
    /// Bundlers can keep each module as a string, which has a map of its own and is only run when it is needed. Its breakpoints are set before that.
    fn set_strings(&mut self, t: i64, file: &str) {
        let Some(text) = to_path(file).and_then(|p| std::fs::read_to_string(p).ok()) else { return };
        let ends: Vec<String> = self.breaks.keys().filter_map(|f| f.file_name().map(|n| n.to_string_lossy().into_owned())).collect();
        for (map, url) in strings(&text) { if ends.iter().any(|e| url.contains(e)) && let Some(m) = self.map_of(url, map) { self.set_mapped(t, url, &m, None); } }
    }
    fn set_one(&mut self, t: i64, file: &Path, i: usize, mut what: Value, script: String, (l, c): (u32, u32)) {
        let b = &mut self.breaks.get_mut(file).unwrap()[i];
        let key = (t, script);
        if b.set.get(&key).is_some_and(|s| (s.0, s.1) == (l, c)) { return; }
        if !b.cond.is_empty() { what["condition"] = json!(b.cond); }
        // It was there before, so the script was loaded again and has changed since.
        if let Some((_, _, id)) = b.set.insert(key.clone(), (l, c, String::new())) { self.unset(t, id); }
        let Ok(r) = self.call(t, "Debugger.setBreakpointByUrl", what) else { return };
        let Some(b) = self.breaks.get_mut(file).and_then(|v| v.get_mut(i)) else { return };
        let name = r["breakpointId"].as_str().unwrap_or("").to_string();
        self.dead.remove(&(t, name.clone()));
        b.set.insert(key, (l, c, name));
        for l in r["locations"].as_array().into_iter().flatten() { b.at.push((t, l.clone())); }
        if !b.at.is_empty() && !std::mem::replace(&mut b.ok, true) && !b.once { let id = b.id; self.event("breakpoint", json!({"reason": "changed", "breakpoint": {"id": id, "verified": true}})); }
    }
    fn map_of(&mut self, url: &str, map: &str) -> Option<Arc<Map>> {
        // What goes by another name than a file's was made in the folder of the project.
        let p = to_path(url).or_else(|| map.starts_with("data:").then(|| self.plan.root.join("_")))?;
        let key = { use std::hash::{Hash, Hasher}; let mut h = std::hash::DefaultHasher::new(); (&p, map).hash(&mut h); h.finish() };
        if let Some(m) = self.maps.get(&key) { return m.clone(); }
        let m = Map::load(map, &p, &self.plan.root).map(Arc::new);
        self.maps.insert(key, m.clone());
        m
    }
    /// The map of a script, which is read now if it hasn't been.
    fn read(&mut self, t: i64, id: &str) -> Option<Arc<Map>> {
        let s = self.targets.get(&t)?.scripts.get(id)?;
        let (url, at) = match &s.map { Mapped::No => return None, Mapped::Read(m) => return Some(m.clone()), Mapped::Later { at, .. } => (s.url.clone(), at.clone()) };
        let at = match at { Some(a) => a, None => {
            let r = self.call(t, "Debugger.getScriptSource", json!({"scriptId": id})).ok()?;
            let text = r["scriptSource"].as_str()?;
            text[text.rfind("sourceMappingURL=")? + 17..].split_whitespace().next()?.to_string()
        } };
        let m = self.map_of(&url, &at);
        self.targets.get_mut(&t)?.scripts.get_mut(id)?.map = m.clone().map_or(Mapped::No, Mapped::Read);
        m
    }

    // ---- what the program says ----

    fn heard(&mut self, t: i64, mut v: Value) {
        if !self.targets.contains_key(&t) { return; }
        let p = v["params"].take();
        match v["method"].as_str().unwrap_or("") {
            "Debugger.scriptParsed" => {
                let (id, url, at) = (p["scriptId"].as_str().unwrap_or("").to_string(), p["url"].as_str().unwrap_or("").to_string(), p["sourceMapURL"].as_str().unwrap_or(""));
                let (path, inside) = (to_path(&url), at.starts_with("data:"));
                let map = if at.is_empty() || !self.plan.maps || url.contains("/node_modules/") || path.is_none() && !inside { Mapped::No }
                    else { Mapped::Later { at: (!inside).then(|| at.into()), names: (inside || self.wanted()).then(|| names(at, path.as_deref().unwrap_or(Path::new("")))) } };
                // Most scripts have nothing to do with any breakpoint, and their maps are never read.
                let need = matches!(&map, Mapped::Later { names: Some(n), .. } if self.breaks.iter().any(|(f, b)| !b.is_empty() && n.contains(&tag(&f.display().to_string()))));
                let x = self.targets.get_mut(&t).unwrap();
                if path.is_none() && !matches!(map, Mapped::No) && let Some(s) = p["stackTrace"]["callFrames"][0]["scriptId"].as_str().and_then(|s| x.scripts.get_mut(s)) { s.made = matches!(s.map, Mapped::No); }
                x.scripts.insert(id.clone(), Script { url: url.clone(), path, module: p["isModule"] == true, map, made: false });
                if need && let Some(m) = self.map_of(&url, at) { self.targets.get_mut(&t).unwrap().scripts.get_mut(&id).unwrap().map = Mapped::Read(m.clone()); self.set_mapped(t, &url, &m, None); }
            }
            "Debugger.breakpointResolved" => {
                let id = p["breakpointId"].as_str().unwrap_or("");
                let Some(b) = self.breaks.values_mut().flatten().find(|b| b.set.iter().any(|(k, s)| k.0 == t && s.2 == id)) else { return };
                b.at.push((t, p["location"].clone()));
                if !std::mem::replace(&mut b.ok, true) && !b.once { let id = b.id; self.event("breakpoint", json!({"reason": "changed", "breakpoint": {"id": id, "verified": true}})); }
            }
            "Debugger.paused" => self.paused(t, p),
            "Debugger.resumed" => if self.targets.get_mut(&t).unwrap().paused.take().is_some() { self.event("continued", json!({"threadId": t})); },
            "Runtime.executionContextCreated" => if p["context"]["auxData"]["isDefault"] == true { self.targets.get_mut(&t).unwrap().context.get_or_insert(p["context"]["id"].as_i64().unwrap_or(1)); },
            // It has run to its end, and would wait for the debugger to go.
            "Runtime.executionContextDestroyed" => if self.targets[&t].context == p["executionContextId"].as_i64() { self.shut(t); },
            // Otherwise it comes from the program itself.
            "Runtime.consoleAPICalled" if self.plan.cmd.is_none() && self.child.is_none() && self.plan.terminal.is_none() && self.plan.dir.is_none() => {
                let s: Vec<String> = p["args"].as_array().into_iter().flatten().map(|a| a["value"].as_str().map(String::from).unwrap_or_else(|| show(a))).collect();
                self.say(plain(&s.join(" ")) + "\n");
            }
            "Runtime.exceptionThrown" if self.plan.port.is_some() && self.child.is_none() => self.say(thrown(&p["exceptionDetails"]) + "\n"),
            _ => {}
        }
    }
    /// The file and line of a place, as the reader knows them, and whether it came through a source map.
    fn place(&self, t: i64, l: &Value) -> (Option<PathBuf>, u32, bool) {
        let n = |k: &str| l[k].as_u64().unwrap_or(0) as u32;
        let Some(s) = self.targets.get(&t).and_then(|x| x.scripts.get(l["scriptId"].as_str().unwrap_or(""))) else { return (None, n("lineNumber"), false) };
        match &s.map { Mapped::Read(m) => match m.back(n("lineNumber"), n("columnNumber")) { Some((p, l, _)) => (Some(p.into()), l, true), None => (None, n("lineNumber"), true) }, _ => (s.path.clone(), n("lineNumber"), false) }
    }
    fn is_boot(&self, t: i64, f: &Value) -> bool { self.plan.dir.is_some() && self.targets.get(&t).and_then(|x| x.scripts.get(f["location"]["scriptId"].as_str().unwrap_or(""))).is_some_and(|s| s.url.ends_with(BOOT_NAME)) }
    /// Whether a frame is in what Node or Deno does itself, or in the file that is loaded into Node for debugging.
    fn is_inner(&self, t: i64, f: &Value) -> bool { self.is_boot(t, f) || self.targets.get(&t).and_then(|x| x.scripts.get(f["location"]["scriptId"].as_str().unwrap_or(""))).is_some_and(|s| inner(&s.url)) }
    fn paused(&mut self, t: i64, mut p: Value) {
        let top = p["callFrames"][0].clone();
        let why = p["reason"].as_str().unwrap_or("").to_string();
        let boot = self.is_boot(t, &top);
        if boot && top["functionName"] == "kalpaMapped" {
            // A module with a source map is about to run.
            if let Ok(r) = self.call(t, "Debugger.evaluateOnCallFrame", json!({"callFrameId": top["callFrameId"], "expression": "[file,map]", "returnByValue": true})) {
                let (f, m) = (r["result"]["value"][0].as_str().unwrap_or("").to_string(), r["result"]["value"][1].as_str().unwrap_or("").to_string());
                if m.is_empty() { self.set_strings(t, &f); } else if let Some(m) = self.map_of(&f, &m) { self.set_mapped(t, &f, &m, None); }
            }
            if self.targets.get(&t).is_some_and(|x| x.step.is_some()) { self.out(t); } else { self.send(t, "Debugger.resume", json!({})); }
            return;
        }
        let script = top["location"]["scriptId"].as_str().unwrap_or("").to_string();
        // Before something that has a source map. Its breakpoints are there by now, V8 looks for them after this, and a
        // step under way goes on by itself. Any other command than this one is ignored here.
        if why == "instrumentation" { self.relax(t, &script); self.send(t, "Debugger.resume", json!({})); return; }
        let mut hits: Vec<String> = p["hitBreakpoints"].as_array().into_iter().flatten().filter_map(|h| h.as_str().map(String::from)).collect();
        let x = self.targets.get_mut(&t).unwrap();
        let through: Vec<String> = hits.extract_if(.., |h| x.gates.values().any(|g| g == h)).collect();
        // It is for the first line, which runs once. If it comes again, it ended up somewhere else.
        let wrong: Vec<String> = through.iter().filter(|g| !x.passed.insert(((*g).clone(), script.clone()))).cloned().collect();
        let fresh: Vec<PathBuf> = x.gates.iter().filter(|(_, g)| through.contains(g)).map(|(f, _)| f.clone()).collect();
        x.gates.retain(|_, g| !wrong.contains(g));
        for g in wrong { self.unset(t, g); }
        // They may have moved since the file was loaded the last time.
        for f in fresh { self.set_plain(t, &f); }
        let hit = |b: &Break| b.set.iter().any(|(k, s)| k.0 == t && hits.contains(&s.2));
        // One just set at the very place where it stands wouldn't stop it any more.
        // Deno's stop before the first line has no name of its own.
        let start = why == "Break on start" || why == "debugCommand" && hits.is_empty() && self.plan.port.is_some() && !self.targets[&t].begun;
        let here = start || why == "ambiguous" || !through.is_empty();
        if start || !here { self.targets.get_mut(&t).unwrap().begun = true; }
        let on = |b: &Break| here && b.cond.is_empty() && b.at.iter().any(|a| a.0 == t && a.1 == top["location"]);
        let real = self.breaks.values().flatten().any(|b| hit(b) || on(b));
        let once = self.breaks.values().flatten().any(|b| b.once && (hit(b) || on(b)));
        let throws = why == "exception" || why == "promiseRejection";
        if !real && !throws {
            let late = !hits.is_empty() && hits.iter().all(|h| self.dead.contains(&(t, h.clone())));
            if start || self.targets.get(&t).is_none_or(|x| x.step.is_none()) {
                if here || late { self.send(t, "Debugger.resume", json!({})); return; }
            } else if self.onward(t, &p["callFrames"]) { return; }
        }
        if once {
            let gone: Vec<_> = self.breaks.values().flatten().filter(|b| b.once).flat_map(|b| b.set.clone()).collect();
            for ((t, _), (_, _, id)) in gone { self.unset(t, id); }
            for v in self.breaks.values_mut() { v.retain(|b| !b.once); }
        }
        let x = self.targets.get_mut(&t).unwrap();
        let stepped = x.step.take().is_some();
        let text = if throws { let d = &p["data"]; d["description"].as_str().map(String::from).unwrap_or_else(|| show(d)).lines().next().unwrap_or("").to_string() } else { String::new() };
        p["text"] = json!(text);
        x.paused = Some(p);
        self.refs.clear();
        self.frames.clear();
        self.trail(t, true);
        self.event("stopped", json!({"threadId": t, "reason": if throws { "exception" } else if once { "entry" } else if real { "breakpoint" } else if stepped { "step" } else { "pause" }, "text": text, "allThreadsStopped": false}));
    }
    /// Whether a step goes on from where it stopped, because the reader wouldn't know the place or is there already.
    fn onward(&mut self, t: i64, frames: &Value) -> bool {
        let (top, depth) = (&frames[0], frames.as_array().map_or(0, Vec::len));
        let script = top["location"]["scriptId"].as_str().unwrap_or("");
        self.read(t, script);
        let (path, line, mapped) = self.place(t, &top["location"]);
        let (inner, made) = (self.is_inner(t, top), self.made(t, script));
        let done = frames.as_array().into_iter().flatten().all(|f| self.is_inner(t, f));
        // What compilers add for `await` in old JavaScript is called back by nobody of the reader's, and calls what is.
        let alone = frames.as_array().into_iter().flatten().all(|f| self.is_inner(t, f) || self.made(t, f["location"]["scriptId"].as_str().unwrap_or("")) || self.place(t, &f["location"]).0.is_none());
        let boot = self.is_boot(t, top);
        let Some(s) = self.targets.get_mut(&t).and_then(|x| x.step.as_mut()) else { return false };
        let (into, late) = (s.how == INTO, s.since.elapsed() > Duration::from_secs(3));
        if inner && (late || done && !into) {
            // It has left all that is the reader's.
            self.targets.get_mut(&t).unwrap().step = None;
            self.send(t, "Debugger.resume", json!({}));
            return true;
        }
        if inner && !done && !(boot && into) || !into && depth > s.depth && s.lost <= 8 { self.out(t); return true; }
        // Several steps of the JavaScript can be one of the TypeScript, and some of it is in no file.
        let nowhere = inner || s.at.is_some() && (made || path.is_none());
        let same = mapped && s.how != OUT && depth == s.depth && s.at.is_some() && s.at == path.map(|p| (p, line));
        if !nowhere && !same || late { return false; }
        // Step by step it ends up in the right function. Where that takes long, as in a loop on one line or between the
        // modules of a bundle, V8 runs through it, to the next line or to whatever of the reader's comes next.
        if nowhere { s.lost += 1; } else { (s.same, s.lost) = (s.same + 1, 0); }
        let left = alone && (depth != s.depth || top["functionLocation"] != s.from);
        if left { s.how = INTO; } else if s.how == OUT { s.how = OVER; }
        let (how, long) = (s.how, !inner && if nowhere { left || s.lost > 8 } else { s.same > 3 });
        let _ = self.step(t, how, long.then_some(script));
        true
    }
    /// With several programs, another may still be waiting.
    fn other_stop(&mut self) { if let Some((t, _)) = self.targets.iter().find(|x| x.1.paused.is_some()) { self.event("stopped", json!({"threadId": t, "reason": "breakpoint", "allThreadsStopped": false})); } }

    // ---- what the app asks ----

    fn answer(&self, v: &Value, r: Result<Value, String>) { if let Some(s) = v["seq"].as_i64().and_then(|i| self.pending.lock().unwrap().remove(&i)) { let _ = s.send(r); } }
    fn asked(&mut self, v: Value) {
        let a = &v["arguments"];
        let t = a["threadId"].as_i64().filter(|t| self.targets.contains_key(t)).or_else(|| self.targets.iter().find(|x| x.1.paused.is_some()).or(self.targets.iter().next()).map(|x| *x.0)).unwrap_or(0);
        let r = match v["command"].as_str().unwrap_or("") {
            "initialize" => Ok(json!({"supportsConfigurationDoneRequest": true, "supportsConditionalBreakpoints": true, "supportsLogPoints": true, "supportsEvaluateForHovers": true, "exceptionBreakpointFilters": [{"filter": "uncaught", "label": "Uncaught Errors", "default": true}, {"filter": "all", "label": "Caught Errors", "default": false}]})),
            "launch" | "attach" => {
                if let Some(e) = self.plan.entry.take() { let id = self.id(); self.breaks.entry(tidy(&e)).or_default().push(Break { id, line: 0, cond: String::new(), set: Default::default(), at: vec![], ok: false, once: true }); }
                self.launch()
            }
            "setBreakpoints" => Ok(self.set_breaks(a)),
            "setExceptionBreakpoints" => {
                let has = |k: &str| a["filters"].as_array().is_some_and(|f| f.iter().any(|x| x == k));
                self.throws = if has("all") { "all" } else if has("uncaught") { "uncaught" } else { "none" };
                for t in self.targets.keys().copied().collect::<Vec<_>>() {
                    self.send(t, "Debugger.setPauseOnExceptions", json!({"state": self.throws}));
                    let paused = self.targets[&t].paused.is_some();
                    self.trail(t, paused);
                }
                Ok(json!({}))
            }
            "configurationDone" => { self.ready = true; self.reach(); Ok(json!({})) }
            "threads" => Ok(json!({"threads": self.targets.iter().map(|(t, x)| json!({"id": t, "name": x.pid.map_or(x.name.clone(), |p| format!("{} ({p})", x.name))})).collect::<Vec<_>>()})),
            "stackTrace" => Ok(self.stack(t)),
            "scopes" => Ok(self.scopes(a["frameId"].as_i64().unwrap_or(0))),
            "variables" => self.variables(a["variablesReference"].as_i64().unwrap_or(0)),
            "evaluate" => self.evaluate(t, a),
            "continue" => { self.trail(t, false); self.go(t, "Debugger.resume") }
            "next" => self.go(t, OVER),
            "stepIn" => self.go(t, INTO),
            "stepOut" => self.go(t, OUT),
            "pause" => self.call(t, "Debugger.pause", json!({})),
            "disconnect" | "terminate" => { self.over = true; Ok(json!({})) }
            c => Err(format!("{c} isn't something JavaScript's debugger does")),
        };
        self.answer(&v, r);
    }
    fn go(&mut self, t: i64, how: &'static str) -> Result<Value, String> {
        let Some(p) = self.targets.get(&t).and_then(|x| x.paused.clone()) else { return Err("The program isn't paused.".into()) };
        let depth = p["callFrames"].as_array().map_or(0, Vec::len);
        let script = p["callFrames"][0]["location"]["scriptId"].as_str().unwrap_or("");
        self.read(t, script);
        let (path, line, _) = self.place(t, &p["callFrames"][0]["location"]);
        let (path, from) = (path.filter(|_| !self.made(t, script)), p["callFrames"][0]["functionLocation"].clone());
        let x = self.targets.get_mut(&t).unwrap();
        x.paused = None;
        x.step = (how != "Debugger.resume").then(|| Step { how, depth: if how == OUT { depth.saturating_sub(1) } else { depth }, at: path.map(|p| (p, line)), from, since: Instant::now(), same: 0, lost: 0 });
        let r = if how == OUT { self.out(t); Ok(json!({})) } else { self.step(t, how, None) };
        if how == "Debugger.resume" { self.other_stop(); }
        r
    }
    fn made(&self, t: i64, script: &str) -> bool { self.targets.get(&t).and_then(|x| x.scripts.get(script)).is_some_and(|s| s.made) }
    /// Lets it go on. A stop takes a tenth of a second in a big bundle, so V8 can be told to run through what a step
    /// has no business in: code of this script that is in none of the reader's files, and the rest of the line.
    fn step(&mut self, t: i64, how: &str, through: Option<&str>) -> Result<Value, String> {
        let mut skip = vec![];
        if let Some(script) = through && let Some(x) = self.targets.get(&t) && let Some((file, line)) = x.step.as_ref().and_then(|s| s.at.as_ref()) {
            let mut add = |id: &str, r: [(u32, u32); 2]| { let at = |(l, c)| json!({"lineNumber": l, "columnNumber": c}); skip.push(json!({"scriptId": id, "start": at(r[0]), "end": at(r[1])})); };
            if let Some(Mapped::Read(m)) = x.scripts.get(script).map(|s| &s.map) { for r in m.apart(Some((file, *line))) { add(script, r); } }
            for (id, s) in &x.scripts { if s.made || s.url.ends_with(BOOT_NAME) { add(id, [(0, 0), (END, 0)]); } }
        }
        if let Some(x) = self.targets.get_mut(&t) { x.skips = !skip.is_empty(); }
        // One script that is gone by now spoils the whole list.
        if !skip.is_empty() && let Ok(r) = self.call(t, how, json!({"skipList": skip})) { return Ok(r); }
        self.call(t, how, json!({}))
    }
    /// Steps out. V8 would use a list it still has for that too, and get lost. Any other step makes it forget the list,
    /// and the next stop is as good a place to step out from.
    fn out(&mut self, t: i64) {
        let old = self.targets.get_mut(&t).is_some_and(|x| std::mem::take(&mut x.skips));
        self.send(t, if old { OVER } else { OUT }, json!({}));
    }
    fn stack(&mut self, t: i64) -> Value {
        let Some(p) = self.targets.get(&t).and_then(|x| x.paused.clone()) else { return json!({"stackFrames": []}) };
        let mut out = vec![];
        let mut a = &p["asyncStackTrace"];
        let mut used: Vec<&str> = p["callFrames"].as_array().into_iter().flatten().filter_map(|f| f["location"]["scriptId"].as_str()).collect();
        while a.is_object() && used.len() < 200 { used.extend(a["callFrames"].as_array().into_iter().flatten().filter_map(|f| f["scriptId"].as_str())); a = &a["parent"]; }
        for id in used { self.read(t, id); }
        // Of no interest: what Node itself does.
        let inner = |j: &Self, id: &Value| j.targets[&t].scripts.get(id.as_str().unwrap_or("")).is_none_or(|s| s.path.is_none() && !matches!(s.map, Mapped::Read(_)));
        let row = |j: &Self, id: i64, name: &str, l: &Value| {
            let (path, line, _) = j.place(t, l);
            // What a bundler added is only in what it made.
            let (path, line) = match path { Some(p) => (Some(p), line), None => (j.targets[&t].scripts.get(l["scriptId"].as_str().unwrap_or("")).and_then(|s| s.path.clone()), l["lineNumber"].as_u64().unwrap_or(0) as u32) };
            let mut f = json!({"id": id, "name": if name.is_empty() { "(anonymous)" } else { name }, "line": line + 1, "column": 1});
            if let Some(p) = path { f["source"] = json!({"name": p.file_name().map(|n| n.to_string_lossy().into_owned()), "path": p}); }
            f
        };
        for (i, f) in p["callFrames"].as_array().into_iter().flatten().enumerate() {
            // Unless that is where it stands.
            if self.is_boot(t, f) || i > 0 && inner(self, &f["location"]["scriptId"]) { continue; }
            let id = self.id();
            self.frames.insert(id, (t, i));
            out.push(row(self, id, f["functionName"].as_str().unwrap_or(""), &f["location"]));
        }
        let mut a = &p["asyncStackTrace"];
        while a.is_object() && out.len() < 60 {
            for f in a["callFrames"].as_array().into_iter().flatten() {
                if inner(self, &f["scriptId"]) || self.is_boot(t, &json!({"location": f})) { continue; }
                let id = self.id();
                out.push(row(self, id, &format!("{} (awaited)", f["functionName"].as_str().filter(|n| !n.is_empty()).unwrap_or("(anonymous)")), f));
            }
            a = &a["parent"];
        }
        json!({"totalFrames": out.len(), "stackFrames": out})
    }
    fn refer(&mut self, r: Ref) -> i64 { let id = self.id(); self.refs.insert(id, r); id }
    fn scopes(&mut self, frame: i64) -> Value {
        let Some((t, i)) = self.frames.get(&frame).copied() else { return json!({"scopes": []}) };
        let Some(f) = self.targets.get(&t).and_then(|x| x.paused.as_ref()).map(|p| p["callFrames"][i].clone()) else { return json!({"scopes": []}) };
        let (mut local, mut rest) = (vec![], vec![]);
        for s in f["scopeChain"].as_array().into_iter().flatten() {
            let Some(o) = s["object"]["objectId"].as_str().map(String::from) else { continue };
            // The blocks a line is in belong to its function as far as the reader is concerned.
            match s["type"].as_str().unwrap_or("") {
                "local" | "block" | "catch" | "with" | "eval" if rest.is_empty() => local.push(o),
                k => rest.push((match k { "closure" => s["name"].as_str().filter(|n| !n.is_empty()).map_or("Closure".into(), |n| format!("Closure ({n})")), "module" => "Module".into(), "script" => "Script".into(), "global" => "Global".into(), _ => "Block".to_string() }, o)),
            }
        }
        let mut extra = vec![];
        if f["returnValue"].is_object() { extra.push(self.var(t, "Return value", &f["returnValue"], "")); }
        if f["this"]["type"] != "undefined" { extra.push(self.var(t, "this", &f["this"], "this")); }
        let (mut out, file) = (vec![], self.place(t, &f["location"]).0);
        if !local.is_empty() { out.push(json!({"name": "Local", "variablesReference": self.refer(Ref::Scope(t, local, extra, file.clone())), "expensive": false})); }
        for (n, o) in rest { let dear = n == "Global"; out.push(json!({"name": n, "variablesReference": self.refer(Ref::Scope(t, vec![o], vec![], file.clone())), "expensive": dear})); }
        json!({"scopes": out})
    }
    fn var(&mut self, t: i64, name: &str, v: &Value, path: &str) -> Value {
        let inside = match v["objectId"].as_str() { Some(o) if v["type"] != "function" && v["type"] != "symbol" => self.refer(Ref::Thing(t, o.into(), path.into(), v["subtype"] == "proxy")), _ => 0 };
        json!({"name": name, "value": show(v), "type": v["className"].as_str().or(v["subtype"].as_str()).or(v["type"].as_str()).unwrap_or(""), "variablesReference": inside, "evaluateName": path})
    }
    fn variables(&mut self, at: i64) -> Result<Value, String> {
        let mut out = vec![];
        match self.refs.get(&at).cloned().ok_or("That value isn't there any more.")? {
            Ref::Scope(t, objects, extra, file) => {
                let (mut had, mut more) = (HashSet::new(), vec![]);
                let text = file.and_then(|f| std::fs::read_to_string(f).ok()).unwrap_or_default();
                let said: HashSet<&str> = text.split(|c: char| !c.is_alphanumeric() && c != '_' && c != '$').collect();
                for o in objects {
                    // The innermost of the same name is the one meant.
                    let names: Vec<String> = self.names(t, &o, true)?.into_iter().filter(|n| had.insert(n.clone())).collect();
                    self.some(t, o, None, names, |n| said.contains(n), &mut out, &mut more)?;
                }
                out.extend(extra);
                out.extend(more);
            }
            Ref::Thing(t, o, path, odd) => {
                // Asked in one go, so a list of a million isn't all sent over.
                let n = if odd { -1 } else { self.call(t, "Runtime.callFunctionOn", json!({"objectId": o, "functionDeclaration": "function(){return Array.isArray(this)||ArrayBuffer.isView(this)&&!(this instanceof DataView)?this.length:-1-Object.keys(this).length}", "returnByValue": true}))?["result"]["value"].as_i64().unwrap_or(-1) };
                if n > 100 { self.parts(t, &o, &path, 0, n as usize, &mut out); return Ok(json!({"variables": out})); }
                if n < -1 - MANY as i64 { let (names, mut more) = (self.names(t, &o, false)?, vec![]); self.some(t, o, Some(path), names, |_| true, &mut out, &mut more)?; out.extend(more); return Ok(json!({"variables": out})); }
                let r = self.call(t, "Runtime.getProperties", json!({"objectId": o, "ownProperties": true, "accessorPropertiesOnly": true}))?;
                let getters: Vec<String> = r["result"].as_array().into_iter().flatten().filter(|p| p["get"]["type"] == "function" && p["enumerable"] == true).filter_map(|p| p["name"].as_str().map(String::from)).collect();
                let r = self.call(t, "Runtime.getProperties", json!({"objectId": o, "ownProperties": true, "generatePreview": true}))?;
                let fault = r["result"].as_array().into_iter().flatten().any(|p| p["name"] == "stack");
                for p in r["result"].as_array().into_iter().flatten() {
                    let name = p["name"].as_str().unwrap_or("");
                    if p["enumerable"] != true && !(name == "length" && n >= 0) && !(fault && matches!(name, "message" | "stack" | "cause")) { continue; }
                    if p["value"].is_object() { out.push(self.var(t, name, &p["value"], &child(&path, name))); } else if getters.iter().any(|g| g == name) { out.push(getter(name, &child(&path, name))); }
                }
                for p in r["internalProperties"].as_array().into_iter().flatten() {
                    let name = p["name"].as_str().unwrap_or("");
                    if matches!(name, "[[Prototype]]" | "[[Entries]]" | "[[PromiseState]]" | "[[PromiseResult]]" | "[[PrimitiveValue]]" | "[[Target]]") && p["value"].is_object() && p["value"]["subtype"] != "null" { out.push(self.var(t, name.trim_matches(['[', ']']), &p["value"], "")); }
                }
            }
            Ref::Names(t, o, path, names) if names.len() > 100 => {
                let many = names.len().div_ceil(100);
                for c in names.chunks(if many > 40 { (many as f64).sqrt().ceil() as usize * 100 } else { 100 }) { let r = self.refer(Ref::Names(t, o.clone(), path.clone(), c.to_vec())); out.push(group(format!("{} … {}", c[0], c[c.len() - 1]), r)); }
            }
            Ref::Names(t, o, path, names) => self.named(t, &o, path.as_deref(), &names, &mut out)?,
            Ref::Part(t, o, path, a, z) => {
                if z - a > 100 { self.parts(t, &o, &path, a, z, &mut out); return Ok(json!({"variables": out})); }
                let r = self.call(t, "Runtime.callFunctionOn", json!({"objectId": o, "functionDeclaration": "function(a,z){const r={__proto__:null};for(let i=a;i<z;i++)if(i in this)r[i]=this[i];return r}", "arguments": [{"value": a}, {"value": z}]}))?;
                for p in self.props(t, r["result"]["objectId"].as_str().unwrap_or(""), true)? { let name = p["name"].as_str().unwrap_or("").to_string(); out.push(self.var(t, &name, &p["value"], &child(&path, &name))); }
            }
        }
        Ok(json!({"variables": out}))
    }
    fn props(&mut self, t: i64, o: &str, preview: bool) -> Result<Vec<Value>, String> { Ok(self.call(t, "Runtime.getProperties", json!({"objectId": o, "ownProperties": true, "generatePreview": preview}))?["result"].as_array().cloned().unwrap_or_default()) }
    fn names(&mut self, t: i64, o: &str, all: bool) -> Result<Vec<String>, String> {
        let r = self.call(t, "Runtime.callFunctionOn", json!({"objectId": o, "functionDeclaration": if all { "function(){return Object.getOwnPropertyNames(this)}" } else { "function(){return Object.keys(this)}" }, "returnByValue": true}))?;
        Ok(r["result"]["value"].as_array().into_iter().flatten().filter_map(|n| n.as_str().map(String::from)).collect())
    }
    /// These names with their values. If there are very many, the ones that matter most, with the rest in alphabetical order behind one row.
    #[allow(clippy::too_many_arguments)]
    fn some(&mut self, t: i64, o: String, path: Option<String>, names: Vec<String>, first: impl Fn(&str) -> bool, out: &mut Vec<Value>, more: &mut Vec<Value>) -> Result<(), String> {
        if names.len() <= MANY { return self.named(t, &o, path.as_deref(), &names, out); }
        let (mut a, mut b): (Vec<String>, Vec<String>) = names.into_iter().partition(|n| first(n));
        if a.len() > MANY - 10 { b.extend(a.split_off(MANY - 10)); }
        self.named(t, &o, path.as_deref(), &a, out)?;
        b.sort_by_cached_key(|n| (n.parse::<u64>().unwrap_or(u64::MAX), n.to_lowercase(), n.clone()));
        let name = format!("{} {}", b.len(), if a.is_empty() { "names" } else { "more" });
        let r = self.refer(Ref::Names(t, o, path, b));
        more.push(group(name, r));
        Ok(())
    }
    fn named(&mut self, t: i64, o: &str, path: Option<&str>, names: &[String], out: &mut Vec<Value>) -> Result<(), String> {
        if names.is_empty() { return Ok(()); }
        // Copied without running anything: what isn't set yet can't be, and is left out.
        let r = self.call(t, "Runtime.callFunctionOn", json!({"objectId": o, "functionDeclaration": "function(...n){const r=Object.create(null);for(const k of n)try{Object.defineProperty(r,k,Object.getOwnPropertyDescriptor(this,k))}catch{}return r}", "arguments": names.iter().map(|n| json!({"value": n})).collect::<Vec<_>>()}))?;
        let mut got: HashMap<String, Value> = self.props(t, r["result"]["objectId"].as_str().unwrap_or(""), true)?.into_iter().map(|p| (p["name"].as_str().unwrap_or("").to_string(), p)).collect();
        for n in names {
            let (p, at) = (got.remove(n).unwrap_or_default(), path.map_or(n.clone(), |p| child(p, n)));
            if p["value"].is_object() { out.push(self.var(t, n, &p["value"], &at)); }
            else if path.is_some() { if p["get"]["type"] == "function" { out.push(getter(n, &at)); } }
            else if !p["get"].is_object() { out.push(json!({"name": n, "value": "not set yet", "type": "", "variablesReference": 0, "evaluateName": n})); }
        }
        Ok(())
    }
    /// A long list, in at most a hundred pieces.
    fn parts(&mut self, t: i64, o: &str, path: &str, a: usize, z: usize, out: &mut Vec<Value>) {
        let mut step = 100;
        while (z - a).div_ceil(step) > 100 { step *= 100; }
        for i in (a..z).step_by(step) { let e = (i + step).min(z); let r = self.refer(Ref::Part(t, o.into(), path.into(), i, e)); out.push(group(format!("[{i}…{}]", e - 1), r)); }
    }
    fn evaluate(&mut self, t: i64, a: &Value) -> Result<Value, String> {
        let text = a["expression"].as_str().unwrap_or("").trim().trim_end_matches(';').to_string();
        // `{a: 1}` would be a block.
        let e = if text.starts_with('{') && text.ends_with('}') { format!("({text})") } else { text.clone() };
        let what = a["context"].as_str().unwrap_or("repl");
        let mut o = json!({"expression": e, "generatePreview": true, "silent": true, "timeout": if what == "repl" { 10000 } else { 2000 }});
        // Pointing at something must never change it.
        if what == "hover" { o["throwOnSideEffect"] = json!(true); }
        if what == "repl" { o["includeCommandLineAPI"] = json!(true); }
        let at = a["frameId"].as_i64().and_then(|f| self.frames.get(&f).copied()).and_then(|(t, i)| Some((t, self.targets.get(&t)?.paused.as_ref()?["callFrames"][i]["callFrameId"].clone())));
        let r = match at { Some((t, f)) => { o["callFrameId"] = f; self.call(t, "Debugger.evaluateOnCallFrame", o)? } None => { if what == "repl" { o["replMode"] = json!(true); } self.call(t, "Runtime.evaluate", o)? } };
        if r["exceptionDetails"].is_object() { return Err(thrown(&r["exceptionDetails"]).lines().next().unwrap_or("").into()); }
        let v = self.var(t, &text, &r["result"], &text);
        Ok(json!({"result": v["value"], "type": v["type"], "variablesReference": v["variablesReference"], "evaluateName": text}))
    }
}

// ---- values, as text ----

fn getter(name: &str, path: &str) -> Value { json!({"name": name, "value": "(worked out when asked for)", "type": "getter", "variablesReference": 0, "evaluateName": path}) }
fn group(name: String, at: i64) -> Value { json!({"name": name, "value": "", "type": "", "variablesReference": at, "evaluateName": ""}) }
fn child(path: &str, name: &str) -> String {
    if path.is_empty() { return String::new(); }
    if name.bytes().all(|b| b.is_ascii_digit()) { return format!("{path}[{name}]"); }
    if name.chars().enumerate().all(|(i, c)| c == '_' || c == '$' || c.is_alphabetic() || i > 0 && c.is_numeric()) { format!("{path}.{name}") } else { format!("{path}[{}]", json!(name)) }
}
fn thrown(d: &Value) -> String { let e = &d["exception"]; e["description"].as_str().map(String::from).or_else(|| e.is_object().then(|| show(e))).unwrap_or_else(|| d["text"].as_str().unwrap_or("").into()) }
fn show(v: &Value) -> String {
    let d = v["description"].as_str().unwrap_or("");
    match v["type"].as_str().unwrap_or("") {
        "string" => json!(v["value"].as_str().unwrap_or("")).to_string(),
        "undefined" => "undefined".into(),
        "function" => title(d),
        "object" if v["subtype"] == "null" => "null".into(),
        "object" => match v["subtype"].as_str() { Some("error" | "date" | "regexp") => d.lines().next().unwrap_or("").into(), _ if v["preview"].is_object() => glance(&v["preview"], d), _ => d.into() },
        _ if !d.is_empty() => d.into(),
        _ => v["unserializableValue"].as_str().map_or_else(|| v["value"].to_string(), String::from),
    }
}
/// "ƒ name(a, b)", or the class's name.
fn title(d: &str) -> String {
    let l = d.lines().next().unwrap_or("");
    if l.starts_with("class") { return l.split('{').next().unwrap_or(l).trim().into(); }
    let a = l.trim_start_matches("async ").trim_start_matches("function").trim_start_matches('*').trim();
    let cut = a.find("=>").or_else(|| a.find('{')).unwrap_or(a.len());
    format!("ƒ {}", a[..cut].trim())
}
/// The first few things in an object, from what came along with it.
fn glance(p: &Value, d: &str) -> String {
    let one = |x: &Value| -> String { match x["type"].as_str() { Some("string") => json!(x["value"].as_str().unwrap_or("")).to_string(), Some("function") => "ƒ".into(), Some("accessor") => "…".into(), Some("object") if x["subtype"] == "null" => "null".into(), Some("object") => match x["value"].as_str().unwrap_or("") { "Object" => "{…}".into(), s => s.into() }, _ => x["value"].as_str().or(x["description"].as_str()).unwrap_or("").into() } };
    let deep = |x: &Value| match x["type"].as_str() { Some("string") => json!(x["description"].as_str().unwrap_or("")).to_string(), _ => match x["description"].as_str().unwrap_or("") { "Object" => "{…}".into(), s => s.to_string() } };
    let list = matches!(p["subtype"].as_str(), Some("array" | "typedarray"));
    let mut v: Vec<String> = match p["entries"].as_array() {
        Some(e) => e.iter().map(|e| if e["key"].is_object() { format!("{} => {}", deep(&e["key"]), deep(&e["value"])) } else { deep(&e["value"]) }).collect(),
        None => p["properties"].as_array().into_iter().flatten().map(|x| { let n = x["name"].as_str().unwrap_or(""); if list && n.bytes().all(|b| b.is_ascii_digit()) { one(x) } else { format!("{n}: {}", one(x)) } }).collect(),
    };
    if p["overflow"] == true { v.push("…".into()); }
    let head = if d == "Object" || list && d.starts_with("Array(") { if list { d.trim_start_matches("Array").to_string() + " " } else { String::new() } } else { format!("{d} ") };
    if v.is_empty() { return if list { format!("{head}[]") } else { format!("{head}{{}}") }; }
    if list { format!("{head}[{}]", v.join(", ")) } else { format!("{head}{{{}}}", v.join(", ")) }
}
/// The condition of a breakpoint. One that only prints does so there, and never holds.
fn condition(cond: &str, log: &str) -> String {
    let cond = cond.trim();
    if log.is_empty() { return cond.into(); }
    let (mut parts, mut rest) = (vec![], log);
    while let Some(i) = rest.find('{') {
        let (mut deep, mut end) = (0, None);
        for (k, c) in rest[i..].char_indices() { match c { '{' => deep += 1, '}' => { deep -= 1; if deep == 0 { end = Some(i + k); break; } } _ => {} } }
        let Some(z) = end else { break };
        if i > 0 { parts.push(json!(rest[..i]).to_string()); }
        let e = rest[i + 1..z].trim();
        if !e.is_empty() { parts.push(format!("(()=>{{try{{const v=({e});return typeof v==='object'&&v&&!(v instanceof Error)?JSON.stringify(v):String(v)}}catch(e){{return '<'+e.message+'>'}}}})()")); }
        rest = &rest[z + 1..];
    }
    if !rest.is_empty() { parts.push(json!(rest).to_string()); }
    let print = format!("(console.log({}),false)", if parts.is_empty() { "''".into() } else { format!("''+{}", parts.join("+")) });
    if cond.is_empty() { print } else { format!("({cond})&&{print}") }
}
/// Leaves out what Node and Deno say about being debugged.
fn own_words(t: &str) -> String {
    const NOT: [&str; 9] = ["Debugger attached.", "Debugger listening on ", "Debugger ending on ", "Waiting for the debugger to disconnect", "For help, see: https://nodejs.org/", "Visit chrome://inspect to connect", "Deno is waiting for debugger", "Debugger session started", "Debugger session ended"];
    t.split_inclusive('\n').filter(|l| !NOT.iter().any(|n| l.starts_with(n))).collect()
}

/// The modules a bundler kept as strings: where the map of each is, and what the script will be called.
fn strings(text: &str) -> impl Iterator<Item = (&str, &str)> {
    text.match_indices("sourceMappingURL=data:").filter_map(|(i, _)| {
        let (map, rest) = text[i + 17..].split_once('\\')?;
        let url = rest.strip_prefix("n//# sourceURL=")?.split(['\\', '"', '\n']).next()?;
        Some((map, url))
    })
}

// ---- reaching it ----

fn to_path(url: &str) -> Option<PathBuf> {
    let p = if let Some(p) = url.strip_prefix("file://") { unescape(p.split(['?', '#']).next()?) } else if url.starts_with('/') { url.split('?').next()?.to_string() } else { return None };
    // `/C:/a` is `C:/a`.
    let p = if cfg!(windows) && p.as_bytes().get(2) == Some(&b':') { &p[1..] } else { &p };
    Some(tidy(Path::new(p)))
}
/// Matches a file whether it goes by its path or as an address. In those `require` leaves `[id].js` as it is and
/// `import` writes `%5Bid%5D.js`, so each character may be there either way.
fn url_pattern(p: &Path) -> String {
    let p = if cfg!(windows) { format!("/{}", p.display()).replace('\\', "/") } else { p.display().to_string() };
    let safe = |c: char| if c.is_ascii() && !c.is_ascii_alphanumeric() && !"_/%- ".contains(c) { format!("\\{c}") } else { c.to_string() };
    let either = |c: char| if c.is_ascii_alphanumeric() || "/-_.".contains(c) { safe(c) } else { format!("(?:{}|{})", safe(c), c.to_string().bytes().map(|b| format!("%{b:02X}")).collect::<String>()) };
    format!("^(?:{}|file://{})(?:\\?.*)?$", p.chars().map(safe).collect::<String>(), p.chars().map(either).collect::<String>())
}
/// The first thing to debug that a program lists.
fn listed(host: &str, port: u16) -> Option<String> {
    let mut s = TcpStream::connect((host, port)).ok()?;
    s.set_read_timeout(Some(Duration::from_secs(2))).ok()?;
    write!(s, "GET /json/list HTTP/1.1\r\nHost: {host}:{port}\r\nConnection: close\r\n\r\n").ok()?;
    let mut r = BufReader::new(s);
    let (mut l, mut n) = (String::new(), 0usize);
    loop { l.clear(); if r.read_line(&mut l).ok()? == 0 { return None; } if l.trim().is_empty() { break; } if let Some((k, v)) = l.split_once(':') && k.eq_ignore_ascii_case("content-length") { n = v.trim().parse().ok()?; } }
    let mut b = vec![0; n.min(1 << 20)];
    r.read_exact(&mut b).ok()?;
    serde_json::from_slice::<Value>(&b).ok()?.as_array()?.iter().find_map(|t| t["webSocketDebuggerUrl"].as_str().map(String::from))
}
/// Opens the connection the debugger talks over.
fn open(url: &str) -> anyhow::Result<(TcpStream, BufReader<TcpStream>)> {
    let (host, path) = url.strip_prefix("ws://").and_then(|u| u.split_once('/')).ok_or_else(|| anyhow::anyhow!("it can't be reached at {url}"))?;
    let mut s = TcpStream::connect(host)?;
    s.set_nodelay(true)?;
    s.set_read_timeout(Some(Duration::from_secs(3)))?;
    write!(s, "GET /{path} HTTP/1.1\r\nHost: {host}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: a2FscGEtY29kZS1kZWJ1Zw==\r\nSec-WebSocket-Version: 13\r\n\r\n")?;
    let mut r = BufReader::new(s.try_clone()?);
    let mut l = String::new();
    r.read_line(&mut l)?;
    if !l.contains(" 101 ") { anyhow::bail!("it refused the connection"); }
    loop { l.clear(); if r.read_line(&mut l)? == 0 || l.trim().is_empty() { break; } }
    s.set_read_timeout(None)?;
    Ok((s, r))
}
/// One message, as a WebSocket carries it. The mask is there for old proxies; on this Mac any will do.
fn framed(kind: u8, b: &[u8]) -> Vec<u8> {
    let mut v = vec![0x80 | kind];
    match b.len() { n if n < 126 => v.push(0x80 | n as u8), n if n < 65536 => { v.push(0xfe); v.extend((n as u16).to_be_bytes()); } n => { v.push(0xff); v.extend((n as u64).to_be_bytes()); } }
    v.extend([0; 4]);
    v.extend(b);
    v
}
fn message(r: &mut impl Read) -> Option<Vec<u8>> {
    let mut all = vec![];
    loop {
        let mut h = [0u8; 2];
        r.read_exact(&mut h).ok()?;
        let n = match h[1] & 127 { 126 => { let mut b = [0; 2]; r.read_exact(&mut b).ok()?; u16::from_be_bytes(b) as u64 } 127 => { let mut b = [0; 8]; r.read_exact(&mut b).ok()?; u64::from_be_bytes(b) } n => n as u64 };
        if n > 1 << 30 { return None; }
        let at = all.len();
        all.resize(at + n as usize, 0);
        r.read_exact(&mut all[at..]).ok()?;
        match h[0] & 15 { 8 => return None, 9 | 10 => all.truncate(at), _ if h[0] & 128 != 0 => return Some(all), _ => {} }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shows_values() {
        let o = json!({"type": "object", "description": "Object", "preview": {"overflow": true, "properties": [{"name": "a", "type": "string", "value": "x"}, {"name": "b", "type": "object", "value": "Object"}]}});
        assert_eq!(show(&o), r#"{a: "x", b: {…}, …}"#);
        let a = json!({"type": "object", "subtype": "array", "description": "Array(2)", "preview": {"subtype": "array", "properties": [{"name": "0", "type": "number", "value": "1"}, {"name": "1", "type": "object", "subtype": "null", "value": "null"}]}});
        assert_eq!(show(&a), "(2) [1, null]");
        let m = json!({"type": "object", "subtype": "map", "description": "Map(1)", "preview": {"properties": [], "entries": [{"key": {"type": "string", "description": "k"}, "value": {"type": "number", "description": "1"}}]}});
        assert_eq!(show(&m), r#"Map(1) {"k" => 1}"#);
        assert_eq!((show(&json!({"type": "number", "unserializableValue": "-0", "description": "-0"})), show(&json!({"type": "boolean", "value": false}))), ("-0".into(), "false".into()));
        assert_eq!((title("async function go(a, b) {\n}"), title("(x) => x + 1"), title("class A extends B {")), ("ƒ go(a, b)".into(), "ƒ (x)".into(), "class A extends B".into()));
        assert_eq!((child("a", "b"), child("a", "0"), child("a", "x-y"), child("", "b")), ("a.b".into(), "a[0]".into(), r#"a["x-y"]"#.into(), String::new()));
    }
    #[test]
    fn makes_conditions() {
        assert_eq!(condition(" i == 3 ", ""), "i == 3");
        let c = condition("i > 1", "n is {n}!");
        assert!(c.starts_with(r#"(i > 1)&&(console.log(''+"n is "+(()=>"#) && c.ends_with(r#"()+"!"),false)"#), "{c}");
        assert_eq!(condition("", "open { only"), r#"(console.log(''+"open { only"),false)"#);
    }
    #[test]
    fn matches_files() {
        let r = regex::Regex::new(&url_pattern(Path::new("/w/a b+c.ts"))).unwrap();
        assert!(r.is_match("/w/a b+c.ts") && r.is_match("file:///w/a%20b+c.ts?v=1") && !r.is_match("/w/a b+cxts") && !r.is_match("/x/w/a b+c.ts"));
        let r = regex::Regex::new(&url_pattern(Path::new("/w/[id] é%.ts"))).unwrap();
        for (u, is) in [("/w/[id] é%.ts", true), ("file:///w/[id]%20%C3%A9%25.ts", true), ("file:///w/%5Bid%5D%20%C3%A9%25.ts?t=1", true), ("file:///w/i%20%C3%A9%25.ts", false), ("file:///w/[id]%20%C3%A9.ts", false)] { assert_eq!(r.is_match(u), is, "{u}"); }
        assert_eq!((to_path("file:///w/a%20b.ts?x"), to_path("node:fs"), to_path("")), (Some("/w/a b.ts".into()), None, None));
    }
    #[test]
    fn carries_messages() {
        for n in [5, 300, 70_000] { let b = vec![b'x'; n]; let mut f = framed(1, &b); let at = f.len() - n - 4; f.drain(at..at + 4); f[1] &= 127; assert_eq!(message(&mut &f[..]), Some(b)); }
        assert_eq!(message(&mut &[0x01, 1, b'a', 0x89, 1, b'p', 0x80, 1, b'b'][..]), Some(b"ab".to_vec()));
        assert_eq!(own_words("Debugger attached.\nreal\nWaiting for the debugger to disconnect...\n"), "real\n");
    }

    // ---- with a real program. Without Node, or Deno, there is nothing to try. ----

    struct Run { c: crate::dap::Client, rx: Receiver<Said>, out: String, dir: PathBuf, temp: Option<PathBuf>, code: Option<i64>, known: usize }
    impl Drop for Run { fn drop(&mut self) { for d in self.temp.iter().chain([&self.dir]) { let _ = std::fs::remove_dir_all(d); } } }
    impl Run {
        fn new(files: &[(&str, &str)], cfg: Value, breaks: &[(&str, Value)]) -> Option<Run> {
            use std::sync::atomic::{AtomicU32, Ordering};
            static N: AtomicU32 = AtomicU32::new(0);
            if crate::config::which(if cfg["runtimeExecutable"] == "deno" { "deno" } else { "node" }).is_none() { eprintln!("skipped: not installed"); return None; }
            let dir = tidy(&std::env::temp_dir()).join(format!("kalpa cdp {}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
            for (n, t) in files { let p = dir.join(n); std::fs::create_dir_all(p.parent().unwrap()).unwrap(); std::fs::write(p, t).unwrap(); }
            let mut cfg = cfg;
            if cfg["type"].is_null() { cfg["type"] = json!("node"); }
            let r = match crate::dap::prepare(&cfg, &dir, &Default::default(), &|_| {}) { Ok(r) => r, Err(crate::dap::No::Because(e)) => panic!("{e}"), Err(_) => panic!("needs a tool") };
            let (tx, rx) = channel();
            let c = crate::dap::Client::start(r.how, move |s| { let _ = tx.send(s); }).unwrap();
            let run = Run { c, rx, out: String::new(), dir, temp: r.temp, code: None, known: 0 };
            run.ask("initialize", json!({}));
            run.ask("launch", r.args);
            for (f, b) in breaks { let p = run.dir.join(f); run.ask("setBreakpoints", json!({"source": {"path": p}, "breakpoints": b})); }
            run.ask("setExceptionBreakpoints", json!({"filters": ["uncaught"]}));
            run.ask("configurationDone", json!({}));
            Some(run)
        }
        fn try_ask(&self, c: &str, a: Value) -> Result<Value, String> { futures::executor::block_on(self.c.ask(c, a)) }
        fn ask(&self, c: &str, a: Value) -> Value { self.try_ask(c, a).unwrap_or_else(|e| panic!("{c}: {e}")) }
        /// Until it stops, or ends. Says why, and where: "breakpoint a.js:3 add".
        fn next(&mut self) -> String {
            loop { match self.rx.recv_timeout(Duration::from_secs(20)).expect("nothing happened") {
                Said::Text(t) => self.out += &t,
                Said::Event(e, b) => match &*e {
                    "stopped" => { let s = self.ask("stackTrace", json!({"threadId": b["threadId"]})); let f = &s["stackFrames"][0]; return format!("{} {}:{} {}", b["reason"].as_str().unwrap(), f["source"]["name"].as_str().unwrap_or("?"), f["line"], f["name"].as_str().unwrap()); }
                    "exited" => self.code = b["exitCode"].as_i64(),
                    "breakpoint" => self.known += 1,
                    "terminated" => return "end".into(),
                    _ => {}
                },
                _ => {}
            } }
        }
        fn go(&mut self, how: &str) -> String { self.ask(how, json!({})); self.next() }
        fn frame(&self) -> i64 { self.ask("stackTrace", json!({}))["stackFrames"][0]["id"].as_i64().unwrap() }
        fn list(&self, at: &Value) -> Vec<(String, String, Value)> { self.ask("variables", json!({"variablesReference": at}))["variables"].as_array().unwrap().iter().map(|v| (v["name"].as_str().unwrap().into(), v["value"].as_str().unwrap().into(), v["variablesReference"].clone())).collect() }
        fn locals(&self) -> Vec<(String, String, Value)> { let s = self.ask("scopes", json!({"frameId": self.frame()})); assert_eq!(s["scopes"][0]["name"], "Local"); self.list(&s["scopes"][0]["variablesReference"]) }
        fn local(&self, n: &str) -> String { self.locals().into_iter().find(|v| v.0 == n).map(|v| v.1).unwrap_or("none".into()) }
        fn eval(&self, e: &str, how: &str) -> Result<String, String> { self.try_ask("evaluate", json!({"expression": e, "context": how, "frameId": self.frame()})).map(|v| v["result"].as_str().unwrap().into()) }
    }
    const TS: &str = "interface P { name: string; n: number }\nfunction add(p: P, by: number): number {\n  const sum = p.n + by;\n  return sum;\n}\nconst p: P = { name: 'x', n: 1 };\nfor (let i = 0; i < 4; i++) {\n  p.n = add(p, i);\n}\nconst big = Array.from({ length: 25000 }, (_, i) => i * 2);\nconsole.log('total', p.n, big.length);\n";
    fn walk(mut r: Run) {
        assert_eq!(r.next(), "breakpoint a.ts:3 add");
        assert_eq!((r.local("by"), r.local("p"), r.local("sum")), ("0".into(), r#"{name: "x", n: 1}"#.into(), "not set yet".into()));
        assert_eq!(r.go("next"), "step a.ts:4 add");
        assert_eq!((r.local("sum"), r.eval("sum + p.n", "watch"), r.eval("{a: [1, 'b']}", "repl")), ("1".into(), Ok("2".into()), Ok("{a: Array(2)}".into())));
        assert!(r.eval("p.n = 9", "hover").is_err() && r.eval("nope", "watch").unwrap_err().contains("nope is not defined"));
        assert_eq!(r.eval("p.n", "hover"), Ok("1".into()));
        assert_eq!(r.go("stepOut"), "step a.ts:7 (anonymous)");
        assert_eq!(r.go("continue"), "breakpoint a.ts:3 add");
        assert_eq!(r.go("continue"), "breakpoint a.ts:11 (anonymous)");
        assert!(r.out.contains("by is 2, p {\"name\":\"x\",\"n\":2}\n"), "{}", r.out);
        let all = r.ask("scopes", json!({"frameId": r.frame()}));
        let big = all["scopes"].as_array().unwrap().iter().filter(|s| s["name"] != "Global").flat_map(|s| r.list(&s["variablesReference"])).find(|v| v.0 == "big").unwrap();
        assert!(big.1.starts_with("(25000) [0, 2, 4"), "{}", big.1);
        let groups = r.list(&big.2);
        assert_eq!((groups.len(), &*groups[1].0), (3, "[10000…19999]"));
        let part = r.list(&r.list(&groups[2].2)[49].2);
        assert_eq!((&*part[99].0, &*part[99].1), ("24999", "49998"));
        assert_eq!(r.go("continue"), "end");
        assert!(r.out.contains("total 7 25000") && !r.out.contains("ebugger"), "{}", r.out);
        assert_eq!(r.code, Some(0));
    }
    fn marks() -> Value { json!([{"line": 3, "condition": "by < 2"}, {"line": 4, "logMessage": "by is {by}, p {p}", "condition": "by == 2"}, {"line": 11}]) }
    #[test]
    fn debugs_typescript_in_node() { if let Some(r) = Run::new(&[("a.ts", TS)], json!({"program": "a.ts"}), &[("a.ts", marks())]) { walk(r) } }
    #[test]
    fn debugs_typescript_in_deno() { if let Some(r) = Run::new(&[("a.ts", TS)], json!({"program": "a.ts", "runtimeExecutable": "deno"}), &[("a.ts", marks())]) { walk(r) } }
    /// Slow to load, so the debugger is there before the program is.
    #[test]
    fn debugs_what_deno_loads_late() {
        let more: Vec<(String, String)> = (0..400).map(|i| (format!("m{i}.ts"), format!("export const v{i}: number = {i};\n"))).collect();
        let main = TS.to_string() + &(0..400).map(|i| format!("import './m{i}.ts';\n")).collect::<String>();
        let mut files: Vec<(&str, &str)> = more.iter().map(|f| (&*f.0, &*f.1)).collect();
        files.push(("a.ts", &main));
        for _ in 0..3 { if let Some(r) = Run::new(&files, json!({"program": "a.ts", "runtimeExecutable": "deno"}), &[("a.ts", marks())]) { walk(r) } }
    }
    /// As a compiler writes it: other lines, in another folder, with a map beside it or inside.
    fn made(module: bool, inside: bool) -> Vec<(&'static str, String)> {
        // Lines 2 to 5 and 7 of the TypeScript, in another order of lines.
        let js = format!("{}\n\n\nfunction add(p, by) {{\n  const sum = p.n + by;\n  return sum;\n}}\nconsole.log(add({{ n: 1 }}, 2));\n", if module { "export {};" } else { "\"use strict\";" });
        let map = json!({"version": 3, "sources": ["../src/m.ts"], "names": [], "mappings": ";;;AACA;EACE;EACA;AACF;AAEA"}).to_string();
        use base64::Engine;
        let url = if inside { format!("data:application/json;base64,{}", base64::engine::general_purpose::STANDARD.encode(&map)) } else { "m.js.map".into() };
        vec![("src/m.ts", "// m\nfunction add(p: { n: number }, by: number) {\n  const sum = p.n + by;\n  return sum;\n}\n\nconsole.log(add({ n: 1 }, 2));\n".into()), ("dist/m.js", format!("{js}//# sourceMappingURL={url}\n")), ("dist/m.js.map", map), ("package.json", json!({"type": if module { "module" } else { "commonjs" }, "scripts": {"start": "node dist/m.js"}}).to_string())]
    }
    #[test]
    fn debugs_what_was_compiled() {
        for (module, inside) in [(false, false), (true, true)] {
            let f = made(module, inside);
            let f: Vec<(&str, &str)> = f.iter().map(|f| (f.0, &*f.1)).collect();
            let Some(mut r) = Run::new(&f, json!({"program": "src/m.ts", "outFiles": ["dist/**/*.js"], "args": ["x"]}), &[("src/m.ts", json!([{"line": 3}]))]) else { return };
            assert_eq!(r.next(), "breakpoint m.ts:3 add");
            assert_eq!(r.known, 1);
            assert_eq!(r.go("next"), "step m.ts:4 add");
            assert_eq!(r.local("sum"), "3");
            // Set while it is paused, and further on.
            let p = r.dir.join("src/m.ts");
            let b = r.ask("setBreakpoints", json!({"source": {"path": p}, "breakpoints": [{"line": 5}]}));
            assert_eq!(b["breakpoints"][0]["verified"], true);
            assert_eq!(r.go("continue"), "end");
            assert!(r.out.contains("3\n"), "{}", r.out);
        }
    }
    /// JavaScript with its map inside. Each line comes with the line of the file it was made from, or 0.
    fn js(from: &str, lines: &[(&str, i64)]) -> String {
        use base64::{Engine, engine::general_purpose::STANDARD};
        let digits = |n: i64| {
            let (mut n, mut s) = (if n < 0 { -n * 2 + 1 } else { n * 2 }, String::new());
            loop { let d = n & 31; n >>= 5; s.push(b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/"[(d | if n > 0 { 32 } else { 0 }) as usize] as char); if n == 0 { return s; } }
        };
        let (mut out, mut map, mut was) = (String::new(), vec![], (0, 0));
        for (l, to) in lines {
            out += &format!("{l}\n");
            let mut col = 0;
            let at = [Some(l.len() - l.trim_start().len()), l.find('(')].into_iter().flatten().filter(|_| *to > 0).map(|c| c as i64);
            map.push(at.map(|c| { let s = digits(c - col) + "A" + &digits(to - 1 - was.0) + &digits(c - was.1); (col, was) = (c, (to - 1, c)); s }).collect::<Vec<_>>().join(","));
        }
        format!("{out}//# sourceMappingURL=data:application/json;base64,{}\n", STANDARD.encode(json!({"version": 3, "sources": [from], "mappings": map.join(";")}).to_string()))
    }
    #[test]
    fn steps_through_the_lines_of_the_source() {
        let ts = "export function add(a: number) {\n  return a + 1;\n}\nlet t = 0;\nfor (let i = 0; i < 2000; i++) t += add(i) - i;\nhelp(() => {\n  t += 1;\n});\nconsole.log(t);\n";
        let made = js("../src/s.ts", &[("\"use strict\";", 0), ("exports.add = add;", 1), ("function add(a) {", 1), ("  return a + 1;", 2), ("}", 3), ("function help(f) {", 0), ("  for (let i = 0; i < 30; i++) { exports.i = i; }", 0), ("  return f();", 0), ("}", 0),
            ("let t = 0;", 4), ("for (let i = 0; i < 2000; i++)", 5), ("  t += add(i) - i;", 5), ("help(() => {", 6), ("  t += 1;", 7), ("});", 8), ("for (let i = 0; i < 30; i++) { exports.i = i; }", 0), ("console.log(t);", 9)]);
        let files = [("src/s.ts", ts), ("dist/s.js", &made)];
        let Some(mut r) = Run::new(&files, json!({"program": "dist/s.js"}), &[("src/s.ts", json!([{"line": 4}]))]) else { return };
        assert_eq!(r.next(), "breakpoint s.ts:4 (anonymous)");
        // However often the loop goes round, and through what is in no file.
        let from = Instant::now();
        assert_eq!((r.go("next"), r.go("next")), ("step s.ts:5 (anonymous)".into(), "step s.ts:6 (anonymous)".into()));
        assert_eq!((r.go("stepIn"), r.go("next"), r.go("next")), ("step s.ts:7 (anonymous)".into(), "step s.ts:8 (anonymous)".into(), "step s.ts:9 (anonymous)".into()));
        assert!(from.elapsed() < Duration::from_secs(5), "{:?}", from.elapsed());
        assert_eq!(r.go("next"), "end");
        // The line where a function begins stands for the function, not for what exports it.
        let Some(mut r) = Run::new(&files, json!({"program": "dist/s.js"}), &[("src/s.ts", json!([{"line": 1, "condition": "a == 1999"}]))]) else { return };
        assert_eq!((r.next(), r.local("a"), r.go("stepOut")), ("breakpoint s.ts:2 add".into(), "1999".into(), "step s.ts:5 (anonymous)".into()));
        // In the JavaScript itself every statement counts.
        let Some(mut r) = Run::new(&files, json!({"program": "dist/s.js"}), &[("dist/s.js", json!([{"line": 7}]))]) else { return };
        assert_eq!((r.next(), r.go("next")), ("breakpoint s.js:7 help".into(), "step s.js:7 help".into()));
    }
    /// webpack keeps each module as a string and hands it to `eval` when it is first asked for.
    /// Every module of a bundle can be in one scope.
    #[test]
    fn shows_very_many_names_a_part_at_a_time() {
        let src = "const cart = { n: 1 };\nfunction go(c) {\n  return c.n;\n}\nconst odd = strange;\nlet later = go(cart);\nconsole.log(table);\n";
        let mut l: Vec<(String, i64)> = (0..400).map(|i| (format!("const v{i} = {i};"), 0)).collect();
        l.push(("let asked = 0; const trap = () => { asked++; };".into(), 0));
        l.push(("const strange = new Proxy({ a: 1 }, { get: trap, ownKeys: () => { asked++; return []; }, getOwnPropertyDescriptor: trap, getPrototypeOf: () => { asked++; return null; } });".into(), 0));
        l.push(("const table = {}; for (let i = 0; i < 2000; i++) table['k' + i] = i; Object.defineProperty(table, 'made', { enumerable: true, get: trap });".into(), 0));
        for (t, n) in [("const cart = { n: 1 };", 1), ("function go(c) {", 2), ("  return c.n;", 3), ("}", 4), ("const odd = strange;", 5), ("let later = go(cart);", 6), ("console.log(Object.keys(table).length, asked);", 7)] { l.push((t.into(), n)); }
        let l: Vec<(&str, i64)> = l.iter().map(|x| (&*x.0, x.1)).collect();
        let Some(mut r) = Run::new(&[("src/a.ts", src), ("out.mjs", &js("src/a.ts", &l))], json!({"program": "out.mjs"}), &[("src/a.ts", json!([{"line": 6}]))]) else { return };
        assert_eq!(r.next(), "breakpoint a.ts:6 (anonymous)");
        let s = r.ask("scopes", json!({"frameId": r.frame()}));
        let all = r.list(&s["scopes"].as_array().unwrap().iter().find(|s| s["name"] == "Module").expect("no module")["variablesReference"]);
        let is = |n: &str| all.iter().find(|v| v.0 == n).map(|v| v.1.clone()).unwrap_or("none".into());
        assert_eq!((all.len(), is("cart"), is("later"), is("go"), is("v7")), (7, "{n: 1}".into(), "not set yet".into(), "ƒ go(c)".into(), "none".into()), "{all:?}");
        assert_eq!(all[6].0, "402 more");
        let parts = r.list(&all[6].2);
        assert_eq!((parts.len(), &*parts[0].0), (5, "asked … v186"));
        let one = r.list(&parts[1].2);
        assert_eq!((one.len(), &*one[0].0, &*one[0].1, &*one[99].0), (100, "v187", "187", "v276"));
        // An object with as many.
        let many = r.list(&all.iter().find(|v| v.0 == "table").unwrap().2);
        assert_eq!((many.len(), &*many[1].0, &*many[1].1, &*many[80].0), (81, "k1", "1", "1921 more"));
        let last = r.list(&many[80].2).pop().unwrap();
        let last = r.list(&last.2).pop().unwrap();
        assert_eq!((&*last.0, &*last.1), ("made", "(worked out when asked for)"));
        // Looking must not run anything.
        for n in ["odd", "strange"] { let v = &all.iter().find(|v| v.0 == n).unwrap().2; assert_eq!(r.list(v).iter().map(|v| (&*v.0, &*v.1)).collect::<Vec<_>>(), [("Target", "Object")]); }
        assert_eq!(r.go("continue"), "end");
        assert!(r.out.contains("2001 0\n"), "{}", r.out);
    }
    #[test]
    fn debugs_modules_kept_as_strings() {
        let module = |name: &str, lines: &[(&str, i64)]| { let url = format!("webpack-internal:///./src/{name}"); format!("{}: function (exports) {{ eval({}); }},\n", json!(name), json!(js(&format!("webpack://app/./src/{name}?1a2b"), lines) + "//# sourceURL=" + &url + "\n")) };
        let bundle = format!("var modules = {{\n{}{}}};\nfunction load(id) {{\n  const exports = {{}};\n  modules[id](exports);\n  exports.done = true;\n  return exports;\n}}\nload('m.ts');\n",
            module("a.ts", &[("Object.assign(exports, { a: 1 });", 0), ("exports.twice = function twice(x) {", 1), ("  const y = x * 2;", 2), ("  return y;", 3), ("}", 4)]), module("m.ts", &[("Object.assign(exports, { m: 1 });", 0), ("var a = load('a.ts');", 1), ("var r = a.twice(4);", 2), ("console.log('r', r);", 3)]));
        let files = [("src/a.ts", "export function twice(x: number) {\n  const y = x * 2;\n  return y;\n}\n"), ("src/m.ts", "import { twice } from './a';\nconst r = twice(4);\nconsole.log('r', r);\n"), ("dist/b.js", &bundle)];
        let Some(mut r) = Run::new(&files, json!({"program": "dist/b.js"}), &[("src/a.ts", json!([{"line": 2}])), ("src/m.ts", json!([{"line": 1}]))]) else { return };
        assert_eq!(r.next(), "breakpoint m.ts:1 (anonymous)");
        // What the bundler added is passed over, both ways.
        assert_eq!((r.go("stepIn"), r.go("next"), r.go("next")), ("step a.ts:1 (anonymous)".into(), "step m.ts:2 (anonymous)".into(), "breakpoint a.ts:2 twice".into()));
        assert_eq!((r.local("x"), r.known), ("4".into(), 2));
        assert_eq!((r.go("stepOut"), r.go("continue")), ("step m.ts:3 (anonymous)".into(), "end".into()));
        assert!(r.out.contains("r 8"), "{}", r.out);
    }
    /// A dev server loads a file again after a change, and the same line is in another place then.
    #[test]
    fn follows_what_is_loaded_again() {
        let (one, two) = (js("../src/g.ts", &[("export function f(x) {", 1), ("  return x * 2;", 2), ("}", 3)]), js("../src/g.ts", &[("export const more = 1;", 0), ("const x = 5;", 0), ("console.log(more, x);", 0), ("export function f(x) {", 1), ("  return x * 2;", 2), ("}", 3)]));
        let main = "import fs from 'node:fs';\nconst at = new URL('./dist/g.mjs', import.meta.url);\nconsole.log((await import(at + '?1')).f(1));\nfs.copyFileSync(new URL('./two.txt', import.meta.url), at);\nconsole.log((await import(at + '?2')).f(2));\n";
        let Some(mut r) = Run::new(&[("src/g.ts", "export function f(x: number) {\n  return x * 2;\n}\n"), ("dist/g.mjs", &one), ("two.txt", &two), ("main.mjs", main)], json!({"program": "main.mjs"}), &[("src/g.ts", json!([{"line": 2}]))]) else { return };
        assert_eq!((r.next(), r.local("x")), ("breakpoint g.ts:2 f".into(), "1".into()));
        assert_eq!((r.go("continue"), r.local("x")), ("breakpoint g.ts:2 f".into(), "2".into()));
        assert_eq!(r.go("continue"), "end");
    }
    /// Lines were added above a breakpoint, and the file was saved, while the program still has the old one too.
    #[test]
    fn stops_where_breakpoints_moved_to() {
        let main = "import fs from 'node:fs';\nconst at = new URL('./dist/g.mjs', import.meta.url);\nconst old = await import(at + '?1');\nold.f(1);\nfs.copyFileSync(new URL('./two.txt', import.meta.url), at);\nold.f(2);\n(await import(at + '?2')).f(3);\n";
        let f = [("export function f(x) {", 1), ("  return x * 2;", 2), ("}", 3)];
        let mapped = [js("../src/g.ts", &f), js("../src/g.ts", &[("export const more = 1;", 0), ("export function f(x) {", 3), ("  return x * 2;", 4), ("}", 5)])];
        let plain = f.map(|l| l.0).join("\n");
        for (file, [one, two]) in [("src/g.ts", mapped), ("dist/g.mjs", [plain.clone(), format!("// one\n// two\n{plain}")])] {
            let Some(mut r) = Run::new(&[("src/g.ts", &plain), ("dist/g.mjs", &one), ("two.txt", &two), ("main.mjs", main)], json!({"program": "main.mjs"}), &[(file, json!([{"line": 2}]))]) else { return };
            let n = file.rsplit('/').next().unwrap();
            assert_eq!((r.next(), r.local("x")), (format!("breakpoint {n}:2 f"), "1".into()));
            let b = r.ask("setBreakpoints", json!({"source": {"path": r.dir.join(file)}, "breakpoints": [{"line": 4}], "sourceModified": true}));
            assert_eq!((&b["breakpoints"][0]["line"], &b["breakpoints"][0]["verified"]), (&json!(4), &json!(true)));
            assert_eq!((r.go("continue"), r.local("x")), (format!("breakpoint {n}:2 f"), "2".into()));
            assert_eq!((r.go("continue"), r.local("x")), (format!("breakpoint {n}:4 f"), "3".into()));
            assert_eq!(r.go("continue"), "end");
        }
    }
    /// As tsx does it: what runs goes by the name of the TypeScript, and only the program itself knows its map.
    #[test]
    fn debugs_what_is_compiled_on_the_way() {
        let made = js("one.ts", &[("const a = 1;", 1), ("var added = 0;", 0), ("var added = 1;", 0), ("exports.b = a + 1;", 4)]);
        let main = format!("require.extensions['.ts'] = (m, f) => m._compile({}, f);\nsetTimeout(() => console.log(require('./one.ts').b), 700);\n", json!(made));
        let files = [("one.ts", "const a: number = 1;\ntype T = string;\n\nexport const b = a + 1;\n"), ("main.js", &main)];
        // On the first line, which is also where it waits for the rest to be set.
        let Some(mut r) = Run::new(&files, json!({"program": "main.js"}), &[("one.ts", json!([{"line": 1}, {"line": 4}]))]) else { return };
        assert_eq!((r.next(), r.go("next"), r.go("continue")), ("breakpoint one.ts:1 (anonymous)".into(), "breakpoint one.ts:4 (anonymous)".into(), "end".into()));
        // Set while it runs already.
        let Some(mut r) = Run::new(&files, json!({"program": "main.js"}), &[]) else { return };
        std::thread::sleep(Duration::from_millis(250));
        let p = r.dir.join("one.ts");
        r.ask("setBreakpoints", json!({"source": {"path": p}, "breakpoints": [{"line": 4}]}));
        assert_eq!((r.next(), r.go("continue")), ("breakpoint one.ts:4 (anonymous)".into(), "end".into()));
    }
    #[test]
    fn stops_in_what_deno_loads_while_running() {
        let files = [("main.ts", "await new Promise((r) => setTimeout(r, 50));\nconst m = await import('./late.ts');\nconsole.log(m.f(1));\n"), ("late.ts", "export const begun: number = 1;\nexport function f(x: number): number {\n  return x + begun;\n}\n")];
        let Some(mut r) = Run::new(&files, json!({"program": "main.ts", "runtimeExecutable": "deno"}), &[("late.ts", json!([{"line": 1}, {"line": 3}]))]) else { return };
        assert_eq!((r.next(), r.go("continue"), r.go("continue")), ("breakpoint late.ts:1 (anonymous)".into(), "breakpoint late.ts:3 f".into(), "end".into()));
    }
    #[test]
    fn debugs_what_npm_starts() {
        let f = made(false, true);
        let f: Vec<(&str, &str)> = f.iter().map(|f| (f.0, &*f.1)).collect();
        if crate::config::which("npm").is_none() { return; }
        let Some(mut r) = Run::new(&f, json!({"runtimeExecutable": "npm", "runtimeArgs": ["run", "start"]}), &[("src/m.ts", json!([{"line": 4}]))]) else { return };
        assert_eq!(r.next(), "breakpoint m.ts:4 add");
        assert_eq!(r.go("continue"), "end");
    }
    #[test]
    fn looks_back_across_await_when_there_is_somewhere_to_stop() {
        let code = [("w.js", "async function inner() { await null; debugger; return 1 }\nasync function outer() { await inner(); await inner(); }\nouter();\nfunction never() {\n  return 2;\n}\nif (!process) never();\n")];
        // Whether the caller that waits is known, at the first stop and at the second.
        for (breaks, plain, known) in [(false, false, [false, false]), (true, false, [true, true]), (true, true, [false, false])] {
            let b = [("w.js", json!([{"line": 5}]))];
            let Some(mut r) = Run::new(&code, json!({"program": "w.js", "showAsyncStacks": !plain}), if breaks { &b } else { &[] }) else { return };
            for k in known {
                let at = r.next();
                assert!(at.ends_with(" w.js:1 inner"), "{at} {breaks} {plain}");
                let s = r.ask("stackTrace", json!({}));
                assert_eq!(s["stackFrames"].as_array().unwrap().iter().any(|f| f["name"].as_str().unwrap().contains("outer")), k, "{breaks} {plain} {s:#}");
                r.ask("continue", json!({}));
            }
        }
    }
    #[test]
    fn stops_on_errors_and_at_the_start() {
        let Some(mut r) = Run::new(&[("e.js", "// a\nlet m = new Map([['k', { a: 1 }]]);\ntry { throw new Error('small') } catch {}\nasync function f() { await null; throw new TypeError('big ' + m.size) }\nf();\n")], json!({"program": "e.js", "stopOnEntry": true}), &[]) else { return };
        assert_eq!(r.next(), "entry e.js:2 (anonymous)");
        assert_eq!(r.go("next"), "step e.js:3 (anonymous)");
        assert!(r.locals().iter().any(|v| v.0 == "m" && v.1 == r#"Map(1) {"k" => {…}}"#), "{:?}", r.locals());
        assert_eq!(r.go("continue"), "exception e.js:4 f");
        assert_eq!(r.go("continue"), "end");
        assert!(r.out.contains("TypeError: big 1") && r.code == Some(1));
    }
    #[test]
    fn stops_at_once_with_all_it_started() {
        let Some(mut r) = Run::new(&[("p.js", "const c = require('child_process').spawn(process.execPath, ['c.js'], { stdio: 'pipe' });\nc.stdout.on('data', d => console.log('child', String(d).trim(), c.pid));\nsetInterval(() => {}, 1000);\n"), ("c.js", "const x = 5;\nconsole.log('up', x);\nsetInterval(() => {}, 1000);\n")], json!({"program": "p.js"}), &[("c.js", json!([{"line": 2}]))]) else { return };
        // A program that the program starts can be stopped in as well.
        assert_eq!(r.next(), "breakpoint c.js:2 (anonymous)");
        assert_eq!(r.ask("threads", json!({}))["threads"].as_array().unwrap().len(), 2);
        r.ask("continue", json!({}));
        let until = Instant::now() + Duration::from_secs(10);
        while !r.out.contains("child up 5") { assert!(Instant::now() < until, "{}", r.out); if let Ok(Said::Text(t)) = r.rx.recv_timeout(Duration::from_secs(5)) { r.out += &t; } }
        let pid: i32 = r.out.trim().rsplit(' ').next().unwrap().parse().unwrap();
        // Not even one that never pauses for breath keeps it waiting.
        let from = Instant::now();
        r.try_ask("disconnect", json!({})).unwrap();
        while unsafe { libc::kill(pid, 0) } == 0 { assert!(from.elapsed() < Duration::from_secs(2)); std::thread::sleep(Duration::from_millis(20)); }
    }
}
