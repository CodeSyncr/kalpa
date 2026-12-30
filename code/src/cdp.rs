//! Debugging JavaScript and TypeScript. Node and Deno have a debugger built in, which speaks the Chrome DevTools
//! Protocol; this stands between it and the app as a debug adapter would, without needing Node for that.
use crate::{dap::{Pending, Said, plain, pour}, srcmap::{Map, tidy, unescape}};
use serde_json::{Value, json};
use std::{collections::{BTreeMap, HashMap, HashSet, VecDeque}, io::{BufRead, BufReader, Read, Write}, net::{Shutdown, TcpStream}, path::{Path, PathBuf}, process::{Child, Command, Stdio}, sync::{Arc, mpsc::{Receiver, RecvTimeoutError, Sender, channel}}, time::{Duration, Instant}};

pub const BOOT: &str = include_str!("../assets/debug-boot.cjs");
type Tell = Arc<dyn Fn(Said) + Send + Sync>;

/// What to run, and how to reach its debugger: programs in Node say so in `dir`, others listen on `port`.
#[derive(Default)]
pub struct Plan { pub cmd: Option<Command>, pub terminal: Option<Value>, pub dir: Option<PathBuf>, pub port: Option<(String, u16)>, /// Stop at the first line of this.
    pub entry: Option<PathBuf>, pub skip: Vec<String>, pub root: PathBuf, pub maps: bool }

pub enum In { Ask(Value), Cdp(i64, Value), Shut(i64), Found(Result<String, String>) }

struct Script { url: String, path: Option<PathBuf>, map: Option<Arc<Map>> }
struct Step { how: &'static str, depth: usize, at: Option<(PathBuf, u32)>, n: usize }
struct Target { begun: bool, /// When it was last told to go.
    told: Instant, tx: Sender<Vec<u8>>, sock: TcpStream, name: String, pid: Option<i32>, context: Option<i64>, scripts: HashMap<String, Script>, paused: Option<Value>, step: Option<Step> }
impl Drop for Target { fn drop(&mut self) { let _ = self.sock.shutdown(Shutdown::Both); } }
struct Break { id: i64, line: u32, cond: String, /// Its names in each program, and the places it was asked for.
    set: Vec<(i64, String)>, places: HashSet<(i64, String, u32, u32)>, at: Vec<(i64, Value)>, ok: bool, once: bool }
#[derive(Clone)]
enum Ref { Scope(i64, Vec<String>, Vec<Value>), Thing(i64, String, String), Part(i64, String, String, usize, usize) }

struct Js { tries: u8, plan: Plan, tell: Tell, rx: Receiver<In>, tx: Sender<In>, pending: Pending, later: VecDeque<In>, targets: BTreeMap<i64, Target>, next: i64, ids: i64, breaks: HashMap<PathBuf, Vec<Break>>, throws: &'static str,
    refs: HashMap<i64, Ref>, frames: HashMap<i64, (i64, usize)>, maps: HashMap<(String, String), Option<Arc<Map>>>, /// Files that differ from what runs under their name, as when TypeScript is turned into JavaScript on the way.
    changed: HashSet<PathBuf>, /// Taken away, though the program may have stopped at one just before.
    dead: HashSet<(i64, String)>, child: Option<Child>, pours: Vec<Receiver<()>>, ready: bool, over: bool, had: bool, quiet: Option<Instant>, pids: Vec<i32>, seen: HashSet<PathBuf> }

/// Runs until the program ends or the app has had enough of it.
pub fn run(plan: Plan, tx: Sender<In>, rx: Receiver<In>, pending: Pending, tell: Tell) {
    let mut j = Js { tries: 0, plan, tell, rx, tx, pending, later: Default::default(), targets: Default::default(), next: 1, ids: 0, breaks: Default::default(), throws: "uncaught", refs: Default::default(), frames: Default::default(), maps: Default::default(), changed: Default::default(), dead: Default::default(), child: None, pours: vec![], ready: false, over: false, had: false, quiet: None, pids: vec![], seen: Default::default() };
    while !j.over {
        let m = match j.later.pop_front() { Some(m) => Some(m), None => {
            let watch = j.child.is_some() || j.plan.dir.is_some();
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
            use std::os::unix::process::ExitStatusExt;
            self.event("exited", json!({"exitCode": s.code().unwrap_or_else(|| 128 + s.signal().unwrap_or(0))}));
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
            unsafe { libc::kill(-group, libc::SIGTERM); }
            for _ in 0..15 { if !matches!(c.try_wait(), Ok(None)) { break; } std::thread::sleep(Duration::from_millis(20)); }
            unsafe { libc::kill(-group, libc::SIGKILL); }
            let _ = c.wait();
        } else if self.plan.terminal.is_some() { for p in &self.pids { unsafe { libc::kill(*p, libc::SIGTERM); } } }
        self.pending.lock().unwrap().clear();
    }
    fn launch(&mut self) -> Result<Value, String> {
        self.event("initialized", json!({}));
        if let Some(v) = self.plan.terminal.clone() { let id = self.id(); (self.tell)(Said::Ask(id, "runInTerminal".into(), v)); return Ok(json!({})); }
        let Some(mut c) = self.plan.cmd.take() else { return Ok(json!({})) };
        use std::os::unix::process::CommandExt;
        let mut c = c.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).process_group(0).spawn().map_err(|e| e.to_string())?;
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
        self.targets.insert(t, Target { begun: false, told: Instant::now(), tx, sock, name, pid, context: None, scripts: Default::default(), paused: None, step: None });
        self.had = true;
        self.call(t, "Runtime.enable", json!({})).map_err(anyhow::Error::msg)?;
        self.call(t, "Debugger.enable", json!({})).map_err(anyhow::Error::msg)?;
        let mut skip = vec!["^node:".to_string(), "^ext:".into(), "^internal/".into()];
        skip.extend(self.plan.skip.iter().cloned());
        self.send(t, "Debugger.setAsyncCallStackDepth", json!({"maxDepth": 8}));
        self.send(t, "Debugger.setBlackboxPatterns", json!({"patterns": skip}));
        self.send(t, "Debugger.setPauseOnExceptions", json!({"state": self.throws}));
        if self.plan.maps { let _ = self.call(t, "Debugger.setInstrumentationBreakpoint", json!({"instrumentation": "beforeScriptWithSourceMapExecution"})); }
        let files: Vec<PathBuf> = self.breaks.keys().cloned().collect();
        for f in files { self.set_plain(t, &f); }
        self.call(t, "Runtime.runIfWaitingForDebugger", json!({})).map_err(anyhow::Error::msg)?;
        Ok(())
    }
    fn shut(&mut self, t: i64) {
        let Some(x) = self.targets.remove(&t) else { return };
        for b in self.breaks.values_mut().flatten() { b.set.retain(|s| s.0 != t); b.places.retain(|p| p.0 != t); b.at.retain(|a| a.0 != t); }
        if x.paused.is_some() { self.event("continued", json!({"threadId": t})); }
        if self.targets.is_empty() && self.child.is_none() && self.plan.terminal.is_none() { self.finish(); } else { self.other_stop(); }
    }

    // ---- breakpoints ----

    fn set_breaks(&mut self, a: &Value) -> Value {
        let file = tidy(Path::new(a["source"]["path"].as_str().unwrap_or("")));
        let old = self.breaks.remove(&file).unwrap_or_default();
        let mut v: Vec<Break> = vec![];
        for b in old { if b.once { v.push(b); } else { for (t, id) in b.set { self.send(t, "Debugger.removeBreakpoint", json!({"breakpointId": id})); self.dead.insert((t, id)); } } }
        for b in a["breakpoints"].as_array().into_iter().flatten() {
            let id = self.id();
            v.push(Break { id, line: b["line"].as_u64().unwrap_or(1).max(1) as u32 - 1, cond: condition(b["condition"].as_str().unwrap_or(""), b["logMessage"].as_str().unwrap_or("")), set: vec![], places: Default::default(), at: vec![], ok: false, once: false });
        }
        self.breaks.insert(file.clone(), v);
        for t in self.targets.keys().copied().collect::<Vec<_>>() {
            self.set_plain(t, &file);
            let mapped: Vec<(String, Arc<Map>)> = self.targets.get(&t).into_iter().flat_map(|x| x.scripts.values()).filter_map(|s| Some((s.url.clone(), s.map.clone().filter(|m| m.has(&file))?))).collect();
            for (u, m) in mapped { self.set_mapped(t, &u, &m, Some(&file)); }
        }
        let out: Vec<Value> = self.breaks[&file].iter().filter(|b| !b.once).map(|b| json!({"id": b.id, "verified": b.ok, "line": b.line + 1})).collect();
        json!({"breakpoints": out})
    }
    /// Those in a file that runs as it is, whether it has been loaded yet or not.
    fn set_plain(&mut self, t: i64, file: &Path) {
        if self.changed.contains(file) { return; }
        let re = url_pattern(file);
        for i in 0..self.breaks.get(file).map_or(0, Vec::len) {
            let line = self.breaks[file][i].line;
            self.set_one(t, file, i, json!({"urlRegex": re, "lineNumber": line, "columnNumber": 0}), (String::new(), line, 0));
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
                let gone: Vec<(i64, String)> = self.breaks.get_mut(&f).into_iter().flatten().flat_map(|b| { b.ok = false; b.places.clear(); b.at.clear(); std::mem::take(&mut b.set) }).collect();
                for (t, id) in gone { let _ = self.call(t, "Debugger.removeBreakpoint", json!({"breakpointId": id})); self.dead.insert((t, id)); }
            }
            for i in 0..self.breaks[&f].len() {
                let Some((l, c)) = map.there(&f, self.breaks[&f][i].line) else { continue };
                let mut at = name.clone();
                (at["lineNumber"], at["columnNumber"]) = (json!(l), json!(c));
                self.set_one(t, &f, i, at, (key.clone(), l, c));
            }
        }
    }
    fn set_one(&mut self, t: i64, file: &Path, i: usize, mut what: Value, place: (String, u32, u32)) {
        let b = &mut self.breaks.get_mut(file).unwrap()[i];
        if !b.places.insert((t, place.0, place.1, place.2)) { return; }
        if !b.cond.is_empty() { what["condition"] = json!(b.cond); }
        let Ok(r) = self.call(t, "Debugger.setBreakpointByUrl", what) else { return };
        let Some(b) = self.breaks.get_mut(file).and_then(|v| v.get_mut(i)) else { return };
        let name = r["breakpointId"].as_str().unwrap_or("").to_string();
        self.dead.remove(&(t, name.clone()));
        b.set.push((t, name));
        for l in r["locations"].as_array().into_iter().flatten() { b.at.push((t, l.clone())); }
        if !b.at.is_empty() && !std::mem::replace(&mut b.ok, true) && !b.once { let id = b.id; self.event("breakpoint", json!({"reason": "changed", "breakpoint": {"id": id, "verified": true}})); }
    }
    fn map_of(&mut self, url: &str, map: &str) -> Option<Arc<Map>> {
        if map.is_empty() || !self.plan.maps || url.contains("/node_modules/") { return None; }
        let key = (to_path(url).map_or(url.to_string(), |p| p.display().to_string()), map.to_string());
        if let Some(m) = self.maps.get(&key) { return m.clone(); }
        let m = to_path(url).and_then(|p| Map::load(map, &p, &self.plan.root)).map(Arc::new);
        self.maps.insert(key, m.clone());
        m
    }

    // ---- what the program says ----

    fn heard(&mut self, t: i64, mut v: Value) {
        if !self.targets.contains_key(&t) { return; }
        let p = v["params"].take();
        match v["method"].as_str().unwrap_or("") {
            "Debugger.scriptParsed" => {
                let (id, url) = (p["scriptId"].as_str().unwrap_or("").to_string(), p["url"].as_str().unwrap_or("").to_string());
                let map = self.map_of(&url, p["sourceMapURL"].as_str().unwrap_or(""));
                let path = to_path(&url);
                self.targets.get_mut(&t).unwrap().scripts.insert(id, Script { url: url.clone(), path, map: map.clone() });
                if let Some(m) = map { self.set_mapped(t, &url, &m, None); }
            }
            "Debugger.breakpointResolved" => {
                let id = p["breakpointId"].as_str().unwrap_or("");
                let Some(b) = self.breaks.values_mut().flatten().find(|b| b.set.iter().any(|s| s.0 == t && s.1 == id)) else { return };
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
        match &s.map { Some(m) => match m.back(n("lineNumber"), n("columnNumber")) { Some((p, l, _)) => (Some(p.into()), l, true), None => (None, n("lineNumber"), true) }, None => (s.path.clone(), n("lineNumber"), false) }
    }
    fn is_boot(&self, t: i64, f: &Value) -> bool { self.plan.dir.is_some() && self.targets.get(&t).and_then(|x| x.scripts.get(f["location"]["scriptId"].as_str().unwrap_or(""))).is_some_and(|s| s.url.ends_with("/kalpa-debug-boot.cjs")) }
    fn paused(&mut self, t: i64, mut p: Value) {
        let top = p["callFrames"][0].clone();
        let why = p["reason"].as_str().unwrap_or("").to_string();
        let depth = p["callFrames"].as_array().map_or(0, Vec::len);
        let boot = self.is_boot(t, &top);
        if boot && top["functionName"] == "kalpaMapped" {
            // A module with a source map is about to run.
            if let Ok(r) = self.call(t, "Debugger.evaluateOnCallFrame", json!({"callFrameId": top["callFrameId"], "expression": "[file,map]", "returnByValue": true})) {
                let (f, m) = (r["result"]["value"][0].as_str().unwrap_or("").to_string(), r["result"]["value"][1].as_str().unwrap_or("").to_string());
                if let Some(m) = self.map_of(&f, &m) { self.set_mapped(t, &f, &m, None); }
            }
            let stepping = self.targets.get(&t).is_some_and(|x| x.step.is_some());
            self.send(t, if stepping { "Debugger.stepOut" } else { "Debugger.resume" }, json!({}));
            return;
        }
        let hits: Vec<String> = p["hitBreakpoints"].as_array().into_iter().flatten().filter_map(|h| h.as_str().map(String::from)).collect();
        let hit = |b: &Break| b.set.iter().any(|s| s.0 == t && hits.contains(&s.1));
        // One just set at the very place where it stands wouldn't stop it any more.
        // Deno's stop before the first line has no name of its own.
        let start = why == "Break on start" || why == "debugCommand" && hits.is_empty() && self.plan.port.is_some() && !self.targets[&t].begun;
        let here = start || why == "instrumentation" || why == "ambiguous";
        if start || !here { self.targets.get_mut(&t).unwrap().begun = true; }
        let on = |b: &Break| here && b.cond.is_empty() && b.at.iter().any(|a| a.0 == t && a.1 == top["location"]);
        let real = self.breaks.values().flatten().any(|b| hit(b) || on(b));
        let once = self.breaks.values().flatten().any(|b| b.once && (hit(b) || on(b)));
        let throws = why == "exception" || why == "promiseRejection";
        if !real && !throws {
            let late = !hits.is_empty() && hits.iter().all(|h| self.dead.contains(&(t, h.clone())));
            if here || late { self.send(t, "Debugger.resume", json!({})); return; }
            if let Some(s) = self.targets.get(&t).and_then(|x| x.step.as_ref()) {
                let (path, line, mapped) = self.place(t, &top["location"]);
                let again = if boot || s.how != "Debugger.stepInto" && depth > s.depth { Some("Debugger.stepOut") }
                    // Several steps of the JavaScript can be one of the TypeScript, and some of it is in no file.
                    else if mapped && (path.is_none() || s.how != "Debugger.stepOut" && depth == s.depth && s.at == path.map(|p| (p, line))) { Some(if s.how == "Debugger.stepOut" { "Debugger.stepOver" } else { s.how }) } else { None };
                if let Some(how) = again && s.n < 80 { self.targets.get_mut(&t).unwrap().step.as_mut().unwrap().n += 1; self.send(t, how, json!({})); return; }
            }
        }
        if once {
            let gone: Vec<(i64, String)> = self.breaks.values().flatten().filter(|b| b.once).flat_map(|b| b.set.clone()).collect();
            for (t, id) in gone { self.send(t, "Debugger.removeBreakpoint", json!({"breakpointId": id})); }
            for v in self.breaks.values_mut() { v.retain(|b| !b.once); }
        }
        let x = self.targets.get_mut(&t).unwrap();
        let stepped = x.step.take().is_some();
        let text = if throws { let d = &p["data"]; d["description"].as_str().map(String::from).unwrap_or_else(|| show(d)).lines().next().unwrap_or("").to_string() } else { String::new() };
        p["text"] = json!(text);
        x.paused = Some(p);
        self.refs.clear();
        self.frames.clear();
        self.event("stopped", json!({"threadId": t, "reason": if throws { "exception" } else if once { "entry" } else if real { "breakpoint" } else if stepped { "step" } else { "pause" }, "text": text, "allThreadsStopped": false}));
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
                if let Some(e) = self.plan.entry.take() { let id = self.id(); self.breaks.entry(tidy(&e)).or_default().push(Break { id, line: 0, cond: String::new(), set: vec![], places: Default::default(), at: vec![], ok: false, once: true }); }
                self.launch()
            }
            "setBreakpoints" => Ok(self.set_breaks(a)),
            "setExceptionBreakpoints" => {
                let has = |k: &str| a["filters"].as_array().is_some_and(|f| f.iter().any(|x| x == k));
                self.throws = if has("all") { "all" } else if has("uncaught") { "uncaught" } else { "none" };
                for t in self.targets.keys().copied().collect::<Vec<_>>() { self.send(t, "Debugger.setPauseOnExceptions", json!({"state": self.throws})); }
                Ok(json!({}))
            }
            "configurationDone" => { self.ready = true; self.reach(); Ok(json!({})) }
            "threads" => Ok(json!({"threads": self.targets.iter().map(|(t, x)| json!({"id": t, "name": x.pid.map_or(x.name.clone(), |p| format!("{} ({p})", x.name))})).collect::<Vec<_>>()})),
            "stackTrace" => Ok(self.stack(t)),
            "scopes" => Ok(self.scopes(a["frameId"].as_i64().unwrap_or(0))),
            "variables" => self.variables(a["variablesReference"].as_i64().unwrap_or(0)),
            "evaluate" => self.evaluate(t, a),
            "continue" => self.go(t, "Debugger.resume"),
            "next" => self.go(t, "Debugger.stepOver"),
            "stepIn" => self.go(t, "Debugger.stepInto"),
            "stepOut" => self.go(t, "Debugger.stepOut"),
            "pause" => self.call(t, "Debugger.pause", json!({})),
            "disconnect" | "terminate" => { self.over = true; Ok(json!({})) }
            c => Err(format!("{c} isn't something JavaScript's debugger does")),
        };
        self.answer(&v, r);
    }
    fn go(&mut self, t: i64, how: &'static str) -> Result<Value, String> {
        let Some(p) = self.targets.get(&t).and_then(|x| x.paused.clone()) else { return Err("The program isn't paused.".into()) };
        let depth = p["callFrames"].as_array().map_or(0, Vec::len);
        let (path, line, _) = self.place(t, &p["callFrames"][0]["location"]);
        let x = self.targets.get_mut(&t).unwrap();
        x.paused = None;
        x.step = (how != "Debugger.resume").then(|| Step { how, depth: if how == "Debugger.stepOut" { depth.saturating_sub(1) } else { depth }, at: path.map(|p| (p, line)), n: 0 });
        let r = self.call(t, how, json!({}));
        if how == "Debugger.resume" { self.other_stop(); }
        r
    }
    fn stack(&mut self, t: i64) -> Value {
        let Some(p) = self.targets.get(&t).and_then(|x| x.paused.clone()) else { return json!({"stackFrames": []}) };
        let mut out = vec![];
        let row = |j: &Self, id: i64, name: &str, l: &Value| {
            let (path, line, _) = j.place(t, l);
            let mut f = json!({"id": id, "name": if name.is_empty() { "(anonymous)" } else { name }, "line": line + 1, "column": 1});
            if let Some(p) = path { f["source"] = json!({"name": p.file_name().map(|n| n.to_string_lossy().into_owned()), "path": p}); }
            f
        };
        for (i, f) in p["callFrames"].as_array().into_iter().flatten().enumerate() {
            let inner = self.targets[&t].scripts.get(f["location"]["scriptId"].as_str().unwrap_or("")).is_some_and(|s| s.path.is_none());
            // What Node itself does is of no interest, unless that is where it stands.
            if self.is_boot(t, f) || inner && i > 0 { continue; }
            let id = self.id();
            self.frames.insert(id, (t, i));
            out.push(row(self, id, f["functionName"].as_str().unwrap_or(""), &f["location"]));
        }
        let mut a = &p["asyncStackTrace"];
        while a.is_object() && out.len() < 60 {
            for f in a["callFrames"].as_array().into_iter().flatten() {
                if self.targets[&t].scripts.get(f["scriptId"].as_str().unwrap_or("")).is_none_or(|s| s.path.is_none()) || self.is_boot(t, &json!({"location": f})) { continue; }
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
        let mut out = vec![];
        if !local.is_empty() { out.push(json!({"name": "Local", "variablesReference": self.refer(Ref::Scope(t, local, extra)), "expensive": false})); }
        for (n, o) in rest { let dear = n == "Global"; out.push(json!({"name": n, "variablesReference": self.refer(Ref::Scope(t, vec![o], vec![])), "expensive": dear})); }
        json!({"scopes": out})
    }
    fn var(&mut self, t: i64, name: &str, v: &Value, path: &str) -> Value {
        let inside = match v["objectId"].as_str() { Some(o) if v["type"] != "function" && v["type"] != "symbol" => self.refer(Ref::Thing(t, o.into(), path.into())), _ => 0 };
        json!({"name": name, "value": show(v), "type": v["className"].as_str().or(v["subtype"].as_str()).or(v["type"].as_str()).unwrap_or(""), "variablesReference": inside, "evaluateName": path})
    }
    fn variables(&mut self, at: i64) -> Result<Value, String> {
        let mut out = vec![];
        match self.refs.get(&at).cloned().ok_or("That value isn't there any more.")? {
            Ref::Scope(t, objects, extra) => {
                let mut had = HashSet::new();
                for o in objects { for p in self.props(t, &o, true)? {
                    let n = p["name"].as_str().unwrap_or("").to_string();
                    // The innermost of the same name is the one meant.
                    if !had.insert(n.clone()) { continue; }
                    if p["value"].is_object() { out.push(self.var(t, &n, &p["value"], &n)); } else if !p["get"].is_object() { out.push(json!({"name": n, "value": "not set yet", "type": "", "variablesReference": 0, "evaluateName": n})); }
                } }
                out.extend(extra);
            }
            Ref::Thing(t, o, path) => {
                let r = self.call(t, "Runtime.getProperties", json!({"objectId": o, "ownProperties": true, "accessorPropertiesOnly": true}))?;
                let getters: Vec<String> = r["result"].as_array().into_iter().flatten().filter(|p| p["get"]["type"] == "function" && p["enumerable"] == true).filter_map(|p| p["name"].as_str().map(String::from)).collect();
                // Asked in one go, so a list of a million isn't all sent over.
                let n = self.call(t, "Runtime.callFunctionOn", json!({"objectId": o, "functionDeclaration": "function(){return Array.isArray(this)||ArrayBuffer.isView(this)&&!(this instanceof DataView)?this.length:-1}", "returnByValue": true}))?["result"]["value"].as_i64().unwrap_or(-1);
                if n > 100 { self.parts(t, &o, &path, 0, n as usize, &mut out); return Ok(json!({"variables": out})); }
                let r = self.call(t, "Runtime.getProperties", json!({"objectId": o, "ownProperties": true, "generatePreview": true}))?;
                let fault = r["result"].as_array().into_iter().flatten().any(|p| p["name"] == "stack");
                for p in r["result"].as_array().into_iter().flatten() {
                    let name = p["name"].as_str().unwrap_or("");
                    if p["enumerable"] != true && !(name == "length" && n >= 0) && !(fault && matches!(name, "message" | "stack" | "cause")) { continue; }
                    if p["value"].is_object() { out.push(self.var(t, name, &p["value"], &child(&path, name))); } else if getters.iter().any(|g| g == name) { out.push(json!({"name": name, "value": "(worked out when asked for)", "type": "getter", "variablesReference": 0, "evaluateName": child(&path, name)})); }
                }
                for p in r["internalProperties"].as_array().into_iter().flatten() {
                    let name = p["name"].as_str().unwrap_or("");
                    if matches!(name, "[[Prototype]]" | "[[Entries]]" | "[[PromiseState]]" | "[[PromiseResult]]" | "[[PrimitiveValue]]" | "[[Target]]") && p["value"].is_object() && p["value"]["subtype"] != "null" { out.push(self.var(t, name.trim_matches(['[', ']']), &p["value"], "")); }
                }
            }
            Ref::Part(t, o, path, a, z) => {
                if z - a > 100 { self.parts(t, &o, &path, a, z, &mut out); return Ok(json!({"variables": out})); }
                let r = self.call(t, "Runtime.callFunctionOn", json!({"objectId": o, "functionDeclaration": "function(a,z){const r={__proto__:null};for(let i=a;i<z;i++)if(i in this)r[i]=this[i];return r}", "arguments": [{"value": a}, {"value": z}]}))?;
                for p in self.props(t, r["result"]["objectId"].as_str().unwrap_or(""), true)? { let name = p["name"].as_str().unwrap_or("").to_string(); out.push(self.var(t, &name, &p["value"], &child(&path, &name))); }
            }
        }
        Ok(json!({"variables": out}))
    }
    fn props(&mut self, t: i64, o: &str, preview: bool) -> Result<Vec<Value>, String> { Ok(self.call(t, "Runtime.getProperties", json!({"objectId": o, "ownProperties": true, "generatePreview": preview}))?["result"].as_array().cloned().unwrap_or_default()) }
    /// A long list, in at most a hundred pieces.
    fn parts(&mut self, t: i64, o: &str, path: &str, a: usize, z: usize, out: &mut Vec<Value>) {
        let mut step = 100;
        while (z - a).div_ceil(step) > 100 { step *= 100; }
        for i in (a..z).step_by(step) { let e = (i + step).min(z); let r = self.refer(Ref::Part(t, o.into(), path.into(), i, e)); out.push(json!({"name": format!("[{i}…{}]", e - 1), "value": "", "type": "", "variablesReference": r, "evaluateName": ""})); }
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

// ---- reaching it ----

fn to_path(url: &str) -> Option<PathBuf> {
    let p = if let Some(p) = url.strip_prefix("file://") { unescape(p.split(['?', '#']).next()?) } else if url.starts_with('/') { url.split('?').next()?.to_string() } else { return None };
    Some(tidy(Path::new(&p)))
}
/// Matches a file whether it goes by its path or as an address.
fn url_pattern(p: &Path) -> String {
    let p = p.display().to_string();
    let safe = |s: &str| s.chars().flat_map(|c| if c.is_ascii() && !c.is_ascii_alphanumeric() && c != '_' && c != '/' && c != '%' && c != '-' && c != ' ' { vec!['\\', c] } else { vec![c] }).collect::<String>();
    let coded: String = p.bytes().map(|b| if b.is_ascii_alphanumeric() || b"/-_.!~*'()@:&=+$,;".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect();
    format!("^(?:{}|file://{})(?:\\?.*)?$", safe(&p), safe(&coded))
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
