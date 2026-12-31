//! Kalpa's own kind of extension. It has no code: its manifest says which programs do the work for a language, such as the
//! language server and the debugger that come with an SDK. See `library/README.md` for what it can say.
use crate::{config, dap, extensions::{self, Installed}, lsp, palette::{Item, Palette, Pic}, tools::Tool, workspace::{Act, Workspace}};
use gpui::*;
use serde_json::{Map, Value, json};
use std::{collections::HashMap, path::{Path, PathBuf}, rc::Rc, sync::{Arc, LazyLock, Mutex}, time::Duration};

/// One extension of this kind, as its manifest has it.
pub struct Kit { pub id: String, pub name: String, on: bool, said: Value, defaults: Map<String, Value> }
static KITS: Mutex<Vec<Arc<Kit>>> = Mutex::new(vec![]);
static USER: LazyLock<Mutex<Map<String, Value>>> = LazyLock::new(Default::default);

/// Names and lists that the rest of the app holds for as long as it runs. Each is made once.
fn keep(s: &str) -> &'static str {
    static ALL: LazyLock<Mutex<HashMap<String, &'static str>>> = LazyLock::new(Default::default);
    let mut m = ALL.lock().unwrap();
    if let Some(k) = m.get(s) { return k; }
    let k: &'static str = Box::leak(s.to_string().into_boxed_str());
    m.insert(s.into(), k);
    k
}
fn words(v: &Value) -> Vec<String> { v.as_array().into_iter().flatten().filter_map(Value::as_str).map(String::from).collect() }
fn has(v: &Value, s: &str) -> bool { v.as_array().is_some_and(|a| a.iter().any(|x| x == s)) }

pub fn is_kit(m: &Value) -> bool { m["kalpa"].is_object() }
/// What the library gave has been checked. Anything else of this kind asks first, since it starts programs.
pub fn trusted(id: &str) -> bool { config::load_state()["library"][id.to_lowercase()].is_string() }
pub fn trust(id: &str, version: Option<&str>) {
    let (mut s, id) = (config::load_state(), id.to_lowercase());
    match version { Some(v) => s["library"][&id] = json!(v), None => { if let Some(m) = s["library"].as_object_mut() { m.remove(&id); } } }
    config::save_state(&s);
}
/// Whether one is here that has to be allowed.
pub fn asks(id: &str) -> bool { KITS.lock().unwrap().iter().any(|k| k.id.eq_ignore_ascii_case(id)) && !trusted(id) }

/// Looks through what is installed.
pub fn learn(set: &Installed) {
    let state = config::load_state();
    let v = set.0.iter().filter(|e| !e.builtin && is_kit(&e.manifest)).map(|e| {
        let id = e.id();
        Arc::new(Kit { on: state["library"][&id].is_string() || state["allowed"][&id] == true, name: e.name(), said: e.manifest["kalpa"].clone(), defaults: e.settings().into_iter().collect(), id })
    }).collect();
    *KITS.lock().unwrap() = v;
}
pub fn user(m: &Map<String, Value>) { *USER.lock().unwrap() = m.clone(); }
fn on() -> Vec<Arc<Kit>> { KITS.lock().unwrap().iter().filter(|k| k.on).cloned().collect() }
fn each(kind: &str) -> Vec<(Arc<Kit>, Value)> { on().into_iter().flat_map(|k| { let v = k.said[kind].as_array().cloned().unwrap_or_default(); v.into_iter().map(move |x| (k.clone(), x)) }).collect() }

// ---- language servers ----

fn server(name: &str) -> Option<(Arc<Kit>, Value)> { each("servers").into_iter().find(|(_, s)| s["name"] == name) }
/// The servers for a language that the app has none for.
pub fn servers(lang: &str) -> &'static [lsp::Spec] {
    static MADE: LazyLock<Mutex<HashMap<String, &'static [lsp::Spec]>>> = LazyLock::new(Default::default);
    let v: Vec<(String, Vec<String>)> = each("servers").iter().filter(|(_, s)| has(&s["languages"], lang) && s["name"].is_string()).map(|(_, s)| (s["name"].as_str().unwrap().into(), words(&s["run"]))).collect();
    if v.is_empty() { return &[]; }
    let key = format!("{lang}{v:?}");
    *MADE.lock().unwrap().entry(key).or_insert_with(|| v.iter().map(|(n, run)| { let args: Vec<&'static str> = run.iter().skip(1).map(|a| keep(a)).collect(); (keep(n), &*args.leak(), keep(lang)) }).collect::<Vec<lsp::Spec>>().leak())
}
/// The files that say where a project for a language begins.
pub fn marks(lang: &str) -> Vec<String> { each("servers").iter().filter(|(_, s)| has(&s["languages"], lang)).flat_map(|(_, s)| words(&s["marks"])).collect() }
pub fn init(name: &str) -> Value { server(name).map_or(Value::Null, |(_, s)| s["init"].clone()) }
/// What a server is told about one part of the settings. Nothing if it isn't one of these.
pub fn settings(name: &str, section: &str) -> Option<Value> {
    let (k, _) = server(name)?;
    let mut all = json!({});
    for (key, v) in k.defaults.iter().chain(USER.lock().unwrap().iter()) {
        let Some(rest) = key.strip_prefix(section).and_then(|r| r.strip_prefix('.')) else { continue };
        let mut at = &mut all;
        for p in rest.split('.') { if !at.is_object() { *at = json!({}); } at = &mut at[p]; }
        *at = v.clone();
    }
    Some(all)
}
/// The program that a name stands for: a server of one of these, or a tool that one can fetch.
pub fn find(name: &str) -> Option<PathBuf> {
    let run = server(name).and_then(|(_, s)| s["run"][0].as_str().map(String::from));
    let program = run.as_deref().unwrap_or(name);
    if run.is_none() && !fetched().iter().any(|t| t.name == name) { return None; }
    config::which(program).or_else(|| fetched().iter().find(|t| t.name == program).and_then(|t| t.here()))
}
/// The tools that these can fetch, each with its checksum.
pub fn fetched() -> Vec<&'static Tool> {
    static MADE: LazyLock<Mutex<HashMap<String, &'static Tool>>> = LazyLock::new(Default::default);
    each("tools").iter().filter_map(|(_, t)| {
        let key = t.to_string();
        if let Some(t) = MADE.lock().unwrap().get(&key) { return Some(*t); }
        let s = |v: &Value| v.as_str().map(keep);
        let pkg = |k: &str| { let (u, h) = (s(&t[k]["url"])?, s(&t[k]["sha256"])?); (u.starts_with("https://") && h.len() == 64 && !t[k]["bin"].as_str()?.contains("..")).then_some((u, h)) };
        let made: &'static Tool = Box::leak(Box::new(Tool::new(s(&t["name"])?, s(&t["about"]).unwrap_or(""), t["mb"].as_u64().unwrap_or(10) as u32, s(&t["version"])?, pkg("arm")?, pkg("intel")?, (s(&t["arm"]["bin"])?, s(&t["intel"]["bin"])?))));
        MADE.lock().unwrap().insert(key, made);
        Some(made)
    }).collect()
}
/// What has to be on the Mac for a language and isn't, with where to get it.
pub fn lacks(lang: &str) -> Option<(String, String)> {
    each("needs").into_iter().filter(|(_, n)| has(&n["languages"], lang)).find(|(_, n)| n["program"].as_str().is_some_and(|p| config::which(p).is_none())).map(|(_, n)| (n["say"].as_str().unwrap_or("").into(), n["url"].as_str().filter(|u| u.starts_with("https://")).unwrap_or("").into()))
}

// ---- debuggers ----

fn debugger(t: &str) -> Option<(Arc<Kit>, Value)> { each("debuggers").into_iter().find(|(_, d)| d["type"] == t) }
pub fn debugs(t: &str) -> Option<&'static str> { debugger(t).map(|_| keep(t)) }
/// The nearest folder above a file that has one of these files in it.
fn project(from: &Path, marks: &[String]) -> Option<PathBuf> { from.ancestors().find(|d| marks.iter().any(|m| d.join(m).is_file())).map(Path::to_path_buf) }
/// Whether a debugger is for a project: some need a word in a file, as Flutter's does in pubspec.yaml.
fn suits(d: &Value, dir: &Path) -> bool { let f = &d["if"]; f.is_null() || f["file"].as_str().and_then(|n| std::fs::read_to_string(dir.join(n)).ok()).is_some_and(|t| f["has"].as_str().is_some_and(|h| t.contains(h))) }
/// A configuration for a file, or for a folder.
pub fn guess(file: Option<(&Path, &str)>, roots: &[PathBuf]) -> Option<Value> {
    let mut all = each("debuggers");
    // One that is only for some projects knows them better than one for all.
    all.sort_by_key(|(_, d)| d["if"].is_null());
    let made = |d: &Value, dir: PathBuf, file: Option<&Path>| {
        let test = file.filter(|f| d["test"]["ends"].as_str().is_some_and(|e| f.to_string_lossy().ends_with(e)));
        let main = d["program"].as_str().map(|p| dir.join(p.replace("${folder}", &name_of(&dir)))).filter(|p| p.is_file());
        // An app starts at its main file, whichever of its files is open.
        let p = test.map(Path::to_path_buf).or(if d["app"] == true { main.clone() } else { None }).or(file.map(Path::to_path_buf)).or(main)?;
        Some(json!({"name": if test.is_some() { name_of(&p) } else { name_of(&dir) }, "type": d["type"], "request": "launch", "program": p, "cwd": dir}))
    };
    if let Some((f, lang)) = file {
        for (_, d) in all.iter().filter(|(_, d)| has(&d["languages"], lang)) {
            let dir = project(f, &words(&d["marks"]));
            if dir.is_none() && d["app"] == true { continue; }
            let dir = dir.unwrap_or_else(|| f.parent().unwrap_or(f).into());
            if suits(d, &dir) { return made(d, dir, Some(f)); }
        }
        if lang != "text" && all.iter().any(|(_, d)| has(&d["languages"], lang)) { return None; }
    }
    roots.iter().find_map(|r| all.iter().filter(|(_, d)| words(&d["marks"]).iter().any(|m| r.join(m).is_file()) && suits(d, r)).find_map(|(_, d)| made(d, r.clone(), None)))
}
fn name_of(p: &Path) -> String { p.file_name().unwrap_or_default().to_string_lossy().into() }
/// Puts what was chosen, such as a device, where the manifest says. A list whose choice wasn't made is left out.
fn fill(v: &Value, id: &str) -> Option<Value> {
    Some(match v {
        Value::String(s) => match s.strip_prefix("${choice:").and_then(|s| s.strip_suffix('}')) { Some(c) => json!(choice(id, c)?), None => v.clone() },
        Value::Array(a) => Value::Array(a.iter().map(|x| fill(x, id)).collect::<Option<_>>()?),
        Value::Object(o) => Value::Object(o.iter().filter_map(|(k, x)| Some((k.clone(), fill(x, id)?))).collect()),
        v => v.clone(),
    })
}
/// Whether this event says that the tests have ended.
pub fn over(t: &str, event: &str, body: &Value) -> bool { debugger(t).is_some_and(|(_, d)| { let o = &d["test"]["over"]; o["event"] == event && o["type"] == body["type"] }) }
pub fn prepare(t: &str, c: &Value, a: &mut Map<String, Value>, env: Map<String, Value>) -> Result<std::process::Command, dap::No> {
    let (k, d) = debugger(t).ok_or_else(|| dap::No::Because(format!("The extension for \"{t}\" isn't here any more")))?;
    let test = c["program"].as_str().zip(d["test"]["ends"].as_str()).is_some_and(|(p, e)| p.ends_with(e));
    let run = words(if test { &d["test"]["run"] } else { &d["run"] });
    let Some(name) = run.first() else { return Err(dap::No::Because(format!("{} doesn't say what to run", k.name))) };
    let p = config::which(name).or_else(|| find(name)).ok_or_else(|| dap::No::Because(each("needs").iter().find(|(_, n)| n["program"] == **name).and_then(|(_, n)| n["say"].as_str().map(String::from)).unwrap_or_else(|| format!("{name} isn't installed"))))?;
    if !test && let Some(Value::Object(m)) = fill(&d["args"], &k.id) { for (x, v) in m { a.entry(x).or_insert(v); } }
    if !env.is_empty() { a.insert("env".into(), Value::Object(env)); }
    a.remove("console");
    let mut cmd = config::command(p);
    cmd.args(&run[1..]);
    if let Some(d) = a.get("cwd").and_then(Value::as_str).filter(|d| Path::new(d).is_dir()) { cmd.current_dir(d); }
    Ok(cmd)
}

// ---- choices and commands ----

fn choice(id: &str, name: &str) -> Option<String> { config::load_state()["chosen"][id][name]["value"].as_str().map(String::from) }
/// What a program lists, as names, details and values.
fn listed(c: &Value) -> Result<Vec<(String, String, String)>, String> {
    let run = words(&c["run"]);
    let p = run.first().and_then(|n| config::which(n).or_else(|| find(n))).ok_or("the program for that isn't installed")?;
    let o = config::command(p).args(&run[1..]).current_dir(config::home()).output().map_err(|e| e.to_string())?;
    let t = String::from_utf8_lossy(&o.stdout);
    // Some print news before their answer.
    let v: Value = t.find('[').and_then(|i| serde_json::from_str(&t[i..]).ok()).ok_or_else(|| String::from_utf8_lossy(&o.stderr).lines().next().unwrap_or("it gave no list").to_string())?;
    let s = |x: &Value, k: &str| x[c[k].as_str().unwrap_or("")].as_str().unwrap_or("").to_string();
    Ok(v.as_array().into_iter().flatten().map(|x| (s(x, "name"), s(x, "detail"), s(x, "value"))).filter(|x| !x.2.is_empty()).collect())
}
impl Workspace {
    /// The commands that these add to the palette.
    pub fn kit_commands(&self, cx: &App) -> Vec<(String, Act)> {
        let mut v: Vec<(String, Act)> = vec![];
        let session = self.debug.kit();
        for (k, c) in each("commands") {
            let Some(title) = c["title"].as_str().map(String::from) else { continue };
            if let Some(ask) = c["ask"].as_str().map(String::from) {
                // Something for a program that is being debugged.
                if session == c["type"].as_str() && session.is_some() { v.push((title, Rc::new(move |w, _, cx| w.kit_ask(&ask, "manual", cx)))); }
            } else if let Some(n) = c["choose"].as_str().map(String::from) {
                v.push((title, Rc::new(move |w, window, cx| w.kit_choose(&k, &n, None, window, cx))));
            } else if c["run"].is_array() {
                let marks = words(&c["marks"]);
                let Some(dir) = self.kit_folder(&marks, cx) else { continue };
                let run = words(&c["run"]);
                v.push((title, Rc::new(move |w, window, cx| {
                    let Some(p) = config::which(&run[0]).or_else(|| find(&run[0])) else { return w.toast(format!("{} isn't installed", run[0]), true, cx) };
                    w.start_terminal(&dir, Some((p.display().to_string(), run[1..].to_vec())), window, cx);
                })));
            }
        }
        v
    }
    /// The project of the open file, or else a folder of the workspace that is one.
    fn kit_folder(&self, marks: &[String], cx: &App) -> Option<PathBuf> {
        if marks.is_empty() { return self.roots.first().cloned(); }
        let open = self.editor().and_then(|e| e.read(cx).buf.borrow().path.clone());
        open.and_then(|p| project(&p, marks)).or_else(|| self.roots.iter().find(|r| marks.iter().any(|m| r.join(m).is_file())).cloned())
    }
    /// Lets one be chosen from what a program lists, and then goes on.
    fn kit_choose(&mut self, k: &Arc<Kit>, name: &str, then: Option<Act>, window: &mut Window, cx: &mut Context<Self>) {
        let c = k.said["choices"][name].clone();
        if !c.is_object() { return; }
        let (id, name, hint) = (k.id.clone(), name.to_string(), c["title"].as_str().unwrap_or("Choose one").to_string());
        self.toast(c["wait"].as_str().unwrap_or("Looking…"), false, cx);
        let work = cx.background_spawn(async move { listed(&c) });
        cx.spawn_in(window, async move |this, cx| {
            let r = work.await;
            let _ = this.update_in(cx, |w, window, cx| {
                let v = match r { Ok(v) if v.is_empty() => return w.toast("None was found", true, cx), Ok(v) => v, Err(e) => return w.toast(format!("That didn't work: {e}"), true, cx) };
                let now = choice(&id, &name);
                let items = v.into_iter().map(|(label, detail, value)| {
                    let (id, name, then, l2) = (id.clone(), name.clone(), then.clone(), label.clone());
                    let detail = if now.as_ref() == Some(&value) { format!("{detail}  chosen") } else { detail };
                    Item::new(label, detail, Pic::None, Rc::new(move |w, window, cx| {
                        let mut s = config::load_state();
                        s["chosen"][&id][&name] = json!({"name": l2, "value": value});
                        config::save_state(&s);
                        if let Some(t) = &then { t(w, window, cx); } else { w.toast(format!("From now on: {l2}"), false, cx); }
                    }))
                }).collect();
                Palette::choose(w, &hint, items, window, cx);
            });
        }).detach();
    }
    /// Whether something must be chosen before a debugger can start. It is asked for then, and `then` goes on.
    pub fn kit_first(&mut self, c: &Value, then: Act, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some((k, d)) = debugger(c["type"].as_str().unwrap_or("")) else { return false };
        if !c["toolArgs"].is_null() || c["program"].as_str().zip(d["test"]["ends"].as_str()).is_some_and(|(p, e)| p.ends_with(e)) { return false; }
        let Some(n) = d["first"].as_str().filter(|n| choice(&k.id, n).is_none()).map(String::from) else { return false };
        self.kit_choose(&k, &n, Some(then), window, cx);
        true
    }
    /// Asks the debugger for something of its own, such as Flutter's hot reload.
    fn kit_ask(&mut self, what: &str, why: &str, cx: &mut Context<Self>) {
        let Some(q) = self.debug.ask_kit(what, json!({"reason": why})) else { return };
        cx.spawn(async move |this, cx| if let Err(e) = q.await { let _ = this.update(cx, |w, cx| w.toast(format!("That didn't work: {e}"), true, cx)); }).detach();
    }
    /// A file was saved: a running program may want to take the change in.
    pub fn kit_saved(&mut self, lang: &str, cx: &mut Context<Self>) {
        let Some((_, d)) = self.debug.kit().and_then(debugger) else { return };
        let on = d["saved"]["setting"].as_str().is_none_or(|s| crate::config::Settings::get(cx).bool(s, true));
        if let Some(a) = d["saved"]["ask"].as_str().filter(|_| on && has(&d["languages"], lang)).map(String::from) {
            // Files saved together count as one.
            self.debug.soon = cx.spawn(async move |this, cx| { cx.background_executor().timer(Duration::from_millis(150)).await; let _ = this.update(cx, |w, cx| w.kit_ask(&a, "save", cx)); });
        }
    }
    /// Looks again which of these may run, and starts or stops their servers.
    pub fn kits_turned(&mut self, cx: &mut Context<Self>) {
        learn(cx.global());
        let ours: Vec<&'static str> = KITS.lock().unwrap().iter().flat_map(|k| k.said["servers"].as_array().cloned().unwrap_or_default()).filter_map(|s| s["name"].as_str().map(keep)).collect();
        let names: Vec<&'static str> = self.servers.keys().map(|k| k.0).chain(ours).collect();
        for n in names {
            if server(n).is_some() { self.dead_no_more(n); continue; }
            // Only those that came from one of these are let go.
            if !self.kits.contains(n) { continue; }
            self.kits.remove(n);
            self.servers.retain(|k, _| k.0 != n);
            let had: Vec<PathBuf> = self.diags.iter().filter(|(_, v)| v.iter().any(|d| d.by == n)).map(|(p, _)| p.clone()).collect();
            for p in had { self.note(lsp::Note::Diagnostics(n, p, vec![]), cx); }
            for e in self.editors() { e.update(cx, |e, cx| if e.server.as_ref().is_some_and(|s| s.name == n) { e.server = None; cx.notify(); }); }
        }
        for (_, s) in each("servers") { if let Some(n) = s["name"].as_str() { self.kits.insert(keep(n)); } }
        for e in self.editors() { self.serve(&e, cx); }
    }
    /// Asks for leave where one of these isn't from the library, and says what a language still needs.
    pub fn kit_serve(&mut self, lang: &str, cx: &mut Context<Self>) {
        let waits = KITS.lock().unwrap().iter().find(|k| !k.on && extensions::leave(&k.id).is_none() && ["servers", "debuggers"].iter().any(|p| k.said[*p].as_array().is_some_and(|a| a.iter().any(|x| has(&x["languages"], lang))))).cloned();
        if let Some(k) = waits { return self.ask_leave(&k.id, &k.name, None, cx); }
        if let Some((say, url)) = lacks(lang) && self.lint.complained.insert(say.clone()) { self.toast(if url.is_empty() { say } else { format!("{say}: {url}") }, false, cx); }
    }
}

#[cfg(test)]
pub fn try_out(m: Value) { KITS.lock().unwrap().push(Arc::new(Kit { id: "t.t".into(), name: "T".into(), on: true, said: m["kalpa"].clone(), defaults: Map::from_iter([("dart.lineLength".to_string(), json!(80)), ("dart.a.b".to_string(), json!(1))]) })); }
#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;
    #[test]
    fn a_manifest_is_enough() {
        for n in ["dart", "flutter"] { try_out(config::read_jsonc(&Path::new(env!("CARGO_MANIFEST_DIR")).join("library").join(format!("kalpa.{n}")).join("package.json")).unwrap()); }
        assert_eq!(lsp::servers_for("dart").iter().map(|s| (s.0, s.2)).collect::<Vec<_>>(), [("dart", "dart")]);
        assert!(lsp::servers_for("dart")[0].1.starts_with(&["language-server"]) && std::ptr::eq(lsp::servers_for("dart"), lsp::servers_for("dart")));
        USER.lock().unwrap().insert("dart.lineLength".into(), json!(100));
        let s = settings("dart", "dart").unwrap();
        assert_eq!((&s["lineLength"], &s["a"]["b"], settings("other", "dart")), (&json!(100), &json!(1), None));
        let d = std::env::temp_dir().join(format!("kalpa-kit-{}", std::process::id()));
        let put = |p: &str, t: &str| { let f = d.join(p); std::fs::create_dir_all(f.parent().unwrap()).unwrap(); std::fs::write(f, t).unwrap(); };
        put("app/pubspec.yaml", "dependencies:\n  flutter:\n    sdk: flutter\n"); put("app/lib/main.dart", ""); put("app/lib/x.dart", ""); put("app/test/a_test.dart", "");
        put("cli/pubspec.yaml", "name: cli\n"); put("cli/bin/cli.dart", ""); put("cli/bin/y.dart", ""); put("lone/z.dart", "");
        let g = |f: &str| guess(Some((&d.join(f), "dart")), &[]).map(|c| (c["type"].as_str().unwrap().to_string(), Path::new(c["program"].as_str().unwrap()).strip_prefix(&d).unwrap().display().to_string()));
        let v = [g("app/lib/x.dart"), g("app/test/a_test.dart"), g("cli/bin/y.dart"), g("lone/z.dart")];
        let folder = guess(None, &[d.join("cli")]).map(|c| c["program"].as_str().unwrap().ends_with("bin/cli.dart"));
        std::fs::remove_dir_all(&d).unwrap();
        assert_eq!(v.map(|x| x.unwrap()), [("flutter", "app/lib/main.dart"), ("flutter", "app/test/a_test.dart"), ("dart", "cli/bin/y.dart"), ("dart", "lone/z.dart")].map(|(a, b)| (a.to_string(), b.to_string())));
        assert_eq!(folder, Some(true));
        assert!(debugs("flutter").is_some() && debugs("nope").is_none());
    }
}
