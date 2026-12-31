//! Enough Markdown for a conversation: headings, lists, quotes, tables, and code in the theme's colours.
use crate::{icons::icon, theme::{self, Ui, ui}};
use gpui::{prelude::*, *};
use std::ops::Range;

#[derive(Clone, Debug, PartialEq)]
pub enum Block { Text(String), Head(u8, String), Item(usize, String, String), Quote(String), Code(String, String), Table(Vec<Vec<String>>), Rule }

pub fn parse(s: &str) -> Vec<Block> {
    let mut out: Vec<Block> = vec![];
    let mut it = s.lines().peekable();
    let mut fresh = true;
    while let Some(l) = it.next() {
        let t = l.trim_start();
        if let Some(info) = t.strip_prefix("```") {
            let pad = l.len() - t.len();
            let mut code = vec![];
            for l in it.by_ref() { if l.trim() == "```" { break; } code.push(l.get(pad..).filter(|_| l[..pad.min(l.len())].trim().is_empty()).unwrap_or(l)); }
            out.push(Block::Code(info.trim().split([' ', ':', ',']).next().unwrap_or("").into(), code.join("\n")));
            fresh = true;
            continue;
        }
        if t.is_empty() { fresh = true; continue; }
        if t.starts_with('|') && it.peek().is_some_and(|n| n.contains("---") && n.trim_start().starts_with('|')) {
            let cells = |l: &str| l.trim().trim_matches('|').split('|').map(|c| c.trim().to_string()).collect::<Vec<_>>();
            let mut rows = vec![cells(t)];
            it.next();
            while let Some(n) = it.next_if(|n| n.trim_start().starts_with('|')) { rows.push(cells(n)); }
            out.push(Block::Table(rows));
            fresh = true;
            continue;
        }
        let hashes = t.bytes().take_while(|b| *b == b'#').count();
        if (1..=6).contains(&hashes) && t[hashes..].starts_with(' ') { out.push(Block::Head(hashes as u8, t[hashes..].trim().into())); fresh = true; continue; }
        if t.len() >= 3 && t.chars().all(|c| c == '-' || c == '*') { out.push(Block::Rule); fresh = true; continue; }
        if let Some(q) = t.strip_prefix('>') { match out.last_mut() { Some(Block::Quote(p)) if !fresh => { p.push(' '); p.push_str(q.trim()); } _ => out.push(Block::Quote(q.trim().into())) } fresh = false; continue; }
        let depth = (l.len() - t.len()) / 2;
        let digits = t.bytes().take_while(u8::is_ascii_digit).count();
        if let Some(r) = t.strip_prefix("- ").or(t.strip_prefix("* ")) { out.push(Block::Item(depth, "•".into(), r.into())); fresh = false; continue; }
        if digits > 0 && t[digits..].starts_with(". ") { out.push(Block::Item(depth, t[..digits + 1].into(), t[digits + 2..].into())); fresh = false; continue; }
        match out.last_mut() { Some(Block::Text(p) | Block::Item(_, _, p) | Block::Quote(p)) if !fresh => { p.push(' '); p.push_str(t); } _ => out.push(Block::Text(t.into())) }
        fresh = false;
    }
    out
}

type Links = Vec<(Range<usize>, String)>;
/// Bold, italics, code and links, as plain text and its styles.
fn inline(s: &str, u: &Ui) -> (String, Vec<(Range<usize>, HighlightStyle)>, Links) {
    let mut links = vec![];
    let mut out = String::new();
    let mut hl = vec![];
    let mut i = 0;
    let style = |k: u8| match k {
        b'`' => HighlightStyle { background_color: Some(u.text.opacity(0.09)), ..Default::default() },
        2 => HighlightStyle { font_weight: Some(FontWeight::SEMIBOLD), color: Some(u.text.blend(if u.dark { white() } else { black() }.opacity(0.4))), ..Default::default() },
        1 => HighlightStyle { font_style: Some(FontStyle::Italic), ..Default::default() },
        _ => HighlightStyle { color: Some(u.link), ..Default::default() },
    };
    while i < s.len() {
        let r = &s[i..];
        let mut wrap = |mark: &str, k: u8| -> Option<usize> {
            let body = r.strip_prefix(mark)?;
            let end = body.find(mark).filter(|e| *e > 0)?;
            if mark == "*" && body.starts_with(' ') { return None; }
            let a = out.len();
            out.push_str(&body[..end]);
            hl.push((a..out.len(), style(k)));
            Some(mark.len() * 2 + end)
        };
        if let Some(n) = wrap("`", b'`').or_else(|| wrap("**", 2)).or_else(|| wrap("*", 1)) { i += n; continue; }
        if r.starts_with('[') && let Some(m) = r.find("](") && !r[1..m].contains('[') && let Some(e) = r[m..].find(')') {
            let a = out.len();
            out.push_str(&r[1..m]);
            hl.push((a..out.len(), style(0)));
            let to = r[m + 2..m + e].split(' ').next().unwrap_or("");
            // Only web pages: what a link names may come from anyone.
            if to.starts_with("https://") || to.starts_with("http://") { links.push((a..out.len(), to.to_string())); }
            i += m + e + 1;
            continue;
        }
        let c = r.chars().next().unwrap();
        out.push(c);
        i += c.len_utf8();
    }
    (out, hl, links)
}
fn rich(id: usize, s: &str, u: &Ui) -> AnyElement {
    let (t, h, links) = inline(s, u);
    let t = StyledText::new(t).with_highlights(h);
    if links.is_empty() { return t.into_any_element(); }
    let (at, to): (Vec<_>, Vec<_>) = links.into_iter().unzip();
    InteractiveText::new(("md", id), t).on_click(at, move |i, _, cx| cx.open_url(&to[i])).into_any_element()
}

type Marks = Vec<(Range<usize>, HighlightStyle)>;
/// Colours for code. A conversation is drawn many times over, so the last ones are kept.
pub fn code_lines(code: &str, lang: &str, cx: &App) -> (String, Marks) {
    thread_local! { static KEPT: std::cell::RefCell<std::collections::VecDeque<(u64, Marks)>> = const { std::cell::RefCell::new(std::collections::VecDeque::new()) }; }
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (code, lang, &ui(cx).name).hash(&mut h);
    let key = h.finish();
    if let Some(v) = KEPT.with_borrow(|k| k.iter().find(|k| k.0 == key).map(|k| k.1.clone())) { return (code.into(), v); }
    let v = colours(code, lang, cx);
    KEPT.with_borrow_mut(|k| { if k.len() >= 48 { k.pop_front(); } k.push_back((key, v.clone())); });
    (code.into(), v)
}
fn colours(code: &str, lang: &str, cx: &App) -> Marks {
    let u = ui(cx);
    let hl = theme::lang(cx);
    let Ok(r) = hl.code_to_tokens(code, &irosashi::CodeToTokensOptions::new(lang, &u.name)) else { return vec![] };
    let mut v = vec![];
    for l in &r.lines { for t in &l.tokens {
        if let Some(c) = t.style.color.and_then(|c| theme::parse_color(r.color(c))) { v.push((l.range.start + t.start..l.range.start + t.end, HighlightStyle { color: Some(c), ..Default::default() })); }
    } }
    v
}

pub fn view(id: usize, blocks: &[Block], cx: &App) -> Div {
    let u = ui(cx);
    let mut d = div().flex().flex_col().w_full().min_w_0().text_size(px(13.)).line_height(px(19.5));
    let made = std::cell::Cell::new(id * 100_000);
    let rich = |t: &str, u: &Ui| { made.set(made.get() + 1); rich(made.get(), t, u) };
    for (n, b) in blocks.iter().enumerate() {
        // The points of a list stay close to each other and to what leads up to them.
        let gap = match (n.checked_sub(1).map(|n| &blocks[n]), b) { (None, _) => 0., (Some(Block::Item(..)), Block::Item(..)) => 3., (Some(Block::Text(_)), Block::Item(..)) => 5., _ => 10. };
        if gap > 0. { d = d.child(div().h(px(gap))); }
        d = match b {
            Block::Text(t) => d.child(div().child(rich(t, &u))),
            Block::Head(l, t) => d.child(div().mt(px(4.)).text_size(px(if *l == 1 { 17. } else if *l == 2 { 15. } else { 13. })).font_weight(FontWeight::SEMIBOLD).child(rich(t, &u))),
            Block::Item(depth, mark, t) => d.child(div().flex().gap(px(5.)).pl(px(*depth as f32 * 18. + 8.)).child(div().flex_none().min_w(px(10.)).text_color(u.text).child(SharedString::from(mark.clone()))).child(div().flex_1().min_w_0().child(rich(t, &u)))),
            Block::Quote(t) => d.child(div().pl(px(10.)).border_l_2().border_color(u.border).text_color(u.dim).child(rich(t, &u))),
            Block::Rule => d.child(div().h(px(1.)).my(px(4.)).bg(u.border)),
            Block::Table(rows) => {
                let cols = rows.iter().map(Vec::len).max().unwrap_or(1) as u16;
                d.child(div().border_1().border_color(u.border).rounded(px(6.)).overflow_hidden().text_size(px(12.)).children(rows.iter().enumerate().map(|(i, r)| {
                    div().grid().grid_cols(cols).when(i > 0, |d| d.border_t_1().border_color(u.border)).when(i == 0, |d| d.bg(u.code_bg).font_weight(FontWeight::SEMIBOLD)).children((0..cols as usize).map(|c| div().px(px(8.)).py(px(4.)).min_w_0().child(rich(r.get(c).map_or("", |s| s), &u))))
                })))
            }
            Block::Code(lang, code) => {
                let (t, h) = code_lines(code, lang, cx);
                let copy = code.clone();
                let code_bg = if u.dark { black().opacity(0.26) } else { u.code_bg };
                d.child(div().group("code").relative().rounded(px(8.)).bg(code_bg).border_1().border_color(u.text.opacity(0.18))
                    .child(div().id(("code", id * 1000 + n)).overflow_x_scroll().px(px(10.)).py(px(8.)).pr(px(32.)).font_family("Menlo").text_size(px(11.5)).line_height(px(17.5)).whitespace_nowrap().text_color(u.fg).child(StyledText::new(t).with_highlights(h)))
                    .child(div().id(("copy", id * 1000 + n)).absolute().top(px(4.)).right(px(4.)).p(px(4.)).rounded(px(5.)).bg(u.code_bg).cursor_pointer().hover(|s| s.bg(u.active)).child(icon("copy", 14., u.dim))
                        .on_click(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(copy.clone())))))
            }
        };
    }
    d
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;
    #[test]
    fn blocks() {
        let b = parse("# Hi\none\ntwo\n\n- a\n  - b\n1. c\n```rs\nfn x() {}\n```\n| a | b |\n|---|---|\n| 1 | 2 |\n---\nunfinished ```");
        assert_eq!(b, vec![Block::Head(1, "Hi".into()), Block::Text("one two".into()), Block::Item(0, "•".into(), "a".into()), Block::Item(1, "•".into(), "b".into()), Block::Item(0, "1.".into(), "c".into()),
            Block::Code("rs".into(), "fn x() {}".into()), Block::Table(vec![vec!["a".into(), "b".into()], vec!["1".into(), "2".into()]]), Block::Rule, Block::Text("unfinished ```".into())]);
        parse("  ```\né\n x"); // Code cut off mid-stream, with less indent than its fence.
    }
}
