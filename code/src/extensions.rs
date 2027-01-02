//! VS Code extensions: themes, icons, snippets and language rules, and the few with code that runs here (see `plugins`).
use crate::{config::{data_dir, read_jsonc}, readme::Piece};
use gpui::Global;
use serde_json::{Value, json};
use std::{collections::HashMap, io::Read, path::{Path, PathBuf}, rc::Rc};

pub struct Extension { pub dir: PathBuf, pub manifest: Value, nls: Value, pub builtin: bool }
pub struct Installed(pub Vec<Rc<Extension>>);
impl Global for Installed {}

/// What an extension can do here.
#[derive(Clone, PartialEq, Debug)]
pub enum Support { Data, Server(&'static str, bool), Runs, Partly, Code }

impl Extension {
    fn read(dir: PathBuf, builtin: bool) -> Option<Self> {
        let manifest = read_jsonc(&dir.join("package.json"))?;
        let nls = read_jsonc(&dir.join("package.nls.json")).unwrap_or_default();
        Some(Extension { dir, manifest, nls, builtin })
    }
    pub fn contrib(&self, kind: &str) -> &[Value] {
        self.manifest["contributes"][kind].as_array().map(Vec::as_slice).unwrap_or(&[])
    }
    /// Text that may be a `%key%` to look up.
    pub fn nls(&self, s: &str) -> String {
        match s.strip_prefix('%').and_then(|s| s.strip_suffix('%')) {
            Some(k) => self.nls[k].as_str().or(self.nls[k]["message"].as_str()).unwrap_or(k).into(),
            None => s.into(),
        }
    }
    pub fn id(&self) -> String { id_of(&self.manifest) }
    /// Its settings, as they are when nobody changed them.
    pub fn settings(&self) -> Vec<(String, Value)> {
        let c = &self.manifest["contributes"]["configuration"];
        c.as_array().map_or(std::slice::from_ref(c), Vec::as_slice).iter().filter_map(|c| c["properties"].as_object()).flatten().map(|(k, p)| {
            let kind = p["type"].as_str().or(p["type"][0].as_str());
            (k.clone(), p.get("default").cloned().unwrap_or_else(|| match kind { Some("boolean") => json!(false), Some("number" | "integer") => json!(0), Some("string") => json!(""), Some("array") => json!([]), Some("object") => json!({}), _ => Value::Null }))
        }).collect()
    }
    pub fn name(&self) -> String { self.nls(self.manifest["displayName"].as_str().or(self.manifest["name"].as_str()).unwrap_or("")) }
    pub fn text(&self, key: &str) -> String { self.nls(self.manifest[key].as_str().unwrap_or("")) }
    pub fn support(&self) -> Support { support(&self.id(), &self.manifest) }
    pub fn file(&self, name: &str) -> Option<PathBuf> { std::fs::read_dir(&self.dir).ok()?.flatten().find(|f| f.file_name().to_string_lossy().eq_ignore_ascii_case(name)).map(|f| f.path()) }
}

fn id_of(m: &Value) -> String { format!("{}.{}", m["publisher"].as_str().unwrap_or("vscode"), m["name"].as_str().unwrap_or("")).to_lowercase() }

/// Extensions whose code has been tried here, and runs.
const TRIED: &[&str] = &["oderwat.indent-rainbow", "wayou.vscode-todo-highlight", "dzhavat.bracket-pair-toggler"];
/// The same for those that change files, start programs or use the network. They only run once someone allowed it.
const TRIED_OPEN: &[&str] = &["formulahendry.auto-rename-tag", "gruntfuggly.todo-tree", crate::tailwind::ID, crate::eslint::ID, "esbenp.prettier-vscode"];
#[cfg(test)]
pub fn tried() -> Vec<String> { TRIED.iter().chain(TRIED_OPEN).map(|t| t.to_lowercase()).collect() }
/// Whether an extension needs to be allowed before it runs.
pub fn needs_leave(id: &str) -> bool { TRIED_OPEN.iter().any(|t| t.eq_ignore_ascii_case(id)) }
/// What was answered for each extension that asked, by its name.
pub fn leave(id: &str) -> Option<bool> { crate::config::load_state()["allowed"][id.to_lowercase()].as_bool() }
pub fn set_leave(id: &str, yes: Option<bool>) {
    let (mut s, id) = (crate::config::load_state(), id.to_lowercase());
    if s["allowed"][&id].as_bool() == yes { return; }
    match yes { Some(y) => s["allowed"][&id] = json!(y), None => { if let Some(m) = s["allowed"].as_object_mut() { m.remove(&id); } } }
    crate::config::save_state(&s);
}
/// Language servers that run as their own programs, by the extension people know them by.
const SERVERS: &[(&str, &str)] = &[
    ("rust-lang.rust-analyzer", "rust-analyzer"), ("golang.go", "gopls"), ("llvm-vs-code-extensions.vscode-clangd", "clangd"),
    ("ziglang.vscode-zig", "zls"), ("sumneko.lua", "lua-language-server"), ("haskell.haskell", "haskell-language-server-wrapper"),
    ("tamasfe.even-better-toml", "taplo"), ("charliermarsh.ruff", "ruff"), ("astral-sh.ty", "ty"), ("ms-python.python", "ty"), ("loriscro.super", "superhtml"), ("swiftlang.swift-vscode", "sourcekit-lsp"), ("sswg.swift-lang", "sourcekit-lsp"),
];

pub fn support(id: &str, manifest: &Value) -> Support {
    if let Some((_, bin)) = SERVERS.iter().find(|(e, _)| e.eq_ignore_ascii_case(id)) {
        return Support::Server(bin, crate::tools::find(bin).is_some());
    }
    // What Node has is only there on Unix so far.
    if TRIED.iter().any(|t| t.eq_ignore_ascii_case(id)) || cfg!(unix) && needs_leave(id) { return Support::Runs; }
    if crate::kit::is_kit(manifest) { return Support::Data; }
    let code = manifest["main"].is_string() || manifest["browser"].is_string();
    let data = ["themes", "iconThemes", "grammars", "snippets"].iter().any(|k| manifest["contributes"][*k].as_array().is_some_and(|a| !a.is_empty()));
    match (code, data) { (false, _) => Support::Data, (true, true) => Support::Partly, _ => Support::Code }
}

/// Whether it is worth installing here. Colours and snippets still work when their extension also has code,
/// but for anything else the code is the point.
pub fn supported(id: &str, m: &Value) -> bool {
    if crate::kit::is_kit(m) { return true; }
    let has = |kinds: &[&str]| kinds.iter().any(|k| m["contributes"][*k].as_array().is_some_and(|a| !a.is_empty()));
    match support(id, m) {
        Support::Server(..) | Support::Runs => true,
        Support::Data => has(&["themes", "iconThemes", "grammars", "snippets", "languages"]),
        Support::Partly => has(&["themes", "iconThemes", "snippets"]) && m["categories"].as_array().is_some_and(|c| !c.is_empty() && c.iter().all(|c| matches!(c.as_str(), Some("Themes" | "Snippets" | "Other")))),
        Support::Code => false,
    }
}

/// What a list needs to know about an extension.
#[derive(Clone, Default)]
pub struct Facts { pub ok: Option<bool>, pub icon: Option<PathBuf> }
pub fn look(f: &Found) -> Facts {
    if crate::zed::theirs(&f.id) { return crate::zed::look(f); }
    if crate::library::known(&f.id).is_some() { return Facts { ok: Some(true), icon: None }; }
    Facts { icon: f.icon.as_ref().and_then(|u| picture(u, ICON).ok()).map(|p| p.0), ok: manifest(f).ok().map(|m| supported(&f.id, &m)) }
}
pub fn look_installed(e: &Extension) -> Facts {
    let icon = e.manifest["icon"].as_str().map(|i| e.dir.join(i)).filter(|p| std::fs::canonicalize(p).is_ok_and(|p| std::fs::canonicalize(&e.dir).is_ok_and(|d| p.starts_with(d))));
    Facts { icon: icon.and_then(|p| small(&format!("{}{}", p.display(), e.text("version")), ICON, || Ok(std::fs::read(&p)?)).ok()).map(|p| p.0), ok: Some(supported(&e.id(), &e.manifest)) }
}

/// What its page shows below the name.
#[derive(Default)]
pub struct Details { pub categories: Vec<String>, pub license: String, pub repo: Option<String>, pub updated: String, pub rating: Option<f64>, pub downloads: u64, pub readme: Vec<Piece>, pub pictures: HashMap<String, (PathBuf, f32, f32)>, pub failed: bool }
fn strings(v: &Value) -> Vec<String> { v.as_array().into_iter().flatten().filter_map(|c| c.as_str().map(String::from)).collect() }
pub fn details(id: &str) -> anyhow::Result<Details> {
    if crate::library::ours(id) { return crate::library::details(id); }
    if crate::zed::theirs(id) { return crate::zed::details(id); }
    let (ns, name) = id.split_once('.').filter(|_| safe_id(id)).ok_or_else(|| anyhow::anyhow!("a bad name"))?;
    let v: Value = serde_json::from_slice(&fetch(&format!("{REGISTRY}/api/{ns}/{name}"), 4 << 20)?)?;
    let repo = v["repository"].as_str().unwrap_or("");
    let text = v["files"]["readme"].as_str().and_then(|u| fetch(u, 1 << 20).ok()).unwrap_or_default();
    Ok(Details { categories: strings(&v["categories"]), license: v["license"].as_str().unwrap_or("").into(), repo: crate::readme::web(repo), updated: v["timestamp"].as_str().unwrap_or("").chars().take(10).collect(), rating: v["averageRating"].as_f64(), downloads: v["downloadCount"].as_u64().unwrap_or(0),
        readme: crate::readme::pieces(&String::from_utf8_lossy(&text), repo), ..Default::default() })
}
/// The same, from what is on this Mac.
pub fn details_installed(e: &Extension) -> Details {
    let repo = e.manifest["repository"]["url"].as_str().or(e.manifest["repository"].as_str()).unwrap_or("").to_string();
    let text = e.file("readme.md").and_then(|p| std::fs::read(p).ok()).unwrap_or_default();
    Details { categories: strings(&e.manifest["categories"]), license: e.text("license"), repo: crate::readme::web(&repo), readme: crate::readme::pieces(&String::from_utf8_lossy(&text), &repo), ..Default::default() }
}

const ICON: u32 = 168;
const PICTURE: u32 = 1200;
/// A picture from the web, made no larger than it is shown and kept on disk: whole ones can take megabytes each.
pub fn picture(url: &str, max: u32) -> anyhow::Result<(PathBuf, f32, f32)> { small(url, max, || fetch(url, 8 << 20)) }
pub fn readme_picture(url: &str) -> anyhow::Result<(PathBuf, f32, f32)> { picture(url, PICTURE) }
fn small(key: &str, max: u32, get: impl FnOnce() -> anyhow::Result<Vec<u8>>) -> anyhow::Result<(PathBuf, f32, f32)> {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (key, max).hash(&mut h);
    let dir = cache();
    let to = dir.join(format!("{:016x}.png", h.finish()));
    if !to.exists() {
        let mut r = image::ImageReader::new(std::io::Cursor::new(get()?)).with_guessed_format()?;
        let mut l = image::Limits::default();
        (l.max_image_width, l.max_image_height, l.max_alloc) = (Some(8192), Some(8192), Some(128 << 20));
        r.limits(l);
        let i = r.decode()?;
        let i = if i.width().max(i.height()) > max { i.thumbnail(max, max) } else { i };
        let mut out = std::io::Cursor::new(vec![]);
        i.to_rgba8().write_to(&mut out, image::ImageFormat::Png)?;
        std::fs::create_dir_all(&dir)?;
        crate::config::write_atomic(&to, out.get_ref())?;
    }
    let (w, h) = image::image_dimensions(&to)?;
    Ok((to, w as f32, h as f32))
}
fn cache() -> PathBuf { data_dir().join("cache/pictures") }
/// Forgets pictures from more than a month ago.
pub fn tidy() {
    for f in std::fs::read_dir(cache()).into_iter().flatten().flatten() {
        if f.metadata().and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().is_ok_and(|d| d.as_secs() > 30 * 86400)) { let _ = std::fs::remove_file(f.path()); }
    }
}

pub fn dir() -> PathBuf { data_dir().join("extensions") }

pub fn scan() -> Installed {
    let mut v = vec![];
    for (root, builtin) in [(dir(), false), (crate::config::assets().join("extensions"), true)] {
        let mut dirs: Vec<_> = std::fs::read_dir(root).into_iter().flatten().flatten().map(|e| e.path()).collect();
        dirs.sort();
        v.extend(dirs.into_iter().filter_map(|d| Extension::read(d, builtin)).map(Rc::new));
    }
    Installed(v)
}

/// Endings of files that the highlighter has colours for, but doesn't know by itself.
const ENDINGS: &[(&str, &str)] = &[
    ("dart", "dart"), ("hcl", "hcl"), ("prisma", "prisma"), ("graphql gql", "graphql"), ("ex exs", "elixir"), ("zig zon", "zig"), ("nim nims", "nim"), ("scala sc sbt", "scala"), ("astro", "astro"), ("proto", "proto"), ("sol", "solidity"), ("ml mli", "ocaml"),
    ("rkt", "racket"), ("cr", "crystal"), ("v", "v"), ("wgsl", "wgsl"), ("glsl vert frag", "glsl"), ("nix", "nix"), ("gradle groovy", "groovy"), ("tex sty cls", "latex"), ("bib", "bibtex"), ("csv", "csv"), ("mdx", "mdx"), ("feature", "gherkin"), ("pas", "pascal"), ("cbl cob", "cobol"),
    ("asm s", "asm"), ("cljs cljc", "clojure"), ("coffee", "coffee"), ("jsonl ndjson", "jsonl"), ("json5", "json5"), ("rst", "rst"), ("twig", "twig"), ("liquid", "liquid"), ("erb", "erb"), ("haml", "haml"), ("pug", "pug"), ("sass", "sass"), ("postcss pcss", "postcss"), ("cmake", "cmake"),
    ("bicep", "bicep"), ("gleam", "gleam"), ("fish", "fish"), ("vb", "vb"), ("cue", "cue"), ("jsonnet libsonnet", "jsonnet"), ("templ", "templ"), ("m", "objective-c"), ("mm", "objective-cpp"), ("ada adb ads", "ada"), ("d", "d"), ("elm", "elm"), ("purs", "purescript"), ("reg", "reg"),
    ("el", "emacs-lisp"), ("scm ss", "scheme"), ("pl pm", "perl"), ("r R", "r"), ("diff patch", "diff"), ("ini", "ini"), ("log", "log"), ("mermaid mmd", "mermaid"), ("razor cshtml", "razor"), ("odin", "odin"), ("luau", "luau"), ("move", "move"), ("hx", "haxe"), ("raku", "raku"),
    ("sv svh", "system-verilog"), ("vhd vhdl", "vhdl"), ("wat", "wasm"), ("cypher", "cypher"), ("kdl", "kdl"), ("plist", "xml"),
];
/// Teaches the highlighter the grammars that installed extensions bring.
pub fn load_grammars(set: &Installed, hl: &irosashi::Highlighter) {
    for (ends, lang) in ENDINGS { for e in ends.split(' ') { if hl.detect_language(&format!("a.{e}")).is_none() { hl.register_extension(e, lang); } } }
    for e in set.0.iter().filter(|e| !e.builtin) {
        for g in e.contrib("grammars") {
            let (Some(path), Some(lang)) = (g["path"].as_str(), g["language"].as_str()) else { continue };
            if let Ok(bytes) = std::fs::read(e.dir.join(path)) { let _ = hl.load_language(lang, bytes); }
        }
        for l in e.contrib("languages") {
            let Some(id) = l["id"].as_str() else { continue };
            for x in l["extensions"].as_array().into_iter().flatten().filter_map(Value::as_str) { hl.register_extension(x.trim_start_matches('.'), id); }
            for x in l["filenames"].as_array().into_iter().flatten().filter_map(Value::as_str) { hl.register_filename(x, id); }
        }
    }
}

#[derive(Clone, Debug)]
pub struct Found { pub id: String, pub name: String, pub publisher: String, pub about: String, pub downloads: u64, pub version: String, pub manifest_url: String, pub download: String, pub icon: Option<String> }

const REGISTRY: &str = "https://open-vsx.org";
const MAX_VSIX: u64 = 200 << 20;

pub fn secure(url: &str) -> anyhow::Result<()> {
    anyhow::ensure!(url.starts_with("https://") || cfg!(any(test, feature = "shot")) && url.starts_with("http://127.0.0.1:"), "not a secure address");
    Ok(())
}
pub fn fetch(url: &str, limit: u64) -> anyhow::Result<Vec<u8>> {
    secure(url)?;
    // A host can have an address that never answers, and macOS would wait on it for over a minute.
    let ask = || ureq::get(url).config().timeout_connect(Some(std::time::Duration::from_secs(8))).build().header("User-Agent", "Kalpa-Code").call();
    let mut r = ask().or_else(|e| if matches!(e, ureq::Error::StatusCode(_)) { Err(e) } else { ask().or_else(|_| ask()) })?;
    let mut v = vec![];
    r.body_mut().as_reader().take(limit + 1).read_to_end(&mut v)?;
    anyhow::ensure!(v.len() as u64 <= limit, "the file is too large");
    Ok(v)
}

/// What fits in Kalpa's own library, and then what the marketplace has. Either will do if the other can't be reached.
pub fn search(query: &str) -> anyhow::Result<Vec<Found>> {
    let (mut own, rest) = std::thread::scope(|s| { let own = s.spawn(|| crate::library::search(query)); let rest = search_registry(query); (own.join().unwrap_or_default(), rest) });
    match rest { Ok(v) => own.extend(v.into_iter().filter(|f| !crate::library::ours(&f.id) && !crate::zed::theirs(&f.id))), Err(e) if own.is_empty() => return Err(e), Err(_) => {} }
    Ok(own)
}
/// One by its name.
pub fn find(id: &str) -> anyhow::Result<Found> {
    if crate::library::ours(id) { return crate::library::find(id); }
    if crate::zed::theirs(id) { return crate::zed::find(id); }
    let (ns, name) = id.split_once('.').filter(|_| safe_id(id)).ok_or_else(|| anyhow::anyhow!("a bad name"))?;
    found(&serde_json::from_slice(&fetch(&format!("{REGISTRY}/api/{ns}/{name}"), 4 << 20)?)?).ok_or_else(|| anyhow::anyhow!("there is no {id}"))
}
fn search_registry(query: &str) -> anyhow::Result<Vec<Found>> {
    let q: String = query.bytes().map(|b| if b.is_ascii_alphanumeric() { (b as char).to_string() } else { format!("%{b:02X}") }).collect();
    let v: Value = serde_json::from_slice(&fetch(&format!("{REGISTRY}/api/-/search?query={q}&size=30&sortBy=relevance"), 8 << 20)?)?;
    Ok(v["extensions"].as_array().into_iter().flatten().filter_map(found).collect())
}
fn found(x: &Value) -> Option<Found> {
    let s = |k: &str| x[k].as_str().unwrap_or("").to_string();
    Some(Found { id: format!("{}.{}", x["namespace"].as_str()?, x["name"].as_str()?), name: x["displayName"].as_str().filter(|s| !s.is_empty()).unwrap_or(x["name"].as_str()?).into(),
        publisher: s("namespace"), about: s("description"), downloads: x["downloadCount"].as_u64().unwrap_or(0), version: s("version"),
        // Search results leave the manifest out, but it sits beside the download.
        manifest_url: x["files"]["download"].as_str()?.rsplit_once('/')?.0.to_string() + "/package.json", download: x["files"]["download"].as_str()?.into(), icon: x["files"]["icon"].as_str().map(Into::into) })
}
pub fn manifest(f: &Found) -> anyhow::Result<Value> {
    Ok(serde_json::from_slice(&irosashi::jsonc_to_json(&fetch(&f.manifest_url, 4 << 20)?))?)
}
pub fn install(f: &Found) -> anyhow::Result<String> { if crate::library::ours(&f.id) { return crate::library::install(&f.id); } if crate::zed::theirs(&f.id) { return crate::zed::install(f); } unpack(&fetch(&f.download, MAX_VSIX)?) }

/// Unpacks a .vsix (a zip) beside the others, then moves it into place.
pub fn unpack(vsix: &[u8]) -> anyhow::Result<String> {
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(vsix))?;
    place(|tmp| {
        let mut total = 0u64;
        let m: Value = zip.by_name("extension/package.json").ok().and_then(|f| { let mut v = vec![]; f.take(4 << 20).read_to_end(&mut v).ok()?; serde_json::from_slice(&irosashi::jsonc_to_json(&v)).ok() }).unwrap_or_default();
        let runs = support(&id_of(&m), &m) == Support::Runs;
        for i in 0..zip.len() {
            let mut f = zip.by_index(i)?;
            // `enclosed_name` refuses paths that climb out of the folder.
            let Some(name) = f.enclosed_name() else { continue };
            let Ok(rel) = name.strip_prefix("extension") else { continue };
            // Code is only kept where it runs.
            if f.is_dir() || f.is_symlink() || rel.components().any(|c| c.as_os_str() == "node_modules") { continue; }
            if matches!(rel.extension().and_then(|e| e.to_str()), Some("map" | "node" | "wasm" | "ts")) || !runs && is_code(rel) { continue; }
            let to = tmp.join(rel);
            std::fs::create_dir_all(to.parent().unwrap())?;
            total += std::io::copy(&mut (&mut f).take(MAX_VSIX), &mut std::fs::File::create(to)?)?;
            anyhow::ensure!(total < 2 * MAX_VSIX, "the extension is too large");
        }
        Ok(())
    })
}
/// Has an extension written to a new folder, and only then puts it where the others are.
pub fn place(write: impl FnOnce(&Path) -> anyhow::Result<()>) -> anyhow::Result<String> {
    static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    std::fs::create_dir_all(dir())?;
    let tmp = dir().join(format!(".new-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    let done = (|| {
        std::fs::create_dir_all(&tmp)?;
        write(&tmp)?;
        let e = Extension::read(tmp.clone(), false).ok_or_else(|| anyhow::anyhow!("not an extension"))?;
        let id = e.id();
        anyhow::ensure!(safe_id(&id), "the extension has a bad name");
        let to = dir().join(&id);
        if to.exists() { std::fs::remove_dir_all(&to)?; }
        std::fs::rename(&tmp, to)?;
        // Only the library says that its own came from it, once this is done.
        crate::kit::trust(&id, None);
        Ok(id)
    })();
    let _ = std::fs::remove_dir_all(&tmp);
    done
}
fn is_code(p: &Path) -> bool { matches!(p.extension().and_then(|e| e.to_str()), Some("js" | "cjs" | "mjs")) }
fn safe_id(id: &str) -> bool { !id.starts_with('.') && !id.contains("..") && id.len() < 200 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b)) }

pub fn uninstall(e: &Extension) -> std::io::Result<()> {
    if e.builtin || !e.dir.starts_with(dir()) { return Ok(()); }
    // Put in again, it asks again.
    set_leave(&e.id(), None);
    crate::kit::trust(&e.id(), None);
    std::fs::remove_dir_all(&e.dir)
}

/// Copies the extensions VS Code has on this Mac, without their code where it doesn't run. Gives how many came across.
pub fn import_from_vscode(root: &Path) -> usize {
    let mut n = 0;
    for d in std::fs::read_dir(root).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_dir()) {
        let Some(e) = Extension::read(d.clone(), false) else { continue };
        let id = e.id();
        // Microsoft's own extensions are licensed for its products only.
        let runs = e.support() == Support::Runs;
        if id.starts_with("ms-") || !safe_id(&id) || !runs && !matches!(e.support(), Support::Data | Support::Partly) { continue; }
        let to = dir().join(&id);
        if to.exists() { continue; }
        if copy_parts(&d, &to, runs, 0).is_ok() { n += 1; } else { let _ = std::fs::remove_dir_all(&to); }
    }
    n
}
fn copy_parts(from: &Path, to: &Path, code: bool, depth: u8) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for f in std::fs::read_dir(from)?.flatten() {
        let (p, t) = (f.path(), f.file_type()?);
        if t.is_dir() && depth < 8 && f.file_name() != "node_modules" { copy_parts(&p, &to.join(f.file_name()), code, depth + 1)?; }
        else if t.is_file() && matches!(p.extension().and_then(|e| e.to_str()), Some("json" | "tmLanguage" | "tmTheme" | "svg" | "png" | "ttf" | "woff" | "jsonc" | "md")) || t.is_file() && code && is_code(&p) { std::fs::copy(&p, to.join(f.file_name()))?; }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    #[test]
    fn endings_have_colours() {
        let hl = irosashi::Highlighter::new().unwrap();
        load_grammars(&Installed(vec![]), &hl);
        for (ends, lang) in ENDINGS { for e in ends.split(' ') {
            assert!(hl.detect_language(&format!("a.{e}")).is_some(), "{e}");
            assert!(hl.languages().iter().any(|l| **l == **lang), "{lang}");
        } }
        assert_eq!(hl.detect_language("a.dart").as_deref(), Some("dart"));
    }
    #[test]
    fn unpack_keeps_data_and_refuses_escapes() {
        let home = std::env::temp_dir().join(format!("kalpa-code-test-{}", std::process::id()));
        // Safety: this is the only test that reads the variable.
        unsafe { std::env::set_var("KALPA_CODE_HOME", &home) };
        let mut z = zip::ZipWriter::new(std::io::Cursor::new(vec![]));
        let o = zip::write::SimpleFileOptions::default();
        for (n, t) in [("extension/package.json", r#"{"name":"t","publisher":"me","contributes":{"themes":[{}]},"main":"x.js"}"#), ("extension/x.js", "1"), ("extension/themes/a.json", "{}"), ("extension/../../../evil.json", "{}")] {
            z.start_file(n, o).unwrap(); z.write_all(t.as_bytes()).unwrap();
        }
        // One that runs keeps its code, but no programs of its own and no packages.
        let mut r = zip::ZipWriter::new(std::io::Cursor::new(vec![]));
        for (n, t) in [("extension/x.node", "1"), ("extension/package.json", r#"{"name":"Indent-Rainbow","publisher":"oderwat","main":"./dist/x","contributes":{"configuration":[{"properties":{"a.b":{"type":"boolean"}}},{"properties":{"a.c":{"type":["string","null"],"default":"x"}}}]}}"#), ("extension/dist/x.js", "1"), ("extension/node_modules/y.js", "1")] {
            r.start_file(n, o).unwrap(); r.write_all(t.as_bytes()).unwrap();
        }
        let id = unpack(&z.finish().unwrap().into_inner()).unwrap();
        assert_eq!(id, "me.t");
        assert!(dir().join("me.t/themes/a.json").exists() && !dir().join("me.t/x.js").exists() && !home.join("evil.json").exists());
        assert_eq!(scan().0[0].support(), Support::Partly);
        assert_eq!(unpack(&r.finish().unwrap().into_inner()).unwrap(), "oderwat.indent-rainbow");
        let at = |p: &str| dir().join("oderwat.indent-rainbow").join(p).exists();
        assert!(at("dist/x.js") && !at("x.node") && !at("node_modules/y.js"));
        let e = scan().0.into_iter().find(|e| e.id() == "oderwat.indent-rainbow").unwrap();
        assert_eq!((e.support(), e.settings()), (Support::Runs, vec![("a.b".into(), json!(false)), ("a.c".into(), json!("x"))]));
        // The same from a folder, as VS Code has them.
        std::fs::rename(dir().join("oderwat.indent-rainbow"), home.join("theirs")).unwrap();
        std::fs::create_dir_all(home.join("all")).unwrap();
        std::fs::rename(home.join("theirs"), home.join("all/oderwat.indent-rainbow-8.4.0")).unwrap();
        assert!(import_from_vscode(&home.join("all")) == 1 && at("dist/x.js"));
        std::fs::remove_dir_all(home).unwrap();
        // A picture is shrunk once, then read from disk.
        let mut png = std::io::Cursor::new(vec![]);
        image::RgbaImage::new(400, 200).write_to(&mut png, image::ImageFormat::Png).unwrap();
        let home = std::env::temp_dir().join(format!("kalpa-code-test-{}", std::process::id()));
        assert_eq!(small("k", 100, || Ok(png.into_inner())).unwrap().1, 100.);
        assert_eq!(small("k", 100, || anyhow::bail!("asked twice")).unwrap().2, 50.);
        assert!(small("bad", 100, || Ok(vec![1, 2, 3])).is_err());
        std::fs::remove_dir_all(home).unwrap();
        let s = |id: &str, m: &str| supported(id, &serde_json::from_str(m).unwrap());
        assert!(s("a.b", r#"{"contributes":{"themes":[{}]}}"#) && s("a.b", r#"{"main":"x","categories":["Themes"],"contributes":{"themes":[{}]}}"#) && s("golang.Go", r#"{"main":"x"}"#));
        assert!(!s("a.b", r#"{"main":"x"}"#) && !s("a.b", r#"{"extensionPack":["c.d"]}"#) && !s("a.b", r#"{"main":"x","categories":["Linters"],"contributes":{"snippets":[{}]}}"#));
        assert!(!safe_id("../x") && !safe_id(".x"));
    }
}
