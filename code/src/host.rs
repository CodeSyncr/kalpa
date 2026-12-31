//! The helper process that runs extensions which have code: this same program, started again with a hidden argument.
//! QuickJS runs their JavaScript, and `assets/vscode.js` is the `vscode` they talk to. It speaks with the app in lines of
//! JSON. The process can read files, but not write any, start programs or use the network.
use crate::{buffer::cpu, config};
use rquickjs::{CatchResultExt, CaughtError, Context, Ctx, Exception, Function, Object, Persistent, Runtime, Value, context::EvalOptions, function::IntoArgs, qjs};
use std::{cell::{Cell, RefCell}, io::Write, path::{Path, PathBuf}, rc::Rc, sync::mpsc::{RecvTimeoutError, channel}, time::{Duration, Instant}};

pub const ARG: &str = "--extensions";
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
/// Processor time for one thing. Longer than this and it won't come to an end.
const ENOUGH: Duration = Duration::from_secs(10);

type Kept = Persistent<Value<'static>>;
pub struct Host {
    module: Persistent<Object<'static>>,
    lost: Rc<RefCell<Vec<(Kept, Kept)>>>,
    ended: Rc<Cell<bool>>, over: Rc<Cell<bool>>, until: Rc<Cell<Duration>>, enough: Duration,
    cx: Context, rt: Runtime,
}

impl Host {
    pub fn new(enough: Duration, out: impl Fn(String) + 'static) -> rquickjs::Result<Host> {
        let (rt, lost) = (Runtime::new()?, Rc::new(RefCell::new(Vec::<(Kept, Kept)>::new())));
        let (ended, over, until) = (Rc::new(Cell::new(false)), Rc::new(Cell::new(false)), Rc::new(Cell::new(Duration::MAX)));
        rt.set_memory_limit(MEMORY);
        rt.set_interrupt_handler(Some(Box::new({ let (over, until) = (over.clone(), until.clone()); move || { let o = cpu() > until.get(); if o { over.set(true); } o } })));
        // A promise that fails is lost if nobody has looked after it by the time all is quiet.
        rt.set_host_promise_rejection_tracker(Some(Box::new({ let lost = lost.clone(); move |cx, promise, why, handled| {
            let mut l = lost.borrow_mut();
            if handled { l.retain(|(p, _)| p.clone().restore(&cx).is_ok_and(|p| p != promise)); } else { l.push((Persistent::save(&cx, promise), Persistent::save(&cx, why))); }
        } })));
        let cx = Context::full(&rt)?;
        let module = cx.with(|cx| {
            let host = Object::new(cx.clone())?;
            let may: Rc<RefCell<Vec<PathBuf>>> = Default::default();
            let born = Instant::now();
            host.set("send", Function::new(cx.clone(), out)?)?;
            host.set("now", Function::new(cx.clone(), move || born.elapsed().as_secs_f64() * 1000.)?)?;
            host.set("end", Function::new(cx.clone(), { let e = ended.clone(); move || e.set(true) })?)?;
            host.set("full", Function::new(cx.clone(), full)?)?;
            host.set("allow", Function::new(cx.clone(), { let may = may.clone(); move |p: Vec<String>| *may.borrow_mut() = p.iter().filter_map(|p| std::fs::canonicalize(p).ok()).collect() })?)?;
            host.set("kind", Function::new(cx.clone(), { let may = may.clone(); move |p: String| real(&may.borrow(), &p).map(|p| if p.is_dir() { "folder" } else { "file" }) })?)?;
            host.set("read", Function::new(cx.clone(), { let may = may.clone(); move |cx: Ctx<'_>, p: String| read(&may.borrow(), &p).map_err(|e| Exception::throw_message(&cx, &format!("{p}: {e}"))) })?)?;
            host.set("find", Function::new(cx.clone(), move |cx: Ctx<'_>, roots: Vec<String>, want: String, not: Vec<String>, most: f64| {
                let may = may.borrow();
                let roots: Vec<PathBuf> = roots.iter().filter_map(|r| real(&may, r).map(|_| r.into())).collect();
                find(&roots, &want, &not, most as usize).map_err(|e| Exception::throw_message(&cx, &e.to_string()))
            })?)?;
            host.set("compile", Function::new(cx.clone(), compile)?)?;
            let mut o = EvalOptions::default();
            o.filename = Some("vscode.js".into());
            let made = cx.eval_with_options::<Function, _>(MODULE, o).and_then(|f| f.call::<_, Object>((host,)));
            match made.catch(&cx) { Ok(m) => Ok(Persistent::save(&cx, m)), Err(e) => { eprintln!("{e}"); Err(rquickjs::Error::Exception) } }
        })?;
        Ok(Host { module, lost, ended, over, until, enough, cx, rt })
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
            if self.over.take() { self.until.set(Duration::MAX); told(&m, "stopped", bad.unwrap_or(Value::new_undefined(cx.clone()))); return -1.; }
            if let Some(e) = bad { told(&m, "lost", e); }
            for (_, e) in self.lost.take() { if let Ok(e) = e.restore(&cx) { told(&m, "lost", e); } }
            wait
        })
    }
    pub fn tell(&self, line: &str) { self.step("tell", (line,)); }
    pub fn turn(&self) { self.step("turn", ()); }
    /// Sends what piled up. Gives the time until something is due.
    pub fn rest(&self) -> Option<Duration> { let ms = self.step("rest", ()); (ms >= 0.).then(|| Duration::from_secs_f64(ms / 1000.)) }
    pub fn stop(&self) { self.step("stop", ()); }
    pub fn ended(&self) -> bool { self.ended.get() }
}

fn told<'js>(m: &Object<'js>, name: &str, e: Value<'js>) {
    if let Err(e) = m.get::<_, Function>(name).and_then(|f| f.call::<_, ()>((e,))).catch(m.ctx()) { eprintln!("{name}: {e}"); }
}
/// The way Node runs a file, inside a function. The outer one brings what belongs to the extension alone.
fn compile<'js>(cx: Ctx<'js>, file: String, code: String) -> rquickjs::Result<Value<'js>> {
    let mut o = EvalOptions::default();
    (o.strict, o.filename) = (false, Some(file));
    cx.eval_with_options(format!("(function (console, setTimeout, setInterval, setImmediate) {{ return function (exports, require, module, __filename, __dirname) {{ {code}\n}}}})"), o)
}
/// Whether the memory has run out. If so, there is room again for the last words.
fn full(cx: Ctx<'_>) -> bool {
    let mut u = std::mem::MaybeUninit::uninit();
    // Safety: the context, and so its runtime, is in use here, and the call fills in all of `u`.
    unsafe {
        let rt = qjs::JS_GetRuntime(cx.as_raw().as_ptr());
        qjs::JS_ComputeMemoryUsage(rt, u.as_mut_ptr());
        let full = u.assume_init().malloc_size as usize > MEMORY / 4 * 3;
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
    if let Err(e) = shut() { eprintln!("The helper couldn't be closed off, so no extension runs: {e}"); std::process::exit(1); }
    let (tx, rx) = channel::<String>();
    std::thread::spawn(move || for l in std::io::stdin().lines() { let Ok(l) = l else { break }; if tx.send(l).is_err() { break; } });
    let out = Rc::new(RefCell::new(std::io::BufWriter::new(std::io::stdout())));
    let host = Host::new(ENOUGH, { let out = out.clone(); move |l| { let _ = writeln!(out.borrow_mut(), "{l}"); } });
    let host = host.unwrap_or_else(|e| { eprintln!("{e}"); std::process::exit(1) });
    let (mut due, mut tidy) = (None::<Instant>, true);
    loop {
        // After a moment of quiet the memory goes back to the system, and then nothing happens until there is something to do.
        let calm = (!tidy).then(|| Instant::now() + Duration::from_secs(2));
        let got = match due.into_iter().chain(calm).min() { Some(t) => rx.recv_timeout(t.saturating_duration_since(Instant::now())), None => rx.recv().map_err(|_| RecvTimeoutError::Disconnected) };
        match got {
            Ok(l) => host.tell(&l),
            Err(RecvTimeoutError::Disconnected) => break,
            Err(RecvTimeoutError::Timeout) if due.is_some_and(|d| d <= Instant::now()) => host.turn(),
            Err(RecvTimeoutError::Timeout) => { host.rt.run_gc(); config::release_memory(); tidy = true; continue; }
        }
        tidy = false;
        due = host.rest().map(|d| Instant::now() + d);
        if out.borrow_mut().flush().is_err() { break; }
        if host.ended() { std::process::exit(ENDED); }
    }
    // The app is done with it.
    host.stop();
    std::process::exit(0)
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
            let host = Host::new(Duration::from_millis(300), { let o = out.clone(); move |l| o.borrow_mut().push(serde_json::from_str(&l).unwrap()) }).unwrap();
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
