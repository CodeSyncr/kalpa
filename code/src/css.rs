//! Suggestions for CSS, SCSS and Less. They come from data in the app, so they need no language server.
use serde_json::Value;
use std::{collections::BTreeSet, sync::OnceLock};

pub struct Hint { pub label: String, pub detail: String, pub kind: u64, pub insert: String, pub caret: usize }

fn data() -> &'static Value { static D: OnceLock<Value> = OnceLock::new(); D.get_or_init(|| serde_json::from_str(include_str!("../assets/css.json")).unwrap_or_default()) }
pub fn is(lang: &str) -> bool { matches!(lang, "css" | "scss" | "less") }

const COLORS: &str = "transparent currentColor aliceblue antiquewhite aqua aquamarine azure beige bisque black blanchedalmond blue blueviolet brown burlywood cadetblue chartreuse chocolate coral cornflowerblue cornsilk crimson cyan darkblue darkcyan darkgoldenrod darkgray darkgreen darkkhaki darkmagenta darkolivegreen darkorange darkorchid darkred darksalmon darkseagreen darkslateblue darkslategray darkturquoise darkviolet deeppink deepskyblue dimgray dodgerblue firebrick floralwhite forestgreen fuchsia gainsboro ghostwhite gold goldenrod gray green greenyellow honeydew hotpink indianred indigo ivory khaki lavender lavenderblush lawngreen lemonchiffon lightblue lightcoral lightcyan lightgoldenrodyellow lightgray lightgreen lightpink lightsalmon lightseagreen lightskyblue lightslategray lightsteelblue lightyellow lime limegreen linen magenta maroon mediumaquamarine mediumblue mediumorchid mediumpurple mediumseagreen mediumslateblue mediumspringgreen mediumturquoise mediumvioletred midnightblue mintcream mistyrose moccasin navajowhite navy oldlace olive olivedrab orange orangered orchid palegoldenrod palegreen paleturquoise palevioletred papayawhip peachpuff peru pink plum powderblue purple rebeccapurple red rosybrown royalblue saddlebrown salmon sandybrown seagreen seashell sienna silver skyblue slateblue slategray snow springgreen steelblue tan teal thistle tomato turquoise violet wheat white whitesmoke yellow yellowgreen";

#[derive(Debug, PartialEq)]
enum Spot { Property, Value(String), Rule, Pseudo, Other }

/// What belongs at the end of `before`.
fn spot(before: &str, lang: &str) -> Spot {
    let c: Vec<char> = before.chars().collect();
    let (mut i, mut from) = (0, 0);
    // For each open block, whether it holds declarations and not whole rules, as @media does.
    let mut open: Vec<bool> = vec![];
    let text = |a: usize, z: usize| c[a..z].iter().collect::<String>().trim().to_string();
    while i < c.len() {
        match c[i] {
            '/' if c.get(i + 1) == Some(&'*') => { i += 2; loop { if i + 1 >= c.len() { return Spot::Other; } if c[i] == '*' && c[i + 1] == '/' { break; } i += 1; } i += 1; if text(from, i + 1).starts_with("/*") { from = i + 1; } }
            '/' if lang != "css" && c.get(i + 1) == Some(&'/') && (i == 0 || c[i - 1] != ':') => { while i < c.len() && c[i] != '\n' { i += 1; } if i == c.len() { return Spot::Other; } if text(from, i).starts_with("//") { from = i; } }
            q @ ('"' | '\'') => { i += 1; while i < c.len() && c[i] != q && c[i] != '\n' { if c[i] == '\\' { i += 1; } i += 1; } if i >= c.len() { return Spot::Other; } }
            '{' if i > 0 && matches!(c[i - 1], '#' | '@') => { while i < c.len() && c[i] != '}' { i += 1; } }
            '{' => {
                let h = text(from, i);
                let group = ["@media", "@supports", "@layer", "@container", "@scope", "@keyframes", "@starting-style"].iter().any(|g| h.starts_with(g));
                open.push(!group || open.last() == Some(&true));
                from = i + 1;
            }
            '}' => { open.pop(); from = i + 1; }
            ';' => from = i + 1,
            _ => {}
        }
        i += 1;
    }
    let s: String = c[from.min(c.len())..].iter().collect();
    let s = s.trim_start();
    let name = |t: &str| t.chars().all(|c| c.is_alphanumeric() || matches!(c, '-' | '_'));
    if let Some(r) = s.strip_prefix('@') && name(r) { return Spot::Rule; }
    let inside = open.last() == Some(&true);
    if let Some((p, _)) = s.split_once(':') {
        let p = p.trim();
        if p.starts_with('$') || p.starts_with('@') && lang == "less" { return Spot::Value(String::new()); }
        if inside && (p.starts_with("--") || data()["p"][p].is_object()) { return Spot::Value(p.into()); }
    }
    if s.starts_with('@') { return Spot::Other; }
    if inside && name(s) { return Spot::Property; }
    match s.rsplit_once(':') { Some((_, t)) if name(t) => Spot::Pseudo, _ => Spot::Other }
}

/// Suggestions between `before` and `after`. Nothing when the text there isn't something it knows.
pub fn complete(before: &str, after: &str, lang: &str) -> Option<Vec<Hint>> {
    let hint = |label: &str, detail: &str, kind: u64, insert: String| { let caret = insert.chars().count(); Hint { label: label.into(), detail: detail.into(), kind, insert, caret } };
    let list = |k: &str| data()[k].as_object().into_iter().flatten();
    Some(match spot(before, lang) {
        Spot::Property => {
            let has = after.trim_start_matches(|c: char| c.is_alphanumeric() || c == '-').trim_start().starts_with(':');
            list("p").map(|(n, v)| { let d = v["d"].as_str().unwrap_or(""); if has { hint(n, d, 10, n.clone()) } else { Hint { caret: n.len() + 2, ..hint(n, d, 10, format!("{n}: ;")) } } }).collect()
        }
        Spot::Value(p) => {
            let e = &data()["p"][&p];
            let mut v: Vec<Hint> = e["v"].as_array().into_iter().flatten().filter_map(Value::as_str).map(|s| {
                match s.strip_suffix("()") { Some(f) => Hint { caret: f.chars().count() + 1, ..hint(s, "", 12, s.into()) }, None => hint(s, "", 12, s.into()) }
            }).collect();
            let vars: BTreeSet<&str> = [before, after].into_iter().flat_map(|t| t.split(|c: char| !(c.is_alphanumeric() || matches!(c, '-' | '_' | ':')))).filter_map(|w| w.strip_suffix(':')).filter(|w| w.starts_with("--") && w.len() > 2).collect();
            // Inside var( only the name is missing.
            let open = before.trim_end_matches(|c: char| c.is_alphanumeric() || matches!(c, '-' | '_')).ends_with("var(");
            if open { return Some(vars.into_iter().map(|w| hint(w, "", 6, w.into())).collect()); }
            v.extend(vars.into_iter().map(|w| { let s = format!("var({w})"); hint(&s, "", 6, s.clone()) }));
            if e["c"] == true || p.starts_with("--") || p.is_empty() { v.extend(COLORS.split(' ').map(|c| hint(c, "color", 16, c.into()))); }
            if !p.is_empty() { v.extend(["inherit", "initial", "unset", "revert"].map(|s| hint(s, "", 14, s.into()))); }
            v
        }
        Spot::Rule => list("a").map(|(n, d)| hint(n, d.as_str().unwrap_or(""), 14, n.trim_start_matches('@').into())).collect(),
        Spot::Pseudo => {
            let two = before.trim_end_matches(|c: char| c.is_alphanumeric() || c == '-').ends_with("::");
            list("s").filter(|(n, _)| !two || n.starts_with("::")).map(|(n, d)| {
                let word = n.trim_start_matches(':').trim_end_matches("()");
                let call = n.ends_with("()");
                let s = format!("{}{word}{}", if n.starts_with("::") && !two { ":" } else { "" }, if call { "()" } else { "" });
                let end = s.chars().count();
                Hint { caret: if call { end - 1 } else { end }, ..hint(n, d.as_str().unwrap_or(""), 3, s) }
            }).collect()
        }
        Spot::Other => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn knows_where_it_is() {
        let v = |s: &str| Spot::Value(s.into());
        for (t, l, want) in [("a { col", "css", Spot::Property), ("a { color: r", "css", v("color")), ("a:ho", "css", Spot::Pseudo), ("@med", "css", Spot::Rule), ("@media print { a:ho", "css", Spot::Pseudo),
            ("@media print { a { dis", "css", Spot::Property), ("a { b:ho", "scss", Spot::Pseudo), ("$x: r", "scss", v("")), ("a { color: red; /* di", "css", Spot::Other), ("a { content: \"di", "css", Spot::Other),
            ("a { // it's\n dis", "scss", Spot::Property), ("a { color: red; } b", "css", Spot::Other), ("a { width: calc(1px); /* x */ di", "css", Spot::Property), ("a#{$x} { di", "scss", Spot::Property), ("a { @media print { di", "scss", Spot::Property)] {
            assert_eq!(spot(t, l), want, "{t}");
        }
    }
    #[test]
    fn suggests() {
        let get = |b: &str, a: &str, l: &str| complete(b, a, "css").unwrap().into_iter().find(|h| h.label == l).map(|h| (h.insert, h.caret));
        assert_eq!(get("a { dis", "", "display"), Some(("display: ;".into(), 9)));
        assert_eq!(get("a { dis", "play : x", "display"), Some(("display".into(), 7)));
        assert!(get("a { display: ", "", "flex").is_some() && get("a { color: ", "", "tomato").is_some() && get("a { display: ", "", "tomato").is_none());
        assert_eq!(get(":root { --main: red; } a { color: ", "", "var(--main)").unwrap().0, "var(--main)");
        assert_eq!(get(":root { --main: red; } a { color: var(--m", "", "--main").unwrap().0, "--main");
        assert_eq!(get("a:be", "", "::before").unwrap().0, ":before");
        assert_eq!(get("a::be", "", "::before").unwrap().0, "before");
    }
}
