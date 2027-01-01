//! The helper process that runs extensions which have code: this same program, started again with a hidden argument.
//! QuickJS runs their JavaScript, and `assets/vscode.js` is the `vscode` they talk to. It speaks with the app in lines of
//! JSON. There are two of them. The usual one can read files, but not write any, start programs or use the network. Extensions that
//! someone allowed to do all that run in the other, which also has what Node has (`assets/node.js`). A program that such an
//! extension starts in Node's place is this one too, and runs a script.
use crate::{buffer::cpu, config, node};
use rquickjs::{CatchResultExt, CaughtError, Context, Ctx, Exception, Function, Object, Persistent, Runtime, Value, context::EvalOptions, function::IntoArgs, qjs};
use std::{cell::{Cell, RefCell}, io::Write, path::{Path, PathBuf}, rc::Rc, sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, sync_channel}, time::{Duration, Instant}};

pub const ARG: &str = "--extensions";
/// After the version: these extensions may do what programs may.
pub const OPEN: &str = "open";
/// Runs a script the way Node would.
pub const NODE: &str = "--node";
/// How the process ends when an extension took too much time or memory.
pub const ENDED: i32 = 3;
/// How it ends when the app that started it is another version.
pub const OTHER: i32 = 4;
const MODULE: &str = include_str!("../assets/vscode.js");
/// What the app and the helper must agree on. An update can put another program in place while the app runs.
pub fn version() -> String { format!("{}-{}", env!("CARGO_PKG_VERSION"), MODULE.len()) }
/// The largest text that extensions get to see.
pub const LARGEST: usize = 5 << 20;
const MEMORY: usize = 256 << 20;
/// A bundle of a large extension alone can take a hundred.
const MORE: usize = 768 << 20;
/// Processor time for one thing. Longer than this and it won't come to an end.
const ENOUGH: Duration = Duration::from_secs(10);

/// What comes in: a line from the app, or something that happened outside.
pub enum In { Line(String), Event(u32, &'static str, Val), End }
pub enum Val { None, Text(String), Bytes(Vec<u8>) }
impl<'js> rquickjs::IntoJs<'js> for Val {
    fn into_js(self, cx: &Ctx<'js>) -> rquickjs::Result<Value<'js>> { match self { Val::None => Ok(Value::new_null(cx.clone())), Val::Text(s) => rquickjs::IntoJs::into_js(s, cx), Val::Bytes(b) => Ok(rquickjs::TypedArray::<u8>::new(cx.clone(), b)?.into_value()) } }
}
/// What a helper is for.
pub enum Kind<'a> { Closed, Open(SyncSender<In>), Script(SyncSender<In>, &'a [String]) }
/// The number of the open line to the program that started this one with `fork`.
pub fn line() -> Option<i32> { std::env::var("NODE_CHANNEL_FD").ok()?.parse().ok() }

type Kept = Persistent<Value<'static>>;
pub struct Host {
    module: Persistent<Object<'static>>,
    lost: Rc<RefCell<Vec<(Kept, Kept)>>>,
    ended: Rc<Cell<bool>>, over: Rc<Cell<bool>>, until: Rc<Cell<Duration>>, enough: Duration, most: usize,
    things: node::Things, cx: Context, rt: Runtime,
}

impl Host {
    pub fn new(enough: Duration, kind: Kind, out: impl Fn(String) + 'static) -> rquickjs::Result<Host> {
        let (rt, lost) = (Runtime::new()?, Rc::new(RefCell::new(Vec::<(Kept, Kept)>::new())));
        let (ended, over, until) = (Rc::new(Cell::new(false)), Rc::new(Cell::new(false)), Rc::new(Cell::new(Duration::MAX)));
        let (free, most) = (!matches!(kind, Kind::Closed), if matches!(kind, Kind::Closed) { MEMORY } else { MORE });
        rt.set_memory_limit(most);
        // Compilers and the like call themselves deeply. Threads of tests have less room than the main one.
        if free { rt.set_max_stack_size(if cfg!(test) { 1 << 20 } else { 6 << 20 }); }
        rt.set_interrupt_handler(Some(Box::new({ let (over, until) = (over.clone(), until.clone()); move || { let o = cpu() > until.get(); if o { over.set(true); } o } })));
        // A promise that fails is lost if nobody has looked after it by the time all is quiet.
        rt.set_host_promise_rejection_tracker(Some(Box::new({ let lost = lost.clone(); move |cx, promise, why, handled| {
            let mut l = lost.borrow_mut();
            if handled { l.retain(|(p, _)| p.clone().restore(&cx).is_ok_and(|p| p != promise)); } else { l.push((Persistent::save(&cx, promise), Persistent::save(&cx, why))); }
        } })));
        if free { rt.set_loader(Import, Import); }
        let cx = Context::full(&rt)?;
        let things = node::Things::default();
        let module = cx.with(|cx| {
            let host = Object::new(cx.clone())?;
            let may: Rc<RefCell<Vec<PathBuf>>> = Default::default();
            if free { may.borrow_mut().push("/".into()); }
            host.set("script", matches!(kind, Kind::Script(..)))?;
            match kind { Kind::Closed => {} Kind::Open(tx) => node::set(&cx, &host, tx, None, things.clone())?, Kind::Script(tx, argv) => node::set(&cx, &host, tx, Some(argv), things.clone())? }
            let born = Instant::now();
            host.set("send", Function::new(cx.clone(), out)?)?;
            host.set("now", Function::new(cx.clone(), move || born.elapsed().as_secs_f64() * 1000.)?)?;
            host.set("end", Function::new(cx.clone(), { let e = ended.clone(); move || e.set(true) })?)?;
            host.set("full", Function::new(cx.clone(), move |cx| full(cx, most))?)?;
            host.set("allow", Function::new(cx.clone(), { let may = may.clone(); move |p: Vec<String>| if !free { *may.borrow_mut() = p.iter().filter_map(|p| std::fs::canonicalize(p).ok()).collect() } })?)?;
            host.set("kind", Function::new(cx.clone(), { let may = may.clone(); move |p: String| real(&may.borrow(), &p).map(|p| if p.is_dir() { "folder" } else { "file" }) })?)?;
            host.set("read", Function::new(cx.clone(), { let may = may.clone(); move |cx: Ctx<'_>, p: String| read(&may.borrow(), &p).map_err(|e| Exception::throw_message(&cx, &format!("{p}: {e}"))) })?)?;
            // The code itself may be larger than any text that is worked on.
            host.set("source", Function::new(cx.clone(), { let may = may.clone(); move |cx: Ctx<'_>, p: String| code(&may.borrow(), &p, free).map_err(|e| Exception::throw_message(&cx, &format!("{p}: {e}"))) })?)?;
            host.set("find", Function::new(cx.clone(), move |cx: Ctx<'_>, roots: Vec<String>, want: String, not: Vec<String>, most: f64| {
                let may = may.borrow();
                let roots: Vec<PathBuf> = roots.iter().filter_map(|r| real(&may, r).map(|_| r.into())).collect();
                find(&roots, &want, &not, most as usize).map_err(|e| Exception::throw_message(&cx, &e.to_string()))
            })?)?;
            // Which of many files a pattern is for.
            host.set("sift", Function::new(cx.clone(), |g: String, v: Vec<String>| { let g = globset::GlobBuilder::new(&g).literal_separator(true).build().ok().map(|g| g.compile_matcher()); v.into_iter().map(|p| g.as_ref().is_some_and(|g| g.is_match(p))).collect::<Vec<bool>>() })?)?;
            host.set("fits", Function::new(cx.clone(), |g: String, p: String| globset::GlobBuilder::new(&g).literal_separator(true).build().is_ok_and(|g| g.compile_matcher().is_match(p)))?)?;
            host.set("compile", Function::new(cx.clone(), compile)?)?;
            if free { host.set("module", Function::new(cx.clone(), module)?)?; }
            let mut o = EvalOptions::default();
            o.filename = Some("vscode.js".into());
            let made = cx.eval_with_options::<Function, _>(MODULE, o).and_then(|f| f.call::<_, Object>((host,)));
            match made.catch(&cx) { Ok(m) => Ok(Persistent::save(&cx, m)), Err(e) => { eprintln!("{e}"); Err(rquickjs::Error::Exception) } }
        })?;
        Ok(Host { module, lost, ended, over, until, enough, most, things, cx, rt })
    }
    /// Runs one of the module's functions, and then the promises that follow from it.
    fn step<A: for<'a> IntoArgs<'a>>(&self, name: &str, args: A) -> f64 {
        self.until.set(cpu() + self.enough);
        self.cx.with(|cx| {
            let Ok(m) = self.module.clone().restore(&cx) else { return -1. };
            let mut wait = -1.;
            // Something that is stopped by the clock can't catch that itself, so it comes out here.
            let mut bad: Option<Value> = None;
            match m.get::<_, Function>(name).and_then(|f| f.call::<_, Value>(args)).catch(&cx) {
                Ok(v) => wait = v.as_number().unwrap_or(-1.),
                Err(CaughtError::Exception(e)) => bad = Some(e.into_value()),
                Err(CaughtError::Value(v)) => bad = Some(v),
                Err(CaughtError::Error(e)) => eprintln!("{name}: {e}"),
            }
            while bad.is_none() && let Err(e) = cx.drain_jobs() { bad = e.into_value(&cx).ok(); }
            if self.over.take() { self.until.set(Duration::MAX); told(&m, "stopped", bad.unwrap_or(Value::new_undefined(cx.clone())), self.most); return -1.; }
            if let Some(e) = bad { told(&m, "lost", e, self.most); }
            for (_, e) in self.lost.take() { if let Ok(e) = e.restore(&cx) { told(&m, "lost", e, self.most); } }
            wait
        })
    }
    pub fn tell(&self, line: &str) { self.step("tell", (line,)); }
    pub fn turn(&self) { self.step("turn", ()); }
    pub fn event(&self, n: u32, kind: &str, v: Val) { self.step("event", (n, kind, v)); }
    /// Sends what piled up. Gives the time until something is due.
    #[cfg(test)]
    pub fn rest(&self) -> Option<Duration> { self.next().flatten() }
    /// The same, or nothing at all if a script is at its end.
    fn next(&self) -> Option<Option<Duration>> { let ms = self.step("rest", ()); (ms != -2.).then(|| (ms >= 0.).then(|| Duration::from_secs_f64((ms / 1000.).min(1e9)))) }
    pub fn stop(&self) { self.step("stop", ()); self.things.end(); }
    pub fn ended(&self) -> bool { self.ended.get() }
}

fn told<'js>(m: &Object<'js>, name: &str, e: Value<'js>, most: usize) {
    let tell = || m.get::<_, Function>(name).and_then(|f| f.call::<_, ()>((e.clone(),))).catch(m.ctx());
    // With no memory left there is none for this call either, so it gets some.
    let r = tell().or_else(|no| if full(m.ctx().clone(), most) { tell() } else { Err(no) });
    if let Err(e) = r { eprintln!("{name}: {e}"); }
}
/// A module of the new kind, for `require`. A small one imports it, so that it's the same one that `import` gives.
fn module<'js>(cx: Ctx<'js>, file: String) -> rquickjs::Result<Value<'js>> {
    let (m, done) = rquickjs::Module::declare(cx.clone(), format!("kalpa:{file}"), format!("import * as all from {}; export {{ all }};", serde_json::Value::from(file.as_str())))?.eval()?;
    if done.state() == rquickjs::promise::PromiseState::Pending { return Err(Exception::throw_message(&cx, &format!("{file} waits for something before it is ready, so require() can't load it"))); }
    if let Some(r) = done.result::<Value>() { r?; }
    m.get("all")
}
/// What `import` finds, which `vscode.js` works out.
struct Import;
impl Import {
    fn ask<'js, A: IntoArgs<'js>>(cx: &Ctx<'js>, what: &str, args: A) -> rquickjs::Result<String> { cx.globals().get::<_, Object>("__import")?.get::<_, Function>(what)?.call(args) }
}
impl rquickjs::loader::Resolver for Import {
    fn resolve<'js>(&mut self, cx: &Ctx<'js>, base: &str, name: &str, _: Option<rquickjs::loader::ImportAttributes<'js>>) -> rquickjs::Result<String> { Self::ask(cx, "resolve", (base, name)) }
}
impl rquickjs::loader::Loader for Import {
    fn load<'js>(&mut self, cx: &Ctx<'js>, name: &str, _: Option<rquickjs::loader::ImportAttributes<'js>>) -> rquickjs::Result<rquickjs::Module<'js, rquickjs::module::Declared>> {
        let m = rquickjs::Module::declare(cx.clone(), name, Self::ask(cx, "code", (name,))?)?;
        if name.starts_with('/') { m.meta()?.set("url", crate::lsp::uri(Path::new(name.split('?').next().unwrap_or(name))))?; }
        Ok(m)
    }
}
/// The way Node runs a file, inside a function. The outer one brings what belongs to the extension alone.
fn compile<'js>(cx: Ctx<'js>, file: String, code: String) -> rquickjs::Result<Value<'js>> {
    let mut o = EvalOptions::default();
    (o.strict, o.filename) = (false, Some(file));
    cx.eval_with_options(format!("(function (console, setTimeout, setInterval, setImmediate) {{ return function (exports, require, module, __filename, __dirname) {{ {code}\n}}}})"), o)
}
/// Whether the memory has run out. If so, there is room again for the last words.
fn full(cx: Ctx<'_>, most: usize) -> bool {
    let mut u = std::mem::MaybeUninit::uninit();
    // Safety: the context, and so its runtime, is in use here, and the call fills in all of `u`.
    unsafe {
        let rt = qjs::JS_GetRuntime(cx.as_raw().as_ptr());
        qjs::JS_ComputeMemoryUsage(rt, u.as_mut_ptr());
        let full = u.assume_init().malloc_size as usize > most / 4 * 3;
        if full { qjs::JS_SetMemoryLimit(rt, 0); }
        full
    }
}
/// The file or folder itself, if it is in one of the folders that extensions may look into.
fn real(may: &[PathBuf], p: &str) -> Option<PathBuf> { std::fs::canonicalize(p).ok().filter(|p| may.iter().any(|m| p.starts_with(m))) }
fn read(may: &[PathBuf], p: &str) -> Result<String, String> {
    let f = real(may, p).ok_or("There is no such file in the open folders")?;
    if f.metadata().map_err(|e| e.to_string())?.len() as usize > LARGEST { return Err("The file is too big for extensions".into()); }
    let b = std::fs::read(f).map_err(|e| e.to_string())?;
    if b[..b.len().min(8000)].contains(&0) { return Err("The file isn't text".into()); }
    Ok(match String::from_utf8(b) { Ok(s) => s, Err(e) => String::from_utf8_lossy(e.as_bytes()).into_owned() })
}
fn code(may: &[PathBuf], p: &str, free: bool) -> Result<String, String> {
    if !free { return read(may, p); }
    let s = std::fs::read(p).map_err(|e| e.to_string())?;
    if p.ends_with(".node") { return Err("It is compiled for Node, which isn't here".into()); }
    Ok(match String::from_utf8(s) { Ok(s) => s, Err(e) => String::from_utf8_lossy(e.as_bytes()).into_owned() })
}
/// The files that match, in order. The patterns are those of VS Code, and count from each folder.
fn find(roots: &[PathBuf], want: &str, not: &[String], most: usize) -> Result<Vec<String>, globset::Error> {
    let set = |all: &[&str]| { let mut b = globset::GlobSetBuilder::new(); for g in all { b.add(globset::GlobBuilder::new(g).literal_separator(true).build()?); } b.build() };
    let (want, not) = (set(&[want])?, set(&not.iter().map(String::as_str).collect::<Vec<_>>())?);
    const MOST: usize = 200_000;
    let (mut v, mut seen) = (vec![], 0);
    for r in roots {
        let (root, not) = (r.clone(), not.clone());
        // Nothing in a folder is wanted if it would leave out a file of any name there.
        let walk = ignore::WalkBuilder::new(r).standard_filters(false).sort_by_file_path(|a, b| a.cmp(b)).filter_entry(move |e| {
            let p = e.path().strip_prefix(&root).unwrap_or(Path::new(""));
            p.as_os_str().is_empty() || !not.is_match(p) && !(e.file_type().is_some_and(|t| t.is_dir()) && not.is_match(p.join("\u{1}")))
        }).build();
        for e in walk.flatten().filter(|e| e.file_type().is_some_and(|t| t.is_file())) {
            seen += 1;
            if seen > MOST { eprintln!("The folders have more than {MOST} files. Only these were looked at."); }
            if v.len() >= most || seen > MOST { return Ok(v); }
            if want.is_match(e.path().strip_prefix(r).unwrap_or(e.path())) { v.push(e.path().to_string_lossy().into_owned()); }
        }
    }
    Ok(v)
}

/// From here on the process may only read files. What the system lets it do can't be widened again.
#[cfg(target_os = "macos")]
fn shut() -> Result<(), String> {
    use std::ffi::{CStr, c_char, c_int};
    unsafe extern "C" { fn sandbox_init(profile: *const c_char, flags: u64, error: *mut *mut c_char) -> c_int; fn sandbox_free_error(error: *mut c_char); }
    let mut e = std::ptr::null_mut();
    // Safety: the profile is a C string, and `e` is only read if it was set.
    unsafe {
        if sandbox_init(c"(version 1)(deny default)(allow file-read*)(allow sysctl-read)(allow signal (target self))".as_ptr(), 0, &mut e) == 0 { return Ok(()); }
        let s = if e.is_null() { "no reason given".into() } else { CStr::from_ptr(e).to_string_lossy().into_owned() };
        if !e.is_null() { sandbox_free_error(e); }
        Err(s)
    }
}
#[cfg(not(target_os = "macos"))]
fn shut() -> Result<(), String> { Ok(()) }

pub fn run() -> ! {
    if std::env::args().nth(2) != Some(version()) { std::process::exit(OTHER); }
    let free = std::env::args().nth(3).as_deref() == Some(OPEN);
    if !free && let Err(e) = shut() { eprintln!("The helper couldn't be closed off, so no extension runs: {e}"); std::process::exit(1); }
    // There is room for some hundreds. Whoever sends more than that waits.
    let (tx, rx) = sync_channel::<In>(256);
    let kind = if free { Kind::Open(tx.clone()) } else { Kind::Closed };
    std::thread::spawn(move || { for l in std::io::stdin().lines() { let Ok(l) = l else { break }; if tx.send(In::Line(l)).is_err() { return; } } let _ = tx.send(In::End); });
    let out = Rc::new(RefCell::new(std::io::BufWriter::new(std::io::stdout())));
    let host = Host::new(ENOUGH, kind, { let out = out.clone(); move |l| { let _ = writeln!(out.borrow_mut(), "{l}"); } });
    let host = host.unwrap_or_else(|e| { eprintln!("{e}"); std::process::exit(1) });
    turns(&host, rx, true, || out.borrow_mut().flush().is_ok());
    // The app is done with it.
    host.stop();
    std::process::exit(if host.ended() { ENDED } else { 0 })
}
/// Runs the script that comes after the version, until nothing goes on any more.
pub fn script() -> ! {
    if std::env::args().nth(2) != Some(version()) { std::process::exit(OTHER); }
    let argv: Vec<String> = std::env::args_os().skip(3).map(|a| a.to_string_lossy().into_owned()).collect();
    let (tx, rx) = sync_channel::<In>(256);
    // A language server can have a lot to do at its start.
    let host = Host::new(ENOUGH * 12, Kind::Script(tx.clone(), &argv), |l| eprintln!("{l}")).unwrap_or_else(|e| { eprintln!("{e}"); std::process::exit(1) });
    host.step("script", (argv.clone(),));
    turns(&host, rx, false, || true);
    host.step("leave", ());
    std::process::exit(if host.ended() { ENDED } else { 0 })
}
/// Does one thing after another, until the app is gone or a script has nothing left to do.
fn turns(host: &Host, rx: Receiver<In>, helper: bool, flush: impl Fn() -> bool) {
    let (mut due, mut tidy) = (None::<Instant>, false);
    if !helper { match host.next() { Some(d) => due = d.map(|d| Instant::now() + d), None => return } }
    loop {
        // After a moment of quiet the memory goes back to the system, and then nothing happens until there is something to do.
        let calm = (!tidy).then(|| Instant::now() + Duration::from_secs(2));
        let got = match due.into_iter().chain(calm).min() { Some(t) => rx.recv_timeout(t.saturating_duration_since(Instant::now())), None => rx.recv().map_err(|_| RecvTimeoutError::Disconnected) };
        match got {
            Ok(In::Line(l)) => host.tell(&l),
            Ok(In::Event(n, kind, v)) => host.event(n, kind, v),
            Ok(In::End) => break,
            Err(RecvTimeoutError::Disconnected) => break,
            Err(RecvTimeoutError::Timeout) if due.is_some_and(|d| d <= Instant::now()) => host.turn(),
            Err(RecvTimeoutError::Timeout) => { host.rt.run_gc(); config::release_memory(); tidy = true; continue; }
        }
        tidy = false;
        let next = host.next();
        if !flush() || host.ended() { break; }
        let Some(d) = next else { break };
        due = d.map(|d| Instant::now() + d);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value as Json, json};

    struct Lab { host: Host, out: Rc<RefCell<Vec<Json>>>, dir: PathBuf }
    impl Drop for Lab { fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.dir); } }
    impl Lab {
        /// A project with an extension for each of the sources, `a`, `b` and so on.
        fn new(name: &str, code: &[&str], files: &[(&str, &str)]) -> Lab {
            let dir = std::fs::canonicalize(std::env::temp_dir()).unwrap().join(format!("kalpa-code-host-{name}-{}", std::process::id()));
            let put = |p: PathBuf, s: &str| { std::fs::create_dir_all(p.parent().unwrap()).unwrap(); std::fs::write(p, s).unwrap() };
            for (f, s) in files { put(dir.join(f), s); }
            let ids: Vec<char> = ('a'..).take(code.len()).collect();
            for (i, s) in ids.iter().zip(code) { put(dir.join(format!("ext/{i}/out/main.js")), s); }
            let out: Rc<RefCell<Vec<Json>>> = Default::default();
            let host = Host::new(Duration::from_millis(300), Kind::Closed, { let o = out.clone(); move |l| o.borrow_mut().push(serde_json::from_str(&l).unwrap()) }).unwrap();
            let l = Lab { host, out, dir };
            l.tell(json!({"t":"start","dark":true,"langs":{".ts":"typescript"},"folders":[l.dir.join("p")],
                "defaults":{"files.exclude":{"**/.git":true},"test.words":["a","b"],"test.look":{"color":"red","width":1},"editor.tabSize":4},"settings":{"test.look":{"color":"blue"},"[rust]":{"editor.tabSize":2}},
                "extensions":ids.iter().map(|i| json!({"id":i,"dir":l.dir.join(format!("ext/{i}")),"manifest":{"main":"./out/main"}})).collect::<Vec<_>>()}));
            l
        }
        fn tell(&self, m: Json) -> Vec<Json> { self.host.tell(&m.to_string()); self.quiet() }
        /// Everything that comes until nothing is due.
        fn quiet(&self) -> Vec<Json> {
            let end = Instant::now() + Duration::from_secs(5);
            while !self.host.ended() && let Some(d) = self.host.rest() { assert!(Instant::now() < end, "{:?}", self.out.borrow().iter().rev().take(3).collect::<Vec<_>>()); std::thread::sleep(d); self.host.turn(); }
            self.out.take()
        }
        fn open(&self, name: &str, lang: &str, text: &str) -> Vec<Json> {
            let uri = crate::lsp::uri(&self.dir.join("p").join(name));
            self.host.tell(&json!({"t":"open","uri":uri,"lang":lang,"version":1,"text":text,"dirty":false}).to_string());
            self.tell(json!({"t":"editors","all":[{"id":7,"uri":uri,"tab":4,"spaces":true,"column":1}],"on":7}))
        }
    }
    fn of<'a>(all: &'a [Json], kind: &str) -> Vec<&'a Json> { all.iter().filter(|m| m["t"] == kind).collect() }
    fn said(all: &[Json]) -> String { of(all, "out").iter().filter_map(|m| m["text"].as_str()).collect() }

    /// Runs a script in Node's place. What it hands to `done` comes back.
    fn node(name: &str, code: &str) -> Json {
        let dir = std::fs::canonicalize(std::env::temp_dir()).unwrap().join(format!("kalpa-code-node-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("main.js");
        std::fs::write(&file, format!("const done = v => require('fs').writeFileSync(__dirname + '/done.json', JSON.stringify(v));\n{code}")).unwrap();
        let argv = [file.to_string_lossy().into_owned()];
        let (tx, rx) = sync_channel::<In>(256);
        let host = Host::new(Duration::from_secs(5), Kind::Script(tx, &argv), |l| eprintln!("{l}")).unwrap();
        host.step("script", (argv.to_vec(),));
        turns(&host, rx, false, || true);
        let done = std::fs::read_to_string(dir.join("done.json"));
        let _ = std::fs::remove_dir_all(&dir);
        serde_json::from_str(&done.expect("the script never called done")).unwrap()
    }

    #[test]
    fn files_and_programs_work_as_in_node() {
        let v = node("files", r##"
            const fs = require('node:fs'), cp = require('child_process'), path = require('path'), d = path.join(__dirname, 'sub/deep');
            fs.mkdirSync(d, { recursive: true }); fs.writeFileSync(d + '/a.txt', 'h\u00e9llo');
            const out = { read: fs.readFileSync(d + '/a.txt', 'utf8'), size: fs.statSync(d + '/a.txt').size, names: fs.readdirSync(path.dirname(d)) };
            try { fs.readFileSync(d + '/none'); } catch (e) { out.none = [e.code, e.syscall]; }
            out.sync = cp.execFileSync('/bin/cat', { input: 'through' }).toString();
            const p = cp.spawn('/bin/sh', ['-c', 'read l; echo "got $l"; echo bad >&2; exit 3']); let o = '', e = '';
            p.stdout.on('data', b => o += b); p.stderr.on('data', b => e += b); p.stdin.end('line\n');
            p.on('close', async code => {
                out.spawn = [o, e, code];
                out.missing = await new Promise(r => cp.spawn('/no/such/program').on('error', e => r(e.code)));
                await fs.promises.rm(path.join(__dirname, 'sub'), { recursive: true }); out.left = fs.existsSync(d);
                done(out);
            });
        "##);
        assert_eq!(v, json!({"read":"héllo","size":6,"names":["deep"],"none":["ENOENT","open"],"sync":"through","spawn":["got line\n","bad\n",3],"missing":"ENOENT","left":false}));
    }
    #[test]
    fn sockets_streams_and_hashes_work_as_in_node() {
        let v = node("net", r##"
            const net = require('net'), zlib = require('zlib'), crypto = require('crypto'), { Transform, pipeline, Readable } = require('stream');
            const out = { sha: crypto.createHash('sha256').update('abc').digest('hex').slice(0, 16), zip: zlib.gunzipSync(zlib.gzipSync('squeeze')).toString(), b64: Buffer.from('h\u00e9').toString('base64') };
            const up = new Transform({ transform(b, _, next) { next(null, b.toString().toUpperCase()); } }), got = [];
            up.on('data', b => got.push(b.toString()));
            pipeline(Readable.from(['one', 'two']), up, () => {
                out.up = got.join('');
                const s = net.createServer(c => c.on('data', b => c.end('echo ' + b))).listen(0, '127.0.0.1', () => {
                    let r = ''; const c = net.connect(s.address().port, '127.0.0.1', () => c.write('hi'));
                    c.on('data', b => r += b).on('close', () => { out.echo = r; s.close(() => done(out)); });
                });
            });
        "##);
        assert_eq!(v, json!({"sha":"ba7816bf8f01cfea","zip":"squeeze","b64":"aMOp","up":"ONETWO","echo":"echo hi"}));
    }
    #[test]
    fn a_closed_helper_has_no_way_out() {
        let l = Lab::new("shut", &[r##"
            const out = require('vscode').window.createOutputChannel('x');
            exports.activate = () => {
                for (const m of ['child_process', 'net', 'http', 'https', 'worker_threads']) try { require(m); out.appendLine(m + ' is there'); } catch (e) { out.appendLine(m + ' no'); }
                try { require('fs').writeFileSync(__dirname + '/w', 'x'); out.appendLine('wrote'); } catch (e) { out.appendLine('write no'); }
            };
        "##], &[]);
        let all = l.tell(json!({"t":"wake","id":"a"}));
        assert_eq!(said(&all), "child_process no\nnet no\nhttp no\nhttps no\nworker_threads no\nwrite no\n", "{all:?}");
        assert!(!l.dir.join("ext/a/out/w").exists());
    }

    #[test]
    fn an_extension_sees_the_editor() {
        let l = Lab::new("sees", &[r##"
            const vscode = require('vscode'), { twice } = require('./util'), data = require('../data.json'), os = require('node:os');
            const { window, workspace, commands } = vscode;
            exports.activate = context => {
                const type = window.createTextEditorDecorationType({ backgroundColor: 'rgba(1,2,3,0.5)' }), out = window.createOutputChannel('Finds'), item = window.createStatusBarItem(vscode.StatusBarAlignment.Right, 5);
                item.text = '$(zap) ' + twice(data.n) + os.platform(); item.command = 'test.go'; item.show();
                const mark = () => {
                    const e = window.activeTextEditor; if (!e) return;
                    const text = e.document.getText(), all = []; let m; const re = /TODO/g;
                    while (m = re.exec(text)) all.push({ range: new vscode.Range(e.document.positionAt(m.index), e.document.positionAt(m.index + 4)) });
                    e.setDecorations(type, all);
                };
                let wait;
                window.onDidChangeActiveTextEditor(mark, null, context.subscriptions);
                workspace.onDidChangeTextDocument(e => { const c = e.contentChanges[0]; out.appendLine(`${c.range.start.line}:${c.range.start.character}-${c.range.end.line}:${c.range.end.character} ${JSON.stringify(c.text)} ${e.document.lineAt(1).text} ${e.document.version}`); clearTimeout(wait); wait = setTimeout(mark, 30); }, null, context.subscriptions);
                workspace.onDidChangeConfiguration(e => out.appendLine(`changed ${e.affectsConfiguration('test')} ${e.affectsConfiguration('test.look.color')} ${e.affectsConfiguration('editor')} ${workspace.getConfiguration('test').look.color}`));
                context.subscriptions.push(commands.registerCommand('test.go', async (...args) => {
                    const c = workspace.getConfiguration('test'); c.words.push('c');
                    out.appendLine(JSON.stringify([args, c.words, c.get('words'), c.look, c.get('none', 1), c.has('look.width'), workspace.getConfiguration('editor', { languageId: 'rust' }).get('tabSize'), workspace.getConfiguration().get('editor.tabSize')]));
                    const files = await workspace.findFiles('{**/*.ts,**/*.js}', '{**/node_modules/**,**/dist/*}', 10);
                    for (const f of files) { const d = await workspace.openTextDocument(f); out.appendLine(`${vscode.Uri.parse(f.toString()).fsPath.slice(workspace.rootPath.length)} ${d.languageId} ${d.lineCount} ${d.lineAt(d.lineCount - 1).text}`); }
                    const said = await window.showWarningMessage('Sure?', { modal: true, detail: 'It takes a while' }, { title: 'Yes' }, 'No');
                    out.append(`said ${said.title}, `); out.append('picked ' + await window.showQuickPick(Promise.resolve(['one', 'two']), { placeHolder: 'Which?' }));
                    await c.update('look', { color: 'green' }, true); out.show();
                    await commands.executeCommand('not.here');
                }));
            };
            exports.deactivate = () => console.log('bye', 1, { a: 1 });
        "##], &[("ext/a/out/util.js", "exports.twice = n => 2 * n;"), ("ext/a/data.json", r#"{"n": 21}"#), ("p/src/a b#.ts", "let x\r\nend"), ("p/x.js", ""), ("p/node_modules/m/i.js", "no"), ("p/dist/deep/no.js", "no"), ("p/.git/no.js", "no"), ("p/no.txt", "no")]);
        let m = l.open("src/a b#.ts", "typescript", "// é 🌍 TODO\n  TODO");
        assert!(of(&m, "marks").is_empty() && of(&m, "want").is_empty(), "nothing runs before it is woken: {m:?}");
        let m = l.tell(json!({"t":"wake","id":"a"}));
        assert_eq!((of(&m, "up").len(), &of(&m, "status")[0]["text"], &of(&m, "style")[0]["css"]["backgroundColor"]), (1, &json!("$(zap) 42darwin"), &json!("rgba(1,2,3,0.5)")));
        assert_eq!((&of(&m, "status")[0]["left"], &of(&m, "status")[0]["command"], &of(&m, "want")[0]["texts"], &of(&m, "want")[0]["selections"]), (&json!(false), &json!("test.go"), &json!(true), &json!(false)));
        // The emoji counts as two, as it does in VS Code. Two edits in a row lead to one new set of marks.
        let uri = crate::lsp::uri(&l.dir.join("p/src/a b#.ts"));
        l.host.tell(&json!({"t":"edit","uri":uri,"lang":"typescript","version":2,"dirty":true,"at":0,"del":3,"text":""}).to_string());
        let m = l.tell(json!({"t":"edit","uri":uri,"lang":"typescript","version":3,"dirty":true,"at":12,"del":0,"text":"\nTODO "}));
        let (style, marks) = (&of(&m, "style"), of(&m, "marks"));
        assert!(style.is_empty());
        assert_eq!((marks.len(), &marks[0]["at"], &marks[0]["version"], &marks[0]["editor"]), (1, &json!([5, 4, 8, 4, 5, 4]), &json!(3), &json!(7)));
        assert_eq!(said(&m), "0:0-0:3 \"\"   TODO 2\n1:2-1:2 \"\\nTODO \"    3\n");
        // A command, with questions in between.
        let m = l.tell(json!({"t":"run","n":1,"ext":"a","id":"test.go","args":[{"x":1}]}));
        assert_eq!(said(&m), "[[{\"x\":1}],[\"a\",\"b\",\"c\"],[\"a\",\"b\"],{\"color\":\"blue\",\"width\":1},1,true,2,4]\n/src/a b#.ts typescript 3 TODO TODO\n/x.js plaintext 1 \n");
        let q = of(&m, "ask")[0];
        assert_eq!((&q["what"], &q["kind"], &q["text"], &q["items"], &q["id"]), (&json!("say"), &json!("warning"), &json!("Sure?\nIt takes a while"), &json!(["Yes", "No"]), &json!("a")));
        let m = l.tell(json!({"t":"answer","n":q["n"],"value":0}));
        let q = of(&m, "ask")[0];
        assert_eq!((&q["what"], &q["hint"], &q["items"][1]["label"]), (&json!("pick"), &json!("Which?"), &json!("two")));
        let m = l.tell(json!({"t":"answer","n":q["n"],"value":1}));
        let q = of(&m, "ask")[0];
        assert_eq!((&q["what"], &q["key"], &q["value"]), (&json!("set"), &json!("test.look"), &json!({"color":"green"})));
        let m = l.tell(json!({"t":"settings","settings":{"test.look":{"color":"green"},"[rust]":{"editor.tabSize":2}}}));
        assert_eq!(said(&m), "changed true true false green\n");
        let m = l.tell(json!({"t":"answer","n":q["n"]}));
        assert_eq!((of(&m, "out").iter().map(|o| o["op"].as_str().unwrap()).collect::<Vec<_>>(), &of(&m, "ask")[0]["what"]), (vec!["show"], &json!("run")));
        let m = l.tell(json!({"t":"answer","n":of(&m, "ask")[0]["n"],"error":"There is no such command"}));
        assert_eq!((&of(&m, "done")[0]["n"], &of(&m, "done")[0]["error"]), (&json!(1), &json!("There is no such command")));
        l.host.stop();
        assert_eq!(l.quiet()[0]["text"], "bye 1 {\"a\":1}");
    }
    #[test]
    fn a_tree_is_sent_as_it_is_seen() {
        let l = Lab::new("tree", &[r##"
            const v = require('vscode'), e = new v.EventEmitter(), kids = { a: ['b', 'c'], b: ['d'] }, up = { b: 'a', c: 'a', d: 'b' }, log = v.window.createOutputChannel('log');
            let calls = 0, all = v.TreeItemCollapsibleState.Collapsed;
            exports.activate = c => {
                const t = v.window.createTreeView('t', { treeDataProvider: { onDidChangeTreeData: e.event, getParent: x => up[x], getChildren: async x => { calls++; return x ? kids[x] : ['a', 'z', 'z']; },
                    getTreeItem: x => Object.assign(new v.TreeItem(x, kids[x] ? all : 0), { contextValue: 'k' + x, description: 'about ' + x, iconPath: x === 'z' ? new v.ThemeIcon('check', new v.ThemeColor('charts.red')) : 'no-icon', command: x === 'd' ? { command: 'go', arguments: [x, new v.Position(1, 2)] } : undefined }) } });
                t.onDidExpandElement(x => log.append('+' + x.element)); t.onDidCollapseElement(x => log.append('-' + x.element)); t.onDidChangeVisibility(x => log.append(x.visible ? 'seen ' : 'away '));
                v.commands.registerCommand('go', (x, p) => log.append(`go ${x} ${p instanceof v.Position}`)); v.commands.registerCommand('on', x => log.append('on ' + x));
                v.commands.registerCommand('all', () => { all = 2; for (let i = 0; i < 9; i++) e.fire(); });
                v.commands.registerCommand('find', () => t.reveal('d', { focus: true })); v.commands.registerCommand('lost', () => { for (const k in up) delete up[k]; return t.reveal('d'); });
                v.commands.registerCommand('ask', async () => { log.append(JSON.stringify([await v.window.showInputBox({ prompt: 'Name', value: 'x', validateInput: t => t === 'bad' ? 'Not that' : null }), await v.window.showQuickPick(['p', 'q', 'r'], { canPickMany: true })])); });
                v.workspace.registerTextDocumentContentProvider('mine', { provideTextDocumentContent: u => 'made ' + u.path });
                v.commands.registerCommand('show', async () => { await v.window.showTextDocument(await v.workspace.openTextDocument(v.Uri.parse('mine:/a/x.ts'))); });
                v.commands.executeCommand('setContext', 'n', 3); t.title = 'T'; t.badge = { value: 4, tooltip: 'four' };
                log.append(`${c.globalState.get('was')} ${c.workspaceState.get('was')} `); c.workspaceState.update('now', [1]);
            };
        "##], &[]);
        let m = l.tell(json!({"t":"wake","id":"a"}));
        assert!(of(&m, "tree").is_empty() && of(&m, "grown").len() == 1 && of(&m, "failed").is_empty(), "{m:?}");
        assert_eq!((&of(&m, "context")[0]["value"], of(&m, "view").last().map(|v| (&v["title"], &v["badge"]["value"])), of(&m, "keep")[0]), (&json!(3), Some((&json!("T"), &json!(4))), &json!({"t":"keep","id":"a","where":"here","key":"now","value":[1]})));
        let rows = |m: &[Json]| of(m, "tree").last().map(|t| t["rows"].as_array().unwrap().iter().map(|r| format!("{}{}{}", " ".repeat(r["depth"].as_u64().unwrap() as usize), r["label"].as_str().unwrap(), ["", ">", "v"][r["fold"].as_u64().unwrap() as usize])).collect::<Vec<_>>().join("|")).unwrap_or_default();
        let m = l.tell(json!({"t":"seen","view":"t","on":true}));
        assert_eq!(rows(&m), "a>|z|z");
        let r = &of(&m, "tree")[0]["rows"];
        assert!(r[1]["key"] != r[2]["key"] && r[0].get("icon").is_none(), "{r}");
        assert_eq!((&r[1]["icon"], &r[0]["ctx"], &r[0]["desc"], &r[0]["act"]), (&json!({"id":"check","color":"charts.red"}), &json!("ka"), &json!("about a"), &json!(false)));
        let a = r[0]["key"].clone();
        let m = l.tell(json!({"t":"fold","view":"t","key":a,"on":true}));
        assert_eq!((rows(&m), said(&m)), ("av| b>| c|z|z".into(), "+a".into()));
        // It opens the way to what is looked for.
        let m = l.tell(json!({"t":"run","n":0,"ext":"a","id":"find","args":[]}));
        let t = of(&m, "tree")[0];
        assert_eq!((rows(&m), &t["pick"], &t["focus"]), ("av| bv|  d| c|z|z".into(), &t["rows"][2]["key"], &json!(true)));
        let d = t["rows"][2]["key"].clone();
        assert_eq!(said(&l.tell(json!({"t":"act","view":"t","key":d}))), "go d true");
        assert_eq!(said(&l.tell(json!({"t":"run","n":0,"ext":"a","id":"on","view":"t","key":d,"args":[]}))), "on d");
        assert_eq!(rows(&l.tell(json!({"t":"collapse","view":"t"}))), "a>|z|z");
        // The same when the extension can't say what is above it.
        assert_eq!(rows(&l.tell(json!({"t":"run","n":0,"ext":"a","id":"lost","args":[]}))), "av| bv|  d| c|z|z");
        l.tell(json!({"t":"collapse","view":"t"}));
        // Many changes at once are one, and what the extension says anew counts for more than what was closed before.
        let m = l.tell(json!({"t":"run","n":0,"ext":"a","id":"all","args":[]}));
        assert_eq!((of(&m, "tree").len(), rows(&m)), (1, "av| bv|  d| c|z|z".into()));
        // Nobody looks, so nothing is sent until someone does.
        l.tell(json!({"t":"seen","view":"t","on":false}));
        assert!(of(&l.tell(json!({"t":"run","n":0,"ext":"a","id":"all","args":[]})), "tree").is_empty());
        assert_eq!(of(&l.tell(json!({"t":"seen","view":"t","on":true})), "tree").len(), 1);
        // Questions, one of them again.
        let m = l.tell(json!({"t":"run","n":0,"ext":"a","id":"ask","args":[]}));
        let m = l.tell(json!({"t":"answer","n":of(&m, "ask")[0]["n"],"value":"bad"}));
        let q = of(&m, "ask")[0];
        assert_eq!((&q["what"], &q["hint"], &q["value"]), (&json!("input"), &json!("Not that"), &json!("bad")));
        let m = l.tell(json!({"t":"answer","n":q["n"],"value":"good"}));
        assert_eq!(of(&m, "ask")[0]["many"], true);
        assert_eq!(said(&l.tell(json!({"t":"answer","n":of(&m, "ask")[0]["n"],"value":[0, 2]}))), "[\"good\",[\"p\",\"r\"]]");
        let m = l.tell(json!({"t":"run","n":0,"ext":"a","id":"show","args":[]}));
        let q = of(&m, "ask")[0];
        assert_eq!((&q["what"], &q["text"], &q["name"], &q["lang"]), (&json!("show"), &json!("made /a/x.ts"), &json!("x.ts"), &json!("typescript")));
    }
    #[cfg(target_os = "macos")]
    #[test]
    fn the_helper_can_only_read() {
        let me = std::env::current_exe().unwrap();
        if std::env::var_os("KALPA_CODE_SHUT").is_none() {
            let o = std::process::Command::new(me).args(["--exact", "host::tests::the_helper_can_only_read", "--nocapture"]).env("KALPA_CODE_SHUT", "1").output().unwrap();
            assert!(o.status.success(), "{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
            return;
        }
        let (f, l) = (std::env::temp_dir().join(format!("kalpa-code-shut-{}", std::process::id())), std::net::TcpListener::bind("127.0.0.1:0").unwrap());
        shut().unwrap();
        assert!(std::fs::write(&f, "x").is_err() && !f.exists(), "it wrote a file");
        assert!(std::process::Command::new("/usr/bin/true").status().is_err(), "it started a program");
        assert!(std::net::TcpStream::connect(l.local_addr().unwrap()).is_err(), "it reached the network");
        assert!(std::fs::read(me).is_ok() && std::thread::spawn(|| 1).join().is_ok());
    }
    #[test]
    fn a_bad_extension_is_named_and_ends_the_helper() {
        let good = "exports.activate = () => require('vscode').window.onDidChangeActiveTextEditor(() => {});";
        for (name, code) in [
            ("start", "exports.activate = () => { for (;;) { try { for (;;) {} } catch {} } }"),
            ("await", "exports.activate = async () => { await null; await new Promise(r => setTimeout(r, 1)); for (;;) {} }"),
            ("chain", "exports.activate = () => { const f = () => Promise.resolve().then(f); f(); }"),
            ("event", "exports.activate = () => { require('vscode').window.onDidChangeActiveTextEditor(() => { const n = []; while (true) n[0] = 1; }); }"),
            ("regex", "exports.activate = () => { setTimeout(() => /^(a+)+$/.test('a'.repeat(40) + 'b'), 5); }"),
            ("memory", "exports.activate = () => { const all = []; setInterval(() => { for (let i = 0; i < 1e5; i++) all.push(new Array(100).fill(i)); }, 1); }"),
        ] {
            let l = Lab::new(name, &[good, code, good], &[]);
            let mut m = vec![];
            for id in ["a", "b", "c"] { if !l.host.ended() { m.extend(l.tell(json!({"t":"wake","id":id}))); } }
            if !l.host.ended() { m.extend(l.open("x.ts", "typescript", "")); }
            let f = of(&m, "failed");
            assert!(l.host.ended() && f.len() == 1, "{name}: {m:?}");
            assert_eq!((&f[0]["id"], &f[0]["text"]), (&json!("b"), &json!(if name == "memory" { "It needed too much memory" } else { "It kept running without a break" })), "{name}");
        }
        // What it took is free again once it fails to start, so the others go on.
        let l = Lab::new("much", &["exports.activate = () => { const a = []; for (;;) a.push(new Array(1e5).fill(1)); }", good], &[]);
        let (m, n) = (l.tell(json!({"t":"wake","id":"a"})), l.tell(json!({"t":"wake","id":"b"})));
        assert!(!l.host.ended() && of(&m, "failed").iter().map(|f| &f["text"]).eq(["It needed too much memory"]) && of(&n, "failed").is_empty(), "{m:?} {n:?}");
        // One that can't start, or fails later, leaves the others alone.
        let l = Lab::new("fails", &["require('fs')", "exports.activate = async () => { setTimeout(async () => { await null; nothing.here; }, 1); (async () => { throw new Error('late') })(); Promise.reject(1).catch(() => {}); setTimeout(() => null.x, 2); }", good], &[("secret", "x")]);
        let mut m = vec![];
        for id in ["a", "b", "c"] { m.extend(l.tell(json!({"t":"wake","id":id}))); }
        assert_eq!((of(&m, "failed").len(), &of(&m, "failed")[0]["id"], &of(&m, "failed")[0]["text"]), (1, &json!("a"), &json!("It needs “fs”, which isn't here")));
        let logs: Vec<_> = of(&m, "log").iter().map(|m| (m["id"].as_str().unwrap().to_string(), m["text"].as_str().unwrap().lines().next().unwrap().to_string())).collect();
        assert_eq!(logs[1..].iter().map(|(i, t)| (i.as_str(), t.as_str())).collect::<Vec<_>>(), [("b", "Error: late"), ("b", "ReferenceError: nothing is not defined"), ("b", "TypeError: cannot read property 'x' of null")]);
        assert_eq!(of(&m, "up").len(), 2);
        // Nothing outside the open folders can be read, not even through a link.
        std::fs::create_dir_all(l.dir.join("p")).unwrap();
        std::os::unix::fs::symlink(l.dir.join("secret"), l.dir.join("p/link")).unwrap();
        let may = [l.dir.join("p")];
        assert!(read(&may, l.dir.join("secret").to_str().unwrap()).is_err() && read(&may, l.dir.join("p/link").to_str().unwrap()).is_err() && read(&may, l.dir.join("p/../secret").to_str().unwrap()).is_err());
    }
}
