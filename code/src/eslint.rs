//! ESLint. As with Tailwind, the language server that comes with the extension runs in this same program, beside the server of the
//! file's language, in projects that have ESLint set up. It uses the project's own ESLint.
use crate::{config::{self, Settings}, editor::{Editor, lsp_range}, extensions::{self, Extension, Installed}, host, lsp, workspace::Workspace};
use gpui::*;
use serde_json::{Map, Value, json};
use std::{collections::{HashMap, HashSet}, path::{Path, PathBuf}, rc::Rc, sync::{LazyLock, Mutex}, time::Duration};

pub const ID: &str = "dbaeumer.vscode-eslint";
/// The extension has its own table of defaults, so this one isn't in ours.
pub const WHEN: &str = "eslint.run";
pub const NAME: &str = "eslint";
/// These start it. The others that ESLint may know are checked once it runs anyway.
const MAIN: &[&str] = &["javascript", "javascriptreact", "typescript", "typescriptreact", "vue", "svelte", "astro"];
const PROBE: &[&str] = &["astro", "civet", "javascript", "javascriptreact", "typescript", "typescriptreact", "html", "mdx", "vue", "markdown", "json", "jsonc", "css", "glimmer-js", "glimmer-ts", "svelte", "graphql"];

/// What the server is told when it asks how to treat a file.
#[derive(Default)]
struct Told { user: Map<String, Value>, roots: Vec<PathBuf>, langs: HashMap<PathBuf, String>, /// Files that the project's ESLint can't read.
    not: HashSet<PathBuf> }
static TOLD: LazyLock<Mutex<Told>> = LazyLock::new(Default::default);
impl Told {
    fn get(&self, key: &str, or: Value) -> Value { self.user.get(&format!("eslint.{key}")).filter(|v| !v.is_null()).cloned().unwrap_or(or) }
    fn validate(&self, lang: &str, p: &Path) -> &'static str {
        if self.get("enable", json!(true)) == false { return "off"; }
        let has = |v: &Value| v.as_array().is_some_and(|a| a.iter().any(|x| x == lang || x["language"] == lang));
        if let v @ Value::Array(_) = self.get("validate", Value::Null) { return if has(&v) { "on" } else { "off" }; }
        if self.not.contains(p) { return "off"; }
        if self.user.get("eslint.probe").map_or(PROBE.contains(&lang), has) { "probe" } else { "off" }
    }
    /// The folder that ESLint works in for a file: the longest that fits.
    fn works_in(&self, p: &Path, root: &Path) -> Value {
        let (mut best, mut mode): (Option<(PathBuf, bool)>, Value) = (None, Value::Null);
        for d in self.get("workingDirectories", Value::Null).as_array().into_iter().flatten() {
            if d["mode"].is_string() { mode = d.clone(); continue; }
            let stay = d["!cwd"] == true || d["changeProcessCWD"] == false;
            let found = if let Some(s) = d.as_str().or(d["directory"].as_str()) { Some(root.join(s)).filter(|f| p.starts_with(f)) }
                else if let Some(g) = d["pattern"].as_str() && let Ok(g) = globset::GlobBuilder::new(&root.join(g).to_string_lossy()).literal_separator(true).build() { let g = g.compile_matcher(); p.ancestors().skip(1).find(|a| g.is_match(a) || g.is_match(a.join(""))).map(PathBuf::from) }
                else { None };
            if let Some(f) = found && best.as_ref().is_none_or(|b| f.as_os_str().len() > b.0.as_os_str().len()) { best = Some((f, stay)); }
        }
        match best { Some((d, stay)) => json!({"directory":d,"!cwd":stay}), None => mode }
    }
    fn answer(&self, p: &Path) -> Value {
        let lang = self.langs.get(p).cloned().unwrap_or_default();
        let root = self.roots.iter().filter(|r| p.starts_with(r)).max_by_key(|r| r.as_os_str().len());
        let g = |k: &str, or: Value| self.get(k, or);
        let mut v = json!({"validate":self.validate(&lang, p),"packageManager":g("packageManager", json!("npm")),"useESLintClass":g("useESLintClass", json!(false)),"useRealpaths":g("useRealpaths", json!(false)),
            "codeActionOnSave":{"mode":g("codeActionsOnSave.mode", json!("all")),"options":g("codeActionsOnSave.options", json!({}))},"format":g("format.enable", json!(false)),"quiet":g("quiet", json!(false)),
            "bulkSuppression":{"enable":g("bulkSuppression.enable", json!(false)),"severity":g("bulkSuppression.severity", json!("info"))},"onIgnoredFiles":g("onIgnoredFiles", json!("off")),"options":g("options", json!({})),
            "rulesCustomizations":g("rules.customizations", json!([])),"run":g("run", json!("onType")),"problems":{"shortenToSingleLine":g("problems.shortenToSingleLine", json!(false))},"nodePath":g("nodePath", Value::Null),
            "codeAction":{"disableRuleComment":g("codeAction.disableRuleComment", json!({"enable":true,"location":"separateLine","commentStyle":"line"})),"showDocumentation":g("codeAction.showDocumentation", json!({"enable":true}))}});
        let mut put = |k: &str, x: Value| if !x.is_null() { v[k] = x; };
        put("useFlatConfig", g("useFlatConfig", Value::Null));
        if g("experimental.useFlatConfig", Value::Null) == true { put("experimental", json!({"useFlatConfig":true})); }
        if let Some(r) = g("codeActionsOnSave.rules", Value::Null).as_array() { v["codeActionOnSave"]["rules"] = json!(r); }
        if let Some(r) = root {
            v["workspaceFolder"] = json!({"name":r.file_name().unwrap_or_default().to_string_lossy(),"uri":lsp::uri(r)});
            let w = self.works_in(p, r);
            if !w.is_null() { v["workingDirectory"] = w; }
        }
        v
    }
}
pub fn settings(item: &Value) -> Value { TOLD.lock().unwrap().answer(&item["scopeUri"].as_str().and_then(lsp::from_uri).unwrap_or_default()) }

const MISSING: &str = "This project uses ESLint, but it isn't installed here. Run your package manager's install, such as npm install, and then \"ESLint: Restart ESLint Server\"";
/// Whether a file's project has ESLint itself, where Node would look for it.
fn has_it(file: &Path) -> bool { file.ancestors().skip(1).any(|d| d.join("node_modules/eslint/package.json").is_file() || d.join(".pnp.cjs").is_file()) }
/// Whether a file could be what says that a project uses ESLint.
fn tells(p: &Path) -> bool { let n = p.file_name().map(|n| n.to_string_lossy()).unwrap_or_default(); n == "package.json" || set_up(&n) }
fn set_up(name: &str) -> bool { name.starts_with("eslint.config.") || name.starts_with(".eslintrc") }
pub fn uses(root: &Path) -> bool {
    crate::tailwind::any_file(root, |name, p| set_up(name) || name == "package.json" && std::fs::metadata(p).is_ok_and(|m| m.len() < 512 << 10) && std::fs::read_to_string(p).is_ok_and(|t| t.contains("\"eslint\"") || t.contains("\"eslintConfig\"")))
}
/// Whether the server should hear that a file changed.
pub fn minds(p: &Path) -> bool { tells(p) || p.file_name().is_some_and(|n| n == ".eslintignore") }

/// What the server asks or says beyond the usual. Gives the answer, and what the window should do.
pub fn hears(method: &str, params: &Value) -> Option<lsp::Note> {
    let file = params["textDocument"]["uri"].as_str().or(params["uri"].as_str()).and_then(lsp::from_uri);
    match method {
        "eslint/probeFailed" => { if let Some(p) = file { TOLD.lock().unwrap().not.insert(p); } None }
        "eslint/openDoc" => params["url"].as_str().filter(|u| u.starts_with("https://")).map(|u| lsp::Note::Open(u.into())),
        "eslint/noLibrary" => Some(lsp::Note::Trouble(MISSING.into())),
        "eslint/status" if params["state"] == 3 => Some(lsp::Note::Trouble("ESLint couldn't check this file. Why is in the Output panel, under Language servers".into())),
        _ => None,
    }
}

#[derive(Default)]
pub struct Lint { /// Whether each folder uses ESLint. Nothing while it is being looked at.
    uses: HashMap<PathBuf, Option<bool>>, from: Option<PathBuf>, /// What it already complained about.
    pub complained: HashSet<String> }

fn installed(cx: &App) -> Option<(Rc<Extension>, PathBuf)> {
    let e = cx.global::<Installed>().0.iter().find(|e| e.id() == ID)?.clone();
    let s = e.dir.join("server/out/eslintServer.js");
    s.is_file().then_some((e, s))
}
/// Whether saving should make ESLint's fixes, which VS Code can be told in more than one way.
pub fn on_save(user: &Map<String, Value>) -> bool {
    let yes = |v: &Value| v == true || v == "always" || v == "explicit";
    match user.get("editor.codeActionsOnSave") {
        Some(Value::Array(a)) => a.iter().any(|x| x == "source.fixAll.eslint" || x == "source.fixAll"),
        Some(v) => v.get("source.fixAll.eslint").or(v.get("source.fixAll")).is_some_and(yes),
        None => user.get("eslint.autoFixOnSave").is_some_and(yes),
    }
}
impl Workspace {
    /// Gives a file the server, if its project uses ESLint and the extension may run.
    pub fn lint(&mut self, e: &Entity<Editor>, cx: &mut Context<Self>) {
        let (path, lang) = { let r = e.read(cx); if r.lint.is_some() || r.read_only { return; } let b = r.buf.borrow(); (b.path.clone(), crate::theme::lang_id(&b.lang).to_string()) };
        let Some(path) = path else { return };
        if self.dead.contains(NAME) || !Settings::get(cx).bool("kalpa.languageServers", true) { return; }
        let Some((ext, script)) = installed(cx) else { return };
        let Some(top) = self.roots.iter().find(|r| path.starts_with(r)).cloned() else { return };
        let asked = matches!(Settings::get(cx).map.get("eslint.validate"), Some(Value::Array(a)) if a.iter().any(|x| *x == lang || x["language"] == lang));
        let runs = self.servers.contains_key(&(NAME, top.clone()));
        if !MAIN.contains(&&*lang) && !asked && !runs { return; }
        {
            let mut t = TOLD.lock().unwrap();
            (t.user, t.roots) = (Settings::get(cx).map.clone(), self.roots.clone());
            t.langs.insert(path.clone(), lang.clone());
            if t.validate(&lang, &path) == "off" { return; }
        }
        match self.lint.uses.get(&top) {
            Some(Some(true)) => {}
            Some(_) => return,
            None => {
                self.lint.uses.insert(top.clone(), None);
                cx.spawn(async move |this, cx| {
                    let yes = cx.background_spawn({ let top = top.clone(); async move { uses(&top) } }).await;
                    let _ = this.update(cx, |w, cx| { w.lint.uses.insert(top, Some(yes)); if yes { w.lint_all(cx); } });
                }).detach();
                return;
            }
        }
        match extensions::leave(ID) { Some(true) => {} Some(false) => return, None => return self.ask_leave(ID, &ext.name(), None, cx) }
        let s = match self.servers.get(&(NAME, top.clone())) { Some(s) => s.clone(), None => {
            self.lint.from = Some(script.clone());
            let Ok(me) = std::env::current_exe() else { return };
            let mut c = config::command(me);
            c.args([host::NODE, &host::version()]).arg(&script).arg("--stdio");
            match lsp::Server::start_as(NAME, c, &top, self.notes.clone()) {
                Ok(s) => { self.servers.insert((NAME, top), s.clone()); s }
                Err(err) => { self.dead.insert(NAME); return self.toast(err.to_string(), true, cx); }
            }
        } };
        let (text, v) = { let b = e.read(cx).buf.borrow(); s.news(&path, b.version); (b.rope.to_string(), b.version + 1) };
        s.notify("textDocument/didOpen", json!({"textDocument":{"uri":lsp::uri(&path),"languageId":lang,"version":v,"text":text}}));
        e.update(cx, |e, _| e.lint = Some(s));
        // The server says nothing of it for the files that it only tries.
        if MAIN.contains(&&*lang) && !matches!(Settings::get(cx).map.get("eslint.nodePath"), Some(Value::String(p)) if !p.is_empty()) {
            let here = cx.background_spawn(async move { has_it(&path) });
            cx.spawn(async move |this, cx| if !here.await { let _ = this.update(cx, |w, cx| w.note(lsp::Note::Trouble(MISSING.into()), cx)); }).detach();
        }
        self.pull_errors(cx);
    }
    pub fn lint_here(&self) -> bool { self.lint.from.is_some() }
    pub fn lint_all(&mut self, cx: &mut Context<Self>) {
        // Those that start it come first, so that the others find it.
        let mut v = self.editors();
        v.sort_by_key(|e| !MAIN.contains(&crate::theme::lang_id(&e.read(cx).buf.borrow().lang)));
        for e in v { self.lint(&e, cx); }
    }
    /// Looks again whether the extension is here and allowed, and starts or stops its servers.
    pub fn lint_turned(&mut self, cx: &mut Context<Self>) {
        let now = installed(cx).filter(|_| extensions::leave(ID) == Some(true)).map(|i| i.1);
        if self.lint.from.is_some() && self.lint.from != now { self.lint_ends(cx); }
        self.dead_no_more(NAME);
        self.lint_all(cx);
    }
    fn lint_ends(&mut self, cx: &mut Context<Self>) {
        self.lint.from = None;
        self.lint.complained.clear();
        self.servers.retain(|k, _| k.0 != NAME);
        let had: Vec<PathBuf> = self.diags.iter().filter(|(_, v)| v.iter().any(|d| d.by == NAME)).map(|(p, _)| p.clone()).collect();
        for p in had { self.note(lsp::Note::Diagnostics(NAME, p, vec![]), cx); }
        for e in self.editors() { e.update(cx, |e, cx| { e.lint = None; cx.notify(); }); }
    }
    pub fn lint_again(&mut self, cx: &mut Context<Self>) { self.lint_ends(cx); self.lint.uses.clear(); TOLD.lock().unwrap().not.clear(); self.dead_no_more(NAME); self.lint_all(cx); }
    pub fn lint_settings(&mut self, cx: &mut Context<Self>) {
        if self.lint.from.is_none() { return; }
        let new = Settings::get(cx).map.clone();
        let own = |m: &Map<String, Value>| m.iter().filter(|(k, _)| k.starts_with("eslint.")).map(|(k, v)| (k.clone(), v.clone())).collect::<Vec<_>>();
        { let mut t = TOLD.lock().unwrap(); let same = own(&t.user) == own(&new); t.user = new; if same { return; } t.not.clear(); }
        for (k, s) in &self.servers { if k.0 == NAME { s.notify("workspace/didChangeConfiguration", json!({"settings":{}})); } }
        self.lint_all(cx);
        self.pull_errors(cx);
    }
    /// A project may start to use ESLint while it is open.
    pub fn lint_files(&mut self, v: &[(PathBuf, crate::watch::Fate)], cx: &mut Context<Self>) {
        let n = self.lint.uses.len();
        self.lint.uses.retain(|r, yes| *yes != Some(false) || !v.iter().any(|(p, _)| p.starts_with(r) && tells(p)));
        if v.iter().any(|(p, _)| tells(p)) { TOLD.lock().unwrap().not.clear(); self.lint.complained.clear(); }
        if self.lint.uses.len() != n { self.lint_all(cx); }
    }
}
impl Editor {
    /// Makes every fix that ESLint is sure of.
    pub fn fix_all(&mut self, cx: &mut Context<Self>) -> Task<()> {
        let Some((s, p)) = self.lint.clone().zip(self.buf.borrow().path.clone()) else { return Task::ready(()) };
        self.sync(&s);
        let (v, end) = { let b = self.buf.borrow(); (b.version, b.to_lsp(b.len())) };
        let r = s.request("textDocument/codeAction", json!({"textDocument":{"uri":lsp::uri(&p)},"range":{"start":{"line":0,"character":0},"end":{"line":end.0,"character":end.1}},"context":{"diagnostics":[],"only":["source.fixAll.eslint"],"triggerKind":1}}));
        let wait = cx.background_executor().timer(Duration::from_secs(6));
        cx.spawn(async move |this, cx| {
            let futures::future::Either::Left((a, _)) = futures::future::select(r, wait).await else { return };
            let a = a.unwrap_or_default();
            let _ = this.update(cx, |e, cx| {
                if e.buf.borrow().version != v { return; }
                let edits: Vec<_> = { let b = e.buf.borrow(); a.as_array().into_iter().flatten().flat_map(|a| a["edit"]["documentChanges"].as_array().into_iter().flatten()).filter(|d| d["textDocument"]["uri"].as_str().and_then(lsp::from_uri).as_ref() == Some(&p)).flat_map(|d| d["edits"].as_array().into_iter().flatten())
                    .filter_map(|x| Some((lsp_range(&b, &x["range"]), x["newText"].as_str()?.to_string()))).collect() };
                if !edits.is_empty() { e.apply(edits, cx); }
            });
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;
    fn told(v: Value) -> Told { Told { user: v.as_object().unwrap().clone(), roots: vec!["/w".into()], langs: HashMap::from([("/w/pk/a/x.ts".into(), "typescript".into())]), not: Default::default() } }
    #[test]
    fn knows_what_to_check() {
        let p = Path::new("/w/pk/a/x.ts");
        let v = |s: Value, l: &str| told(s).validate(l, p);
        assert_eq!((v(json!({}), "typescript"), v(json!({}), "rust"), v(json!({"eslint.enable":false}), "typescript")), ("probe", "off", "off"));
        assert_eq!((v(json!({"eslint.validate":["vue",{"language":"typescript"}]}), "typescript"), v(json!({"eslint.validate":["vue"]}), "typescript")), ("on", "off"));
        let mut t = told(json!({})); t.not.insert(p.into());
        assert_eq!(t.validate("typescript", p), "off");
        let a = told(json!({"eslint.run":"onSave","eslint.useFlatConfig":true})).answer(p);
        assert_eq!((&a["validate"], &a["run"], &a["useFlatConfig"], &a["workspaceFolder"]["uri"], a.get("workingDirectory")), (&json!("probe"), &json!("onSave"), &json!(true), &json!("file:///w"), None));
    }
    #[test]
    fn finds_the_working_folder() {
        let w = |v: Value| told(json!({"eslint.workingDirectories":v})).answer(Path::new("/w/pk/a/x.ts"))["workingDirectory"].clone();
        assert_eq!(w(json!(["pk", "pk/a", "other"])), json!({"directory":"/w/pk/a","!cwd":false}));
        assert_eq!(w(json!([{"pattern":"pk/*","!cwd":true}]))["directory"], "/w/pk/a");
        assert_eq!((w(json!([{"mode":"auto"}])), w(json!(["other"]))), (json!({"mode":"auto"}), Value::Null));
    }
    #[test]
    fn knows_when_to_fix() {
        for (v, want) in [(json!({}), false), (json!({"editor.codeActionsOnSave":{"source.fixAll.eslint":"explicit"}}), true), (json!({"editor.codeActionsOnSave":{"source.fixAll.eslint":"never","source.fixAll":true}}), false), (json!({"editor.codeActionsOnSave":["source.fixAll"]}), true)] { assert_eq!(on_save(v.as_object().unwrap()), want, "{v}"); }
    }
}
