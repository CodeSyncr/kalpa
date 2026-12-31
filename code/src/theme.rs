//! VS Code colour themes: the same JSON files, for both the interface and the code.
use crate::config::{self, read_jsonc};
use gpui::{App, Global, Hsla, Rgba};
use irosashi::{Highlighter, Theme};
use serde_json::{Map, Value, json};
use std::{collections::HashMap, path::{Path, PathBuf}, rc::Rc, sync::Arc};

pub const DEFAULT: &str = "Kalpa Comet";

pub fn parse_color(s: &str) -> Option<Hsla> {
    let h = s.strip_prefix('#')?;
    if !h.is_ascii() { return None; }
    let long: String = if h.len() <= 4 { h.chars().flat_map(|c| [c, c]).collect() } else { h.into() };
    let v = u32::from_str_radix(&long, 16).ok()?;
    let v = match long.len() { 6 => (v << 8) | 0xff, 8 => v, _ => return None };
    let f = |n: u32| ((v >> n) & 0xff) as f32 / 255.;
    Some(Rgba { r: f(24), g: f(16), b: f(8), a: f(0) }.into())
}

macro_rules! ui {
    ($($field:ident = $key:literal, $dark:literal, $light:literal;)*) => {
        #[derive(Clone)]
        pub struct Ui { pub name: String, pub dark: bool, pub ansi: [Hsla; 16], /// Brackets by how deep they are, over and over.
            pub brackets: Vec<Hsla>, pub code: Arc<Theme>, /// All that the theme sets, by VS Code's names.
            named: Rc<Map<String, Value>>, $(pub $field: Hsla,)* }
        impl Ui {
            /// A colour by VS Code's name for it, whether the theme sets it or not.
            pub fn color(&self, id: &str) -> Option<Hsla> {
                if let Some(c) = self.named.get(id).and_then(Value::as_str).and_then(parse_color) { return Some(c); }
                $(if $key.split('|').next() == Some(id) { return Some(self.$field); })*
                let a = |i: usize| Some(self.ansi[i]);
                match id {
                    "charts.red" | "errorForeground" | "list.errorForeground" | "problemsErrorIcon.foreground" => Some(self.error), "charts.yellow" | "list.warningForeground" | "problemsWarningIcon.foreground" => Some(self.warn), "charts.blue" | "problemsInfoIcon.foreground" => Some(self.info),
                    "charts.green" | "testing.iconPassed" => a(2), "charts.orange" => Some(self.modified), "charts.purple" => a(5), "charts.foreground" | "icon.foreground" => Some(self.text), "charts.lines" | "disabledForeground" => Some(self.dim),
                    "editor.rangeHighlightBackground" | "editor.wordHighlightBackground" => Some(if self.dark { gpui::white().opacity(0.06) } else { self.find }),
                    _ => id.strip_prefix("terminal.ansi").and_then(|n| { let (b, n) = match n.strip_prefix("Bright") { Some(n) => (8, n), None => (0, n) }; ["Black","Red","Green","Yellow","Blue","Magenta","Cyan","White"].iter().position(|x| *x == n).and_then(|i| a(b + i)) }),
                }
            }
            fn build(name: String, dark: bool, code: Arc<Theme>, c: &Map<String, Value>) -> Ui {
                let get = |keys: &str, d: &str, l: &str| keys.split('|')
                    .find_map(|k| c.get(k).and_then(Value::as_str).and_then(parse_color))
                    .unwrap_or_else(|| parse_color(if dark { d } else { l }).unwrap());
                let names = ["Black","Red","Green","Yellow","Blue","Magenta","Cyan","White"];
                let d = ["#1d2027","#f47c7c","#7fd6a4","#f3c677","#7cb0ff","#c79bff","#6fd3e0","#d6dae3","#626977","#ff9b9b","#9de8bd","#ffd894","#a2c7ff","#dabcff","#95e6f0","#f4f6fa"];
                let l = ["#24262b","#c33434","#1f7a55","#94650f","#2a62c4","#7b45b8","#13798a","#6e6e73","#5d6068","#d64545","#2a9168","#ad7a1c","#3f78dc","#9159cf","#2090a3","#a1a1a6"];
                let ansi = std::array::from_fn(|i| {
                    let key = format!("terminal.ansi{}{}", if i > 7 { "Bright" } else { "" }, names[i % 8]);
                    get(&key, d[i], l[i])
                });
                // The last three are clear unless the theme sets them, and clear ones are left out.
                let d = ["#ffd700", "#da70d6", "#179fff"];
                let l = ["#0431fa", "#319331", "#7b3814"];
                let brackets = (0..6).map(|i| get(&format!("editorBracketHighlight.foreground{}", i + 1), d.get(i).unwrap_or(&"#0000"), l.get(i).unwrap_or(&"#0000"))).filter(|c| c.a > 0.).collect();
                Ui { name, dark, ansi, brackets, code, named: Rc::new(c.clone()), $($field: get($key, $dark, $light),)* }
            }
        }
    };
}
ui! {
    bg = "editor.background", "#1f1f1f", "#ffffff";
    fg = "editor.foreground|foreground", "#cccccc", "#3b3b3b";
    text = "foreground", "#cccccc", "#3b3b3b";
    dim = "descriptionForeground", "#9d9d9d", "#6b6b6b";
    accent = "kalpa.accent|activityBarBadge.background|button.background|focusBorder", "#0078d4", "#005fb8";
    focus = "focusBorder", "#0078d4", "#005fb8";
    side_bg = "sideBar.background", "#181818", "#f8f8f8";
    side_fg = "sideBar.foreground|foreground", "#cccccc", "#3b3b3b";
    border = "sideBar.border|panel.border|editorGroup.border", "#2b2b2b", "#e5e5e5";
    act_bg = "activityBar.background", "#181818", "#f8f8f8";
    act_fg = "activityBar.foreground", "#d7d7d7", "#1f1f1f";
    act_dim = "activityBar.inactiveForeground", "#868686", "#616161";
    title_bg = "titleBar.activeBackground", "#181818", "#f8f8f8";
    title_fg = "titleBar.activeForeground|foreground", "#cccccc", "#1e1e1e";
    tabs_bg = "editorGroupHeader.tabsBackground", "#181818", "#f8f8f8";
    tab_on = "tab.activeBackground|editor.background", "#1f1f1f", "#ffffff";
    tab_fg = "tab.activeForeground", "#ffffff", "#3b3b3b";
    tab_dim = "tab.inactiveForeground", "#9d9d9d", "#868686";
    status_bg = "statusBar.background", "#181818", "#f8f8f8";
    status_fg = "statusBar.foreground", "#cccccc", "#3b3b3b";
    panel_bg = "panel.background", "#181818", "#f8f8f8";
    button = "button.background", "#0078d4", "#005fb8";
    button_fg = "button.foreground", "#ffffff", "#ffffff";
    button_hover = "button.hoverBackground", "#026ec1", "#0258a8";
    input_bg = "input.background", "#313131", "#ffffff";
    input_border = "input.border|sideBar.border", "#3c3c3c", "#cecece";
    placeholder = "input.placeholderForeground", "#989898", "#767676";
    hover = "list.hoverBackground", "#2a2d2e", "#f2f2f2";
    active = "list.activeSelectionBackground", "#37373d", "#e8e8e8";
    active_fg = "list.activeSelectionForeground|foreground", "#ffffff", "#000000";
    line_no = "editorLineNumber.foreground", "#6e7681", "#6e7681";
    line_no_on = "editorLineNumber.activeForeground", "#cccccc", "#171184";
    selection = "editor.selectionBackground", "#264f78", "#add6ff";
    line_hl = "editor.lineHighlightBackground|editor.lineHighlightBorder", "#28282866", "#eeeeee66";
    guide = "editorIndentGuide.background1|editorIndentGuide.background", "#40404080", "#d3d3d380";
    guide_on = "editorIndentGuide.activeBackground1|editorIndentGuide.activeBackground", "#707070", "#939393";
    cursor = "editorCursor.foreground", "#aeafad", "#000000";
    stray = "editorBracketHighlight.unexpectedBracket.foreground", "#ff1212cc", "#ff1212cc";
    find = "editor.findMatchHighlightBackground", "#ea5c0055", "#ea5c0055";
    find_on = "editor.findMatchBackground", "#9e6a03", "#a8ac94";
    widget = "editorWidget.background|quickInput.background", "#202020", "#f8f8f8";
    widget_border = "editorWidget.border|widget.border", "#454545", "#c8c8c8";
    error = "editorError.foreground", "#f14c4c", "#d13438";
    warn = "editorWarning.foreground", "#cca700", "#a06a00";
    info = "editorInfo.foreground", "#3794ff", "#1a85ff";
    added = "gitDecoration.untrackedResourceForeground", "#73c991", "#007100";
    modified = "gitDecoration.modifiedResourceForeground", "#e2c08d", "#895503";
    deleted = "gitDecoration.deletedResourceForeground", "#c74e39", "#ad0707";
    link = "textLink.foreground", "#4daafc", "#005fb8";
    code_bg = "textCodeBlock.background", "#2b2b2b", "#f0f0f0";
}
impl Global for UiGlobal {}
pub struct UiGlobal(pub Rc<Ui>);
pub struct Lang(pub Arc<Highlighter>);
impl Global for Lang {}

pub fn ui(cx: &App) -> Rc<Ui> { cx.global::<UiGlobal>().0.clone() }
pub fn lang(cx: &App) -> Arc<Highlighter> { cx.global::<Lang>().0.clone() }

/// A theme file with everything it includes folded in.
fn merged(path: &Path, depth: u8) -> Option<Map<String, Value>> {
    let Value::Object(mut me) = read_jsonc(path)? else { return None };
    if depth == 0 { return Some(me); }
    let Some(inc) = me.get("include").and_then(Value::as_str) else { return Some(me) };
    let mut base = merged(&path.parent()?.join(inc), depth - 1)?;
    let mut colors = base.remove("colors").and_then(|v| match v { Value::Object(m) => Some(m), _ => None }).unwrap_or_default();
    if let Some(Value::Object(c)) = me.remove("colors") { colors.extend(c); }
    let mut tokens = base.remove("tokenColors").and_then(|v| match v { Value::Array(a) => Some(a), _ => None }).unwrap_or_default();
    if let Some(Value::Array(t)) = me.remove("tokenColors") { tokens.extend(t); }
    base.extend(me);
    base.insert("colors".into(), Value::Object(colors));
    base.insert("tokenColors".into(), Value::Array(tokens));
    Some(base)
}

#[derive(Clone)]
pub struct ThemeEntry { pub label: String, pub dark: bool, pub path: PathBuf }

pub fn list(cx: &App) -> Vec<ThemeEntry> {
    let mut v = vec![];
    for e in &cx.global::<crate::extensions::Installed>().0 {
        for t in e.contrib("themes") {
            let Some(p) = t["path"].as_str() else { continue };
            v.push(ThemeEntry { label: e.nls(t["label"].as_str().or(t["id"].as_str()).unwrap_or(p)),
                dark: t["uiTheme"].as_str().is_none_or(|u| u != "vs" && u != "hc-light"), path: e.dir.join(p) });
        }
    }
    v.sort_by_key(|t| (!t.label.starts_with("Kalpa"), !t.dark, t.label.to_lowercase()));
    v.dedup_by(|a, b| a.label == b.label);
    v
}

pub fn load(cx: &App, label: &str) -> Option<Ui> {
    let entry = list(cx).into_iter().find(|t| t.label == label)?;
    let mut doc = merged(&entry.path, 6)?;
    // Older themes point at a .tmTheme file; their code keeps the default colours.
    if !doc.get("tokenColors").is_some_and(Value::is_array) { doc.insert("tokenColors".into(), json!([])); }
    doc.insert("type".into(), json!(if entry.dark { "dark" } else { "light" }));
    doc.insert("name".into(), json!(label));
    let colors = doc.get("colors").and_then(Value::as_object).cloned().unwrap_or_default();
    let hl = lang(cx);
    hl.load_theme(label, serde_json::to_vec(&doc).ok()?).ok()?;
    let code = hl.registry().theme(label).ok()?;
    Some(Ui::build(label.into(), entry.dark, code, &colors))
}

pub fn apply(cx: &mut App, label: &str) {
    if let Some(u) = load(cx, label).or_else(|| load(cx, DEFAULT)) {
        cx.set_global(UiGlobal(Rc::new(u)));
        cx.refresh_windows();
    }
}

/// VS Code's language rules: comments, brackets and the like, read once for each language.
#[derive(Default, Clone)]
pub struct LangRules { pub line: Option<String>, pub block: Option<(String, String)>, pub pairs: Vec<(char, char)>, /// The brackets that are coloured by depth, a bit for each of `()`, `[]`, `{}` and `<>`.
    pub nest: u8 }
#[derive(Default)]
pub struct RulesCache(HashMap<String, Rc<LangRules>>);
impl Global for RulesCache {}

/// VS Code's name for a language.
pub fn lang_id(lang: &str) -> &str {
    match lang { "tsx" => "typescriptreact", "jsx" => "javascriptreact", "shell" | "bash" | "sh" | "zsh" => "shellscript", "make" => "makefile", "docker" => "dockerfile", "text" => "plaintext", l => l }
}
pub fn rules(cx: &mut App, lang: &str) -> Rc<LangRules> {
    if let Some(r) = cx.global::<RulesCache>().0.get(lang) { return r.clone(); }
    let id = lang_id(lang);
    let file = cx.global::<crate::extensions::Installed>().0.iter().find_map(|e| {
        e.contrib("languages").iter().find(|l| l["id"] == id && l["configuration"].is_string())
            .map(|l| e.dir.join(l["configuration"].as_str().unwrap()))
    });
    let v = file.and_then(|f| config::read_jsonc(&f)).unwrap_or_default();
    let text = |v: &Value| v.as_str().or(v["comment"].as_str()).map(String::from);
    let block = &v["comments"]["blockComment"];
    let mut r = LangRules { line: text(&v["comments"]["lineComment"]),
        block: block[0].as_str().zip(block[1].as_str()).map(|(a, b)| (a.into(), b.into())), pairs: vec![], nest: 0 };
    let bit = |p: &Value| ["()", "[]", "{}", "<>"].iter().position(|k| Some(k.split_at(1)) == p[0].as_str().zip(p[1].as_str())).map_or(0, |i| 1 << i);
    r.nest = match v["colorizedBracketPairs"].as_array().or(v["brackets"].as_array()) { Some(a) => a.iter().map(bit).fold(0, |a, b| a | b), None if v.is_object() || matches!(lang, "text" | "log" | "diff") => 0, None => 7 };
    for p in v["autoClosingPairs"].as_array().into_iter().flatten() {
        let (a, b) = if p.is_array() { (&p[0], &p[1]) } else { (&p["open"], &p["close"]) };
        let one = |v: &Value| { let mut c = v.as_str()?.chars(); c.next().filter(|_| c.next().is_none()) };
        if let (Some(a), Some(b)) = (one(a), one(b)) { r.pairs.push((a, b)); }
    }
    if r.pairs.is_empty() && lang != "text" { r.pairs = vec![('(', ')'), ('[', ']'), ('{', '}'), ('"', '"')]; }
    let r = Rc::new(r);
    cx.global_mut::<RulesCache>().0.insert(lang.into(), r.clone());
    r
}
