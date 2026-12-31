//! Tailwind CSS. Its language server is a script that comes with the extension. It runs in this same program (see `host::script`), beside
//! the server of the file's language, and only for projects that use Tailwind. The rest of the extension isn't needed.
use crate::{buffer::Zone, config::{self, Settings}, editor::Editor, extensions::{self, Extension, Installed}, host, lsp, plugins::{Layer, Look}, workspace::Workspace};
use gpui::*;
use serde_json::{Map, Value, json};
use std::{collections::{BTreeMap, HashMap}, path::{Path, PathBuf}, rc::Rc, sync::Mutex, time::Duration};

pub const ID: &str = "bradlc.vscode-tailwindcss";
pub const NAME: &str = "tailwindcss";
/// Marks for colours have numbers from here on, above all those of extensions.
pub const TINT: u64 = 1 << 60;
/// Where class names are written.
const LANGS: &[&str] = &["html", "css", "scss", "less", "sass", "postcss", "tailwindcss", "javascript", "javascriptreact", "typescript", "typescriptreact", "vue", "svelte", "astro", "php", "blade", "twig", "erb", "handlebars", "mdx", "liquid", "nunjucks", "templ", "elixir", "phoenix-heex", "html-eex", "eex", "ejs", "django-html", "razor", "aspnetcorerazor", "slim", "jade", "mustache", "reason", "rescript"];

/// What the server is told when it asks for the settings.
static ANSWERS: Mutex<Value> = Mutex::new(Value::Null);
pub fn settings(section: &str) -> Value { ANSWERS.lock().unwrap()[section].clone() }
/// The settings of the extension as one tree, with those of the user in place of its own.
fn answers(manifest: &Value, user: &Map<String, Value>) -> Value {
    let mut all = json!({"editor": {"tabSize": user.get("editor.tabSize").cloned().unwrap_or(json!(4))}, "tailwindCSS": {}});
    let c = &manifest["contributes"]["configuration"];
    let own = c.as_array().map_or(vec![c], |a| a.iter().collect()).into_iter().filter_map(|c| c["properties"].as_object()).flatten().map(|(k, v)| (k, &v["default"]));
    // Looks through every class there is for a shorter way to write one. That takes longer than all the rest together, so it waits to be asked for.
    let off = ("tailwindCSS.lint.suggestCanonicalClasses".to_string(), json!("ignore"));
    for (k, v) in own.chain([(&off.0, &off.1)]).chain(user) {
        let Some(path) = k.strip_prefix("tailwindCSS.") else { continue };
        let mut at = &mut all["tailwindCSS"];
        for p in path.split('.') { if !at.is_object() { *at = json!({}); } at = &mut at[p]; }
        *at = v.clone();
    }
    all
}

/// Whether a project has a file that fits, without what packages bring and without reading for ever.
pub fn any_file(root: &Path, mut fits: impl FnMut(&str, &Path) -> bool) -> bool {
    ignore::WalkBuilder::new(root).max_depth(Some(7)).hidden(false).filter_entry(|e| e.file_name() != "node_modules" && e.file_name() != ".git").build().flatten().take(20_000).any(|e| e.file_type().is_some_and(|t| t.is_file()) && fits(&e.file_name().to_string_lossy(), e.path()))
}
/// Whether a project has Tailwind in it. The first sign is enough.
pub fn uses(root: &Path) -> bool {
    any_file(root, |name, p| {
        if !tells(p) { return false; }
        if name != "package.json" && name.starts_with("tailwind.") { return true; }
        if std::fs::metadata(p).map_or(true, |m| m.len() > 512 << 10) { return false; }
        let Ok(t) = std::fs::read_to_string(p) else { return false };
        if name == "package.json" { t.contains("\"tailwindcss\"") || t.contains("\"@tailwindcss/") } else { ["\"tailwindcss", "'tailwindcss", "@tailwind "].iter().any(|s| t.contains(s)) }
    })
}
/// Whether a file could be what says that a project uses Tailwind.
fn tells(p: &Path) -> bool {
    let name = p.file_name().map(|n| n.to_string_lossy()).unwrap_or_default();
    name == "package.json" || name.starts_with("tailwind.") || matches!(p.extension().and_then(|e| e.to_str()), Some("css" | "scss" | "less" | "sass" | "pcss" | "postcss"))
}
/// Whether the server should hear that a file changed.
pub fn minds(p: &Path) -> bool {
    let name = p.file_name().map(|n| n.to_string_lossy()).unwrap_or_default();
    tells(p) || name.contains("tailwind") || matches!(&*name, "package-lock.json" | "yarn.lock" | "pnpm-lock.yaml") || (name.starts_with("tsconfig") || name.starts_with("jsconfig")) && name.ends_with(".json")
}

/// What Tailwind adds to the rules of CSS that begin with an `@`.
pub fn directives() -> impl Iterator<Item = crate::css::Hint> {
    [("apply", "The styles of these classes"), ("theme", "Defines colours, sizes and fonts"), ("utility", "Defines a class of your own"), ("variant", "Styles for a variant, such as hover"), ("custom-variant", "Defines a variant of your own"),
        ("source", "Where else to look for classes"), ("plugin", "Loads a plugin"), ("config", "Loads a configuration in JavaScript"), ("reference", "Uses the theme of another file"), ("tailwind", "Puts the styles of Tailwind here")]
        .into_iter().map(|(n, d)| crate::css::Hint { label: format!("@{n}"), detail: d.into(), kind: 14, insert: n.into(), caret: n.len() })
}
/// What the text before the cursor asks for.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Place { Class, Theme }
/// Whether Tailwind may have something to suggest here. The server knows for sure, and says nothing where it hasn't.
pub fn place(before: &str, lang: &str, zone: Zone) -> Option<Place> {
    if zone == Zone::Comment { return None; }
    if matches!(lang, "css" | "scss" | "less" | "sass" | "postcss" | "tailwindcss") {
        let s = before.rsplit(['{', '}', ';']).next().unwrap_or("").trim_start();
        if ["@apply", "@variant", "@screen"].iter().any(|w| s.strip_prefix(w).is_some_and(|r| r.starts_with(char::is_whitespace))) { return Some(Place::Class); }
        // Inside the last bracket that is still open.
        let mut depth = 0;
        let open = s.char_indices().rev().find(|(_, c)| { match c { ')' => depth += 1, '(' => depth -= 1, _ => {} } depth < 0 })?.0;
        let head = &s[..open];
        return ["theme", "--theme", "--alpha", "--spacing", "screen"].iter().any(|f| head.strip_suffix(f).is_some_and(|r| !r.ends_with(|c: char| c.is_alphanumeric() || c == '-' || c == '_'))).then_some(Place::Theme);
    }
    if zone == Zone::Text { return Some(Place::Class); }
    // In a tag, after a quote that is still open.
    let tag = &before[before.rfind('<')?..];
    if !tag[1..].starts_with(|c: char| c.is_alphabetic()) { return None; }
    let mut quote = None;
    for c in tag.chars() { match quote { Some(q) if q == c => quote = None, None if c == '"' || c == '\'' => quote = Some(c), None if c == '>' => return None, _ => {} } }
    quote.map(|_| Place::Class)
}
/// How many characters before the cursor belong to the name being typed. What comes before a colon is a name of its own, unless the colon is in brackets.
pub fn name(before: &str, place: Place) -> usize {
    let all = before.chars().rev().take_while(|c| !(c.is_whitespace() || matches!(c, '"' | '\'' | '`' | '{' | '}'))).count();
    let s: Vec<char> = before.chars().skip(before.chars().count() - all).collect();
    let (mut depth, mut from) = (0, 0);
    for (i, c) in s.iter().enumerate() { match c { '[' => depth += 1, ']' => depth -= 1, ':' if place == Place::Class && depth <= 0 => from = i + 1, '(' | '.' | ',' if place == Place::Theme => from = i + 1, _ => {} } }
    s.len() - from
}

/// The colours in a file, each with the places it is at.
pub fn tints(v: &Value, at: impl Fn(&Value) -> Option<std::ops::Range<usize>>) -> Vec<(Hsla, Vec<(u32, u32)>)> {
    let mut all: BTreeMap<[u8; 4], Vec<(u32, u32)>> = BTreeMap::new();
    for c in v.as_array().into_iter().flatten() {
        let Some(r) = at(&c["range"]) else { continue };
        let part = |k: &str| (c["color"][k].as_f64().unwrap_or(0.).clamp(0., 1.) * 255.).round() as u8;
        let v = all.entry([part("red"), part("green"), part("blue"), part("alpha")]).or_default();
        if r.start < r.end { v.push((r.start as u32, r.end as u32)); }
    }
    all.into_iter().filter(|(k, _)| k[3] > 0).take(400).map(|(k, mut v)| { v.sort_unstable(); v.dedup(); (rgba(u32::from_be_bytes(k)).into(), v) }).collect()
}
/// A line in the colour under the name.
pub fn layers(editor: u64, v: Vec<(Hsla, Vec<(u32, u32)>)>) -> Vec<Layer> {
    v.into_iter().enumerate().map(|(i, (c, at))| { let l = Look { edge: Some([0., 0., 2., 0.]), edge_color: Some(c), ..Default::default() }; Layer::new(editor, TINT + i as u64, Rc::new([l.clone(), l]), at) }).collect()
}

#[derive(Default)]
pub struct Wind { /// Whether each folder uses Tailwind. Nothing while it is being looked at.
    uses: HashMap<PathBuf, Option<bool>>, /// The extension that the servers came from.
    from: Option<PathBuf> }

/// The extension, if it is here and brings the server.
fn installed(cx: &App) -> Option<(Rc<Extension>, PathBuf)> {
    let e = cx.global::<Installed>().0.iter().find(|e| e.id() == ID)?.clone();
    let s = e.dir.join("dist/tailwindServer.js");
    s.is_file().then_some((e, s))
}
impl Workspace {
    /// Gives a file the server, if its project uses Tailwind and the extension may run.
    pub fn blow(&mut self, e: &Entity<Editor>, cx: &mut Context<Self>) {
        let (path, lang) = { let r = e.read(cx); if r.wind.is_some() || r.read_only { return; } let b = r.buf.borrow(); (b.path.clone(), crate::theme::lang_id(&b.lang).to_string()) };
        let Some(path) = path else { return };
        if self.dead.contains(NAME) || !Settings::get(cx).bool("kalpa.languageServers", true) { return; }
        let Some((ext, script)) = installed(cx) else { return };
        let also = Settings::get(cx).map.get("tailwindCSS.includeLanguages").is_some_and(|m| m.get(&lang).is_some());
        if !LANGS.contains(&lang.as_str()) && !also { return; }
        let Some(top) = self.roots.iter().find(|r| path.starts_with(r)).cloned() else { return };
        match self.wind.uses.get(&top) {
            Some(Some(true)) => {}
            Some(_) => return,
            None => {
                self.wind.uses.insert(top.clone(), None);
                cx.spawn(async move |this, cx| {
                    let yes = cx.background_spawn({ let top = top.clone(); async move { uses(&top) } }).await;
                    let _ = this.update(cx, |w, cx| { w.wind.uses.insert(top, Some(yes)); if yes { w.blow_all(cx); } });
                }).detach();
                return;
            }
        }
        match extensions::leave(ID) { Some(true) => {} Some(false) => return, None => return self.ask_leave(ID, &ext.name(), None, cx) }
        let s = match self.servers.get(&(NAME, top.clone())) { Some(s) => s.clone(), None => {
            *ANSWERS.lock().unwrap() = answers(&ext.manifest, &Settings::get(cx).map);
            self.wind.from = Some(script.clone());
            let Ok(me) = std::env::current_exe() else { return };
            let mut c = config::command(me);
            c.args([host::NODE, &host::version()]).arg(&script).arg("--stdio");
            match lsp::Server::start_as(NAME, c, &top, self.notes.clone()) { Ok(s) => { self.servers.insert((NAME, top), s.clone()); s } Err(err) => { self.dead.insert(NAME); return self.toast(err.to_string(), true, cx); } }
        } };
        let (text, v) = { let b = e.read(cx).buf.borrow(); s.news(&path, b.version); (b.rope.to_string(), b.version + 1) };
        s.notify("textDocument/didOpen", json!({"textDocument":{"uri":lsp::uri(&path),"languageId":lang,"version":v,"text":text}}));
        e.update(cx, |e, cx| { e.wind = Some(s); e.tint(Duration::ZERO, cx); });
    }
    /// Whether it runs in this window.
    pub fn wind_here(&self) -> bool { self.wind.from.is_some() }
    pub fn blow_all(&mut self, cx: &mut Context<Self>) { for e in self.editors() { self.blow(&e, cx); } }
    /// Looks again whether the extension is here and allowed, and starts or stops its servers.
    pub fn wind_turned(&mut self, cx: &mut Context<Self>) {
        let now = installed(cx).filter(|_| extensions::leave(ID) == Some(true)).map(|i| i.1);
        if self.wind.from.is_some() && self.wind.from != now { self.calm(cx); }
        self.dead_no_more(NAME);
        self.blow_all(cx);
    }
    fn calm(&mut self, cx: &mut Context<Self>) {
        self.wind.from = None;
        self.servers.retain(|k, _| k.0 != NAME);
        let had: Vec<PathBuf> = self.diags.iter().filter(|(_, v)| v.iter().any(|d| d.by == NAME)).map(|(p, _)| p.clone()).collect();
        for p in had { self.note(lsp::Note::Diagnostics(NAME, p, vec![]), cx); }
        for e in self.editors() { e.update(cx, |e, cx| { e.wind = None; e.untint(); cx.notify(); }); }
    }
    /// The settings changed.
    pub fn wind_settings(&mut self, cx: &mut Context<Self>) {
        let Some((ext, _)) = installed(cx).filter(|_| self.wind.from.is_some()) else { return };
        let new = answers(&ext.manifest, &Settings::get(cx).map);
        if std::mem::replace(&mut *ANSWERS.lock().unwrap(), new.clone()) == new { return; }
        for (k, s) in &self.servers { if k.0 == NAME { s.notify("workspace/didChangeConfiguration", json!({"settings":new})); } }
        for e in self.editors() { e.update(cx, |e, cx| e.tint(Duration::from_millis(500), cx)); }
    }
    /// A project may start to use Tailwind while it is open.
    pub fn wind_files(&mut self, v: &[(PathBuf, crate::watch::Fate)], cx: &mut Context<Self>) {
        let n = self.wind.uses.len();
        self.wind.uses.retain(|r, yes| *yes != Some(false) || !v.iter().any(|(p, _)| p.starts_with(r) && tells(p)));
        if self.wind.uses.len() != n { self.blow_all(cx); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;
    #[test]
    fn places() {
        let p = |b: &str, l: &str, z: Zone| place(b, l, z);
        let c = Zone::Code;
        for (b, l, want) in [("<p class=\"", "html", Some(Place::Class)), ("<p class=\"a>b hover:", "html", Some(Place::Class)), ("<p class=\"a\" ", "html", None), ("<p class=\"a\">b", "html", None), ("if a < b \"", "html", None),
            (".a { @apply px-", "css", Some(Place::Class)), (".a { @apply", "css", None), (".a { col", "css", None), (".a { @apply a; col", "css", None), (".a { color: theme(--co", "css", Some(Place::Theme)), (".a { color: theme(--co) ", "css", None), (".a { color: my-theme(", "css", None), (".a { width: calc(--spacing(4) + ", "css", None), (".a { width: calc(1px + --spacing(", "css", Some(Place::Theme))] {
            assert_eq!(p(b, l, c), want, "{b}");
        }
        assert_eq!((p("x", "typescript", Zone::Text), p("x", "typescript", c), p("<p class=\"", "html", Zone::Comment)), (Some(Place::Class), None, None));
        for (b, n) in [("<p class=\"bg-re", 5), ("a hover:bg-re", 5), ("a w-[calc(1px:2", 13), ("a [&:hover]:p", 1), ("a [&:ho", 5), ("a w-1.", 4), ("`2x", 2), ("a ", 0), ("a hover:", 0)] { assert_eq!(name(b, Place::Class), n, "{b}"); }
        assert_eq!((name("color: theme(--co", Place::Theme), name("theme(colors.re", Place::Theme)), (4, 2));
    }
    #[test]
    fn settings_make_a_tree() {
        let m = json!({"contributes":{"configuration":{"properties":{"tailwindCSS.lint.cssConflict":{"default":"warning"},"tailwindCSS.lint.suggestCanonicalClasses":{"default":"warning"},"tailwindCSS.validate":{"default":true},"other.x":{"default":1}}}}});
        let user = |v: Value| v.as_object().unwrap().clone();
        assert_eq!(answers(&m, &user(json!({"tailwindCSS.validate":false,"editor.tabSize":2})))["tailwindCSS"], json!({"lint":{"cssConflict":"warning","suggestCanonicalClasses":"ignore"},"validate":false}));
        assert_eq!(answers(&m, &user(json!({"tailwindCSS.lint.suggestCanonicalClasses":"warning"})))["tailwindCSS"]["lint"]["suggestCanonicalClasses"], "warning");
    }
    #[test]
    fn finds_out_who_uses_it() {
        let d = std::env::temp_dir().join(format!("kalpa-wind-{}", std::process::id()));
        let put = |p: &str, t: &str| { let f = d.join(p); std::fs::create_dir_all(f.parent().unwrap()).unwrap(); std::fs::write(f, t).unwrap(); };
        put("a/package.json", "{\"dependencies\":{\"react\":\"1\"}}"); put("a/x.css", "a {}"); put("a/node_modules/tailwindcss/package.json", "{\"name\":\"tailwindcss\"}");
        put("b/web/package.json", "{\"dependencies\":{\"tailwindcss\":\"4\"}}"); put("c/s/app.css", "@import \"tailwindcss\";"); put("d/tailwind.config.ts", "");
        let v = ["a", "b", "c", "d"].map(|n| uses(&d.join(n)));
        std::fs::remove_dir_all(&d).unwrap();
        assert_eq!(v, [false, true, true, true]);
    }
    #[test]
    fn colours_are_put_together() {
        let c = |a: u64, r: f64| json!({"range":a,"color":{"red":r,"green":0,"blue":0,"alpha":1}});
        let v = tints(&json!([c(5, 1.), c(1, 1.), c(3, 0.5)]), |r| r.as_u64().map(|n| n as usize..n as usize + 1));
        assert_eq!(v.iter().map(|x| x.1.clone()).collect::<Vec<_>>(), [vec![(3, 4)], vec![(1, 2), (5, 6)]]);
    }
}
