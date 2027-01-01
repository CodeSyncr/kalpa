//! Language servers: separate native programs (rust-analyzer, gopls, clangd …) that speak LSP over a pipe.
use crate::config;
use futures::channel::{mpsc, oneshot};
use serde_json::{Value, json};
use std::{cell::{Cell, RefCell}, collections::HashMap, io::{BufRead, BufReader, Write}, path::{Path, PathBuf}, process::{Child, Stdio}, rc::Rc, sync::{Arc, Mutex, atomic::{AtomicBool, Ordering}}};

#[derive(Clone, Debug)]
pub struct Diag { pub start: (usize, usize), pub end: (usize, usize), pub severity: u64, pub message: String, pub source: String, /// The server it came from, and its own words, which that server needs to offer fixes.
    pub by: &'static str, pub raw: Arc<Value> }
pub enum Note { Diagnostics(&'static str, PathBuf, Vec<Diag>), Edit(Value), Status(&'static str, String), /// Which program ended.
    Gone(u64), /// A page to show.
    Open(String), /// Something the user should know, said once.
    Trouble(String), /// What it said about files may not be true any more.
    AskAgain }

type Pending = Arc<Mutex<HashMap<i64, oneshot::Sender<Value>>>>;
enum Out { Ready(std::sync::mpsc::Sender<Value>), Waiting(std::sync::mpsc::Sender<Value>, Vec<Value>) }

pub struct Server { pub name: &'static str, /// No other has it, even one of the same name.
    pub id: u64, out: Arc<Mutex<Out>>, pending: Pending, next: Cell<i64>, /// The version of each open file that it has.
    told: RefCell<HashMap<PathBuf, u64>>, child: Mutex<Child>, loading: Arc<AtomicBool>, caps: Arc<Mutex<Value>> }

/// Stands in for a result when the server dropped the question because something changed under it.
pub const ASK_AGAIN: &str = "ask again";
/// ServerCancelled, ContentModified and RequestCancelled.
fn dropped(m: &Value) -> bool { matches!(m["error"]["code"].as_i64(), Some(-32802..=-32800)) }
/// Whether this progress is the server getting ready, and not a check that runs after a save.
fn readies(token: &str) -> bool { !token.contains("flycheck") }

/// The servers for a language: each one's program, arguments, and the language's LSP id. The first that
/// suggests is the main one; ruff only helps, with formatting and style checks.
pub type Spec = (&'static str, &'static [&'static str], &'static str);
pub fn servers_for(lang: &str) -> &'static [Spec] {
    const TS: &[&str] = &["--lsp", "--stdio"];
    match crate::theme::lang_id(lang) {
        "rust" => &[("rust-analyzer", &[], "rust")],
        "go" => &[("gopls", &[], "go")],
        "c" => &[("clangd", &["--function-arg-placeholders=0"], "c")],
        "cpp" => &[("clangd", &["--function-arg-placeholders=0"], "cpp")],
        "zig" => &[("zls", &[], "zig")],
        "lua" => &[("lua-language-server", &[], "lua")],
        "swift" => &[("sourcekit-lsp", &[], "swift")],
        "python" => &[("ty", &["server"], "python"), ("ruff", &["server"], "python")],
        "typescript" => &[("typescript", TS, "typescript")],
        "typescriptreact" => &[("typescript", TS, "typescriptreact")],
        "javascript" => &[("typescript", TS, "javascript")],
        "javascriptreact" => &[("typescript", TS, "javascriptreact")],
        "html" => &[("superhtml", &["lsp"], "html")],
        "toml" => &[("taplo", &["lsp", "stdio"], "toml")],
        "haskell" => &[("haskell-language-server-wrapper", &["--lsp"], "haskell")],
        l => crate::kit::servers(l),
    }
}
/// Answers a server that asks for its settings.
fn settings(name: &str, item: &Value) -> Value {
    if name == crate::eslint::NAME { return crate::eslint::settings(item); }
    let section = item["section"].as_str().unwrap_or("");
    if let Some(v) = crate::kit::settings(name, section) { return v; }
    if name == crate::tailwind::NAME { return crate::tailwind::settings(section); }
    // Rename a thing where it is defined too, and not just give it another name in this file.
    if name == "typescript" && matches!(section, "js/ts" | "typescript" | "javascript") { return json!({"preferences":{"useAliasesForRenames":false}}); }
    Value::Null
}
/// Works beside a file's main server.
pub fn helps(name: &str) -> bool { name == "ruff" }
/// Whether a file means anything to a server, so that all that a build writes doesn't keep it busy.
/// What has no ending may be a folder that is gone.
pub fn minds(name: &str, p: &Path) -> bool {
    let Some(e) = p.extension().and_then(|e| e.to_str()).filter(|e| !e.bytes().all(|b| b.is_ascii_digit())) else { return true };
    match name {
        crate::tailwind::NAME => crate::tailwind::minds(p),
        crate::eslint::NAME => crate::eslint::minds(p),
        "gopls" => matches!(e, "go" | "mod" | "sum" | "work" | "s" | "h" | "c"),
        "rust-analyzer" => matches!(e, "rs" | "toml" | "lock"),
        "typescript" => matches!(e, "ts" | "tsx" | "mts" | "cts" | "js" | "jsx" | "mjs" | "cjs" | "json"),
        "ty" | "ruff" => matches!(e, "py" | "pyi" | "ipynb" | "toml" | "cfg" | "ini" | "pth"),
        _ => true,
    }
}
/// Says what is wrong only when asked. The others say it by themselves.
pub fn asks_for_errors(name: &str) -> bool { name == "typescript" || name == crate::eslint::NAME }

/// Whether typing `c` after `before` should open suggestions. Not after every `:`, or Enter behind `def f():` would take one.
pub fn opens(lang: &str, before: Option<char>, c: char) -> bool {
    match crate::theme::lang_id(lang) {
        "css" | "scss" | "less" => matches!(c, ':' | ' ' | '@' | '('),
        "html" => matches!(c, '<' | ' ' | '"' | '/'),
        "typescript" | "javascript" => matches!(c, '.' | '"' | '\'' | '/' | '@'),
        "typescriptreact" | "javascriptreact" => matches!(c, '.' | '"' | '\'' | '/' | '@' | '<'),
        "python" => c == '.',
        // Where a link goes: `[a](`, `[a](#` and `[[`.
        "markdown" => matches!((before, c), (Some(']'), '(') | (Some('('), '#') | (Some('['), '[')),
        "lua" => matches!(c, '.' | ':'),
        "c" | "cpp" => c == '.' || c == ':' && before == Some(':') || c == '>' && before == Some('-'),
        _ => c == '.' || c == ':' && before == Some(':'),
    }
}

/// What a server says is wrong in a file.
fn diags(items: &Value, name: &'static str) -> Vec<Diag> {
    let pos = |v: &Value| (v["line"].as_u64().unwrap_or(0) as usize, v["character"].as_u64().unwrap_or(0) as usize);
    items.as_array().into_iter().flatten().map(|d| Diag {
        start: pos(&d["range"]["start"]), end: pos(&d["range"]["end"]), severity: d["severity"].as_u64().unwrap_or(1),
        message: d["message"].as_str().unwrap_or("").into(), source: d["source"].as_str().unwrap_or(name).into(), by: name, raw: Arc::new(d.clone()) }).collect()
}
/// Puts one server's findings among those of the others.
pub fn merge(old: &[Diag], by: &str, new: Vec<Diag>) -> Vec<Diag> {
    let mut v: Vec<Diag> = old.iter().filter(|d| d.by != by).cloned().chain(new).collect();
    // ty and ruff both report a syntax error. Once is enough.
    if v.iter().any(|d| d.by == "ty" && d.raw["code"] == "invalid-syntax") { v.retain(|d| d.by != "ruff" || d.raw["code"] != "invalid-syntax"); }
    v
}

pub fn uri(p: &Path) -> String {
    let mut s = String::from("file://");
    let t = p.to_string_lossy();
    // `C:\a` is `/C:/a` there.
    let t = if cfg!(windows) { format!("/{}", t.trim_start_matches(r"\\?\").replace('\\', "/")) } else { t.into_owned() };
    for b in t.bytes() {
        if b.is_ascii_alphanumeric() || b"/-._~".contains(&b) { s.push(b as char) } else { s += &format!("%{b:02X}") }
    }
    s
}
pub fn from_uri(u: &str) -> Option<PathBuf> {
    let s = u.strip_prefix("file://")?.as_bytes();
    let (mut v, mut i) = (vec![], 0);
    while i < s.len() {
        if s[i] == b'%' && let Some(b) = s.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(std::str::from_utf8(h).ok()?, 16).ok()) { v.push(b); i += 3; }
        else { v.push(s[i]); i += 1; }
    }
    let s = String::from_utf8(v).ok()?;
    if cfg!(windows) && s.as_bytes().get(2) == Some(&b':') { return Some(format!("{}{}", s[1..2].to_uppercase(), &s[2..]).replace('/', "\\").into()); }
    Some(s.into())
}

pub fn read(r: &mut impl BufRead) -> Option<Value> {
    let mut len = 0usize;
    loop {
        let mut l = String::new();
        if r.read_line(&mut l).ok()? == 0 { return None; }
        let l = l.trim();
        if l.is_empty() { break; }
        if let Some((k, v)) = l.split_once(':') && k.eq_ignore_ascii_case("content-length") { len = v.trim().parse().ok()?; }
    }
    if len > 256 << 20 { return None; }
    let mut b = vec![0; len];
    r.read_exact(&mut b).ok()?;
    serde_json::from_slice(&b).ok()
}

impl Server {
    pub fn start(name: &'static str, args: &[&str], root: &Path, notes: mpsc::UnboundedSender<Note>) -> anyhow::Result<Rc<Server>> {
        let bin = crate::tools::find(name).ok_or_else(|| anyhow::anyhow!("{name} is not installed"))?;
        let mut c = config::command(bin);
        c.args(args);
        Self::start_as(name, c, root, notes)
    }
    pub fn start_as(name: &'static str, mut program: std::process::Command, root: &Path, notes: mpsc::UnboundedSender<Note>) -> anyhow::Result<Rc<Server>> {
        static LAST: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let id = LAST.fetch_add(1, Ordering::Relaxed);
        let mut child = program.current_dir(root).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()?;
        crate::output::say("Language servers", &format!("{name} started for {}", root.display()));
        let stderr = child.stderr.take().unwrap();
        std::thread::spawn(move || for l in BufReader::new(stderr).split(b'\n') { let Ok(l) = l else { break }; crate::output::say("Language servers", &format!("[{name}] {}", String::from_utf8_lossy(&l))); });
        let mut stdin = child.stdin.take().unwrap();
        let mut stdout = BufReader::new(child.stdout.take().unwrap());
        let (tx, rx) = std::sync::mpsc::channel::<Value>();
        std::thread::spawn(move || for v in rx {
            let s = v.to_string();
            if write!(stdin, "Content-Length: {}\r\n\r\n{s}", s.len()).and_then(|_| stdin.flush()).is_err() { break; }
        });
        let _ = tx.send(json!({"jsonrpc":"2.0","id":0,"method":"initialize","params":{
            "processId": std::process::id(), "rootUri": uri(root), "workspaceFolders":[{"uri":uri(root),"name":root.file_name().unwrap_or_default().to_string_lossy()}],
            "capabilities":{"textDocument":{"synchronization":{"didSave":true},"publishDiagnostics":{},"hover":{"contentFormat":["plaintext","markdown"]},"definition":{"linkSupport":true},
                "completion":{"contextSupport":true,"completionItem":{"snippetSupport":true,"insertReplaceSupport":false,"labelDetailsSupport":true,"resolveSupport":{"properties":["additionalTextEdits"]}}},
                "signatureHelp":{"signatureInformation":{"activeParameterSupport":true,"parameterInformation":{"labelOffsetSupport":true}}},"rename":{"prepareSupport":true},"references":{},
                "codeAction":{"isPreferredSupport":true,"disabledSupport":true,"dataSupport":true,"resolveSupport":{"properties":["edit"]},"codeActionLiteralSupport":{"codeActionKind":{"valueSet":["quickfix","refactor","source"]}}},"formatting":{}},
              "workspace":{"configuration":true,"workspaceFolders":true,"applyEdit":true,"workspaceEdit":{"documentChanges":true},"executeCommand":{}},"window":{"workDoneProgress":true},"experimental":{"serverStatusNotification":true}},
            // rust-analyzer: get ready before the first question, hold less, and add brackets to calls without
            // filling in argument names, since there is no Tab from one to the next.
            "initializationOptions": if name == "rust-analyzer" { json!({"cachePriming":{"enable":true,"numThreads":2},"lru":{"capacity":64},"completion":{"callable":{"snippets":"add_parentheses"}}}) } else { crate::kit::init(name) }
        }}));
        let out = Arc::new(Mutex::new(Out::Waiting(tx.clone(), vec![])));
        let pending: Pending = Default::default();
        let (o, p) = (out.clone(), pending.clone());
        let loading = Arc::new(AtomicBool::new(true));
        let busy = loading.clone();
        let caps: Arc<Mutex<Value>> = Default::default();
        let can = caps.clone();
        std::thread::spawn(move || {
            // What it says it is doing, by token. rust-analyzer also says outright when it is ready.
            let mut doing: Vec<(String, String)> = vec![];
            let own = name == "rust-analyzer";
            while let Some(m) = read(&mut stdout) {
                let method = m["method"].as_str();
                match (method, m.get("id")) {
                    (None, Some(id)) if id == 0 => {
                        *can.lock().unwrap() = m["result"]["capabilities"].clone();
                        let mut g = o.lock().unwrap();
                        let _ = tx.send(json!({"jsonrpc":"2.0","method":"initialized","params":{}}));
                        if let Out::Waiting(t, q) = &mut *g { for v in q.drain(..) { let _ = t.send(v); } }
                        *g = Out::Ready(tx.clone());
                        if !own { busy.store(false, Ordering::Relaxed); }
                    }
                    (None, Some(id)) => {
                        if m["error"].is_object() && !dropped(&m) { crate::output::say("Language servers", &format!("[{name}] {}", m["error"]["message"].as_str().unwrap_or("error"))); }
                        if let Some(s) = id.as_i64().and_then(|i| p.lock().unwrap().remove(&i)) { let _ = s.send(if dropped(&m) { ASK_AGAIN.into() } else { m["result"].clone() }); }
                    }
                    (Some(q), Some(id)) => {
                        let result = if q == "workspace/configuration" { m["params"]["items"].as_array().into_iter().flatten().map(|i| settings(name, i)).collect() }
                            else if q == "workspace/applyEdit" { let _ = notes.unbounded_send(Note::Edit(m["params"]["edit"].clone())); json!({"applied":true}) }
                            else if name == crate::eslint::NAME && q.starts_with("eslint/") { if let Some(n) = crate::eslint::hears(q, &m["params"]) { let _ = notes.unbounded_send(n); } json!({}) }
                            else { if q == "workspace/diagnostic/refresh" { let _ = notes.unbounded_send(Note::AskAgain); } Value::Null };
                        let _ = tx.send(json!({"jsonrpc":"2.0","id":id,"result":result}));
                    }
                    (Some("textDocument/publishDiagnostics"), _) => if let Some(path) = m["params"]["uri"].as_str().and_then(from_uri) {
                        let _ = notes.unbounded_send(Note::Diagnostics(name, path, diags(&m["params"]["diagnostics"], name)));
                    },
                    (Some("$/progress"), _) => {
                        let v = &m["params"]["value"];
                        let token = m["params"]["token"].to_string();
                        doing.retain(|d| d.0 != token);
                        if v["kind"] != "end" { doing.push((token, v["message"].as_str().or(v["title"].as_str()).unwrap_or("").into())); }
                        if !own { busy.store(doing.iter().any(|d| readies(&d.0)), Ordering::Relaxed); }
                        let _ = notes.unbounded_send(Note::Status(name, doing.last().map(|d| d.1.clone()).unwrap_or_default()));
                    }
                    (Some("window/logMessage" | "window/showMessage"), _) => crate::output::say("Language servers", &format!("[{name}] {}", m["params"]["message"].as_str().unwrap_or(""))),
                    (Some(q), None) if name == crate::eslint::NAME && q.starts_with("eslint/") => if let Some(n) = crate::eslint::hears(q, &m["params"]) { let _ = notes.unbounded_send(n); },
                    (Some("experimental/serverStatus"), _) => busy.store(m["params"]["quiescent"] == false, Ordering::Relaxed),
                    _ => {}
                }
            }
            p.lock().unwrap().clear();
            crate::output::say("Language servers", &format!("{name} stopped"));
            let _ = notes.unbounded_send(Note::Gone(id));
        });
        Ok(Rc::new(Server { name, id, out, pending, next: Cell::new(1), told: Default::default(), child: Mutex::new(child), loading, caps }))
    }
    /// Whether a version of an open file is one it wasn't told of yet. From now on it was.
    pub fn news(&self, p: &Path, version: u64) -> bool { self.told.borrow_mut().insert(p.into(), version) != Some(version) }
    /// Not ready yet: until then it may answer with nothing.
    pub fn loading(&self) -> bool { self.loading.load(Ordering::Relaxed) }
    /// Whether it does something, by its name in the protocol. Not known until it has started.
    pub fn can(&self, what: &str) -> bool { self.caps.lock().unwrap().pointer(what).is_some_and(|v| !v.is_null() && *v != false) }
    pub fn caps_list(&self, what: &str, c: char) -> bool { let mut t = [0; 4]; let t: &str = c.encode_utf8(&mut t); self.caps.lock().unwrap().pointer(what).and_then(Value::as_array).is_some_and(|a| a.iter().any(|x| *x == *t)) }
    pub fn runs(&self, command: &str) -> bool { self.caps.lock().unwrap()["executeCommandProvider"]["commands"].as_array().is_some_and(|a| a.iter().any(|c| c == command)) }
    /// Asks what is wrong in a file, for a server that waits to be asked.
    pub fn errors(self: &Rc<Self>, p: &Path) -> impl Future<Output = Option<Vec<Diag>>> + use<> {
        let (s, u) = (self.clone(), uri(p));
        async move {
            let v = s.request("textDocument/diagnostic", json!({"textDocument":{"uri":u}})).await.ok()?;
            v["items"].is_array().then(|| diags(&v["items"], s.name))
        }
    }
    fn send(&self, v: Value) {
        match &mut *self.out.lock().unwrap() { Out::Ready(t) => { let _ = t.send(v); } Out::Waiting(_, q) => q.push(v) }
    }
    pub fn notify(&self, method: &str, params: Value) { self.send(json!({"jsonrpc":"2.0","method":method,"params":params})); }
    pub fn request(&self, method: &str, params: Value) -> oneshot::Receiver<Value> { self.call(method, params).1 }
    /// Takes a question back. Whoever waits for the answer hears at once that there won't be one.
    pub fn cancel(&self, id: i64) { if self.pending.lock().unwrap().remove(&id).is_some() { self.notify("$/cancelRequest", json!({"id":id})); } }
    /// Asks, and gives the number to take it back by.
    pub fn call(&self, method: &str, params: Value) -> (i64, oneshot::Receiver<Value>) {
        let id = self.next.get();
        self.next.set(id + 1);
        let (tx, rx) = oneshot::channel();
        self.pending.lock().unwrap().insert(id, tx);
        self.send(json!({"jsonrpc":"2.0","id":id,"method":method,"params":params}));
        (id, rx)
    }
}
impl Drop for Server { fn drop(&mut self) { if let Ok(c) = self.child.get_mut() { let _ = c.kill(); let _ = c.wait(); } } }

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;
    #[test]
    fn uris_round_trip() {
        let p = Path::new("/a b/é#%.rs");
        assert_eq!(uri(p), "file:///a%20b/%C3%A9%23%25.rs");
        assert_eq!(from_uri(&uri(p)).unwrap(), p);
    }
    #[test]
    fn react_files_have_their_server() {
        for (l, id) in [("tsx", "typescriptreact"), ("jsx", "javascriptreact")] { assert_eq!(servers_for(l), [("typescript", &["--lsp", "--stdio"][..], id)]); }
        assert!(opens("tsx", None, '<'));
    }
    #[test]
    fn dropped_questions() {
        assert!(dropped(&json!({"id":1,"error":{"code":-32801,"message":"content modified"}})));
        assert!(!dropped(&json!({"id":1,"error":{"code":-32603}})) && !dropped(&json!({"id":1,"result":null})));
        assert!(opens("rust", Some(':'), ':') && !opens("python", Some(')'), ':') && !opens("go", Some('1'), ':') && opens("css", Some('r'), ':'));
        let d = |by, code: &str| diags(&json!([{"range":{},"message":"m","code":code}]), by);
        let v = merge(&d("ruff", "invalid-syntax"), "ty", d("ty", "invalid-syntax"));
        assert!(v.len() == 1 && v[0].by == "ty" && merge(&v, "ty", vec![]).is_empty() && merge(&d("ruff", "F401"), "ty", d("ty", "x")).len() == 2);
        assert!(readies("rustAnalyzer/cachePriming") && !readies("rust-analyzer/flycheck/0"));
    }
    #[test]
    fn frames() {
        let mut r = BufReader::new(&b"Content-Length: 7\r\nX: y\r\n\r\n{\"a\":1}"[..]);
        assert_eq!(read(&mut r).unwrap()["a"], 1);
        assert!(read(&mut r).is_none());
    }
}
