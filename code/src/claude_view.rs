//! How a conversation with Claude looks: as in Claude Code's own extension for VS Code, drawn by us. A timeline of steps,
//! its questions above the message box, and lists that open over it.
use crate::{claude::*, config, editor, icons::{self, icon}, markdown, side::text_button, theme::{Ui, ui}, workspace::{name_of, tip}};
use gpui::{prelude::*, *};
use serde_json::Value;
use std::{path::{Path, PathBuf}, time::Duration};

/// Claude's own warm clay colours, for what is his.
fn clay() -> Hsla { rgb(0xd97757).into() }
fn deep_clay() -> Hsla { rgb(0xc6613f).into() }
const SIDE: f32 = 16.;
const WIDE: f32 = 900.;
const MONO: &str = "Menlo";
const VERBS: [&str; 12] = ["Crafting", "Incubating", "Pondering", "Brewing", "Tinkering", "Noodling", "Musing", "Puzzling", "Simmering", "Working", "Percolating", "Thinking"];

/// The panel's own shades, mixed from the theme so that they fit any.
#[derive(Clone, Copy)]
struct Look { card: Hsla, bubble: Hsla, edge: Hsla, line: Hsla, code: Hsla, mute: Hsla, bright: Hsla, tint: Hsla }
fn look(u: &Ui, tab: bool) -> Look {
    let (bg, fg) = (if tab { u.bg } else { u.side_bg }, u.side_fg);
    let over = |a: f32| bg.blend(fg.opacity(a));
    let bright = fg.blend(if u.dark { white() } else { black() }.opacity(0.4));
    Look { card: over(0.065), bubble: over(0.1), edge: over(0.2), line: over(0.17), code: if u.dark { black().opacity(0.26) } else { black().opacity(0.045) }, mute: over(0.775), bright, tint: fg.opacity(0.08) }
}
/// An icon of the panel's: most come from the font, and a few are drawn.
pub(crate) fn pic(name: &str, size: f32, color: Hsla) -> AnyElement {
    let d: &[u8] = match name {
        "hand" => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="black" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"><path d="M18 11V6a2 2 0 0 0-2-2a2 2 0 0 0-2 2"/><path d="M14 10V4a2 2 0 0 0-2-2a2 2 0 0 0-2 2v2"/><path d="M10 10.5V6a2 2 0 0 0-2-2a2 2 0 0 0-2 2v8"/><path d="M18 8a2 2 0 1 1 4 0v6a8 8 0 0 1-8 8h-2c-2.8 0-4.5-.86-5.99-2.34l-3.6-3.6a2 2 0 0 1 2.83-2.82L7 15"/></svg>"#,
        "slash" => br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none" stroke="black" stroke-width="1.1" stroke-linecap="round"><rect x="2" y="2" width="12" height="12" rx="2.2"/><path d="M9.7 5.2L6.3 10.8"/></svg>"#,
        n => return icon(n, size, color).into_any_element(),
    };
    svg().data(d).flex_none().size(px(size)).text_color(color).into_any_element()
}

#[derive(Clone, Copy, PartialEq)]
enum Dot { Plain, Busy, Good, Bad }

impl Claude {
    fn is_step(&self, i: usize) -> bool { matches!(self.msgs.get(i), Some(Msg::Thought { .. } | Msg::Tool { .. } | Msg::Note(..))) }
    /// The message before or after this one. Questions take no room, so they don't count.
    fn next_to(&self, i: usize, after: bool) -> Option<usize> { let is = |k: &usize| !matches!(self.msgs[*k], Msg::Ask(_)); if after { (i + 1..self.msgs.len()).find(is) } else { (0..i).rev().find(is) } }
    /// One step of Claude's, on the line that joins them.
    fn step(&self, i: usize, dot: Dot, u: &Ui, child: impl IntoElement) -> Div {
        let l = look(u, self.tab);
        let (up, down) = (self.next_to(i, false).is_some_and(|k| self.is_step(k)), self.next_to(i, true).is_some_and(|k| self.is_step(k)));
        let c = match dot { Dot::Plain => l.mute.opacity(0.75), Dot::Busy => clay(), Dot::Good => u.added, Dot::Bad => u.error };
        let line = || div().absolute().left(px(22.)).w(px(1.)).bg(l.line);
        div().relative().w_full().pl(px(36.)).pr(px(SIDE)).py(px(5.))
            .when(up, |d| d.child(line().top_0().h(px(8.)))).when(down, |d| d.child(line().top(px(21.)).bottom_0()))
            .when(dot == Dot::Busy, |d| d.child(div().absolute().left(px(16.)).top(px(8.)).size(px(13.)).rounded_full().bg(c.opacity(0.35))))
            .child(div().absolute().left(px(19.)).top(px(11.)).size(px(7.)).rounded_full().bg(c))
            .child(child)
    }
    /// What Claude is at, below the last message.
    fn busy_line(&self, l: &Look) -> Div {
        let (secs, beat) = (self.since.elapsed().as_secs(), self.since.elapsed().as_millis() / 350 % 3);
        div().flex().items_center().h(px(20.)).mt(px(7.)).mb(px(8.)).pl(px(SIDE)).child(div().w(px(20.)).flex().gap(px(1.5)).children((0..3).map(|n| div().size(px(3.)).rounded_full().bg(clay().opacity(if n == beat { 1. } else { 0.45 })))))
            .child(div().font_weight(FontWeight::MEDIUM).child(format!("{}…", VERBS[(self.msgs.len() + secs as usize / 20) % VERBS.len()]))).when(secs > 9, |d| d.child(div().pl(px(8.)).text_size(px(12.)).text_color(l.mute).child(format!("{secs}s"))))
    }
    pub fn row(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let (u, last) = (ui(cx), i + 1 == self.msgs.len());
        let l = look(&u, self.tab);
        let body = self.message(i, window, cx);
        // The answer that ends a turn can be copied as a whole.
        let ends = matches!(self.msgs.get(i), Some(Msg::Text(..))) && if last { !self.busy } else { self.next_to(i, true).is_some_and(|k| matches!(self.msgs[k], Msg::User(..))) };
        div().w_full().max_w(px(WIDE)).mx_auto().child(body)
            .when(ends, |d| d.child(div().px(px(12.)).mt(px(-6.)).pb(px(8.)).flex().child(div().id(("copy-all", i)).p(px(4.)).rounded(px(4.)).cursor_pointer().hover(|s| s.bg(l.tint)).child(icon("copy", 15., l.mute)).tooltip(tip("Copy response to clipboard")).on_click(cx.listener(move |c, _, _, cx| if let Some(Msg::Text(_, t)) = c.msgs.get(i) { cx.write_to_clipboard(ClipboardItem::new_string(t.clone())) })))))
            .when(last && self.busy && self.asking().is_none(), |d| d.child(self.busy_line(&l))).when(last, |d| d.pb(px(8.))).into_any_element()
    }
    fn message(&mut self, i: usize, _: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let u = ui(cx);
        let l = look(&u, self.tab);
        let Some(m) = self.msgs.get(i) else { return div().into_any_element() };
        let body = match m {
            Msg::Ask(a) => return match a.answer { Some(w) if a.tool == "AskUserQuestion" && w == "Answered" => div().pl(px(36.)).pr(px(SIDE)).py(px(5.)).child(div().flex().flex_col().gap(px(3.)).px(px(10.)).py(px(7.)).rounded(px(8.)).border_1().border_color(l.line).children(a.picks.iter().map(|(q, p)| div().child(div().text_color(l.mute).child(SharedString::from(q.clone()))).child(SharedString::from(p.join(", ")))))).into_any_element(), _ => div().into_any_element() },
            Msg::User(t, pics, id) => { let can = id.is_some(); div().w_full().px(px(SIDE)).pt(px(if i == 0 { 24. } else { 18. })).pb(px(14.)).flex().justify_end().items_start().gap(px(2.)).group("said").when(can, |d| d.child(div().id(("back", i)).flex_none().mt(px(6.)).p(px(4.)).rounded(px(4.)).cursor_pointer().opacity(0.).group_hover("said", |s| s.opacity(1.)).hover(|s| s.bg(l.tint)).child(icon("discard", 15., l.mute)).tooltip(tip("Fork or rewind")).on_click(cx.listener(move |c, e: &ClickEvent, window, cx| c.back_menu(i, e.position(), window, cx))))).child(div().min_w_0().max_w(relative(0.85)).flex().flex_col().gap(px(6.)).px(px(12.)).py(px(8.)).rounded(px(12.)).bg(l.bubble).text_color(l.bright)
                .when(!pics.is_empty(), |d| d.child(div().flex().flex_wrap().gap(px(6.)).children(pics.iter().map(|p| img(p.clone()).max_h(px(110.)).max_w(px(220.)).rounded(px(6.)).object_fit(ObjectFit::ScaleDown)))))
                .when(!t.is_empty(), |d| d.child(SharedString::from(t.clone())))) }
            Msg::Text(b, _) => div().w_full().px(px(SIDE)).pt(px(if i > 0 && self.is_step(i - 1) { 14. } else { 6. })).pb(px(14.)).child(markdown::view(i, b, cx)),
            Msg::Thought { text, open, took, .. } => {
                let (open, some) = (*open, !text.trim().is_empty());
                let label = match took { None => "Thinking".to_string(), Some(s) if *s > 1 => format!("Thought for {s}s"), _ => "Thought".into() };
                self.step(i, if took.is_none() && self.busy { Dot::Busy } else { Dot::Plain }, &u, div().text_color(l.mute).child(div().id(("th", i)).flex().items_center().gap(px(5.)).child(label).when(some, |d| d.cursor_pointer().hover(|s| s.text_color(l.bright)).child(icon(if open { "chevron-down" } else { "chevron-right" }, 12., l.mute)).on_click(cx.listener(move |c, _, _, cx| { if let Some(Msg::Thought { open, .. }) = c.msgs.get_mut(i) { *open = !*open; } c.touch(i); cx.notify(); }))))
                    .when(open && some, |d| d.child(div().pt(px(4.)).child(SharedString::from(text.trim().to_string())))))
            }
            Msg::Note(t, bad) => self.step(i, if *bad { Dot::Bad } else { Dot::Plain }, &u, div().text_color(if *bad { u.error } else { l.mute }).child(SharedString::from(t.clone()))),
            Msg::Tool { id, name, input, result, error, open, .. } => self.tool(i, id, name, input, result.as_deref(), *error, *open, &u, cx),
        };
        let body = div().w_full().child(body).on_mouse_down(MouseButton::Right, cx.listener(move |c, e: &MouseDownEvent, window, cx| {
            let text = match c.msgs.get(i) { Some(Msg::User(t, ..) | Msg::Text(_, t) | Msg::Note(t, _)) => t.clone(), Some(Msg::Thought { text, .. }) => text.clone(), Some(Msg::Tool { result: Some(r), .. }) => r.clone(), _ => return };
            cx.stop_propagation();
            crate::menu::show(e.position, crate::menu::Items::default().copy("Copy Message", text), window, cx);
        }));
        // New messages settle in rather than appear.
        if self.busy && i + 1 == self.msgs.len() && config::Settings::get(cx).motion() { return body.with_animation(("in", i), Animation::new(Duration::from_millis(200)).with_easing(ease_out_quint()), |d, t| d.opacity(0.2 + 0.8 * t)).into_any_element(); }
        body.into_any_element()
    }
    #[allow(clippy::too_many_arguments)]
    fn tool(&self, i: usize, id: &str, name: &str, input: &Value, result: Option<&str>, error: bool, flipped: bool, u: &Ui, cx: &mut Context<Self>) -> Div {
        let l = look(u, self.tab);
        let (verb, what) = gist(name, input, &self.cwd);
        let path = input["file_path"].as_str().map(PathBuf::from);
        let dot = match result { None if self.busy => Dot::Busy, None => Dot::Plain, _ if error => Dot::Bad, _ => Dot::Good };
        let edit = matches!(name, "Edit" | "MultiEdit" | "Write") && !error;
        // Edits, plans, lists and what went wrong are there to be read. The rest opens with a click.
        let open = flipped != (edit || error || matches!(name, "ExitPlanMode" | "TodoWrite"));
        let said = result.unwrap_or("").trim_end();
        let lines = said.lines().count();
        let mono = |t: String, c: Hsla| div().font_family(MONO).text_size(px(11.)).line_height(px(16.5)).text_color(c).child(SharedString::from(t));
        let given = match name { "Bash" => input["command"].as_str().unwrap_or("").to_string(), "Read" | "AskUserQuestion" => String::new(), _ if input["file_path"].is_string() => String::new(), _ => input.as_object().filter(|o| !o.is_empty()).map(|_| serde_json::to_string_pretty(input).unwrap_or_default()).unwrap_or_default() };
        let diff = if edit { numbered(name, input) } else { vec![] };
        let some = edit || matches!(name, "ExitPlanMode" | "TodoWrite") || !given.is_empty() || error && lines > 0 || matches!(name, "Grep" | "Glob") && lines > 0;
        let mut head = div().id(("head", i)).flex().items_center().gap(px(5.)).child(div().flex_none().text_color(l.mute).child(SharedString::from(verb)));
        head = if let Some(p) = path {
            let (file, dir) = (name_of(&p), Path::new(&what).parent().map(|p| p.display().to_string()).unwrap_or_default());
            let from = input["offset"].as_u64().unwrap_or(1).saturating_sub(1) as usize;
            let part = what.rfind(" (").filter(|_| name == "Read").map(|k| what[k + 2..].trim_end_matches(')').to_string());
            head.child(div().id(("what", i)).flex_none().max_w(relative(0.7)).truncate().font_weight(FontWeight::MEDIUM).text_color(u.link).cursor_pointer().hover(|s| s.underline()).child(SharedString::from(file)).on_click(cx.listener(move |_, _, _, cx| { cx.stop_propagation(); cx.emit(Out::Open(p.clone(), from)) })))
                .child(div().flex_1().min_w_0().truncate().text_size(px(12.)).text_color(l.mute).child(SharedString::from(match part { Some(p) if dir.is_empty() => p, Some(p) => format!("{dir}, {p}"), None => dir })))
        } else { head.child(div().flex_1().min_w_0().truncate().font_weight(FontWeight::MEDIUM).child(SharedString::from(what.replace('\n', " ")))) };
        if edit {
            let (add, del) = (diff.iter().filter(|l| l.0 == '+').count(), diff.iter().filter(|l| l.0 == '-').count());
            head = head.child(counts(add, del, u));
        } else if lines > 0 && some && !matches!(name, "TodoWrite" | "ExitPlanMode") { head = head.child(div().flex_none().text_size(px(12.)).text_color(l.mute).child(if lines == 1 { "1 line".to_string() } else { format!("{lines} lines") })); }
        head = head.when(some, |d| d.cursor_pointer().child(icon(if open { "chevron-down" } else { "chevron-right" }, 12., l.mute)).on_click(cx.listener(move |c: &mut Self, _, _, cx| { if let Some(Msg::Tool { open, .. }) = c.msgs.get_mut(i) { *open = !*open; } c.touch(i); cx.notify(); })));
        let body: Option<AnyElement> = if !open || !some { None } else { match name {
            _ if edit => {
                let full = self.whole.contains(id);
                let (max, n, key) = (if full { 2000 } else { 24 }, diff.len(), id.to_string());
                Some(div().mt(px(6.)).mb(px(3.)).rounded(px(8.)).border_1().border_color(l.edge).bg(l.code).overflow_hidden().child(diff_view(&diff, max, input["file_path"].as_str().unwrap_or(""), u, &l, cx))
                    .when(n > 24, |d| d.child(div().id(("whole", i)).px(px(10.)).py(px(5.)).border_t_1().border_color(l.line).text_size(px(12.)).text_color(l.mute).cursor_pointer().hover(|s| s.text_color(l.bright)).child(if full { "Show less".to_string() } else { format!("Show {} more lines", n - 24) }).on_click(cx.listener(move |c, _, _, cx| { if !c.whole.remove(&key) { c.whole.insert(key.clone()); } c.touch(i); cx.notify(); })))).into_any_element())
            }
            "TodoWrite" => Some(div().pt(px(4.)).flex().flex_col().gap(px(3.)).children(input["todos"].as_array().into_iter().flatten().map(|t| {
                let st = t["status"].as_str().unwrap_or("");
                div().flex().gap(px(7.)).child(div().pt(px(3.)).child(match st { "completed" => icon("check", 13., u.added), "in_progress" => icon("circle-filled", 13., clay()), _ => icon("circle-large", 13., l.mute) }))
                    .child(div().flex_1().min_w_0().when(st == "completed", |d| d.line_through().text_color(l.mute)).when(st == "in_progress", |d| d.font_weight(FontWeight::MEDIUM)).child(SharedString::from(t["content"].as_str().unwrap_or("").to_string())))
            })).into_any_element()),
            "ExitPlanMode" if !error => Some(div().mt(px(6.)).px(px(12.)).py(px(9.)).rounded(px(8.)).border_1().border_color(l.edge).child(markdown::view(i + 500_000, &markdown::parse(input["plan"].as_str().unwrap_or("")), cx)).into_any_element()),
            _ => {
                let clip = |t: &str, n: usize| -> String { let v: Vec<&str> = t.lines().collect(); let s: String = v.iter().take(n).copied().collect::<Vec<_>>().join("\n").chars().take(20_000).collect(); if v.len() > n { format!("{s}\n… {} more lines", v.len() - n) } else { s } };
                let block = |k: &'static str, label: &'static str, t: String, c: Hsla| { let copy = t.clone(); div().relative().group("io").flex().gap(px(8.)).child(div().flex_none().w(px(22.)).font_family(MONO).text_size(px(11.)).line_height(px(16.5)).text_color(l.mute).child(label)).child(mono(t, c).flex_1().min_w_0())
                    .child(div().id((k, i)).absolute().top(px(-3.)).right(px(-4.)).p(px(3.)).rounded(px(4.)).bg(l.card).opacity(0.).group_hover("io", |s| s.opacity(1.)).cursor_pointer().child(icon("copy", 14., l.mute)).on_click(move |_, _, cx| { cx.stop_propagation(); cx.write_to_clipboard(ClipboardItem::new_string(copy.clone())) })) };
                Some(div().mt(px(6.)).mb(px(3.)).px(px(10.)).py(px(7.)).flex().flex_col().gap(px(6.)).rounded(px(8.)).border_1().border_color(l.edge).bg(l.code).overflow_hidden()
                    .when(!given.is_empty(), |d| d.child(block("in", "IN", given, u.side_fg))).when(!said.trim().is_empty(), |d| d.child(block("out", "OUT", clip(said, 200), if error { u.error } else { u.side_fg }))).into_any_element())
            }
        } };
        self.step(i, dot, u, div().child(head).children(body))
    }

    /// Claude's question, docked above the message box until it is answered.
    fn ask_card(&self, u: &Ui, cx: &mut Context<Self>) -> Option<AnyElement> {
        let at = self.asking()?;
        let Msg::Ask(a) = &self.msgs[at] else { return None };
        let l = look(u, self.tab);
        let what = gist(&a.tool, &a.input, &self.cwd).1;
        let folded = self.folded == Some(at);
        let card = div().track_focus(&self.ask_focus).on_key_down(cx.listener(|c, e: &KeyDownEvent, window, cx| if c.ask_focus.is_focused(window) { c.ask_key(&e.keystroke, window, cx) })).mx(px(SIDE)).mb(px(8.)).p(px(12.)).rounded(px(12.)).bg(l.card).border_1().border_color(l.edge).shadow_md().flex().flex_col().gap(px(8.));
        let small = |id: &'static str, ic: &'static str| div().id(id).flex_none().p(px(3.)).rounded(px(4.)).cursor_pointer().hover(|s| s.bg(l.tint)).child(icon(ic, 14., l.mute));
        let title = |t: String| div().flex_1().min_w_0().text_size(px(14.)).font_weight(FontWeight::SEMIBOLD).text_color(l.bright).child(SharedString::from(t));
        let fold = || small("fold", if folded { "chevron-up" } else { "chevron-down" }).on_click(cx.listener(move |c, _, _, cx| { c.folded = if folded { None } else { Some(at) }; cx.notify(); }));
        let number = |n: usize| div().flex_none().w(px(18.)).text_center().text_color(l.mute).child(n.to_string());
        if a.tool == "AskUserQuestion" {
            let qs = a.input["questions"].as_array().cloned().unwrap_or_default();
            let (ready, one) = (self.ready(), qs.len() == 1);
            let top = if one { qs[0]["question"].as_str().unwrap_or("").to_string() } else { format!("{} questions", qs.len()) };
            let bar = div().flex().items_start().gap(px(8.)).child(title(top)).child(fold()).child(small("ask-skip", "close").tooltip(tip("Skip (esc)")).on_click(cx.listener(|c, _, _, cx| c.reply(Reply::No, cx))));
            if folded { return Some(card.child(bar).into_any_element()); }
            let mut n = 0;
            return Some(card.child(bar).child(div().id("qs").max_h(px(420.)).overflow_y_scroll().flex().flex_col().gap(px(12.)).children(qs.iter().enumerate().map(|(qi, q)| {
                let title = q["question"].as_str().unwrap_or("").to_string();
                let many = q["multiSelect"] == true;
                let picked = a.picks.get(&title).cloned().unwrap_or_default();
                let opts: Vec<Value> = q["options"].as_array().cloned().unwrap_or_default();
                let other: Vec<String> = picked.iter().filter(|p| !opts.iter().any(|o| o["label"] == ***p)).cloned().collect();
                div().flex().flex_col().gap(px(4.)).when(!one, |d| d.child(div().font_weight(FontWeight::SEMIBOLD).child(SharedString::from(title.clone()))))
                    .children(opts.into_iter().enumerate().map(|(oi, o)| {
                        n += 1;
                        let label = o["label"].as_str().unwrap_or("").to_string();
                        let on = picked.contains(&label);
                        let (t, k) = (title.clone(), label.clone());
                        div().id(("opt", qi * 100 + oi)).flex().gap(px(8.)).px(px(6.)).py(px(4.)).rounded(px(6.)).cursor_pointer().when(on, |d| d.bg(l.tint)).hover(|s| s.bg(l.tint))
                            .child(number(oi + 1)).child(div().pt(px(1.)).child(icon(match (many, on) { (true, true) => "pass-filled", (false, true) => "circle-filled", _ => "circle-large" }, 16., if on { clay() } else { l.mute })))
                            .child(div().flex_1().min_w_0().child(SharedString::from(label)).children(o["description"].as_str().map(|d| div().text_size(px(12.)).line_height(px(17.)).text_color(l.mute).child(SharedString::from(d.to_string())))))
                            .on_click(cx.listener(move |c, _, _, cx| { let i = c.asking(); if let Some(Msg::Ask(a)) = i.and_then(|i| c.msgs.get_mut(i)) { let p = a.picks.entry(t.clone()).or_default(); if let Some(x) = p.iter().position(|x| *x == k) { p.remove(x); } else { if !many { p.clear(); } p.push(k.clone()); } } cx.notify(); }))
                    })).children(other.into_iter().map(|o| div().px(px(8.)).text_color(clay()).child(SharedString::from(format!("Your answer: {o}")))))
            }))).child(div().px(px(10.)).py(px(5.)).rounded(px(6.)).bg(l.code).child(self.instead.clone()))
                .child(div().id("ask-send").flex().items_center().justify_center().h(px(28.)).rounded(px(6.)).bg(u.button).text_color(u.button_fg).map(|d| if ready { d.cursor_pointer().hover(|s| s.bg(u.button_hover)) } else { d.opacity(0.4) }).child(if one { "Submit answer" } else { "Submit answers" }).on_click(cx.listener(move |c, _, _, cx| if ready { c.reply(Reply::Yes, cx) })))
                .child(div().text_size(px(11.)).text_color(l.mute).child("Esc to cancel")).into_any_element());
        }
        let new = a.tool == "Write" && a.pairs.first().is_some_and(|p| p.0.is_empty());
        let words = match a.tool.as_str() {
            "Edit" | "MultiEdit" => format!("Make this edit to {}?", name_of(Path::new(&what))), "Write" if new => format!("Create {what}?"), "Write" => format!("Replace what's in {what}?"),
            "Bash" => "Allow this bash command?".into(), "WebFetch" => "Allow reading this page?".into(), "WebSearch" => "Allow this web search?".into(), "ExitPlanMode" => "Go ahead with this plan?".into(), "Read" => format!("Allow reading {what}?"), t => format!("Allow {}?", gist(t, &a.input, &self.cwd).0),
        };
        let given = match a.tool.as_str() { "Bash" => a.input["command"].as_str().map(String::from), "Edit" | "MultiEdit" | "Write" | "ExitPlanMode" | "Read" => None, "WebFetch" => a.input["url"].as_str().map(String::from), _ => serde_json::to_string_pretty(&a.input).ok() };
        let bash = a.tool == "Bash";
        let many = a.parts.len() > 1;
        let edits = !a.parts.is_empty();
        let waiting = self.msgs.iter().filter(|m| matches!(m, Msg::Ask(a) if a.answer.is_none())).count();
        let file = a.input["file_path"].as_str().unwrap_or("").to_string();
        let bar = div().flex().items_center().gap(px(6.)).child(title(words)).when(waiting > 1, |d| d.child(div().text_size(px(12.)).text_color(l.mute).child(format!("1 of {waiting}")))).when(edits, |d| d.child(small("whole", "diff-sidebyside").tooltip(tip("Compare the whole file")).on_click(cx.listener(|c, _, _, cx| c.look_at_ask(cx))))).child(fold());
        if folded { return Some(card.child(bar).into_any_element()); }
        let replies = Self::replies(a);
        let count = replies.len();
        Some(card.child(bar)
            // The whole command: what is allowed must be what is seen.
            .children(given.map(|t| div().id("cmd").max_h(px(200.)).overflow_y_scroll().flex().gap(px(7.)).px(px(9.)).py(px(7.)).rounded(px(6.)).bg(l.code).font_family(MONO).text_size(px(12.)).line_height(px(17.)).when(bash, |d| d.child(div().flex_none().text_color(l.mute).child("$"))).child(div().flex_1().min_w_0().child(SharedString::from(t)))))
            .children(a.input["description"].as_str().filter(|_| bash).map(|d| div().text_color(l.mute).child(SharedString::from(d.to_string()))))
            .when(edits, |d| d.child(div().id("parts").max_h(px(320.)).overflow_y_scroll().flex().flex_col().gap(px(7.)).children(a.parts.iter().enumerate().map(|(k, p)| {
                let on = a.keep[k];
                let p: Vec<_> = p.iter().map(|(k, t)| (*k, None, t.clone())).collect();
                div().rounded(px(8.)).border_1().border_color(l.edge).bg(l.code).overflow_hidden()
                    .when(many, |d| d.child(div().flex().items_center().gap(px(6.)).px(px(10.)).h(px(27.)).text_size(px(12.)).text_color(l.mute).child(div().flex_1().child(if on { format!("Change {} of {}", k + 1, a.parts.len()) } else { format!("Change {} of {}, left out", k + 1, a.parts.len()) }))
                        .child(div().id(("part", k)).flex().items_center().gap(px(4.)).px(px(7.)).h(px(20.)).rounded(px(4.)).cursor_pointer().hover(|s| s.bg(l.tint)).child(icon(if on { "close" } else { "check" }, 12., if on { u.deleted } else { u.added })).child(if on { "Leave out" } else { "Put back" })
                            .on_click(cx.listener(move |c, _, _, cx| { let i = c.asking(); if let Some(Msg::Ask(a)) = i.and_then(|i| c.msgs.get_mut(i)) { a.keep[k] = !a.keep[k]; } c.choice = 0; cx.notify(); })))))
                    .child(diff_view(&p, 400, &file, u, &l, cx).when(!on, |d| d.opacity(0.35)))
            }))))
            .child(div().flex().flex_col().gap(px(4.)).children(replies.into_iter().enumerate().map(|(n, (r, label))| {
                let on = n == self.choice;
                let none = edits && !a.keep.iter().any(|k| *k) && r == Reply::Yes;
                div().id(("reply", n)).flex().items_center().gap(px(6.)).px(px(6.)).min_h(px(28.)).py(px(4.)).rounded(px(6.)).cursor_pointer().when(none, |d| d.opacity(0.45)).map(|d| if on { d.bg(u.button).text_color(u.button_fg) } else { d.hover(|s| s.bg(l.tint)) })
                    .child(number(n + 1).when(on, |d| d.text_color(u.button_fg.opacity(0.75)))).child(div().flex_1().min_w_0().font_weight(FontWeight::MEDIUM).child(SharedString::from(label))).when(r == Reply::No, |d| d.child(div().text_size(px(11.)).map(|d| if on { d } else { d.text_color(l.mute) }).child("Esc")))
                    .on_click(cx.listener(move |c, _, _, cx| if !none { c.reply(r, cx) }))
            })).child(div().id("instead").flex().items_center().gap(px(6.)).px(px(6.)).min_h(px(28.)).py(px(4.)).mt(px(3.)).rounded(px(6.)).bg(l.code).child(number(count + 1)).child(div().flex_1().min_w_0().child(self.instead.clone())))).into_any_element())
    }

    /// What can be done with a message of one's own.
    fn back_menu(&mut self, i: usize, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let me = cx.weak_entity();
        let run = |f: fn(&mut Self, usize, &mut Context<Self>)| { let me = me.clone(); move |_: &mut crate::workspace::Workspace, window: &mut Window, cx: &mut Context<crate::workspace::Workspace>| { let _ = me.update(cx, |c, cx| { f(c, i, cx); if c.turn.is_some() { c.focus(window, cx); } }); } };
        crate::menu::show(at, crate::menu::Items::default()
            .add("Fork Session from Here", run(|c, i, cx| c.fork_at(i, cx)))
            .add("Rewind Code to Here…", run(|c, i, cx| c.turn_to(i, Back::Code, cx)))
            .add("Fork Session and Rewind Code…", run(|c, i, cx| c.turn_to(i, Back::ForkAndCode, cx)))
            .add("Rewind Session to Here…", run(|c, i, cx| c.turn_to(i, Back::Session, cx))), window, cx);
    }
    /// The question whether to go back to a message, and what that changes.
    fn turn_card(&self, u: &Ui, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = self.turn.as_ref()?;
        let l = look(u, self.tab);
        let title = match t.how { Back::Code => "Rewind code", Back::ForkAndCode => "Fork and rewind", Back::Session => "Rewind" };
        let quote = if t.seed.text.is_empty() { "Picture".into() } else { t.seed.text.replace('\n', " ") };
        let files = t.how != Back::Session || t.part != Part::Talk;
        let s = |n: u64| if n == 1 { "" } else { "s" };
        let note = |x: String| div().text_size(px(12.)).line_height(px(17.)).text_color(l.mute).child(SharedString::from(x));
        let ready = t.ready();
        Some(div().track_focus(&self.ask_focus).on_key_down(cx.listener(|c, e: &KeyDownEvent, window, cx| { let m = e.keystroke.modifiers; if c.ask_focus.is_focused(window) && !m.platform && !m.control && !m.alt { cx.stop_propagation(); c.turn_key(&e.keystroke.key, cx) } }))
            .mx(px(SIDE)).mb(px(8.)).p(px(12.)).rounded(px(12.)).bg(l.card).border_1().border_color(l.edge).shadow_md().flex().flex_col().gap(px(8.))
            .child(div().text_size(px(14.)).font_weight(FontWeight::SEMIBOLD).text_color(l.bright).child(title))
            .child(div().truncate().text_color(l.mute).child(SharedString::from(format!("To before “{quote}”"))))
            .when(t.found.is_none(), |d| d.child(note("Looking at the files…".into())))
            .when(t.how == Back::Session && t.found.is_some(), |d| d.child(div().flex().flex_col().gap(px(2.)).children(t.parts().into_iter().enumerate().map(|(n, p)| { let on = p == t.part;
                div().id(("part-of", n)).flex().items_center().gap(px(8.)).px(px(6.)).py(px(4.)).rounded(px(6.)).cursor_pointer().when(on, |d| d.bg(l.tint)).hover(|s| s.bg(l.tint)).child(div().flex_none().w(px(18.)).text_center().text_color(l.mute).child((n + 1).to_string())).child(icon(if on { "circle-filled" } else { "circle-large" }, 16., if on { clay() } else { l.mute })).child(p.name())
                    .on_click(cx.listener(move |c, _, _, cx| { if let Some(t) = &mut c.turn { t.part = p; } cx.notify(); })) }))))
            .children(t.found.as_ref().filter(|_| files || !t.code()).map(|f| match f {
                Ok(f) if f.files.is_empty() => note("Claude's edit tools haven't changed any files since. What its shell commands changed isn't tracked.".into()).into_any_element(),
                Ok(f) => div().flex().flex_col().gap(px(3.)).child(note(format!("Takes out {} line{} and puts back {} in {} file{}:", f.del, s(f.del), f.add, f.files.len(), s(f.files.len() as u64))))
                    .child(div().id("back-files").max_h(px(110.)).overflow_y_scroll().px(px(9.)).py(px(6.)).rounded(px(6.)).bg(l.code).children(f.files.iter().map(|p| div().truncate().text_size(px(12.)).child(SharedString::from(p.strip_prefix(&self.cwd).unwrap_or(p).display().to_string())))))
                    .child(note("Your own changes to these files since then go too. What shell commands changed stays.".into()))
                    .when(f.lost > 0, |d| d.child(note(format!("{} file{} can't be restored, because no copy was kept.", f.lost, s(f.lost))).text_color(u.warn))).into_any_element(),
                Err(e) => note(format!("The files can't be restored: {e}")).into_any_element(),
            }))
            .when(t.how == Back::ForkAndCode || t.how == Back::Session && t.part != Part::Code, |d| d.child(note(if t.how == Back::Session { "Your next message starts the rewound session, and this one goes to the archive." } else { "The copy opens in a new tab. This session stays as it is." }.into())))
            .child(div().flex().gap(px(7.)).child(text_button("back-go", if t.doing { "Restoring…" } else if t.how == Back::ForkAndCode { "Fork and rewind" } else { "Rewind" }, true, u).when(!ready, |d| d.opacity(0.4)).on_click(cx.listener(|c, _, _, cx| c.go_back(cx))))
                .child(text_button("back-no", "Cancel", false, u).on_click(cx.listener(|c, _, window, cx| { c.drop_turn(cx); c.focus(window, cx); })))).into_any_element())
    }

    /// What Claude changed in this conversation: a line that opens into the list of files.
    fn review_strip(&self, u: &Ui, cx: &mut Context<Self>) -> Option<AnyElement> {
        let v = self.review();
        if v.is_empty() { return None; }
        let (a, d) = v.iter().fold((0, 0), |n, t| (n.0 + t.count.0, n.1 + t.count.1));
        let l = look(u, self.tab);
        let open = self.reviewing;
        let first = v[0].path.clone();
        Some(div().mx(px(SIDE)).mb(px(8.)).rounded(px(8.)).border_1().border_color(l.edge).bg(l.card).overflow_hidden()
            .child(div().flex().items_center().gap(px(7.)).h(px(30.)).pl(px(8.)).pr(px(5.)).text_size(px(12.5)).child(div().id("rv").flex().flex_1().min_w_0().items_center().gap(px(6.)).cursor_pointer().child(icon(if open { "chevron-down" } else { "chevron-right" }, 13., u.dim)).child(div().min_w_0().truncate().child(if v.len() == 1 { "1 file changed".to_string() } else { format!("{} files changed", v.len()) })).child(counts(a, d, u)).on_click(cx.listener(|c, _, _, cx| { c.reviewing = !c.reviewing; if c.reviewing { c.recount(cx); } cx.notify(); })))
                .child(div().id("rv-undo").flex_none().px(px(8.)).h(px(22.)).flex().items_center().rounded(px(5.)).cursor_pointer().text_color(u.dim).hover(|s| s.bg(u.hover)).child("Undo all").on_click(cx.listener(|c, _, _, cx| c.undo(None, cx))))
                .child(div().id("rv-go").flex_none().px(px(8.)).h(px(22.)).flex().items_center().rounded(px(5.)).cursor_pointer().bg(l.edge).text_color(l.bright).child("Review").on_click(cx.listener(move |c, _, _, cx| { c.reviewing = true; c.recount(cx); c.look_at_change(&first, cx); cx.notify(); }))))
            .when(open, |x| x.child(div().id("rv-list").max_h(px(190.)).overflow_y_scroll().border_t_1().border_color(u.input_border).py(px(3.)).children(v.iter().enumerate().map(|(i, t)| {
                let (p, q) = (t.path.clone(), t.path.clone());
                let name = name_of(&t.path);
                let dir = t.path.strip_prefix(&self.cwd).unwrap_or(&t.path).parent().map(|p| p.display().to_string()).unwrap_or_default();
                let gone = !t.path.exists();
                div().id(("rf", i)).group("rf").flex().items_center().gap(px(6.)).h(px(25.)).mx(px(4.)).px(px(6.)).rounded(px(5.)).cursor_pointer().text_size(px(12.5)).hover(|s| s.bg(u.hover)).child(crate::icons::file_icon(cx, &name, None)).child(div().flex_none().when(gone, |d| d.line_through()).child(SharedString::from(name))).child(div().flex_1().min_w_0().truncate().text_size(px(11.5)).text_color(u.dim).child(SharedString::from(dir)))
                    .child(match t.was { Was::Unknown => div().text_size(px(11.5)).text_color(u.dim).child("changed"), Was::New if t.count == (0, 0) => div().text_size(px(11.5)).text_color(u.dim).child("new"), _ => counts(t.count.0, t.count.1, u) })
                    .child(div().id("u").p(px(3.)).rounded(px(4.)).opacity(0.).group_hover("rf", |s| s.opacity(1.)).hover(|s| s.bg(u.active)).child(icon("discard", 13., u.dim)).tooltip(tip("Put this file back as it was before the conversation")).on_click(cx.listener(move |c, _, _, cx| { cx.stop_propagation(); c.undo(Some(&q), cx); })))
                    .on_click(cx.listener(move |c, _, _, cx| c.look_at_change(&p, cx)))
            })))).into_any_element())
    }

    /// What can be done with one conversation of the list.
    fn talk_menu(&mut self, id: String, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.past(&id) else { return };
        let (title, group, away, me) = (p.title.clone(), p.group.clone(), p.away, cx.weak_entity());
        let run = |f: Box<dyn Fn(&mut Self, &mut Window, &mut Context<Self>)>| { let me = me.clone(); move |_: &mut crate::workspace::Workspace, window: &mut Window, cx: &mut Context<crate::workspace::Workspace>| { let _ = me.update(cx, |c, cx| f(c, window, cx)); } };
        let to = |g: Option<String>| { let id = id.clone(); run(Box::new(move |c, window, cx| { c.mark(vec![id.clone()], |m| m.group = g.clone(), cx); c.to_list(window, cx); })) };
        let mut m = crate::menu::Items::default()
            .add("Open in a Tab", { let (i, t) = (id.clone(), title.clone()); run(Box::new(move |_, _, cx| cx.emit(Out::Tab(Some((i.clone(), t.clone())))))) }).line()
            .add("Rename…", { let i = id.clone(); run(Box::new(move |c, window, cx| c.ask_name(Naming::Talk(i.clone()), &title, window, cx))) })
            .add(if away { "Take Out of the Archive" } else { "Archive" }, { let i = id.clone(); run(Box::new(move |c, window, cx| { c.mark(vec![i.clone()], |m| m.away = !away, cx); c.to_list(window, cx); })) }).line();
        for g in self.groups().into_iter().filter(|g| Some(g) != group.as_ref()).take(12) { m = m.add(format!("Move to “{g}”"), to(Some(g))); }
        m = m.add("Move to New Group…", { let i = id.clone(); run(Box::new(move |c, window, cx| c.ask_name(Naming::Group(i.clone()), "", window, cx))) });
        if let Some(g) = group { m = m.add(format!("Remove from “{g}”"), to(None)); }
        crate::menu::show(at, m, window, cx);
    }
    fn group_menu(&mut self, g: String, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let me = cx.weak_entity();
        let (a, b, other) = (g.clone(), g, me.clone());
        crate::menu::show(at, crate::menu::Items::default()
            .add("Rename Group…", move |_, window, cx| { let _ = me.update(cx, |c, cx| c.ask_name(Naming::Regroup(a.clone()), &a, window, cx)); })
            .add("Ungroup", move |_, window, cx| { let _ = other.update(cx, |c, cx| { let ids = c.history.iter().flatten().filter(|p| p.group.as_ref() == Some(&b)).map(|p| p.id.clone()).collect(); c.mark(ids, |m| m.group = None, cx); c.to_list(window, cx); }); }), window, cx);
    }
    fn name_view(&self, u: &Ui, cx: &mut Context<Self>) -> AnyElement {
        let (t, ok) = match &self.naming { Some(Naming::Group(_)) => ("New group", "Create"), Some(Naming::Regroup(_)) => ("Rename group", "Rename"), _ => ("Rename session", "Rename") };
        let ready = crate::talks::tidy(&self.name.read(cx).text()).is_some();
        div().absolute().left(px(SIDE)).right(px(SIDE)).top(px(34.)).occlude().p(px(12.)).flex().flex_col().gap(px(8.)).rounded(px(8.)).bg(look(u, self.tab).card).border_1().border_color(look(u, self.tab).edge).shadow_lg().text_size(px(12.5))
            .on_mouse_down_out(cx.listener(|c, _, _, cx| { (c.pop, c.naming) = (None, None); cx.notify(); }))
            .child(div().font_weight(FontWeight::SEMIBOLD).child(t))
            .child(div().px(px(9.)).py(px(5.)).rounded(px(5.)).bg(u.input_bg).border_1().border_color(u.input_border).child(self.name.clone()))
            .child(div().flex().gap(px(7.)).child(text_button("nm-ok", ok, true, u).when(!ready, |d| d.opacity(0.45)).on_click(cx.listener(|c, _, window, cx| c.named(window, cx)))).child(text_button("nm-no", "Cancel", false, u).on_click(cx.listener(|c, _, window, cx| c.name_done(window, cx)))))
            .into_any_element()
    }

    /// A thin bar: how much of something is gone.
    fn bar(part: u64, wide: Option<f32>, u: &Ui) -> Div {
        let color = if part >= 85 { u.warn } else { clay() };
        div().h(px(4.)).rounded_full().bg(u.text.opacity(0.13)).overflow_hidden().map(|d| match wide { Some(w) => d.flex_none().w(px(w)), None => d.w_full() }).child(div().h_full().rounded_full().bg(color).w(relative(part.min(100) as f32 / 100.)))
    }
    /// What fills the conversation, how long it is kept at hand, and what is left of the plan.
    fn figures_view(&self, u: &Ui, cx: &mut Context<Self>) -> AnyElement {
        let (used, max) = self.room();
        let line = |a: String, b: String| div().flex().justify_between().gap(px(10.)).child(div().min_w_0().truncate().child(SharedString::from(a))).child(div().flex_none().text_color(u.dim).child(SharedString::from(b)));
        let title = |t: &'static str| div().text_size(px(11.)).text_color(u.dim).child(t);
        let f = &self.figures;
        let part = percent(used, max);
        let usage = usage();
        let cache = f.cache.map(|c| if c.left().is_zero() { ("Expired".to_string(), format!("Your next message reads all {} tokens anew.", short(c.tokens))) } else { (format!("{} left", left_name(c.left())), format!("Until then, {} tokens are quick and cheap to read again.", short(c.tokens))) });
        div().absolute().left(px(SIDE)).right(px(SIDE)).bottom(relative(1.)).mb(px(8.)).occlude().rounded(px(8.)).bg(look(u, self.tab).card).border_1().border_color(look(u, self.tab).edge).shadow_lg().text_size(px(12.5)).p(px(12.)).flex().flex_col().gap(px(7.)).on_mouse_down_out(cx.listener(|c, _, _, cx| { c.pop = None; cx.notify(); }))
            .child(title("Context")).child(line(if max > 0 { format!("{part}% used") } else { "Used".into() }, if max > 0 { format!("{} of {} tokens", short(used), short(max)) } else { format!("{} tokens", short(used)) })).child(Self::bar(part, None, u))
            .children(f.parts.iter().map(|(n, t)| line(n.clone(), short(*t)).text_size(px(11.5))))
            .when(f.limit > 0, |d| d.child(div().text_size(px(11.5)).text_color(u.dim).child(format!("Claude compacts it by itself at {}.", short(f.limit)))))
            .when(!self.msgs.is_empty(), |d| d.child(div().flex().child(text_button("compact", "Compact now", false, u).on_click(cx.listener(|c, _, window, cx| c.act(Do::Compact, window, cx))))))
            .children(cache.map(|(a, b)| div().flex().flex_col().gap(px(3.)).pt(px(4.)).child(title("Prompt cache")).child(a).child(div().text_size(px(11.5)).line_height(px(16.)).text_color(u.dim).child(b))))
            .when(!usage.is_empty(), |d| d.child(div().pt(px(4.)).child(title("Your plan"))).children(usage.into_iter().map(|(n, p, t)| div().flex().flex_col().gap(px(4.)).child(line(n.into(), match t.and_then(|t| t.duration_since(std::time::SystemTime::now()).ok()) { Some(t) => format!("{p}% · resets in {}", span(t.as_secs())), None => format!("{p}%") })).child(Self::bar(p, None, u)))))
            .into_any_element()
    }
    /// Who has the word in a voice chat, or that it listens.
    fn talk_strip(&self, u: &Ui, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (k, doing) = (self.talk.as_ref()?, self.doing()?);
        let level = if doing == Doing::Listening { k.level } else { 0. };
        let words = match doing { Doing::Asking => "Asking for the microphone…", Doing::Listening if k.chat => "Listening. Pause to send", Doing::Listening => "Listening…", Doing::Thinking => "Claude is at work", Doing::Speaking => "Claude is speaking", Doing::Waiting => "Claude needs an answer below" };
        Some(div().flex().items_center().gap(px(8.)).px(px(10.)).h(px(32.)).mb(px(6.)).rounded(px(8.)).bg(clay().opacity(0.13)).text_size(px(12.5))
            .child(div().flex().flex_none().items_center().gap(px(2.)).h(px(18.)).children([0.5, 0.8, 1., 0.7, 0.4].map(|w: f32| div().w(px(3.)).rounded_full().bg(clay()).h(px(3. + 15. * level * w)))))
            .child(div().flex_1().min_w_0().truncate().child(words))
            .when(doing == Doing::Speaking, |d| d.child(text_button("hush", "Skip", false, u).on_click(cx.listener(|c, _, _, cx| c.stop(cx)))))
            .child(text_button("hang", if k.chat { "End" } else { "Done" }, false, u).on_click(cx.listener(|c, _, window, cx| { c.talk = None; c.focus(window, cx); }))).into_any_element())
    }
    /// The effort as a row of dots with a knob. Hollow, and at the start, while the model chooses it.
    fn slider(&self, picked: Option<usize>, cx: &mut Context<Self>) -> Option<Div> {
        let l = look(&ui(cx), self.tab);
        let all = self.efforts();
        if all.len() < 2 { return None; }
        let at = all.iter().position(|e| *e == self.effort);
        let (w, k, n) = (76., 18., all.len());
        let x = |i: usize| (w - k) * i as f32 / (n - 1) as f32;
        let knob = div().absolute().top_0().left(px(x(picked.or(at).unwrap_or(0)))).size(px(k)).rounded_full().border_2().border_color(clay()).bg(if at.is_some() { clay() } else { l.card });
        Some(div().relative().flex_none().w(px(w)).h(px(k)).rounded_full().bg(l.edge)
            .children((0..n).map(|i| div().absolute().left(px(x(i) + k / 2. - 1.5)).top(px(k / 2. - 1.5)).size(px(3.)).rounded_full().bg(l.mute.opacity(0.7)))).child(knob)
            .child(div().absolute().inset_0().flex().children(all.into_iter().enumerate().map(|(i, e)| div().id(("eff", i)).flex_1().h_full().cursor_pointer().tooltip(tip(effort_name(&e))).on_click(cx.listener(move |c, _, _, cx| { cx.stop_propagation(); let e = if c.effort == e { String::new() } else { e.clone() }; c.set_effort(e, cx); }))))))
    }
    fn pop_view(&self, u: &Ui, cx: &mut Context<Self>) -> Option<AnyElement> {
        let p = self.pop?;
        if p == Pop::Name { return Some(self.name_view(u, cx)); }
        if p == Pop::Figures { return Some(self.figures_view(u, cx)); }
        let l = look(u, self.tab);
        let mut v = self.entries(cx);
        // The efforts are the places of one slider.
        let efforts = v.split_off(v.iter().position(|e| matches!(e.act, Do::Effort(_))).unwrap_or(v.len()));
        let before = v.len();
        let auto = if self.effort.is_empty() { "Auto".to_string() } else { effort_name(&self.effort) };
        let effort = |name: String| div().flex().gap(px(4.)).child("Effort").child(div().text_color(l.mute).child(format!("({name})")));
        let none = v.is_empty().then(|| match p { Pop::Sessions if self.history.is_none() => "Loading…", Pop::Sessions => "No sessions here", Pop::Files => "No file matches", _ if offers().0.is_empty() => "Asking Claude Code…", _ => "Nothing matches" });
        let key = |t: &'static str| div().px(px(5.)).rounded(px(3.)).border_1().border_color(l.edge).child(t);
        let mut slide = self.slider(None, cx);
        let card = div().absolute().left(px(SIDE)).right(px(SIDE)).occlude().rounded(px(8.)).bg(l.card).border_1().border_color(l.edge).shadow_lg().overflow_hidden().on_mouse_down_out(cx.listener(|c, _, _, cx| { c.pop = None; cx.notify(); }))
            .map(|d| if p == Pop::Sessions { d.top(px(34.)) } else { d.bottom(relative(1.)).mb(px(8.)) })
            .when(p == Pop::Sessions || p == Pop::Slash && self.menu, |d| d.child(div().px(px(12.)).py(px(8.)).border_b_1().border_color(l.line).child(self.find.clone())))
            .child(div().id("pop").max_h(px(if p == Pop::Models { 420. } else { 340. })).overflow_y_scroll().track_scroll(&self.pop_scroll).p(px(5.)).children(none.map(|t| div().p(px(8.)).text_color(l.mute).child(t))).children(v.into_iter().enumerate().map(|(i, e)| {
                let sel = i == self.at;
                let act = e.act.clone();
                let (head, of) = (e.head.clone(), e.grouped.then(|| e.head.clone()).flatten());
                let own = if let Do::Session(id, t) = &e.act { Some((id.clone(), t.clone())) } else { None };
                let dim = |t: String| div().text_size(px(11.5)).text_color(l.mute).child(SharedString::from(t));
                let item = div().id(("pop", i)).group("pe").flex().items_center().gap(px(8.)).px(px(7.)).min_h(px(26.)).py(px(3.)).rounded(px(5.)).cursor_pointer().map(|d| if sel { d.bg(l.tint) } else { d.hover(|s| s.bg(l.tint)) });
                let item = match p {
                    Pop::Models | Pop::Modes => item.py(px(4.)).when(p == Pop::Modes, |d| d.items_start().child(div().pt(px(1.)).child(pic(e.icon, 16., u.side_fg))))
                        .map(|d| if matches!(e.act, Do::More) { d.gap(px(5.)).text_color(l.mute).child(SharedString::from(e.label)).child(icon("chevron-down", 12., l.mute)) } else { d.child(div().flex_1().min_w_0().child(div().font_weight(FontWeight::MEDIUM).text_color(l.bright).child(SharedString::from(e.label))).when(!e.detail.is_empty(), |d| d.child(dim(e.detail).line_height(px(16.))))) }),
                    Pop::Rewind => item.child(div().flex_1().min_w_0().truncate().child(SharedString::from(e.label))),
                    Pop::Sessions => item.when(matches!(e.act, Do::Away), |d| d.text_color(l.mute)).child(div().flex_1().min_w_0().truncate().child(SharedString::from(e.label))).child(dim(e.detail).flex_none()),
                    Pop::Files => item.child(if e.icon == "file" { icons::file_icon(cx, &e.label, None).into_any_element() } else { icon(e.icon, 14., l.mute).into_any_element() }).child(div().flex_none().max_w(relative(0.6)).truncate().child(SharedString::from(e.label))).child(dim(e.detail).flex_1().min_w_0().truncate()),
                    _ => match e.icon {
                        "effort" => item.child(div().flex_1().child(effort(auto.clone()))).children(slide.take()),
                        "right" => item.child(div().flex_1().min_w_0().truncate().child(SharedString::from(e.label))).child(dim(e.detail).flex_none().max_w(relative(0.5)).truncate()),
                        _ => item.child(div().flex_none().min_w(px(114.)).max_w(relative(0.62)).truncate().child(SharedString::from(e.label))).child(dim(e.detail).flex_1().min_w_0().truncate()),
                    },
                };
                let first = i == 0;
                div().children(head.map(|h| div().when(!first && p == Pop::Slash, |d| d.mt(px(5.)).pt(px(4.)).border_t_1().border_color(l.line)).child(div().flex().items_center().gap(px(5.)).px(px(7.)).pt(px(4.)).pb(px(3.)).text_size(px(12.)).text_color(l.mute).font_weight(FontWeight::MEDIUM).when(of.is_some(), |d| d.child(icon("folder", 12., l.mute))).child(SharedString::from(h))
                        .when_some(of, |d, g| d.on_mouse_down(MouseButton::Right, cx.listener(move |c, e: &MouseDownEvent, window, cx| { cx.stop_propagation(); c.group_menu(g.clone(), e.position, window, cx); }))))))
                    .when(p == Pop::Modes && first, |d| d.child(div().flex().items_center().gap(px(4.)).px(px(7.)).pt(px(3.)).pb(px(4.)).text_size(px(12.)).text_color(l.mute).child(div().flex_1().font_weight(FontWeight::MEDIUM).child("Mode")).child(key("Shift")).child(key("Tab")).child("to switch")))
                    .child(item
                        .when_some(own.clone(), |d, (id, t)| { let away = self.past(&id).is_some_and(|p| p.away); let (a, b, n) = (id.clone(), id.clone(), t.clone());
                            let small = |k: &'static str, ic: &'static str, tx: &'static str| div().id(k).p(px(2.)).rounded(px(4.)).opacity(0.).group_hover("pe", |s| s.opacity(1.)).hover(|s| s.bg(l.tint)).child(icon(ic, 13., l.mute)).tooltip(tip(tx));
                            d.on_mouse_down(MouseButton::Right, cx.listener({ let id = id.clone(); move |c, e: &MouseDownEvent, window, cx| { cx.stop_propagation(); c.talk_menu(id.clone(), e.position, window, cx); } }))
                                .child(small("rename", "edit", "Rename").on_click(cx.listener(move |c, _, window, cx| { cx.stop_propagation(); c.ask_name(Naming::Talk(a.clone()), &n, window, cx); })))
                                .child(small("away", if away { "discard" } else { "archive" }, if away { "Take out of the archive" } else { "Archive" }).on_click(cx.listener(move |c, _, _, cx| { cx.stop_propagation(); c.mark(vec![b.clone()], |m| m.away = !away, cx); })))
                                .child(small("beside", "open-in-window", "Open in a tab").on_click(cx.listener(move |c, _, _, cx| { cx.stop_propagation(); c.pop = None; cx.emit(Out::Tab(Some((id.clone(), t.clone())))); cx.notify(); }))) })
                        .when(e.on, |d| d.child(icon("check", 15., l.bright)))
                        .on_click(cx.listener(move |c, _, window, cx| c.act(act.clone(), window, cx))))
            })));
        let picked = self.at.checked_sub(before).filter(|k| *k < efforts.len());
        let slider = if efforts.is_empty() { None } else { self.slider(picked, cx) };
        let name = picked.and_then(|k| efforts.get(k)).map_or(auto, |e| e.label.clone());
        Some(card.children(slider.map(|s| div().mx(px(12.)).py(px(8.)).border_t_1().border_color(l.line).flex().items_center().justify_between().child(effort(name)).child(s))).into_any_element())
    }
    /// What an empty page says: whose panel it is, and what was talked about last.
    fn empty_view(&self, u: &Ui, l: &Look, cx: &mut Context<Self>) -> Div {
        let missing = self.installed == Some(false);
        let past: Vec<_> = self.history.iter().flatten().filter(|p| !p.away).take(3).map(|p| (p.id.clone(), p.title.clone(), ago_short(p.when))).collect();
        div().flex_1().min_h_0().flex().flex_col().items_center().justify_center().px(px(SIDE)).pb(px(24.))
            .child(div().flex().items_center().gap(px(4.)).child(icon("claude", 23., clay())).child(div().font_family("Charter").text_size(px(24.)).line_height(px(28.)).font_weight(FontWeight::MEDIUM).text_color(l.bright).child("Claude Code")))
            .when(missing, |d| d.child(div().pt(px(14.)).text_center().text_color(l.mute).child("Claude Code isn't installed. It is a program from Anthropic.")).child(text_button("install", "Install in the terminal", true, u).mt(px(12.)).on_click(cx.listener(|_, _, _, cx| cx.emit(Out::Install)))))
            .when(!missing && !past.is_empty(), |d| d.child(div().w_full().max_w(px(338.)).pt(px(20.)).flex().flex_col()
                .child(div().px(px(8.)).pb(px(4.)).text_size(px(12.)).text_color(l.mute).child("Recent sessions"))
                .children(past.into_iter().enumerate().map(|(i, (id, t, ago))| { let title = t.clone(); div().id(("past", i)).flex().items_center().gap(px(10.)).h(px(28.)).px(px(8.)).rounded(px(6.)).cursor_pointer().hover(|s| s.bg(l.tint)).child(div().flex_1().min_w_0().truncate().child(SharedString::from(t))).child(div().flex_none().text_size(px(12.)).text_color(l.mute).child(ago)).on_click(cx.listener(move |c, _, window, cx| c.act(Do::Session(id.clone(), title.clone()), window, cx))) }))))
    }
}

/// `+2 −1`, in the colours of changes.
fn counts(a: usize, d: usize, u: &Ui) -> Div { div().flex().flex_none().gap(px(4.)).text_size(px(12.)).when(a > 0, |x| x.child(div().text_color(u.added).child(format!("+{a}")))).when(d > 0, |x| x.child(div().text_color(u.deleted).child(format!("−{d}")))) }
/// Changed lines in the theme's colours, with their numbers where they are known. Long ones wrap.
fn diff_view(d: &[(char, Option<u64>, String)], max: usize, file: &str, u: &Ui, l: &Look, cx: &App) -> Div {
    let shown = &d[..d.len().min(max)];
    let code = shown.iter().map(|x| x.2.replace('\t', "    ")).collect::<Vec<_>>();
    let all = code.join("\n");
    let hl = if all.len() < 40_000 { markdown::code_lines(&all, icons::language_id(&name_of(Path::new(file)).to_lowercase()), cx).1 } else { vec![] };
    let (mut at, mut k) = (0, 0);
    let wide = shown.iter().filter_map(|x| x.1).max().map_or(0., |n| n.to_string().len() as f32 * 6.7 + 1.);
    div().py(px(5.)).font_family(MONO).text_size(px(11.)).line_height(px(16.5)).children(shown.iter().zip(code).map(|((kind, n, _), t)| {
        let (from, to) = (at, at + t.len());
        at = to + 1;
        while k < hl.len() && hl[k].0.end <= from { k += 1; }
        let marks: Vec<_> = hl[k..].iter().take_while(|h| h.0.start < to).map(|(r, s)| (r.start.max(from) - from..r.end.min(to) - from, *s)).filter(|(r, _)| r.start < r.end && t.is_char_boundary(r.start) && t.is_char_boundary(r.end)).collect();
        let (bg, c, sign) = match kind { '+' => (u.added.opacity(0.11), u.added, "+"), '-' => (u.deleted.opacity(0.13), u.deleted, "−"), '…' => (l.tint, l.mute, "…"), _ => (transparent_black(), l.mute, " ") };
        div().flex().bg(bg).px(px(10.)).when(wide > 0., |d| d.child(div().flex_none().w(px(wide)).whitespace_nowrap().text_right().text_color(l.mute).child(n.map_or(String::new(), |n| n.to_string()))))
            .child(div().flex_none().w(px(20.)).text_center().text_color(c).child(sign)).child(div().flex_1().min_w_0().text_color(u.fg).child(if t.is_empty() { StyledText::new(" ") } else { StyledText::new(t).with_highlights(marks) }))
    }))
}

impl Render for Claude {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement { crate::drawn("claude");
        let u = ui(cx);
        let l = look(&u, self.tab);
        // A question takes the keyboard if this conversation had it and nothing is half written, and gives it back.
        if std::mem::take(&mut self.grab) && self.has_focus(window, cx) && (self.input.read(cx).text().is_empty() || self.ask_focus.is_focused(window)) {
            let me = cx.weak_entity();
            window.defer(cx, move |window, cx| { let _ = me.update(cx, |c, cx| c.focus(window, cx)); });
        }
        let empty = self.msgs.is_empty();
        let head = |id: &'static str, ic: &'static str, t: &'static str| div().id(id).flex_none().p(px(4.)).rounded(px(5.)).cursor_pointer().hover(|s| s.bg(l.tint)).child(icon(ic, 15., l.mute)).tooltip(tip(t));
        let middle = if empty { self.empty_view(&u, &l, cx).into_any_element() }
            else { div().flex_1().min_h_0().child(list(self.list.clone(), cx.processor(|c: &mut Self, i, w, cx| c.row(i, w, cx))).size_full()).into_any_element() };
        let mode = MODES[self.mode];
        // The lines that are selected, or else the file that is open.
        let chip = self.context.file.as_ref().map(|f| match self.context.lines { Some((a, z)) if a != z => format!("{} lines", z.abs_diff(a) + 1), Some(_) => "1 line".into(), None => name_of(f) });
        let has = !self.input.read(cx).text().trim().is_empty() || !self.images.is_empty();
        let lit = self.input.read(cx).focus.is_focused(window);
        let busy = self.busy;
        if !self.looked && self.installed == Some(true) { let me = cx.weak_entity(); window.defer(cx, move |_, cx| { let _ = me.update(cx, |c, cx| { c.look_once(cx); if c.history.is_none() { c.load_history(cx); } }); }); }
        let ((used, max), cache) = (self.room(), self.figures.cache);
        let full = percent(used, max);
        let model = Some(self.model_name()).filter(|m| !m.is_empty()).unwrap_or_else(|| "Model".into());
        let (chat, dictates) = (self.talk.as_ref().is_some_and(|t| t.chat), self.talk.as_ref().is_some_and(|t| !t.chat));
        let pop = self.pop;
        let small = |id: &'static str, on: bool| div().id(id).flex().flex_none().items_center().justify_center().gap(px(4.)).h(px(26.)).min_w(px(26.)).px(px(5.)).rounded(px(6.)).cursor_pointer().when(on, |d| d.bg(l.edge)).hover(|s| s.bg(l.tint));
        let pops = pop.is_some();
        let on_pop = self.pop_view(&u, cx);
        let (top, over) = if matches!(pop, Some(Pop::Sessions | Pop::Name)) { (on_pop, None) } else { (None, on_pop) };
        div().relative().size_full().flex().flex_col().bg(if self.tab { u.bg } else { u.side_bg }).text_color(u.side_fg).text_size(px(13.)).line_height(px(19.5)).font_family(".SystemUIFont")
            .when(pops, |d| d.capture_action(cx.listener(|c, _: &editor::Up, _, cx| { cx.stop_propagation(); c.pop_step(-1, cx) })).capture_action(cx.listener(|c, _: &editor::Down, _, cx| { cx.stop_propagation(); c.pop_step(1, cx) }))
                .capture_action(cx.listener(|c, _: &editor::Newline, window, cx| { cx.stop_propagation(); c.pop_pick(window, cx) })).capture_action(cx.listener(|c, _: &editor::Tab, window, cx| { cx.stop_propagation(); c.pop_pick(window, cx) }))
                .capture_action(cx.listener(|c, _: &editor::Escape, window, cx| { cx.stop_propagation(); if c.pop == Some(Pop::Name) { return c.name_done(window, cx); } c.pop = None; c.focus(window, cx) })))
            .capture_action(cx.listener(|c, _: &editor::Outdent, _, cx| { cx.stop_propagation(); c.cycle_mode(cx) }))
            .capture_action(cx.listener(|c, _: &editor::Paste, window, cx| if c.input.read(cx).focus.is_focused(window) && c.paste(cx) { cx.stop_propagation() }))
            .on_drop(cx.listener(|c, p: &ExternalPaths, _, cx| c.attach(p.paths().to_vec(), cx)))
            .child(div().flex().flex_none().items_center().gap(px(2.)).h(px(32.)).pl(px(SIDE)).pr(px(10.))
                .child(div().id("title").flex_1().min_w_0().truncate().when(!empty || !self.title.is_empty(), |d| d.cursor_pointer().font_weight(FontWeight::SEMIBOLD).text_color(l.bright).child(SharedString::from(if self.title.is_empty() { "New session".into() } else { self.title.clone() })).on_click(cx.listener(|c, e: &ClickEvent, window, cx| if e.click_count() > 1 { c.act(Do::Rename, window, cx) }))))
                .child(head("past", "history", "Past sessions").on_click(cx.listener(|c, _, window, cx| c.open_pop(Pop::Sessions, window, cx))))
                .child(head("beside", "split-horizontal", "New session in a tab beside (⇧⌘Esc)").on_click(cx.listener(|_, _, _, cx| cx.emit(Out::Tab(None))))).child(head("new", "add", "New session").on_click(cx.listener(|c, _, w, cx| c.fresh(w, cx)))))
            .child(middle)
            .child(div().flex_none().w_full().max_w(px(WIDE)).mx_auto().children(self.review_strip(&u, cx)).children(self.ask_card(&u, cx)).children(self.turn_card(&u, cx)).child(div().relative().px(px(SIDE)).children(over).children(self.talk_strip(&u, cx)).child(div().rounded(px(12.)).border_1().border_color(if lit { l.mute.opacity(0.45) } else { l.edge }).bg(l.card)
                .when(!self.images.is_empty(), |d| d.child(div().flex().flex_wrap().gap(px(6.)).px(px(11.)).pt(px(10.)).children(self.images.iter().enumerate().map(|(i, p)| div().id(("pic", i)).group("pic").relative().rounded(px(6.)).border_1().border_color(l.edge).overflow_hidden().child(img(p.clone()).h(px(48.)).max_w(px(120.)).object_fit(ObjectFit::ScaleDown)).child(div().id("x").absolute().top(px(2.)).right(px(2.)).rounded_full().bg(u.widget).opacity(0.).group_hover("pic", |s| s.opacity(1.)).child(icon("close", 12., u.text)).on_click(cx.listener(move |c, _, _, cx| { c.images.remove(i); cx.notify(); })))))))
                .child(div().px(px(11.)).pt(px(11.)).pb(px(7.)).child(self.input.clone()))
                .child(div().flex().items_center().gap(px(1.)).px(px(5.)).pb(px(5.)).text_size(px(11.5))
                    .child(small("att", false).child(icon("add", 16., u.side_fg)).tooltip(tip("Add a file or picture")).on_click(cx.listener(|c, _, window, cx| c.act(Do::Attach, window, cx))))
                    .child(small("sl", pop == Some(Pop::Slash) && self.menu).child(pic("slash", 16., u.side_fg)).tooltip(tip("Show command menu (/)")).on_click(cx.listener(|c, _, window, cx| c.open_pop(Pop::Slash, window, cx))))
                    .child(small("model", pop == Some(Pop::Models)).flex_shrink(1.).min_w(px(48.)).overflow_hidden().child(div().min_w_0().truncate().child(SharedString::from(model))).tooltip(tip("Switch model or effort")).on_click(cx.listener(|c, _, window, cx| c.open_pop(Pop::Models, window, cx))))
                    .when_some(chip, |d, c| d.child(div().id("ctx").flex().flex_shrink(3.).min_w(px(28.)).ml(px(2.)).overflow_hidden().items_center().gap(px(4.)).px(px(6.)).h(px(20.)).rounded(px(5.)).bg(l.tint).cursor_pointer().hover(|s| s.bg(l.edge)).when(!self.share, |d| d.opacity(0.5).line_through()).child(div().min_w_0().truncate().child(SharedString::from(c))).child(icon(if self.share { "close" } else { "add" }, 12., l.mute)).tooltip(tip(if self.share { "Claude sees what you have open. Click to stop sharing it" } else { "Tell Claude what you have open" })).on_click(cx.listener(|c, _, _, cx| { c.share = !c.share; cx.notify(); }))))
                    .child(div().flex_1())
                    .child(small("mic", dictates).child(icon(if dictates { "mic-filled" } else { "mic" }, 16., if dictates { clay() } else { u.side_fg })).tooltip(tip(if dictates { "Stop dictating (esc)" } else { "Dictate" })).on_click(cx.listener(|c, _, window, cx| c.act(Do::Talk(false), window, cx))))
                    .child(small("chat", chat).child(icon("voice-mode", 16., if chat { clay() } else { u.side_fg })).tooltip(tip(if chat { "End the voice chat (esc)" } else { "Talk with Claude" })).on_click(cx.listener(|c, _, window, cx| c.act(Do::Talk(true), window, cx))))
                    .child(small("mode", pop == Some(Pop::Modes)).flex_shrink(6.).overflow_hidden().justify_start().child(pic(mode.2, 16., u.side_fg)).child(div().min_w_0().truncate().child(mode.1)).tooltip(tip("What Claude may do (⇧Tab)")).on_click(cx.listener(|c, _, window, cx| c.open_pop(Pop::Modes, window, cx))))
                    .child(div().id("go").flex_none().ml(px(3.)).size(px(26.)).rounded(px(6.)).flex().items_center().justify_center().cursor_pointer().map(|d| if busy && !has { d.bg(deep_clay()).child(div().size(px(10.)).rounded(px(2.)).bg(white())).tooltip(tip("Stop (esc)")).on_click(cx.listener(|c, _, _, cx| c.stop(cx))) }
                        else { d.map(|d| if has { d.bg(deep_clay()).child(icon("arrow-up", 16., white())) } else { d.bg(clay().opacity(0.18)).child(icon("arrow-up", 16., clay().opacity(0.7))) }).tooltip(tip("Send (↩)")).on_click(cx.listener(|c, _, _, cx| c.send(cx))) }))))
                // How full the conversation is, and how long it stays quick to go on with.
                .child(div().flex().items_center().h(px(24.)).px(px(4.)).text_size(px(11.)).text_color(l.mute)
                    .child(div().id("room").flex().items_center().gap(px(6.)).px(px(5.)).h(px(18.)).rounded(px(4.)).cursor_pointer().hover(|s| s.bg(l.tint)).child(Self::bar(full, Some(56.), &u)).child(if max > 0 { format!("{full}% of {}", short(max)) } else if used > 0 { format!("{} tokens", short(used)) } else { "Context".into() }).tooltip(tip("Context and usage")).on_click(cx.listener(|c, _, window, cx| c.open_pop(Pop::Figures, window, cx))))
                    .child(div().flex_1())
                    .children(cache.map(|c| { let left = c.left(); let (gone, soon) = (left.is_zero(), left.as_secs() <= 60); let color = if !gone && soon { u.warn } else { l.mute }; div().id("cache").flex().items_center().gap(px(4.)).px(px(5.)).h(px(18.)).rounded(px(4.)).cursor_pointer().hover(|s| s.bg(l.tint)).text_color(color).child(icon("clockface", 12., color)).child(if gone { "Cache expired".into() } else { format!("Cache {}", left_name(left)) }).tooltip(tip(if gone { "The prompt cache expired. Your next message takes longer and uses more of your plan" } else { "Until the prompt cache expires" })).on_click(cx.listener(|c, _, window, cx| c.open_pop(Pop::Figures, window, cx))) })))))
            .children(top)
    }
}
/// `3h 20m` or `5d 2h`.
fn span(s: u64) -> String { match s { 0..3600 => format!("{}m", s.div_ceil(60)), 3600..86400 => format!("{}h {}m", s / 3600, s % 3600 / 60), _ => format!("{}d {}h", s / 86400, s % 86400 / 3600) } }
