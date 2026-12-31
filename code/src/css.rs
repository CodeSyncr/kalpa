//! Suggestions for CSS, SCSS and Less. They come from data in the app, so they need no language server.
use crate::theme::parse_color;
use gpui::{Hsla, Rgba, hsla};
use serde_json::Value;
use std::{collections::BTreeSet, sync::OnceLock};

pub struct Hint { pub label: String, pub detail: String, pub kind: u64, pub insert: String, pub caret: usize }

fn data() -> &'static Value { static D: OnceLock<Value> = OnceLock::new(); D.get_or_init(|| serde_json::from_str(include_str!("../assets/css.json")).unwrap_or_default()) }
/// A colour the way CSS writes it: `#fa0`, `rgb(1 2 3 / 50%)`, `hsla(120, 50%, 50%, 0.3)` or a name.
pub fn color(s: &str) -> Option<Hsla> {
    let s = s.trim().to_ascii_lowercase();
    if s.starts_with('#') { return parse_color(&s); }
    let Some((f, v)) = s.strip_suffix(')').and_then(|s| s.split_once('(')) else { let (mut n, mut h) = (COLORS.split(' ').step_by(2), COLORS.split(' ').skip(1).step_by(2)); return parse_color(&format!("#{}", h.nth(n.position(|n| n == s)?)?)); };
    let v: Vec<&str> = v.split([',', '/', ' ']).filter(|p| !p.is_empty()).collect();
    // A percentage is a part of `of`, and so is a plain number unless it says otherwise.
    let n = |i: usize, of: f32| { let s = v.get(i)?; Some(match s.strip_suffix('%') { Some(p) => p.parse::<f32>().ok()? / 100., None => s.trim_end_matches("deg").parse::<f32>().ok()? / of }) };
    let part = |i, of| n(i, of).map(|n| n.clamp(0., 1.));
    let a = if v.len() > 3 { part(3, 1.)? } else { 1. };
    match f { "rgb" | "rgba" => Some(Rgba { r: part(0, 255.)?, g: part(1, 255.)?, b: part(2, 255.)?, a }.into()), "hsl" | "hsla" => Some(hsla(n(0, 360.)?.rem_euclid(1.), part(1, 100.)?, part(2, 100.)?, a)), _ => None }
}
pub fn is(lang: &str) -> bool { matches!(lang, "css" | "scss" | "less") }

/// Every colour with a name, and what it is.
const COLORS: &str = "transparent 0000 currentColor - aliceblue f0f8ff antiquewhite faebd7 aqua 0ff aquamarine 7fffd4 azure f0ffff beige f5f5dc bisque ffe4c4 black 000 blanchedalmond ffebcd blue 00f blueviolet 8a2be2 brown a52a2a burlywood deb887 cadetblue 5f9ea0 chartreuse 7fff00 chocolate d2691e coral ff7f50 cornflowerblue 6495ed cornsilk fff8dc crimson dc143c cyan 0ff darkblue 00008b darkcyan 008b8b darkgoldenrod b8860b darkgray a9a9a9 darkgreen 006400 darkgrey a9a9a9 darkkhaki bdb76b darkmagenta 8b008b darkolivegreen 556b2f darkorange ff8c00 darkorchid 9932cc darkred 8b0000 darksalmon e9967a darkseagreen 8fbc8f darkslateblue 483d8b darkslategray 2f4f4f darkslategrey 2f4f4f darkturquoise 00ced1 darkviolet 9400d3 deeppink ff1493 deepskyblue 00bfff dimgray 696969 dimgrey 696969 dodgerblue 1e90ff firebrick b22222 floralwhite fffaf0 forestgreen 228b22 fuchsia f0f gainsboro dcdcdc ghostwhite f8f8ff gold ffd700 goldenrod daa520 gray 808080 green 008000 greenyellow adff2f grey 808080 honeydew f0fff0 hotpink ff69b4 indianred cd5c5c indigo 4b0082 ivory fffff0 khaki f0e68c lavender e6e6fa lavenderblush fff0f5 lawngreen 7cfc00 lemonchiffon fffacd lightblue add8e6 lightcoral f08080 lightcyan e0ffff lightgoldenrodyellow fafad2 lightgray d3d3d3 lightgreen 90ee90 lightgrey d3d3d3 lightpink ffb6c1 lightsalmon ffa07a lightseagreen 20b2aa lightskyblue 87cefa lightslategray 789 lightslategrey 789 lightsteelblue b0c4de lightyellow ffffe0 lime 0f0 limegreen 32cd32 linen faf0e6 magenta f0f maroon 800000 mediumaquamarine 66cdaa mediumblue 0000cd mediumorchid ba55d3 mediumpurple 9370db mediumseagreen 3cb371 mediumslateblue 7b68ee mediumspringgreen 00fa9a mediumturquoise 48d1cc mediumvioletred c71585 midnightblue 191970 mintcream f5fffa mistyrose ffe4e1 moccasin ffe4b5 navajowhite ffdead navy 000080 oldlace fdf5e6 olive 808000 olivedrab 6b8e23 orange ffa500 orangered ff4500 orchid da70d6 palegoldenrod eee8aa palegreen 98fb98 paleturquoise afeeee palevioletred db7093 papayawhip ffefd5 peachpuff ffdab9 peru cd853f pink ffc0cb plum dda0dd powderblue b0e0e6 purple 800080 rebeccapurple 639 red f00 rosybrown bc8f8f royalblue 4169e1 saddlebrown 8b4513 salmon fa8072 sandybrown f4a460 seagreen 2e8b57 seashell fff5ee sienna a0522d silver c0c0c0 skyblue 87ceeb slateblue 6a5acd slategray 708090 slategrey 708090 snow fffafa springgreen 00ff7f steelblue 4682b4 tan d2b48c teal 008080 thistle d8bfd8 tomato ff6347 turquoise 40e0d0 violet ee82ee wheat f5deb3 white fff whitesmoke f5f5f5 yellow ff0 yellowgreen 9acd32";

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
            if e["c"] == true || p.starts_with("--") || p.is_empty() { v.extend(COLORS.split(' ').step_by(2).map(|c| hint(c, "color", 16, c.into()))); }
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
    fn reads_colours() {
        let c = |s: &str| color(s).map(|c| { let c = Rgba::from(c); [c.r, c.g, c.b, c.a].map(|n| (n * 255.).round() as u8) });
        for (t, want) in [("red", [255, 0, 0, 255]), (" Rebeccapurple ", [102, 51, 153, 255]), ("transparent", [0, 0, 0, 0]), ("#fff", [255; 4]), ("#FF8000", [255, 128, 0, 255]), ("#0f08", [0, 255, 0, 136]),
            ("rgb(1, 2, 3)", [1, 2, 3, 255]), ("rgba(255,215,0,.5)", [255, 215, 0, 128]), ("rgb(100% 0% 50% / 20%)", [255, 0, 128, 51]), ("rgb(300,-5,0)", [255, 0, 0, 255]), ("hsl(120, 100%, 50%)", [0, 255, 0, 255]), ("hsla(-120deg 100% 50% / 0.5)", [0, 0, 255, 128])] {
            assert_eq!(c(t), Some(want), "{t}");
        }
        for t in ["", "reddish", "#", "#12", "#xyz", "rgb(1,2)", "rgb(a,b,c)", "var(--x)", "url(red)", "0", "currentColor"] { assert_eq!(c(t), None, "{t}"); }
        assert!(COLORS.split(' ').count() % 2 == 0);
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
