//! The Debug Adapter Protocol, and what to run for each language: Apple's lldb-dap, Delve and debugpy. None of them need Node.
use crate::{config, tools::{self, Tool}, workspace::name_of};
use futures::channel::oneshot;
use serde_json::{Map, Value, json};
use std::{collections::HashMap, io::{BufRead, BufReader, Write}, net::TcpStream, path::{Path, PathBuf}, process::{Child, Command, Stdio}, sync::{Arc, Mutex, atomic::{AtomicI64, Ordering}}, time::Duration};

pub enum Said { Event(String, Value), /// The adapter wants something from the app.
    Ask(i64, String, Value), Text(String), Gone }
type Answer = Result<Value, String>;
type Pending = Arc<Mutex<HashMap<i64, oneshot::Sender<Answer>>>>;
/// A program being built, so that it can be called off.
pub type Building = Arc<Mutex<Option<Child>>>;

pub struct Client { tx: std::sync::mpsc::Sender<Value>, pending: Pending, next: AtomicI64, child: Mutex<Child> }

impl Client {
    /// Starts an adapter. With `tcp` it prints the port it listens on, which is how Delve does it.
    pub fn start(mut cmd: Command, tcp: bool, said: impl Fn(Said) + Clone + Send + 'static) -> anyhow::Result<Client> {
        let mut child = cmd.stdin(if tcp { Stdio::null() } else { Stdio::piped() }).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()?;
        let err = child.stderr.take().unwrap();
        let s = said.clone();
        std::thread::spawn(move || pour(err, |t| s(Said::Text(t))));
        let out = child.stdout.take().unwrap();
        let (mut w, mut r): (Box<dyn Write + Send>, Box<dyn BufRead + Send>) = if tcp {
            let mut out = BufReader::new(out);
            let mut l = String::new();
            let port = loop {
                l.clear();
                if out.read_line(&mut l)? == 0 { let _ = child.kill(); let _ = child.wait(); anyhow::bail!("the debugger stopped before it was ready"); }
                if let Some(p) = l.trim().rsplit(':').next().filter(|_| l.contains("listening at")).and_then(|p| p.parse::<u16>().ok()) { break p; }
            };
            // It must be read to the end, or the adapter stops when the pipe is full.
            let s = said.clone();
            std::thread::spawn(move || pour(out, |t| s(Said::Text(t))));
            let c = TcpStream::connect(("127.0.0.1", port))?;
            let _ = c.set_nodelay(true);
            (Box::new(c.try_clone()?), Box::new(BufReader::new(c)))
        } else { (Box::new(child.stdin.take().unwrap()), Box::new(BufReader::new(out))) };
        let (tx, rx) = std::sync::mpsc::channel::<Value>();
        std::thread::spawn(move || for v in rx { let s = v.to_string(); if write!(w, "Content-Length: {}\r\n\r\n{s}", s.len()).and_then(|_| w.flush()).is_err() { break; } });
        let pending: Pending = Default::default();
        let p = pending.clone();
        std::thread::spawn(move || {
            while let Some(m) = crate::lsp::read(&mut r) {
                match m["type"].as_str() {
                    Some("event") => said(Said::Event(m["event"].as_str().unwrap_or("").into(), m["body"].clone())),
                    Some("request") => said(Said::Ask(m["seq"].as_i64().unwrap_or(0), m["command"].as_str().unwrap_or("").into(), m["arguments"].clone())),
                    Some("response") => if let Some(s) = m["request_seq"].as_i64().and_then(|i| p.lock().unwrap().remove(&i)) { let _ = s.send(if m["success"] == true { Ok(m["body"].clone()) } else { Err(failure(&m)) }); },
                    _ => {}
                }
            }
            p.lock().unwrap().clear();
            said(Said::Gone);
        });
        Ok(Client { tx, pending, next: AtomicI64::new(1), child: Mutex::new(child) })
    }
    pub fn ask(&self, command: &str, arguments: Value) -> impl Future<Output = Answer> + use<> {
        let seq = self.next.fetch_add(1, Ordering::Relaxed);
        let (s, r) = oneshot::channel();
        self.pending.lock().unwrap().insert(seq, s);
        if self.tx.send(json!({"seq": seq, "type": "request", "command": command, "arguments": arguments})).is_err() { self.pending.lock().unwrap().remove(&seq); }
        async move { r.await.unwrap_or_else(|_| Err("the debugger has stopped".into())) }
    }
    pub fn answer(&self, to: i64, command: &str, ok: bool) {
        let seq = self.next.fetch_add(1, Ordering::Relaxed);
        let _ = self.tx.send(json!({"seq": seq, "type": "response", "request_seq": to, "command": command, "success": ok, "body": {}}));
    }
}
impl Drop for Client {
    fn drop(&mut self) {
        // The program being debugged must not outlive the app, so the adapter gets a moment to end it.
        drop(self.ask("disconnect", json!({"terminateDebuggee": true})));
        let mut c = self.child.lock().unwrap();
        for _ in 0..40 { if !matches!(c.try_wait(), Ok(None)) { return; } std::thread::sleep(Duration::from_millis(20)); }
        let _ = c.kill();
        let _ = c.wait();
    }
}
fn failure(m: &Value) -> String {
    let e = &m["body"]["error"];
    let mut t = e["format"].as_str().or(m["message"].as_str()).unwrap_or("it didn't say why").to_string();
    for (k, v) in e["variables"].as_object().into_iter().flatten() { t = t.replace(&format!("{{{k}}}"), v.as_str().unwrap_or("")); }
    t.trim().trim_start_matches("error: ").into()
}
/// Hands on text as it comes, in whole lines when they come that fast.
fn pour(mut r: impl std::io::Read, f: impl Fn(String)) {
    let (mut b, mut rest) = ([0u8; 8192], vec![]);
    while let Ok(n) = r.read(&mut b) {
        if n == 0 { break; }
        rest.extend_from_slice(&b[..n]);
        // A letter may be cut in two.
        let keep = match std::str::from_utf8(&rest) { Err(e) if e.error_len().is_none() => e.valid_up_to(), _ => rest.len() };
        f(String::from_utf8_lossy(&rest[..keep]).into_owned());
        rest.drain(..keep);
    }
}

// ---- what to run ----

/// Why a program can't be debugged yet.
pub enum No { Need(&'static Tool), Because(String) }
impl<E: std::fmt::Display> From<E> for No { fn from(e: E) -> Self { No::Because(e.to_string()) } }

pub struct Ready { pub cmd: Command, pub tcp: bool, pub kind: Kind, pub attach: bool, pub args: Value, pub temp: Option<PathBuf> }
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind { Native, Go, Python }

/// Which debugger a `type` in launch.json means. VS Code has had several names for each.
pub fn kind(t: &str) -> Result<Kind, String> {
    Ok(match t {
        "lldb" | "lldb-dap" | "lldb-vscode" | "cppdbg" | "swift" | "swift-lldb" | "codelldb" => Kind::Native,
        "go" | "delve" => Kind::Go,
        "python" | "debugpy" => Kind::Python,
        "node" | "pwa-node" | "chrome" | "pwa-chrome" | "msedge" | "pwa-msedge" | "extensionHost" | "node-terminal" => return Err("Debugging JavaScript needs Node, which Kalpa Code doesn't use.".into()),
        "" => return Err("This configuration has no \"type\".".into()),
        t => return Err(format!("Kalpa Code can't debug \"{t}\". It can debug Rust, C, C++, Swift, Go and Python.")),
    })
}

fn up<'a>(from: &'a Path, name: &str) -> Option<&'a Path> { from.ancestors().find(|d| d.join(name).is_file()) }

/// A configuration for the open file, or for the folder if the file isn't a program.
pub fn guess(file: Option<&Path>, lang: &str, roots: &[PathBuf]) -> Result<Value, String> {
    let cfg = |v: Value| Ok(v);
    if let Some(f) = file {
        let (dir, s) = (f.parent().unwrap_or(f), f.display().to_string());
        match lang {
            "rust" => return match up(dir, "Cargo.toml") { Some(d) => cargo(d, Some(f)), None => cfg(json!({"name": name_of(f), "type": "lldb", "request": "launch", "compile": s})) },
            "c" | "cpp" | "swift" if up(dir, "Package.swift").is_none() => return cfg(json!({"name": name_of(f), "type": "lldb", "request": "launch", "compile": s})),
            "python" => return cfg(json!({"name": name_of(f), "type": "debugpy", "request": "launch", "program": s})),
            "go" => return cfg(json!({"name": if s.ends_with("_test.go") { format!("Tests in {}", name_of(dir)) } else { name_of(dir) }, "type": "go", "request": "launch", "mode": if s.ends_with("_test.go") { "test" } else { "debug" }, "program": dir.display().to_string()})),
            "javascript" | "typescript" | "javascriptreact" | "typescriptreact" => return Err(kind("node").unwrap_err()),
            _ => {}
        }
    }
    for r in roots {
        if r.join("Cargo.toml").is_file() { return cargo(r, None); }
        if r.join("go.mod").is_file() && r.join("main.go").is_file() { return cfg(json!({"name": name_of(r), "type": "go", "request": "launch", "mode": "debug", "program": r.display().to_string()})); }
        if let Some(p) = ["main.py", "app.py"].iter().map(|n| r.join(n)).find(|p| p.is_file()) { return cfg(json!({"name": name_of(&p), "type": "debugpy", "request": "launch", "program": p.display().to_string()})); }
    }
    Err("Open the file you want to debug, or add a launch.json. Kalpa Code can debug Rust, C, C++, Swift, Go and Python.".into())
}

/// Asks cargo what the package builds, and picks the program the file belongs to.
fn cargo(dir: &Path, file: Option<&Path>) -> Result<Value, String> {
    let bin = config::which("cargo").ok_or("Debugging Rust needs cargo, which isn't installed.")?;
    let o = config::command(bin).args(["metadata", "--no-deps", "--offline", "--format-version", "1"]).current_dir(dir).output().map_err(|e| e.to_string())?;
    if !o.status.success() { return Err(String::from_utf8_lossy(&o.stderr).trim().into()); }
    let m: Value = serde_json::from_slice(&o.stdout).map_err(|e| e.to_string())?;
    pick_target(&m, dir, file).ok_or_else(|| "This package has no program or library to debug.".to_string())
}
fn pick_target(m: &Value, dir: &Path, file: Option<&Path>) -> Option<Value> {
    let real = |p: &Path| std::fs::canonicalize(p).unwrap_or(p.into());
    let packs: Vec<&Value> = m["packages"].as_array()?.iter().collect();
    let own = packs.iter().find(|p| p["manifest_path"].as_str().is_some_and(|s| real(Path::new(s)) == real(&dir.join("Cargo.toml"))));
    // A workspace's own folder has no package, so any of them will do.
    let packs: Vec<&Value> = own.map(|p| vec![*p]).unwrap_or(packs);
    let is = |t: &Value, k: &str| t["kind"].as_array().is_some_and(|a| a.iter().any(|x| x == k));
    let all: Vec<(&Value, &Value)> = packs.iter().flat_map(|p| p["targets"].as_array().into_iter().flatten().map(move |t| (*p, t))).collect();
    let mine = |t: &Value| file.is_some_and(|f| t["src_path"].as_str().is_some_and(|s| real(Path::new(s)) == real(f)));
    let runs = |t: &Value| is(t, "bin") || is(t, "example");
    let (p, t) = all.iter().find(|(_, t)| runs(t) && mine(t)).or_else(|| all.iter().find(|(_, t)| is(t, "test") && mine(t)))
        .or_else(|| all.iter().find(|(p, t)| is(t, "bin") && p["default_run"] == t["name"])).or_else(|| all.iter().find(|(_, t)| is(t, "bin")))
        .or_else(|| all.iter().find(|(_, t)| is(t, "lib") || is(t, "rlib") || is(t, "proc-macro")))?;
    let (name, pack) = (t["name"].as_str()?, p["name"].as_str()?);
    let args = if is(t, "bin") { vec!["build", "--package", pack, "--bin", name] } else if is(t, "example") { vec!["build", "--package", pack, "--example", name] } else if is(t, "test") { vec!["test", "--no-run", "--package", pack, "--test", name] } else { vec!["test", "--no-run", "--package", pack, "--lib"] };
    let title = if args[0] == "test" { format!("Tests in {name}") } else { name.into() };
    // `cargo run` starts a program in the folder it is called from, which is the package's.
    Some(json!({"name": title, "type": "lldb", "request": "launch", "cargo": {"args": args}, "cwd": dir.display().to_string()}))
}

/// Fills in `${workspaceFolder}` and the like, everywhere in a configuration.
pub fn expand(v: &Value, root: &Path, file: Option<&Path>) -> Value {
    match v {
        Value::String(s) if s.contains("${") => {
            let (mut out, mut rest) = (String::new(), s.as_str());
            while let Some(i) = rest.find("${") {
                out += &rest[..i];
                let Some(z) = rest[i..].find('}') else { rest = &rest[i..]; break };
                let name = &rest[i + 2..i + z];
                let of = |f: fn(&Path) -> Option<String>| file.and_then(f).unwrap_or_default();
                let env = |n: &str| config::shell_env().get(n).cloned().unwrap_or_default();
                match name {
                    "workspaceFolder" | "workspaceRoot" | "cwd" => out += &root.display().to_string(),
                    "workspaceFolderBasename" => out += &name_of(root),
                    "file" => out += &of(|f| Some(f.display().to_string())),
                    "fileDirname" => out += &of(|f| Some(f.parent()?.display().to_string())),
                    "fileBasename" => out += &of(|f| Some(name_of(f))),
                    "fileBasenameNoExtension" => out += &of(|f| Some(f.file_stem()?.to_string_lossy().into_owned())),
                    "fileExtname" => out += &of(|f| Some(format!(".{}", f.extension()?.to_string_lossy()))),
                    "relativeFileDirname" => out += &file.and_then(|f| Some(f.strip_prefix(root).unwrap_or(f).parent()?.display().to_string())).map(|d| if d.is_empty() { ".".into() } else { d }).unwrap_or_default(),
                    "fileDirnameBasename" => out += &of(|f| Some(name_of(f.parent()?))),
                    "fileWorkspaceFolder" => out += &root.display().to_string(),
                    "relativeFile" => out += &file.map(|f| f.strip_prefix(root).unwrap_or(f).display().to_string()).unwrap_or_default(),
                    "userHome" => out += &config::home().display().to_string(),
                    "pathSeparator" | "/" => out.push('/'),
                    n if n.starts_with("env:") => out += &env(&n[4..]),
                    n if n.starts_with("workspaceFolder:") => out += &root.display().to_string(),
                    _ => out += &rest[i..=i + z],
                }
                rest = &rest[i + z + 1..];
            }
            Value::String(out + rest)
        }
        Value::Array(a) => a.iter().map(|x| expand(x, root, file)).collect(),
        Value::Object(m) => Value::Object(m.iter().map(|(k, x)| (k.clone(), expand(x, root, file))).collect()),
        v => v.clone(),
    }
}

/// `env` as a map, whichever way it was written.
fn vars(c: &Value) -> Map<String, Value> {
    let mut m = Map::new();
    for e in c["environment"].as_array().into_iter().flatten() { if let Some(n) = e["name"].as_str() { m.insert(n.into(), e["value"].clone()); } }
    match &c["env"] {
        Value::Object(o) => m.extend(o.clone()),
        Value::Array(a) => for e in a.iter().filter_map(Value::as_str) { if let Some((k, v)) = e.split_once('=') { m.insert(k.into(), json!(v)); } },
        _ => {}
    }
    m
}

/// Builds the program if that is needed, and says how to start its debugger. Takes a while, so not on the window's thread.
pub fn prepare(c: &Value, root: &Path, building: &Building, say: &(impl Fn(String) + Sync)) -> Result<Ready, No> {
    let kind = kind(c["type"].as_str().unwrap_or(""))?;
    let mut a = c.as_object().cloned().unwrap_or_default();
    for k in ["type", "name", "request", "preLaunchTask", "postDebugTask", "presentation", "internalConsoleOptions", "cargo", "compile", "environment", "MIMode", "miDebuggerPath", "setupCommands", "externalConsole", "sourceLanguages"] { a.remove(k); }
    let attach = c["request"] == "attach";
    if !attach && a.get("cwd").is_none_or(|v| v.as_str() == Some("")) { a.insert("cwd".into(), json!(root)); }
    let cwd = a.get("cwd").and_then(Value::as_str).map(PathBuf::from).unwrap_or(root.into());
    let env = vars(c);
    let own = |n: &str| tools::find(n).ok_or_else(|| No::Need(tools::TOOLS.iter().find(|t| t.name == n).unwrap()));
    match kind {
        Kind::Native => {
            let dap = lldb()?;
            let mut temp = None;
            if !attach {
                if c["cargo"].is_object() {
                    let args: Vec<String> = c["cargo"]["args"].as_array().into_iter().flatten().filter_map(Value::as_str).map(String::from).collect();
                    let dir = c["cargo"]["cwd"].as_str().map(PathBuf::from).unwrap_or(cwd.clone());
                    let p = build_cargo(&args, &dir, building, say)?;
                    a.insert("program".into(), json!(p));
                } else if let Some(src) = c["compile"].as_str() {
                    let p = compile(Path::new(src), building, say)?;
                    a.insert("program".into(), json!(p));
                    temp = p.parent().map(Path::to_path_buf);
                }
                let Some(p) = a.get("program").and_then(Value::as_str) else { return Err(No::Because("This configuration has no \"program\".".into())) };
                let p = if Path::new(p).is_absolute() { PathBuf::from(p) } else { cwd.join(p) };
                if !p.is_file() { return Err(No::Because(format!("{} doesn't exist. Build it first.", p.display()))); }
                a.insert("program".into(), json!(p));
            } else if let Some(p) = a.get("processId").cloned() { a.insert("pid".into(), p.as_str().and_then(|s| s.parse::<i64>().ok()).map_or(p.clone(), |n| json!(n))); }
            a.remove("env");
            if !env.is_empty() { a.insert("env".into(), env.iter().map(|(k, v)| json!(format!("{k}={}", v.as_str().unwrap_or("")))).collect()); }
            if a.remove("console").is_some_and(|v| v == "integratedTerminal") || a.remove("terminal").is_some_and(|v| v == "integrated") { a.insert("runInTerminal".into(), json!(true)); }
            // With these, a Vec or a String shows what is in it instead of its pointers.
            if let Some(p) = rust_views() { let q = p.display().to_string(); let mut v = a.get("preRunCommands").and_then(Value::as_array).cloned().unwrap_or_default(); v.insert(0, json!(format!("command script import \"{q}\""))); a.insert("preRunCommands".into(), json!(v)); }
            Ok(Ready { cmd: config::command(dap), tcp: false, kind, attach, args: Value::Object(a), temp })
        }
        Kind::Go => {
            if config::which("go").is_none() { return Err(No::Because("Debugging Go needs Go itself, which isn't installed.".into())); }
            let dlv = own("dlv")?;
            let mut cmd = config::command(dlv);
            // Go older than this Delve was made for still works, though Delve would rather not.
            cmd.args(["dap", "--check-go-version=false", "--listen=127.0.0.1:0"]);
            // Go that was installed for Intel builds Intel programs, which can't be debugged on Apple silicon.
            if cfg!(target_arch = "aarch64") && !env.contains_key("GOARCH") && !config::shell_env().contains_key("GOARCH") { cmd.env("GOARCH", "arm64"); }
            let mut temp = None;
            if !attach {
                let mode = match a.get("mode").and_then(Value::as_str) { Some("auto") | None => if a.get("program").and_then(Value::as_str).is_some_and(|p| p.ends_with("_test.go")) { "test" } else { "debug" }, Some(m) => m }.to_string();
                let mut p = PathBuf::from(a.get("program").and_then(Value::as_str).unwrap_or(""));
                if !p.is_absolute() { p = cwd.join(p); }
                let dir = if p.is_dir() { p.clone() } else { p.parent().unwrap_or(&cwd).into() };
                if mode == "test" && p.is_file() { p = dir.clone(); }
                if mode != "exec" { let t = scratch()?; a.insert("output".into(), json!(t.join("program"))); temp = Some(t); }
                cmd.current_dir(&dir);
                if c["cwd"].is_null() { a.insert("cwd".into(), json!(dir)); }
                a.extend([("mode".into(), json!(mode)), ("program".into(), json!(p)), ("outputMode".into(), json!("remote"))]);
            }
            if !env.is_empty() { a.insert("env".into(), Value::Object(env)); }
            a.remove("console");
            Ok(Ready { cmd, tcp: true, kind, attach, args: Value::Object(a), temp })
        }
        Kind::Python => {
            let init = own("debugpy")?;
            let py = ["python", "pythonPath"].iter().find_map(|k| c[*k].as_str()).filter(|p| !p.is_empty()).map(PathBuf::from)
                .or_else(|| [".venv", "venv", "env"].iter().map(|d| root.join(d).join("bin/python")).find(|p| p.is_file()))
                .or_else(|| config::which("python3")).or_else(|| config::which("python")).ok_or("Debugging Python needs Python itself, which isn't installed.")?;
            a.remove("pythonPath");
            a.insert("python".into(), json!([py]));
            a.entry("console").or_insert(json!("internalConsole"));
            // Programs it starts would each need a session of their own.
            a.entry("subProcess").or_insert(json!(false));
            if !env.is_empty() { a.insert("env".into(), Value::Object(env)); }
            let mut cmd = config::command(&py);
            // The folder that holds the adapter runs as a program.
            cmd.arg(init.parent().unwrap_or(&init)).env("PYTHONDONTWRITEBYTECODE", "1");
            Ok(Ready { cmd, tcp: false, kind, attach, args: Value::Object(a), temp: None })
        }
    }
}

fn scratch() -> anyhow::Result<PathBuf> {
    static N: AtomicI64 = AtomicI64::new(0);
    let d = std::env::temp_dir().join(format!("kalpa-code-debug-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
    std::fs::create_dir_all(&d)?;
    Ok(d)
}
fn lldb() -> Result<PathBuf, No> {
    if let Some(p) = config::which("lldb-dap") { return Ok(p); }
    let o = config::command("/usr/bin/xcrun").args(["-f", "lldb-dap"]).output()?;
    let p = PathBuf::from(String::from_utf8_lossy(&o.stdout).trim());
    if o.status.success() && p.is_file() { Ok(p) } else { Err(No::Because("Debugging Rust, C, C++ and Swift uses Apple's own debugger, which comes with Xcode 16 or its command line tools. Install or update them, then try again.".into())) }
}
fn rust_views() -> Option<PathBuf> {
    let o = config::command(config::which("rustc")?).args(["--print", "sysroot"]).output().ok()?;
    Some(PathBuf::from(String::from_utf8_lossy(&o.stdout).trim()).join("lib/rustlib/etc/lldb_lookup.py")).filter(|p| p.is_file())
}
/// Runs a build, passing on what it says. Its output goes to `line`, one at a time.
fn build(mut cmd: Command, building: &Building, say: &(impl Fn(String) + Sync), mut line: impl FnMut(&str)) -> Result<(), No> {
    let mut child = cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()?;
    let (out, err) = (child.stdout.take().unwrap(), child.stderr.take().unwrap());
    *building.lock().unwrap() = Some(child);
    std::thread::scope(|s| { s.spawn(|| pour(err, say)); for l in BufReader::new(out).lines().map_while(Result::ok) { line(&l); } });
    let ok = building.lock().unwrap().take().is_some_and(|mut c| c.wait().is_ok_and(|s| s.success()));
    if ok { Ok(()) } else { Err(No::Because("The program didn't build.".into())) }
}
fn build_cargo(args: &[String], dir: &Path, building: &Building, say: &(impl Fn(String) + Sync)) -> Result<PathBuf, No> {
    let bin = config::which("cargo").ok_or("Debugging Rust needs cargo, which isn't installed.")?;
    say(format!("> cargo {}\n", args.join(" ")));
    let mut cmd = config::command(bin);
    // Cargo's own options go before a `--`.
    let cut = args.iter().position(|a| a == "--").unwrap_or(args.len());
    cmd.args(&args[..cut]).arg("--message-format=json").args(&args[cut..]).current_dir(dir);
    let mut made = None;
    build(cmd, building, say, |l| if let Ok(m) = serde_json::from_str::<Value>(l) {
        if let Some(t) = m["message"]["rendered"].as_str().filter(|_| m["message"]["level"] == "error") { say(t.into()); }
        if let Some(e) = m["executable"].as_str() { made = Some(PathBuf::from(e)); }
    })?;
    made.ok_or_else(|| No::Because("Cargo built no program to run.".into()))
}
fn compile(src: &Path, building: &Building, say: &(impl Fn(String) + Sync)) -> Result<PathBuf, No> {
    let ext = src.extension().and_then(|e| e.to_str()).unwrap_or("");
    let (cc, flags): (&str, &[&str]) = match ext { "rs" => ("rustc", &["-g"]), "swift" => ("swiftc", &["-g", "-Onone"]), "c" => ("cc", &["-g", "-O0"]), _ => ("c++", &["-g", "-O0", "-std=c++20"]) };
    let bin = config::which(cc).ok_or_else(|| format!("{cc} isn't installed."))?;
    let dir = scratch()?;
    let to = dir.join(src.file_stem().unwrap_or_default());
    say(format!("> {cc} {} {}\n", flags.join(" "), name_of(src)));
    let mut cmd = config::command(bin);
    cmd.args(flags).arg("-o").arg(&to).arg(src).current_dir(src.parent().unwrap_or(src));
    match build(cmd, building, say, |l| say(format!("{l}\n"))) { Ok(()) => Ok(to), Err(e) => { let _ = std::fs::remove_dir_all(&dir); Err(e) } }
}

/// Colours and other terminal codes, taken out.
pub fn plain(s: &str) -> String {
    let (mut out, mut it) = (String::with_capacity(s.len()), s.chars().peekable());
    while let Some(c) = it.next() {
        match c {
            '\x1b' => match it.next() { Some('[') => { while it.next().is_some_and(|c| !('@'..='~').contains(&c)) {} } Some(']') => { while let Some(c) = it.next() { if c == '\x07' || c == '\x1b' && it.next().is_some() { break; } } } _ => {} },
            '\r' => {}
            c if c.is_control() && c != '\n' && c != '\t' => {}
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fills_in_names() {
        let v = json!({"program": "${workspaceFolder}/a/${fileBasenameNoExtension}", "args": ["${relativeFile}", "x${nope}y", "a${"], "n": 1});
        assert_eq!(expand(&v, Path::new("/w"), Some(Path::new("/w/src/m.rs"))), json!({"program": "/w/a/m", "args": ["src/m.rs", "x${nope}y", "a${"], "n": 1}));
    }
    #[test]
    fn picks_what_cargo_builds() {
        let m = json!({"packages": [{"name": "p", "manifest_path": "/w/Cargo.toml", "default_run": "two", "targets": [
            {"kind": ["lib"], "name": "p", "src_path": "/w/src/lib.rs"}, {"kind": ["bin"], "name": "one", "src_path": "/w/src/bin/one.rs"}, {"kind": ["bin"], "name": "two", "src_path": "/w/src/bin/two.rs"}, {"kind": ["test"], "name": "t", "src_path": "/w/tests/t.rs"}]}]});
        let args = |f: Option<&str>| pick_target(&m, Path::new("/w"), f.map(Path::new)).unwrap()["cargo"]["args"].as_array().unwrap().iter().filter_map(Value::as_str).collect::<Vec<_>>().join(" ");
        assert_eq!(args(Some("/w/src/bin/one.rs")), "build --package p --bin one");
        assert_eq!(args(Some("/w/src/other.rs")), "build --package p --bin two");
        assert_eq!(args(Some("/w/tests/t.rs")), "test --no-run --package p --test t");
        let lib = json!({"packages": [{"name": "l", "manifest_path": "/w/Cargo.toml", "targets": [{"kind": ["lib"], "name": "l", "src_path": "/w/src/lib.rs"}]}]});
        assert_eq!(pick_target(&lib, Path::new("/w"), None).unwrap()["name"], "Tests in l");
    }
    #[test]
    fn knows_its_languages() {
        assert_eq!((kind("lldb"), kind("go"), kind("debugpy")), (Ok(Kind::Native), Ok(Kind::Go), Ok(Kind::Python)));
        assert!(kind("node").unwrap_err().contains("Node") && kind("java").is_err());
        assert_eq!(vars(&json!({"env": ["A=1=2"], "environment": [{"name": "B", "value": "3"}]})), json!({"B": "3", "A": "1=2"}).as_object().cloned().unwrap());
    }
    #[test]
    fn reads_failures_and_plain_text() {
        assert_eq!(failure(&json!({"message": "x", "body": {"error": {"format": "no {what}", "variables": {"what": "luck"}}}})), "no luck");
        assert_eq!(plain("\x1b[1;31mred\x1b[0m\r\nok\x1b]0;t\x07!"), "red\nok!");
    }
}
