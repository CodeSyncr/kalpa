//! Zed's extensions: its list, and its colour themes, file icons and snippets, made into what VS Code's are here.
//! Its languages are WebAssembly for another kind of highlighter and don't run yet. None of an extension's code is kept.
use crate::{extensions::{self, Details, Facts, Found, fetch}, library::newer};
use gpui::{Hsla, Rgba};
use serde_json::{Map, Value, json};
use std::{collections::HashMap, io::Read, path::{Component, Path, PathBuf}, sync::Mutex};

/// What its extensions are called here: Open VSX has nobody by this name.
const PRE: &str = "zed.";
pub fn theirs(id: &str) -> bool { id.get(..PRE.len()).is_some_and(|p| p.eq_ignore_ascii_case(PRE)) }
pub fn page(id: &str) -> String { format!("https://zed.dev/extensions/{}", id.get(PRE.len()..).unwrap_or("").to_lowercase()) }
fn api() -> String {
    #[cfg(feature = "shot")] if let Ok(a) = std::env::var("KALPA_CODE_ZED") { return a; }
    "https://api.zed.dev/extensions".into()
}

/// What the Extensions panel shows of the list: whether it is on, and one kind of extension or all.
#[derive(Default)]
pub struct Shelf { pub on: bool, pub kind: &'static str }

/// What the list said about the ones it gave.
static SEEN: Mutex<Option<HashMap<String, Value>>> = Mutex::new(None);
fn seen(id: &str) -> Option<Value> { SEEN.lock().unwrap().as_ref()?.get(&id.to_lowercase()).cloned() }

fn found(v: &Value) -> Option<Found> {
    let s = |k: &str| v[k].as_str().unwrap_or("").to_string();
    let (id, version) = (v["id"].as_str()?, v["version"].as_str()?);
    let plain = |s: &str| !s.is_empty() && s.len() < 100 && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.+".contains(&b)) && !s.contains("..");
    if !plain(id) || !plain(version) || id.contains('.') { return None; }
    // Authors are "Name <address>": the address is nobody's business here.
    let by = v["authors"][0].as_str().map(|a| a.split('<').next().unwrap_or("").trim()).filter(|a| !a.is_empty() && !a.contains('@')).unwrap_or("Zed");
    let id = format!("{PRE}{}", id.to_lowercase());
    Some(Found { name: s("name"), publisher: by.into(), about: s("description"), downloads: v["download_count"].as_u64().unwrap_or(0), manifest_url: page(&id), download: format!("{}/{}/{version}/download", api(), v["id"].as_str()?), version: version.into(), icon: None, id })
}
fn take(b: &[u8]) -> anyhow::Result<Vec<Found>> {
    let v: Value = serde_json::from_slice(b)?;
    let mut s = SEEN.lock().unwrap();
    let s = s.get_or_insert_default();
    Ok(v["data"].as_array().into_iter().flatten().filter_map(|e| { let f = found(e)?; let mut e = e.clone(); if let Some(m) = e.as_object_mut() { m.remove("authors"); } s.insert(f.id.clone(), e); Some(f) }).collect())
}
fn enc(s: &str) -> String { s.bytes().map(|b| if b.is_ascii_alphanumeric() { (b as char).to_string() } else { format!("%{b:02X}") }).collect() }
/// The most used first. With nothing asked for it is as much of the list as they give at once, and what works here comes first.
pub fn search(q: &str, kind: &str) -> anyhow::Result<Vec<Found>> {
    let mut u = format!("{}?max_schema_version=1", api());
    if !q.is_empty() { u += &format!("&filter={}", enc(q)); }
    if !kind.is_empty() { u += &format!("&provides={kind}"); }
    let mut v = take(&fetch(&u, 16 << 20)?)?;
    if q.is_empty() { v.sort_by_key(|f| fits(&f.id) == Some(false)); }
    Ok(v)
}
pub fn find(id: &str) -> anyhow::Result<Found> {
    let all = take(&fetch(&format!("{}/{}", api(), enc(id.get(PRE.len()..).unwrap_or(""))), 8 << 20)?)?;
    let f = all.into_iter().reduce(|a, b| if newer(&b.version, &a.version) { b } else { a }).ok_or_else(|| anyhow::anyhow!("Zed's list has no {id}"))?;
    Ok(f)
}

/// Whether it works here, from the list alone. Older ones don't say what is in them.
pub fn fits(id: &str) -> Option<bool> {
    let v = seen(id)?;
    let has: Vec<&str> = v["provides"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    if has.is_empty() { return v["wasm_api_version"].is_string().then_some(false); }
    // Some of these were published with nothing in them.
    if has == ["snippets"] { return None; }
    Some(has.iter().all(|k| matches!(*k, "themes" | "icon-themes" | "snippets")))
}
pub fn look(f: &Found) -> Facts { Facts { ok: fits(&f.id).or_else(|| Some(open(&package(f).ok()?).ok()?.fits())), icon: None } }

pub fn details(id: &str) -> anyhow::Result<Details> {
    let v = match seen(id) { Some(v) => v, None => { find(id)?; seen(id).unwrap_or_default() } };
    let repo = v["repository"].as_str().unwrap_or("");
    let web = crate::readme::web(repo);
    // In a repository with more in it, the readme at the top is about something else.
    let text = web.as_ref().filter(|_| !repo.contains("/tree/")).and_then(|w| w.strip_prefix("https://github.com/")).filter(|r| *r != "zed-industries/zed")
        .and_then(|r| fetch(&format!("https://raw.githubusercontent.com/{r}/HEAD/README.md"), 1 << 20).ok()).unwrap_or_default();
    let kinds = v["provides"].as_array().into_iter().flatten().filter_map(Value::as_str).filter_map(|k| Some(match k { "themes" => "Themes", "icon-themes" => "File icons", "languages" => "Languages", "language-servers" => "Language servers", "snippets" => "Snippets", "debug-adapters" => "Debuggers", "context-servers" => "Context servers", _ => return None }).map(String::from)).collect();
    Ok(Details { categories: kinds, repo: web, updated: v["published_at"].as_str().unwrap_or("").chars().take(10).collect(), downloads: v["download_count"].as_u64().unwrap_or(0), readme: crate::readme::pieces(&String::from_utf8_lossy(&text), repo), ..Default::default() })
}

// ---- what is in one ----

const MOST: u64 = 64 << 20;
fn package(f: &Found) -> anyhow::Result<Vec<u8>> {
    // Their downloads are cut short now and then.
    let get = || fetch(&f.download, MOST);
    get().or_else(|_| get()).or_else(|_| get())
}

#[derive(Default)]
struct Parts { themes: Vec<Value>, icons: Vec<Value>, snippets: Vec<(String, Value)>, pictures: HashMap<String, Vec<u8>>, more: bool }
impl Parts { fn fits(&self) -> bool { !self.more && !(self.themes.is_empty() && self.icons.is_empty() && self.snippets.is_empty()) } }

/// A path inside the package, if it stays there.
fn inside(p: &str) -> Option<String> {
    let v: Option<Vec<&str>> = Path::new(p).components().filter(|c| *c != Component::CurDir).map(|c| if let Component::Normal(s) = c { s.to_str() } else { None }).collect();
    v.filter(|v| !v.is_empty() && !p.contains('\\')).map(|v| v.join("/"))
}
fn open(tgz: &[u8]) -> anyhow::Result<Parts> {
    let (mut p, mut total) = (Parts::default(), 0);
    let mut tar = tar::Archive::new(flate2::read::GzDecoder::new(tgz));
    for f in tar.entries()? {
        let f = f?;
        if !f.header().entry_type().is_file() { continue; }
        let Some(name) = f.path()?.to_str().and_then(inside) else { continue };
        let end = name.rsplit('.').next().unwrap_or("").to_lowercase();
        let top = name.split('/').next().unwrap_or("");
        p.more |= matches!(top, "languages" | "grammars") || end == "wasm";
        let wanted = match &*end { "json" => name != "extension.json" && top != "languages", "svg" | "png" | "webp" | "jpg" | "jpeg" => true, _ => false };
        if !wanted { continue; }
        let mut b = vec![];
        total += f.take(MOST).read_to_end(&mut b)?;
        anyhow::ensure!(total < 2 * MOST as usize, "the extension is too large");
        if end != "json" { p.pictures.insert(name, b); continue; }
        // Some have comments in them.
        let Ok(v) = serde_json::from_slice::<Value>(&irosashi::jsonc_to_json(&b)) else { continue };
        let many = || v["themes"].as_array().cloned().unwrap_or_default();
        match top {
            "themes" => p.themes.extend(many().into_iter().filter(|t| t["style"].is_object())),
            "icon_themes" => p.icons.extend(many().into_iter().filter(|t| t["file_icons"].is_object())),
            _ if v.is_object() && (top.contains("snippet") || v.as_object().is_some_and(|m| !m.is_empty() && m.values().all(|s| !s["body"].is_null()))) => p.snippets.push((Path::new(&name).file_stem().unwrap_or_default().to_string_lossy().to_lowercase(), v)),
            _ => {}
        }
    }
    Ok(p)
}

pub fn install(f: &Found) -> anyhow::Result<String> {
    let p = open(&package(f)?)?;
    anyhow::ensure!(p.fits(), if p.more { "it needs Zed's own languages, which don't run here yet" } else { "there are no themes, icons or snippets in it" });
    // A theme is picked by its name, so one that is there already keeps it.
    let taken: Vec<String> = extensions::scan().0.iter().filter(|e| e.id() != f.id).flat_map(|e| e.contrib("themes").iter().map(|t| e.nls(t["label"].as_str().or(t["id"].as_str()).unwrap_or(""))).collect::<Vec<_>>()).collect();
    extensions::place(|to| write(f, p, &taken, to))
}
/// Writes it as an extension of VS Code.
fn write(f: &Found, p: Parts, taken: &[String], to: &Path) -> anyhow::Result<()> {
    let put = |name: &str, v: &Value| anyhow::Ok(std::fs::write(to.join(name), serde_json::to_vec(v)?)?);
    let mut has = json!({"themes":[],"iconThemes":[],"snippets":[]});
    let add = |has: &mut Value, k: &str, v: Value| has[k].as_array_mut().unwrap().push(v);
    for (i, t) in p.themes.iter().enumerate() {
        let (name, file, dark) = (t["name"].as_str().unwrap_or(&f.name), format!("theme-{i}.json"), t["appearance"] != "light");
        let label = if taken.iter().any(|l| l == name) { format!("{name} (Zed)") } else { name.into() };
        put(&file, &colors(&t["style"], dark))?;
        add(&mut has, "themes", json!({"label":label,"uiTheme":if dark { "vs-dark" } else { "vs" },"path":file}));
    }
    for (i, t) in p.icons.iter().enumerate() {
        let file = format!("icons-{i}.json");
        put(&file, &icons(t, |n| p.pictures.contains_key(n)))?;
        add(&mut has, "iconThemes", json!({"id":format!("{}.{i}", f.id),"label":t["name"].as_str().unwrap_or(&f.name),"path":file}));
    }
    if !p.icons.is_empty() {
        for (n, b) in &p.pictures { let at: PathBuf = to.join(n); std::fs::create_dir_all(at.parent().unwrap())?; std::fs::write(at, b)?; }
    }
    for (i, (lang, v)) in p.snippets.iter().enumerate() {
        let file = format!("snippets-{i}.json");
        put(&file, v)?;
        for l in spoken(lang) { add(&mut has, "snippets", json!({"language":l,"path":file})); }
    }
    let v = seen(&f.id).unwrap_or_default();
    put("package.json", &json!({"publisher":"zed","name":&f.id[PRE.len()..],"displayName":f.name,"author":f.publisher,"description":f.about,"version":f.version,"repository":v["repository"],"contributes":has}))
}

/// The languages a file of snippets is for. Zed names them as people do.
fn spoken(name: &str) -> Vec<String> {
    let n = name.strip_suffix(".js").unwrap_or(name);
    let v: &[&str] = match n {
        "tsx" => &["tsx", "typescriptreact"], "jsx" => &["jsx", "javascriptreact"], "javascript" => &["javascript", "jsx"],
        "shell script" | "bash" | "shell" => &["shell", "shellscript", "bash"], "c++" => &["cpp"], "c#" => &["csharp"], "f#" => &["fsharp"], "objective-c" => &["objective-c"], "make" | "makefile" => &["make", "makefile"],
        "docker" | "dockerfile" => &["docker", "dockerfile"], "plain text" => &["text", "plaintext"], "snippets" => &["*"], "html+erb" | "erb" => &["erb"], "heex" | "html+heex" => &["heex"], _ => return vec![n.replace(' ', "-")],
    };
    v.iter().map(|s| s.to_string()).collect()
}

// ---- icons ----

fn icons(t: &Value, there: impl Fn(&str) -> bool) -> Value {
    let (mut defs, mut by) = (Map::new(), HashMap::<String, String>::new());
    let mut def = |p: &Value| -> Option<String> {
        let p = p.as_str().and_then(inside).filter(|p| there(p))?;
        Some(by.entry(p.clone()).or_insert_with(|| { let k = format!("i{}", defs.len()); defs.insert(k.clone(), json!({"iconPath":p})); k }).clone())
    };
    let files: HashMap<&String, String> = t["file_icons"].as_object().into_iter().flatten().filter_map(|(k, v)| Some((k, def(&v["path"])?))).collect();
    let (shut, wide) = (def(&t["directory_icons"]["collapsed"]), def(&t["directory_icons"]["expanded"]));
    let (mut names, mut open, mut ends, mut whole) = (Map::new(), Map::new(), Map::new(), Map::new());
    for (k, v) in t["named_directory_icons"].as_object().into_iter().flatten() {
        if let Some(d) = def(&v["collapsed"]) { names.insert(k.to_lowercase(), json!(d)); }
        if let Some(d) = def(&v["expanded"]) { open.insert(k.to_lowercase(), json!(d)); }
    }
    // An ending can be a whole name as well, such as "Makefile".
    for (k, v) in t["file_suffixes"].as_object().into_iter().flatten() { if let Some(d) = v.as_str().and_then(|v| files.get(&v.to_string())) { ends.insert(k.to_lowercase(), json!(d)); whole.insert(k.to_lowercase(), json!(d)); } }
    for (k, v) in t["file_stems"].as_object().into_iter().flatten() { if let Some(d) = v.as_str().and_then(|v| files.get(&v.to_string())) { whole.insert(k.to_lowercase(), json!(d)); } }
    // Many only draw a kind of file, and leave it to the editor to know which those are.
    for (kind, e, n) in KINDS {
        let Some(d) = files.get(&kind.to_string()) else { continue };
        for x in e.split_whitespace() { ends.entry(x).or_insert_with(|| json!(d)); }
        for x in n.split_whitespace() { whole.entry(x).or_insert_with(|| json!(d)); }
    }
    json!({"file":files.get(&"default".to_string()),"folder":shut,"folderExpanded":wide.or(shut.clone()),"iconDefinitions":defs,"folderNames":names,"folderNamesExpanded":open,"fileExtensions":ends,"fileNames":whole})
}

/// A kind of file, its endings and its whole names.
const KINDS: &[(&str, &str, &str)] = &[
    ("archive", "zip tar gz tgz bz2 xz 7z rar zst", ""), ("astro", "astro", ""), ("audio", "mp3 wav flac ogg m4a aac opus", ""), ("bicep", "bicep", ""), ("bun", "", "bun.lock bun.lockb bunfig.toml"), ("c", "c h", ""), ("code", "bat cmd", ""),
    ("coffeescript", "coffee", ""), ("cpp", "cpp cc cxx hpp hh hxx", ""), ("csharp", "cs", ""), ("crystal", "cr", ""), ("css", "css pcss postcss", ""), ("cue", "cue", ""), ("dart", "dart", ""), ("diff", "diff patch", ""), ("docker", "dockerfile", "dockerfile docker-compose.yml docker-compose.yaml compose.yml compose.yaml .dockerignore"),
    ("document", "doc docx odt pdf txt rtf csv", ""), ("editorconfig", "", ".editorconfig"), ("elixir", "ex exs heex", ""), ("elm", "elm", ""), ("erlang", "erl hrl", ""), ("eslint", "", ".eslintrc .eslintrc.js .eslintrc.cjs .eslintrc.json eslint.config.js eslint.config.mjs eslint.config.ts"), ("font", "ttf otf woff woff2", ""),
    ("fsharp", "fs fsx fsi", ""), ("gleam", "gleam", ""), ("go", "go", "go.mod go.sum go.work"), ("graphql", "graphql gql", ""), ("haskell", "hs lhs", ""), ("hcl", "hcl", ""), ("heroku", "", "procfile"), ("html", "html htm", ""), ("image", "png jpg jpeg gif webp avif bmp ico tiff svg heic", ""), ("java", "java jar", ""),
    ("javascript", "js mjs cjs", ""), ("json", "json jsonc json5", ""), ("julia", "jl", ""), ("kdl", "kdl", ""), ("kotlin", "kt kts", ""), ("lock", "lock", "package-lock.json"), ("log", "log", ""), ("lua", "lua", ""), ("luau", "luau", ""), ("markdown", "md mdx markdown", ""), ("metal", "metal", ""), ("nim", "nim", ""), ("nix", "nix", ""),
    ("ocaml", "ml mli", ""), ("odin", "odin", ""), ("php", "php", ""), ("prettier", "", ".prettierrc .prettierignore .prettierrc.json .prettierrc.js prettier.config.js prettier.config.mjs"), ("prisma", "prisma", ""), ("puppet", "pp", ""), ("python", "py pyi", ""), ("r", "r", ""), ("react", "jsx tsx", ""), ("roc", "roc", ""), ("ruby", "rb", "gemfile rakefile"),
    ("rust", "rs", ""), ("sass", "sass scss", ""), ("scala", "scala sc sbt", ""), ("settings", "ini conf cfg env", ".env"), ("solidity", "sol", ""), ("storage", "db sqlite sqlite3 sql", ""), ("surrealql", "surql", ""), ("svelte", "svelte", ""), ("swift", "swift", ""), ("tcl", "tcl", ""), ("terminal", "sh bash zsh fish ps1", ".bashrc .zshrc .profile"),
    ("terraform", "tf tfvars", ""), ("toml", "toml", ""), ("typescript", "ts mts cts", ""), ("v", "v", ""), ("vcs", "", ".gitignore .gitattributes .gitmodules .gitkeep"), ("video", "mp4 mov mkv webm avi m4v", ""), ("vue", "vue", ""), ("vyper", "vy", ""), ("wgsl", "wgsl", ""), ("yaml", "yml yaml", ""), ("zig", "zig zon", ""),
];

// ---- colours ----

fn hex(c: Rgba) -> String { let b = |v: f32| (v.clamp(0., 1.) * 255.).round() as u8; format!("#{:02x}{:02x}{:02x}{:02x}", b(c.r), b(c.g), b(c.b), b(c.a)) }
/// A colour as it looks on another one. Windows here are never see-through.
fn on(c: Rgba, under: Rgba) -> Rgba { let m = |a: f32, b: f32| a * c.a + b * (1. - c.a); Rgba { r: m(c.r, under.r), g: m(c.g, under.g), b: m(c.b, under.b), a: 1. } }
fn light(c: Rgba) -> f32 { let l = |v: f32| if v <= 0.03928 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }; 0.2126 * l(c.r) + 0.7152 * l(c.g) + 0.0722 * l(c.b) }

/// A theme of Zed's as one of VS Code's, with its names for the parts of the window and of code.
fn colors(s: &Value, dark: bool) -> Value {
    let read = |v: &Value| v.as_str().and_then(crate::theme::parse_color).map(|c: Hsla| Rgba::from(c));
    let get = |keys: &[&str]| keys.iter().find_map(|k| read(&s[*k]));
    let me = &s["players"][0];
    let base = on(get(&["background", "editor.background"]).unwrap_or(gpui::rgb(if dark { 0x1e1e1e } else { 0xffffff })), gpui::rgb(if dark { 0x101010 } else { 0xffffff }));
    let solid = |keys: &[&str]| get(keys).map_or(base, |c| on(c, base));
    let (edit, side) = (solid(&["editor.background", "background"]), solid(&["panel.background", "surface.background", "background"]));
    let text = get(&["text", "editor.foreground"]).unwrap_or(gpui::rgb(if dark { 0xd4d4d4 } else { 0x333333 }));
    // Some leave out what would make a bar readable.
    let plain = text;
    let clear = |c: Rgba, under: Rgba| { let far = |c: Rgba| { let (a, b) = (light(on(c, under)), light(under)); (a.max(b) + 0.05) / (a.min(b) + 0.05) }; if far(c) >= 2. { c } else if far(plain) >= 2. { plain } else if light(under) > 0.18 { gpui::rgb(0x222222) } else { gpui::rgb(0xdddddd) } };
    let text = clear(text, side);
    let dim = get(&["text.muted"]).unwrap_or(Rgba { a: 0.7, ..text });
    let accent = on(get(&["text.accent", "icon.accent"]).or(read(&me["cursor"])).or(get(&["border.focused"])).unwrap_or(text), base);
    let (black, white) = (gpui::rgb(0x111111), gpui::rgb(0xffffff));
    let ink = if light(accent) > 0.18 { black } else { white };
    let widget = Some(solid(&["elevated_surface.background", "surface.background"])).filter(|w| clear(text, *w) == text).unwrap_or(side);
    let line = get(&["border.variant", "border"]).unwrap_or(Rgba { a: 0.15, ..text });
    let chosen = get(&["ghost_element.selected", "element.selected"]).filter(|c| c.a > 0.02).unwrap_or(Rgba { a: 0.14, ..text });
    let hover = get(&["ghost_element.hover", "element.hover"]).filter(|c| c.a > 0.02).unwrap_or(Rgba { a: 0.07, ..text });
    let mut c = Map::new();
    let mut set = |k: &str, v: Option<Rgba>| if let Some(v) = v { c.insert(k.into(), json!(hex(v))); };
    for (k, v) in [
        ("editor.background", edit), ("tab.activeBackground", solid(&["tab.active_background", "editor.background"])), ("sideBar.background", side), ("activityBar.background", side), ("foreground", text), ("descriptionForeground", dim),
        ("editor.foreground", clear(get(&["editor.foreground"]).unwrap_or(text), edit)), ("sideBar.foreground", text), ("sideBar.border", line), ("panel.border", line), ("editorGroup.border", line), ("focusBorder", accent), ("kalpa.accent", accent),
        ("activityBar.foreground", get(&["icon"]).unwrap_or(text)), ("activityBar.inactiveForeground", get(&["icon.muted"]).unwrap_or(dim)), ("titleBar.activeBackground", solid(&["title_bar.background"])), ("titleBar.activeForeground", clear(text, solid(&["title_bar.background"]))),
        ("editorGroupHeader.tabsBackground", solid(&["tab_bar.background"])), ("tab.activeForeground", clear(text, solid(&["tab.active_background", "editor.background"]))), ("tab.inactiveForeground", dim), ("statusBar.background", solid(&["status_bar.background"])), ("statusBar.foreground", clear(text, solid(&["status_bar.background"]))),
        ("panel.background", solid(&["terminal.background", "editor.background"])), ("button.background", accent), ("button.foreground", ink), ("button.hoverBackground", on(Rgba { a: 0.85, ..accent }, if ink == black { white } else { black })),
        ("input.background", on(get(&["element.background"]).unwrap_or(edit), side)), ("input.border", get(&["border"]).unwrap_or(line)), ("input.placeholderForeground", get(&["text.placeholder"]).unwrap_or(dim)),
        ("list.hoverBackground", hover), ("list.activeSelectionBackground", chosen), ("list.activeSelectionForeground", text), ("editorLineNumber.foreground", get(&["editor.line_number"]).unwrap_or(dim)), ("editorLineNumber.activeForeground", get(&["editor.active_line_number"]).unwrap_or(text)),
        ("editor.selectionBackground", read(&me["selection"]).filter(|c| c.a > 0.02).unwrap_or(Rgba { a: 0.3, ..accent })), ("editorCursor.foreground", read(&me["cursor"]).unwrap_or(accent)), ("editor.lineHighlightBackground", get(&["editor.active_line.background"]).unwrap_or(Rgba { a: 0.05, ..text })),
        ("editorWidget.background", widget), ("quickInput.background", widget), ("editorWidget.border", get(&["border"]).unwrap_or(line)), ("textLink.foreground", get(&["link_text.hover"]).unwrap_or(accent)), ("textCodeBlock.background", side),
    ] { set(k, Some(v)); }
    for (k, v) in [("editorIndentGuide.background1", &["editor.indent_guide", "editor.wrap_guide"][..]), ("editorIndentGuide.activeBackground1", &["editor.indent_guide_active", "editor.active_wrap_guide"]), ("editor.findMatchHighlightBackground", &["search.match_background"]), ("editor.findMatchBackground", &["search.active_match_background"]),
        ("editorError.foreground", &["error"]), ("editorWarning.foreground", &["warning"]), ("editorInfo.foreground", &["info"]), ("gitDecoration.untrackedResourceForeground", &["version_control.added", "created"]), ("gitDecoration.modifiedResourceForeground", &["version_control.modified", "modified"]), ("gitDecoration.deletedResourceForeground", &["version_control.deleted", "deleted"])] { set(k, get(v)); }
    for (z, v) in [("black", "Black"), ("red", "Red"), ("green", "Green"), ("yellow", "Yellow"), ("blue", "Blue"), ("magenta", "Magenta"), ("cyan", "Cyan"), ("white", "White")] {
        set(&format!("terminal.ansi{v}"), get(&[&format!("terminal.ansi.{z}")]));
        set(&format!("terminal.ansiBright{v}"), get(&[&format!("terminal.ansi.bright_{z}"), &format!("terminal.ansi.{z}")]));
    }
    for (i, a) in s["accents"].as_array().into_iter().flatten().take(6).enumerate() { set(&format!("editorBracketHighlight.foreground{}", i + 1), read(a)); }
    let mut code = vec![];
    for (names, scopes) in CODE {
        let Some(x) = names.iter().map(|n| &s["syntax"][*n]).find(|x| x.is_object()) else { continue };
        let mut set = Map::new();
        if let Some(c) = read(&x["color"]) { set.insert("foreground".into(), json!(hex(on(c, edit)))); }
        let style = [(x["font_style"] == "italic" || x["font_style"] == "oblique").then_some("italic"), x["font_weight"].as_f64().is_some_and(|w| w >= 600.).then_some("bold")].into_iter().flatten().collect::<Vec<_>>().join(" ");
        set.insert("fontStyle".into(), json!(style));
        code.push(json!({"scope":scopes.split(' ').collect::<Vec<_>>(),"settings":set}));
    }
    json!({"type":if dark { "dark" } else { "light" },"colors":c,"tokenColors":code})
}

/// What Zed calls a part of code, the closest name first, and what VS Code's themes call it.
const CODE: &[(&[&str], &str)] = &[
    (&["variable"], "variable"), (&["variable.special", "variable.builtin", "variable"], "variable.language"), (&["variable.parameter", "parameter", "variable"], "variable.parameter"),
    (&["property", "variable.member", "field", "variable"], "variable.other.property variable.other.object.property variable.other.member support.type.property-name support.variable.property meta.object-literal.key entity.name.tag.yaml support.type.property-name.toml support.type.property-name.css"),
    (&["punctuation"], "punctuation"), (&["punctuation.bracket", "punctuation"], "punctuation.definition.parameters punctuation.section meta.brace punctuation.brackets"), (&["punctuation.delimiter", "punctuation"], "punctuation.separator punctuation.terminator punctuation.accessor"),
    (&["punctuation.special", "punctuation"], "punctuation.definition.template-expression punctuation.section.embedded"), (&["punctuation.list_marker", "punctuation"], "punctuation.definition.list.begin"),
    (&["comment"], "comment punctuation.definition.comment"), (&["comment.doc", "comment.documentation", "comment"], "comment.block.documentation comment.line.documentation"),
    (&["string"], "string punctuation.definition.string"), (&["string.escape", "string"], "constant.character.escape"), (&["string.regex", "string.regexp", "string.special", "string"], "string.regexp"), (&["string.special.symbol", "string.special", "string"], "constant.other.symbol"),
    (&["constant"], "constant variable.other.constant entity.name.constant"), (&["constant.builtin", "constant"], "constant.language support.constant"), (&["number", "constant"], "constant.numeric keyword.other.unit"), (&["boolean", "constant.builtin", "constant"], "constant.language.boolean constant.language.bool"),
    (&["keyword"], "keyword storage storage.type storage.modifier"), (&["keyword.control", "keyword.conditional", "keyword"], "keyword.control"), (&["keyword.import", "keyword"], "keyword.control.import keyword.control.from keyword.control.export"), (&["keyword.operator", "keyword"], "keyword.operator.new keyword.operator.expression keyword.operator.logical.python"), (&["operator", "keyword"], "keyword.operator"),
    (&["preproc", "keyword.directive", "keyword"], "meta.preprocessor keyword.control.directive punctuation.definition.directive"),
    (&["type"], "entity.name.type entity.name.class support.type support.class entity.other.inherited-class"), (&["type.builtin", "type"], "support.type.primitive support.type.builtin storage.type.primitive keyword.type entity.name.type.primitive entity.name.type.numeric storage.type.numeric storage.type.string storage.type.boolean storage.type.built-in"),
    (&["type.interface", "type"], "entity.name.type.interface"), (&["enum", "type"], "entity.name.type.enum"), (&["variant", "constant"], "variable.other.enummember"), (&["lifetime", "label", "keyword"], "entity.name.type.lifetime punctuation.definition.lifetime"), (&["namespace", "module", "type"], "entity.name.namespace entity.name.type.module entity.name.module entity.name.type.namespace"),
    (&["function"], "entity.name.function support.function meta.function-call.generic"), (&["function.method", "function"], "entity.name.function.member"), (&["function.builtin", "function"], "support.function.builtin support.function.any-method"), (&["function.macro", "function.special", "function"], "entity.name.function.macro support.macro"), (&["function.decorator", "attribute", "function"], "entity.name.function.decorator meta.decorator"),
    (&["attribute", "property"], "entity.other.attribute-name meta.attribute"), (&["tag"], "entity.name.tag"), (&["tag.delimiter", "punctuation.bracket", "punctuation"], "punctuation.definition.tag"), (&["tag.doctype", "tag"], "meta.tag.metadata.doctype"),
    (&["label"], "entity.name.label"), (&["title"], "markup.heading entity.name.section"), (&["emphasis"], "markup.italic"), (&["emphasis.strong"], "markup.bold"), (&["link_text"], "string.other.link.title string.other.link.description"), (&["link_uri"], "markup.underline.link"), (&["text.literal", "string"], "markup.inline.raw markup.fenced_code"),
    (&["diff.plus"], "markup.inserted"), (&["diff.minus"], "markup.deleted"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;
    fn tgz(v: &[(&str, &str)]) -> Vec<u8> {
        let mut t = tar::Builder::new(flate2::write::GzEncoder::new(vec![], flate2::Compression::fast()));
        for (n, s) in v {
            let mut h = tar::Header::new_gnu();
            h.as_gnu_mut().unwrap().name[..n.len()].copy_from_slice(n.as_bytes());
            h.set_size(s.len() as u64); h.set_mode(0o644); h.set_cksum();
            t.append(&h, s.as_bytes()).unwrap();
        }
        t.into_inner().unwrap().finish().unwrap()
    }
    fn one(id: &str, more: &str) -> Option<Found> { take(format!(r#"{{"data":[{{"id":"{id}","version":"1.0.0","name":"T","authors":["Me <me@x.y>"],"download_count":3{more}}}]}}"#).as_bytes()).unwrap().pop() }
    #[test]
    fn says_what_works() {
        let f = one("one", r#","provides":["themes","snippets"]"#).unwrap();
        assert_eq!((&*f.id, &*f.publisher, &*f.manifest_url, fits("ZED.one")), ("zed.one", "Me", "https://zed.dev/extensions/one", Some(true)));
        assert!(f.download.ends_with("/extensions/one/1.0.0/download") && seen("zed.one").unwrap()["authors"].is_null());
        one("two", r#","provides":["languages","snippets"]"#); one("old", r#","provides":["snippets"]"#); one("srv", r#","provides":[],"wasm_api_version":"0.1.0""#);
        assert_eq!((fits("zed.two"), fits("zed.old"), fits("zed.srv"), fits("zed.none")), (Some(false), None, Some(false), None));
        assert!(one("../x", "").is_none() && one("a.b", "").is_none() && theirs("Zed.a") && !theirs("zeditor.a"));
    }
    #[test]
    fn becomes_an_extension() {
        let b = tgz(&[("./extension.toml", "x"), ("./themes/a.json", "// hi\n{\"themes\":[{\"name\":\"Night\",\"appearance\":\"dark\",\"style\":{\"background\":\"#000000\",\"editor.background\":\"#ffffff80\",\"text\":\"#eeeeee\",\"text.accent\":\"#ffcc00\",\"border\":null,\"terminal.ansi.red\":\"#ff0000\",\"players\":[{\"cursor\":\"#00ff00\",\"selection\":\"#00ff0040\"}],\"syntax\":{\"keyword\":{\"color\":\"#ff0000\",\"font_style\":\"italic\",\"font_weight\":700}}}}]}"),
            ("./icon_themes/i.json", r#"{"themes":[{"name":"I","appearance":"dark","directory_icons":{"collapsed":"./icons/f.svg","expanded":"../../evil.svg"},"file_icons":{"default":{"path":"./icons/d.svg"},"rust":{"path":"icons/r.svg"},"gone":{"path":"icons/gone.svg"}},"file_suffixes":{"rs":"rust","Makefile":"gone"},"file_stems":{"Cargo.toml":"rust"}}]}"#),
            ("./icons/f.svg", "<svg/>"), ("./icons/d.svg", "<svg/>"), ("./icons/r.svg", "<svg/>"), ("../../up.svg", "<svg/>"), ("./snippets/tsx.json", r#"{"A":{"prefix":"a","body":"b"}}"#), ("./snippets/vue.js.json", "{}")]);
        let p = open(&b).unwrap();
        assert!(p.fits() && p.pictures.len() == 3);
        let to = std::env::temp_dir().join(format!("kalpa-zed-{}", std::process::id()));
        std::fs::create_dir_all(&to).unwrap();
        write(&one("both", "").unwrap(), p, &["Night".into()], &to).unwrap();
        let j = |n: &str| serde_json::from_slice::<Value>(&std::fs::read(to.join(n)).unwrap()).unwrap();
        let (m, t, i) = (j("package.json"), j("theme-0.json"), j("icons-0.json"));
        std::fs::remove_dir_all(&to).unwrap();
        assert!(extensions::supported("zed.both", &m));
        assert_eq!((&m["name"], &m["contributes"]["themes"][0]["label"]), (&json!("both"), &json!("Night (Zed)")));
        assert_eq!(m["contributes"]["snippets"].as_array().unwrap().iter().map(|s| s["language"].as_str().unwrap()).collect::<Vec<_>>(), ["tsx", "typescriptreact", "vue"]);
        let c = &t["colors"];
        // What can be seen through in Zed is as it looks there, and nothing that isn't set gets in.
        assert_eq!((&c["editor.background"], &c["editorCursor.foreground"], &c["button.foreground"], &c["terminal.ansiBrightRed"], &c["editorError.foreground"]), (&json!("#808080ff"), &json!("#00ff00ff"), &json!("#111111ff"), &json!("#ff0000ff"), &Value::Null));
        let k = t["tokenColors"].as_array().unwrap().iter().find(|k| k["scope"][0] == "keyword").unwrap();
        assert_eq!(k["settings"], json!({"foreground":"#ff0000ff","fontStyle":"italic bold"}));
        let pic = |k: &Value| i["iconDefinitions"][k.as_str().unwrap()]["iconPath"].as_str().unwrap().to_string();
        assert_eq!((pic(&i["file"]), pic(&i["folder"]), pic(&i["folderExpanded"]), pic(&i["fileExtensions"]["rs"]), pic(&i["fileNames"]["cargo.toml"])), ("icons/d.svg".into(), "icons/f.svg".into(), "icons/f.svg".into(), "icons/r.svg".into(), "icons/r.svg".into()));
        assert!(i["fileNames"]["makefile"].is_null() && i["fileExtensions"]["go"].is_null());
        assert!(!open(&tgz(&[("themes/a.json", r#"{"themes":[{"style":{}}]}"#), ("languages/x/config.toml", "")])).unwrap().fits() && !open(&tgz(&[("extension.toml", "")])).unwrap().fits() && open(b"nonsense").is_err());
    }
    /// Real ones, if there is a folder of them: `KALPA_ZED_SAMPLES=dir cargo test real_ones -- --nocapture`.
    #[test]
    fn real_ones() {
        let Some(d) = std::env::var_os("KALPA_ZED_SAMPLES") else { return };
        let (mut ok, mut weak) = (0, 0);
        for f in std::fs::read_dir(d).unwrap().flatten() {
            let (n, p) = (f.file_name(), open(&std::fs::read(f.path()).unwrap()).unwrap());
            if !p.fits() { println!("no: {} {}", n.display(), if p.more { "has languages" } else { "is empty" }); continue; }
            ok += 1;
            for t in &p.themes {
                let c = colors(&t["style"], t["appearance"] != "light");
                let at = |k: &str| Rgba::from(crate::theme::parse_color(c["colors"][k].as_str().unwrap_or_else(|| panic!("{} {k}", n.display()))).unwrap());
                let far = |a: Rgba, b: Rgba| { let (x, y) = (light(on(a, b)), light(b)); (x.max(y) + 0.05) / (x.min(y) + 0.05) };
                for (a, b) in [("foreground", "sideBar.background"), ("editor.foreground", "editor.background"), ("button.foreground", "button.background"), ("foreground", "editorWidget.background"), ("statusBar.foreground", "statusBar.background")] {
                    if far(at(a), at(b)) < 2. { weak += 1; println!("hard to read: {} {} {a} {:.1}", n.display(), t["name"], far(at(a), at(b))); }
                }
                if c["tokenColors"].as_array().unwrap().len() < 20 { println!("few colours: {} {}", n.display(), t["name"]); }
            }
            for t in &p.icons { let i = icons(t, |n| p.pictures.contains_key(n)); println!("{}: {} pictures, {} endings, {} names, file {} folder {}", n.display(), i["iconDefinitions"].as_object().unwrap().len(), i["fileExtensions"].as_object().unwrap().len(), i["fileNames"].as_object().unwrap().len(), !i["file"].is_null(), !i["folder"].is_null()); }
            for (l, v) in &p.snippets { println!("{}: {} snippets for {:?}", n.display(), v.as_object().unwrap().len(), spoken(l)); }
        }
        println!("{ok} work, {weak} pairs are hard to read");
    }
}
