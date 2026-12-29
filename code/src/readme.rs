//! An extension's readme, which mixes Markdown with web page tags, as blocks and pictures.
use crate::markdown::{self, Block};
use regex::Regex;
use std::sync::LazyLock;

pub enum Piece { Text(Vec<Block>), Picture(String) }

macro_rules! re { ($($n:ident $r:literal),* $(,)?) => { $(static $n: LazyLock<Regex> = LazyLock::new(|| Regex::new($r).unwrap());)* } }
re! {
    COMMENT r"(?s)<!--.*?-->", TITLE r"(?m)^([^\n#>|\-].*)\n=+[ \t]*$", SUBTITLE r"(?m)^([^\n#>|\-].*)\n-{3,}[ \t]*$",
    DEFINED r"(?m)^ {0,3}\[[^\]]+\]:[ \t]*\S+.*$", BYNAME r"!\[[^\]]*\]\[[^\]]*\]",
    LINKED r"\[\s*!\[[^\]]*\]\(\s*<?([^)\s>]+)>?[^)]*\)\s*\]\([^)]*\)", IMAGE r"!\[[^\]]*\]\(\s*<?([^)\s>]+)>?[^)]*\)", IMG r#"(?i)<img\b[^>]*?\bsrc\s*=\s*["']([^"']+)["'][^>]*>"#,
    HEAD r"(?is)<h([1-6])\b[^>]*>(.*?)</h[1-6]>", LINK r#"(?is)<a\b[^>]*?\bhref\s*=\s*["']([^"']+)["'][^>]*>([^<]*)</a>"#, ITEM r"(?i)<li\b[^>]*>", BREAK r"(?i)<br\s*/?>|</(?:p|div|li|tr|ul|ol|table|summary)>",
    BOLD r"(?i)</?(?:b|strong)>", CODE r"(?i)</?(?:code|kbd)\b[^>]*>",
    TAG r"(?i)</?(?:p|div|span|center|table|thead|tbody|tr|td|th|ul|ol|a|sub|sup|details|summary|picture|source|em|i|u|s|small|font|video|hr|section|h[1-6]|img|blockquote)\b[^>]*>",
    REPO r"^(?:git\+)?(?:https://|git://|ssh://git@|git@)?github\.com[/:]([\w.-]+)/([\w.-]+)",
}
const MARK: char = '\u{1}';

/// The readme in the order it reads. `repo` is where its own pictures are kept.
pub fn pieces(md: &str, repo: &str) -> Vec<Piece> {
    let (mut out, mut text, mut code, mut soft) = (vec![], String::new(), false, String::new());
    let md = md.replace("\r\n", "\n");
    // Tags inside code are code.
    for l in md.split_inclusive('\n') {
        let fence = l.trim_start().starts_with("```");
        if fence && !code { text += &clean(&std::mem::take(&mut soft)); }
        if fence || code { text += l; } else { soft += l; }
        if fence { code = !code; }
    }
    text += &clean(&soft);
    let mut run = String::new();
    let flush = |run: &mut String, out: &mut Vec<Piece>| { let b = markdown::parse(run); if !b.is_empty() { out.push(Piece::Text(b)); } run.clear(); };
    for l in text.lines() {
        match l.strip_prefix(MARK) {
            Some(u) => if let Some(u) = address(u, repo) { flush(&mut run, &mut out); out.push(Piece::Picture(u)); },
            None => { run += l; run.push('\n'); }
        }
    }
    flush(&mut run, &mut out);
    out
}
fn clean(s: &str) -> String {
    let s = COMMENT.replace_all(s, "");
    let s = DEFINED.replace_all(&s, "");
    let s = TITLE.replace_all(&s, "# $1");
    let s = SUBTITLE.replace_all(&s, "## $1");
    let s = BYNAME.replace_all(&s, "");
    // A table's cells must stay on one line, so pictures in them are dropped.
    let s: String = s.split_inclusive('\n').map(|l| {
        let to = if l.trim_start().starts_with('|') { String::new() } else { format!("\n{MARK}$1\n") };
        let l = LINKED.replace_all(l, to.as_str());
        let l = IMAGE.replace_all(&l, to.as_str());
        IMG.replace_all(&l, to.as_str()).into_owned()
    }).collect();
    // A link around a picture leaves the picture.
    let s = LINK.replace_all(&s, |c: &regex::Captures| if c[2].contains(MARK) { c[2].to_string() } else if c[2].trim().is_empty() { String::new() } else { format!("[{}]({})", c[2].split_whitespace().collect::<Vec<_>>().join(" "), &c[1]) });
    let s = BOLD.replace_all(&s, "**");
    let s = CODE.replace_all(&s, "`");
    let s = HEAD.replace_all(&s, |c: &regex::Captures| {
        // A logo in a heading stands on its own.
        let (pics, words): (Vec<&str>, Vec<&str>) = c[2].lines().partition(|l| l.starts_with(MARK));
        let words = TAG.replace_all(&words.join(" "), "").trim().to_string();
        format!("\n{}\n{}\n", pics.join("\n"), if words.is_empty() { words } else { format!("{} {words}", "#".repeat(c[1].parse().unwrap())) })
    });
    let s = ITEM.replace_all(&s, "\n- ");
    let s = BREAK.replace_all(&s, "\n");
    let s = TAG.replace_all(&s, "");
    [("&nbsp;", " "), ("&lt;", "<"), ("&gt;", ">"), ("&quot;", "\""), ("&#39;", "'"), ("&copy;", "©"), ("&mdash;", "—"), ("&amp;", "&")].iter().fold(s.into_owned(), |s, (a, b)| s.replace(a, b))
}
/// The web page of a repository, if it is one that can be opened.
pub fn web(repo: &str) -> Option<String> {
    if let Some(c) = REPO.captures(repo) { return Some(format!("https://github.com/{}/{}", &c[1], c[2].trim_end_matches(".git"))); }
    repo.starts_with("https://").then(|| repo.trim_end_matches(".git").to_string())
}
/// Where a picture is. Status badges and drawings are left out: they say nothing here, or can't be drawn.
fn address(u: &str, repo: &str) -> Option<String> {
    let u = u.replace("http://", "https://");
    let u = if u.starts_with("https://") { u } else if u.contains(':') || u.starts_with("//") || u.starts_with('#') { return None } else { format!("{}/raw/HEAD/{}", web(repo).filter(|w| w.starts_with("https://github.com/"))?, u.trim_start_matches("./").trim_start_matches('/')) };
    let u = if u.starts_with("https://github.com/") { u.replacen("/blob/", "/raw/", 1) } else { u };
    let low = u.to_lowercase();
    let plain = low.split(['?', '#']).next().unwrap_or("");
    (!plain.ends_with(".svg") && !["shields.io", "badge", "badgen", "travis-ci", "codecov", "opencollective", "contrib.rocks"].iter().any(|b| low.contains(b))).then_some(u)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;
    fn show(md: &str) -> Vec<String> { pieces(md, "https://github.com/a/b.git").into_iter().map(|p| match p { Piece::Text(b) => format!("{b:?}"), Piece::Picture(u) => u }).collect() }
    #[test]
    fn web_pages_and_pictures() {
        assert_eq!(show("<h1 align=\"center\">\n  <img src=\"logo.png\" width=\"9\">\n  <b>Hi</b></h1>\n<p>One<br>two</p>\n\n[![x](https://img.shields.io/x.png)](y) ![shot](./img/a.gif \"t\") after"),
            ["https://github.com/a/b/raw/HEAD/logo.png", "[Head(1, \"**Hi**\"), Text(\"One two\")]", "https://github.com/a/b/raw/HEAD/img/a.gif", "[Text(\"after\")]"]);
        assert_eq!(show("<a href=\"https://x\">\n<img src=\"https://img.shields.io/a.png\"></a> <a href=\"https://y\"><img src=\"b.png\"></a>"), ["https://github.com/a/b/raw/HEAD/b.png"]);
        assert_eq!(show("Title\n===\n<!-- no -->text &amp; <a href=\"https://x\">more</a>\n\n[l]: https://z"), ["[Head(1, \"Title\"), Text(\"text & [more](https://x)\")]"]);
    }
    #[test]
    fn code_is_left_alone() {
        assert_eq!(show("```html\n<p>![a](b.png)</p>\n```\n`Vec<T>` | x"), ["[Code(\"html\", \"<p>![a](b.png)</p>\"), Text(\"`Vec<T>` | x\")]"]);
        assert_eq!(show("| a | ![x](b.png) |\n|---|---|\n| 1 | 2 |").len(), 1);
        assert_eq!(show("![x](javascript:1) ![y](a.svg)").len(), 0);
    }
    #[test]
    fn repositories() {
        assert_eq!(web("git+https://github.com/a/b.git").unwrap(), "https://github.com/a/b");
        assert_eq!(web("git@github.com:a/b.git").unwrap(), "https://github.com/a/b");
        assert_eq!(web("file:///etc"), None);
    }
}
