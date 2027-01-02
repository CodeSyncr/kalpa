//! VS Code's codicons, and file icons from any icon theme that uses a font or pictures.
use crate::{config, theme::{parse_color, ui}};
use gpui::{prelude::*, *};
use serde_json::Value;
use std::{collections::HashMap, path::{Path, PathBuf}, sync::OnceLock};

pub fn glyph(name: &str) -> SharedString {
    static MAP: OnceLock<HashMap<String, SharedString>> = OnceLock::new();
    MAP.get_or_init(|| {
        let v: HashMap<String, u32> = serde_json::from_str(include_str!("../assets/codicons.json")).unwrap();
        v.into_iter().filter_map(|(k, c)| Some((k, char::from_u32(c)?.to_string().into()))).collect()
    }).get(name).cloned().unwrap_or_else(|| "\u{ea74}".into())
}

pub fn icon(name: &str, size: f32, color: Hsla) -> Div {
    div().flex_none().font_family("codicon").text_size(px(size)).line_height(px(size)).text_color(color).child(glyph(name))
}

/// A file icon theme, in VS Code's format.
pub struct FileIcons { doc: Value, dir: PathBuf, pub font: bool }
impl Global for FileIcons {}

impl FileIcons {
    pub fn load(cx: &App, id: &str) -> Self {
        let installed = &cx.global::<crate::extensions::Installed>().0;
        let find = |id: &str| installed.iter().find_map(|e| {
            e.contrib("iconThemes").iter().find(|t| t["id"] == id).and_then(|t| Some(e.dir.join(t["path"].as_str()?)))
        });
        let path = find(id).or_else(|| find("vs-seti")).unwrap_or_default();
        let doc = config::read_jsonc(&path).unwrap_or_default();
        let font = doc["fonts"].as_array().is_some_and(|f| !f.is_empty());
        // Seti's font is registered at start; another theme's TrueType font is added here.
        if font && doc["fonts"][0]["id"] != "seti"
            && let Some(p) = doc["fonts"][0]["src"][0]["path"].as_str()
            && let Ok(bytes) = std::fs::read(path.parent().unwrap_or(Path::new("")).join(p)) {
            let _ = cx.text_system().add_fonts(vec![bytes.into()]);
        }
        FileIcons { doc, dir: path.parent().map(Path::to_path_buf).unwrap_or_default(), font }
    }

    fn key(&self, light: bool, name: &str, folder: Option<bool>) -> Option<&str> {
        let lower = name.to_lowercase();
        let pick = |root: &Value| -> Option<String> {
            if let Some(open) = folder {
                let (named, plain) = if open { ("folderNamesExpanded", "folderExpanded") } else { ("folderNames", "folder") };
                return root[named][&lower].as_str().or(root[plain].as_str()).map(String::from);
            }
            if let Some(k) = root["fileNames"][&lower].as_str() { return Some(k.into()); }
            let mut rest = lower.as_str();
            while let Some((_, ext)) = rest.split_once('.') {
                if let Some(k) = root["fileExtensions"][ext].as_str() { return Some(k.into()); }
                rest = ext;
            }
            let lang = language_id(&lower);
            root["languageIds"][lang].as_str().map(String::from)
        };
        let k = (if light { pick(&self.doc["light"]) } else { None }).or_else(|| pick(&self.doc))
            .or_else(|| self.doc[if folder.is_some() { "folder" } else { "file" }].as_str().map(String::from))?;
        self.doc["iconDefinitions"].as_object()?.get_key_value(&k).map(|(k, _)| k.as_str())
    }
}

/// VS Code's language id for a file name, for icon themes that go by language.
pub fn language_id(name: &str) -> &'static str {
    match name.rsplit('.').next().unwrap_or("") {
        "rs" => "rust", "go" => "go", "py" => "python", "js" | "mjs" | "cjs" => "javascript", "ts" | "mts" => "typescript",
        "tsx" => "typescriptreact", "jsx" => "javascriptreact", "json" => "json", "jsonc" => "jsonc", "md" => "markdown",
        "html" | "htm" => "html", "css" => "css", "scss" => "scss", "less" => "less", "c" | "h" => "c", "cpp" | "cc" | "hpp" => "cpp",
        "java" => "java", "rb" => "ruby", "php" => "php", "sh" | "zsh" | "bash" => "shellscript", "swift" => "swift", "sql" => "sql",
        "yml" | "yaml" => "yaml", "xml" | "plist" => "xml", "lua" => "lua", "dart" => "dart", "vue" => "vue", "kt" => "kotlin",
        "cs" => "csharp", "toml" | "ini" | "conf" => "ini", "makefile" => "makefile", "dockerfile" => "dockerfile", _ => "plaintext",
    }
}

/// The icon for a file, or a folder (`Some(open)`).
pub fn file_icon(cx: &App, name: &str, folder: Option<bool>) -> AnyElement {
    let u = ui(cx);
    let set = cx.global::<FileIcons>();
    if let Some(open) = folder && set.font { return icon(if open { "chevron-down" } else { "chevron-right" }, 14., u.dim).into_any_element(); }
    let Some(key) = set.key(!u.dark, name, folder) else {
        if let Some(open) = folder { return icon(if open { "folder-opened" } else { "folder" }, 14., u.dim).into_any_element(); }
        return icon("file", 14., u.dim).into_any_element() };
    let def = &set.doc["iconDefinitions"][key];
    if let Some(p) = def["iconPath"].as_str() {
        return img(set.dir.join(p)).flex_none().size(px(16.)).into_any_element();
    }
    let ch = def["fontCharacter"].as_str().and_then(|s| {
        s.strip_prefix('\\').and_then(|h| u32::from_str_radix(h, 16).ok()).and_then(char::from_u32).map(String::from).or(Some(s.into()))
    }).unwrap_or_default();
    let color = def["fontColor"].as_str().and_then(parse_color).unwrap_or(u.dim);
    let font = set.doc["fonts"][0]["id"].as_str().unwrap_or("seti").to_string();
    div().flex_none().w(px(16.)).flex().justify_center().font_family(font).text_size(px(18.)).line_height(px(18.)).text_color(color).child(ch).into_any_element()
}
