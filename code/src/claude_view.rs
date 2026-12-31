//! How a conversation with Claude looks: a timeline of steps, its questions above the message box, and lists that open over it.
use crate::{claude::*, config, editor, hunks::Lines, icons::icon, markdown, side::text_button, theme::{Ui, ui}, workspace::{name_of, tip}};
use gpui::{prelude::*, *};
use serde_json::Value;
use std::{path::PathBuf, time::Duration};

/// Claude's own warm clay colour, for what is his: sending and thinking.
fn clay() -> Hsla { rgb(0xd97757).into() }
const LEFT: f32 = 18.;
const VERBS: [&str; 12] = ["Orbiting", "Pondering", "Drifting", "Kindling", "Charting", "Weaving", "Circling", "Gathering", "Tinkering", "Glowing", "Tracing", "Musing"];

#[derive(Clone, Copy, PartialEq)]
enum Dot { Plain, Busy, Good, Bad }

impl Claude {
    fn is_step(&self, i: usize) -> bool { matches!(self.msgs.get(i), Some(Msg::Text(..) | Msg::Thought { .. } | Msg::Tool { .. } | Msg::Note(..))) }
    /// One step of Claude's, on the line that joins them.
    fn step(&self, i: usize, dot: Dot, u: &Ui, child: impl IntoElement) -> Div {
        // Questions take no room, so the line runs past them.
        let (up, down) = ((0..i).rev().find(|k| !matches!(self.msgs[*k], Msg::Ask(_))).is_some_and(|k| self.is_step(k)), (i + 1..self.msgs.len()).find(|k| !matches!(self.msgs[*k], Msg::Ask(_))).is_some_and(|k| self.is_step(k)));
        let c = match dot { Dot::Plain => u.dim, Dot::Busy => clay(), Dot::Good => u.added, Dot::Bad => u.error };
        let line = || div().absolute().left(px(LEFT + 3.)).w(px(1.)).bg(u.input_border);
        div().relative().w_full().pl(px(LEFT + 18.)).pr(px(16.)).py(px(7.))
            .when(up, |d| d.child(line().top_0().h(px(11.)))).when(down, |d| d.child(line().top(px(22.)).bottom_0()))
            .child(div().absolute().left(px(LEFT)).top(px(13.5)).size(px(7.)).rounded_full().bg(c).when(dot == Dot::Busy, |d| d.opacity(0.75)))
            .child(child)
    }
    pub fn row(&mut self, i: usize, _: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let u = ui(cx);
        let Some(m) = self.msgs.get(i) else { return div().into_any_element() };
        let body = match m {
            Msg::Ask(a) => return match a.answer { Some(w) if a.tool == "AskUserQuestion" && w == "Answered" => div().px(px(16.)).py(px(5.)).child(div().flex().flex_col().gap(px(2.)).px(px(10.)).py(px(7.)).rounded(px(6.)).border_1().border_color(u.input_border).text_size(px(12.5)).children(a.picks.iter().map(|(q, p)| div().child(div().text_color(u.dim).child(SharedString::from(q.clone()))).child(SharedString::from(p.join(", ")))))).into_any_element(), _ => div().into_any_element() },
            Msg::User(t, pics) => div().w_full().px(px(16.)).pt(px(12.)).pb(px(7.)).flex().child(div().max_w_full().flex().flex_col().gap(px(6.)).px(px(10.)).py(px(6.)).rounded(px(6.)).bg(u.input_bg).border_1().border_color(u.input_border).line_height(px(20.))
                .when(!pics.is_empty(), |d| d.child(div().flex().flex_wrap().gap(px(6.)).children(pics.iter().map(|p| img(p.clone()).max_h(px(110.)).max_w(px(220.)).rounded(px(4.)).object_fit(ObjectFit::ScaleDown)))))
                .when(!t.is_empty(), |d| d.child(SharedString::from(t.clone())))),
            Msg::Text(b, _) => self.step(i, Dot::Plain, &u, markdown::view(i, b, cx).text_color(u.text)),
            Msg::Thought { text, open, took, .. } => {
                let (open, some) = (*open, !text.trim().is_empty());
                let label = match took { None => "Thinking…".to_string(), Some(0) => "Thought for a moment".into(), Some(s) => format!("Thought for {s}s") };
                self.step(i, if took.is_none() && self.busy { Dot::Busy } else { Dot::Plain }, &u, div().text_color(u.dim).child(div().id(("th", i)).flex().items_center().gap(px(4.)).line_height(px(20.)).italic().child(label).when(some, |d| d.cursor_pointer().child(icon(if open { "chevron-down" } else { "chevron-right" }, 12., u.dim)).on_click(cx.listener(move |c, _, _, cx| { if let Some(Msg::Thought { open, .. }) = c.msgs.get_mut(i) { *open = !*open; } c.touch(i); cx.notify(); }))))
                    .when(open && some, |d| d.child(div().pt(px(4.)).text_size(px(12.5)).line_height(px(18.)).child(SharedString::from(text.trim().to_string())))))
            }
            Msg::Note(t, bad) => self.step(i, if *bad { Dot::Bad } else { Dot::Plain }, &u, div().line_height(px(20.)).text_color(if *bad { u.error } else { u.dim }).child(SharedString::from(t.clone()))),
            Msg::Tool { name, input, result, error, open, .. } => self.tool(i, name, input, result.as_deref(), *error, *open, &u, cx),
        };
        let body = div().w_full().max_w(px(860.)).mx_auto().child(body).on_mouse_down(MouseButton::Right, cx.listener(move |c, e: &MouseDownEvent, window, cx| {
            let text = match c.msgs.get(i) { Some(Msg::User(t, _) | Msg::Text(_, t) | Msg::Note(t, _)) => t.clone(), Some(Msg::Thought { text, .. }) => text.clone(), Some(Msg::Tool { result: Some(r), .. }) => r.clone(), _ => return };
            cx.stop_propagation();
            crate::menu::show(e.position, crate::menu::Items::default().copy("Copy Message", text), window, cx);
        }));
        // New messages settle in rather than appear.
        if self.busy && i + 1 == self.msgs.len() && config::Settings::get(cx).motion() { return body.with_animation(("in", i), Animation::new(Duration::from_millis(200)).with_easing(ease_out_quint()), |d, t| d.opacity(0.2 + 0.8 * t)).into_any_element(); }
        body.into_any_element()
    }
    fn tool(&self, i: usize, name: &str, input: &Value, result: Option<&str>, error: bool, open: bool, u: &Ui, cx: &mut Context<Self>) -> Div {
        let (verb, what) = gist(name, input, &self.cwd);
        let path = input["file_path"].as_str().map(PathBuf::from);
        let dot = match result { None if self.busy => Dot::Busy, None => Dot::Plain, _ if error => Dot::Bad, _ => Dot::Good };
        let flip = cx.listener(move |c: &mut Self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>| { if let Some(Msg::Tool { open, .. }) = c.msgs.get_mut(i) { *open = !*open; } c.touch(i); cx.notify(); });
        let head = div().flex().gap(px(6.)).items_baseline().line_height(px(20.)).child(div().flex_none().font_weight(FontWeight::SEMIBOLD).child(SharedString::from(verb)))
            .child(div().id(("what", i)).flex_1().min_w_0().truncate().text_size(px(12.)).when(path.is_some(), |d| d.font_family("Geist Mono").text_size(px(11.5))).text_color(u.dim).child(SharedString::from(what.replace('\n', " ")))
                .when_some(path, |d, p| d.cursor_pointer().hover(|s| s.text_color(u.link)).on_click(cx.listener(move |_, _, _, cx| cx.emit(Out::Open(p.clone(), 0))))));
        let mono = |t: String, c: Hsla| div().font_family("Geist Mono").text_size(px(11.5)).line_height(px(17.)).text_color(c).child(SharedString::from(t));
        let clip = |t: &str, n: usize| -> String { let v: Vec<&str> = t.trim_end().lines().collect(); if open || v.len() <= n { v.join("\n").chars().take(8000).collect() } else { v[..n].join("\n").chars().take(600).collect::<String>() + &format!("\n… {} more lines", v.len() - n) } };
        let said = result.unwrap_or("");
        let boxed = || div().id(("tool", i)).mt(px(6.)).rounded(px(5.)).border_1().border_color(u.input_border).bg(u.code_bg.opacity(0.5)).overflow_hidden();
        // What went in and what came out, side by side with their labels.
        let io = |label: &'static str, t: String, c: Hsla, top: bool| div().flex().px(px(8.)).py(px(6.)).when(top, |d| d.border_t_1().border_color(u.input_border)).child(div().w(px(32.)).flex_none().font_family("Geist Mono").text_size(px(10.5)).line_height(px(17.)).text_color(u.dim.opacity(0.75)).child(label)).child(mono(t, c).flex_1().min_w_0().overflow_hidden());
        let body: Option<AnyElement> = match name {
            "Edit" | "MultiEdit" | "Write" if !error => {
                let d = edit_lines(name, input);
                let (add, del) = (d.iter().filter(|l| l.0 == '+').count(), d.iter().filter(|l| l.0 == '-').count());
                let s = |n: usize| if n == 1 { "" } else { "s" };
                let sum = match (add, del) { (a, 0) => format!("Added {a} line{}", s(a)), (0, d) => format!("Removed {d} line{}", s(d)), (a, d) => format!("Added {a} line{}, removed {d} line{}", s(a), s(d)) };
                Some(div().child(div().text_size(px(12.)).text_color(u.dim).child(sum)).child(boxed().cursor_pointer().child(diff_view(&d, if open { 600 } else { 14 }, u)).on_click(flip)).into_any_element())
            }
            "TodoWrite" => Some(div().pt(px(4.)).flex().flex_col().gap(px(3.)).text_size(px(12.5)).children(input["todos"].as_array().into_iter().flatten().map(|t| {
                let st = t["status"].as_str().unwrap_or("");
                div().flex().gap(px(7.)).line_height(px(18.)).child(div().pt(px(2.)).child(match st { "completed" => icon("check", 13., u.added), "in_progress" => icon("circle-filled", 13., clay()), _ => icon("circle-large", 13., u.dim) }))
                    .child(div().flex_1().min_w_0().when(st == "completed", |d| d.line_through().text_color(u.dim)).when(st == "in_progress", |d| d.font_weight(FontWeight::MEDIUM)).child(SharedString::from(t["content"].as_str().unwrap_or("").to_string())))
            })).into_any_element()),
            "Read" | "Grep" | "Glob" | "ExitPlanMode" | "AskUserQuestion" if !error => {
                if name == "ExitPlanMode" { Some(div().mt(px(6.)).px(px(12.)).py(px(9.)).rounded(px(6.)).border_1().border_color(u.input_border).child(markdown::view(i + 500_000, &markdown::parse(input["plan"].as_str().unwrap_or("")), cx)).into_any_element()) }
                else if name == "Read" || name == "AskUserQuestion" || result.is_none() { None }
                else { let n = said.lines().count(); Some(div().id(("tool", i)).cursor_pointer().text_size(px(12.)).text_color(u.dim).child(if n == 1 { "1 line of output".to_string() } else { format!("{n} lines of output") }).when(open, |d| d.child(mono(clip(said, 400), u.dim).pt(px(4.)))).on_click(flip).into_any_element()) }
            }
            _ => {
                let given = if name == "Bash" { input["command"].as_str().unwrap_or("").to_string() } else if error && input["file_path"].is_string() { String::new() } else { input.as_object().filter(|o| !o.is_empty()).map(|_| serde_json::to_string_pretty(input).unwrap_or_default()).unwrap_or_default() };
                Some(boxed().cursor_pointer().when(!given.is_empty(), |d| d.child(io("IN", clip(&given, 4), u.text, false))).when(!said.trim().is_empty(), |d| d.child(io("OUT", clip(said, if error { 12 } else { 4 }), if error { u.error } else { u.dim }, !given.is_empty()))).on_click(flip).into_any_element())
            }
        };
        self.step(i, dot, u, div().child(head).children(body))
    }

    /// Claude's question, docked above the message box until it is answered.
    fn ask_card(&self, u: &Ui, cx: &mut Context<Self>) -> Option<AnyElement> {
        let Some(Msg::Ask(a)) = self.asking().map(|i| &self.msgs[i]) else { return None };
        let what = gist(&a.tool, &a.input, &self.cwd).1;
        let mono = |t: String| div().id("cmd").max_h(px(200.)).overflow_y_scroll().px(px(9.)).py(px(6.)).rounded(px(5.)).bg(u.code_bg).font_family("Geist Mono").text_size(px(12.)).line_height(px(18.)).child(SharedString::from(t));
        let card = div().track_focus(&self.ask_focus).on_key_down(cx.listener(|c, e: &KeyDownEvent, window, cx| if c.ask_focus.is_focused(window) { c.ask_key(&e.keystroke, window, cx) })).mx(px(12.)).mb(px(6.)).p(px(10.)).rounded(px(9.)).bg(u.input_bg).border_1().border_color(u.input_border).focus(|s| s.border_color(clay().opacity(0.65))).flex().flex_col().gap(px(8.)).max_w(px(836.));
        let field = |hint: &'static str| div().px(px(9.)).py(px(5.)).rounded(px(5.)).border_1().border_color(u.input_border).child(self.instead.clone()).id(hint);
        if a.tool == "AskUserQuestion" {
            let qs = a.input["questions"].as_array().cloned().unwrap_or_default();
            let ready = self.ready();
            return Some(card.child(div().id("qs").max_h(px(420.)).overflow_y_scroll().flex().flex_col().gap(px(12.)).children(qs.iter().enumerate().map(|(qi, q)| {
                let title = q["question"].as_str().unwrap_or("").to_string();
                let many = q["multiSelect"] == true;
                let picked = a.picks.get(&title).cloned().unwrap_or_default();
                let opts: Vec<Value> = q["options"].as_array().cloned().unwrap_or_default();
                let other: Vec<String> = picked.iter().filter(|p| !opts.iter().any(|o| o["label"] == ***p)).cloned().collect();
                div().flex().flex_col().gap(px(4.)).children(q["header"].as_str().map(|h| div().text_size(px(11.5)).text_color(u.dim).child(SharedString::from(h.to_string())))).child(div().font_weight(FontWeight::SEMIBOLD).child(SharedString::from(title.clone())))
                    .children(opts.into_iter().enumerate().map(|(oi, o)| {
                        let label = o["label"].as_str().unwrap_or("").to_string();
                        let on = picked.contains(&label);
                        let (t, l) = (title.clone(), label.clone());
                        div().id(("opt", qi * 100 + oi)).flex().gap(px(8.)).px(px(8.)).py(px(5.)).rounded(px(5.)).cursor_pointer().when(on, |d| d.bg(u.active)).hover(|s| s.bg(u.hover))
                            .child(div().pt(px(2.)).child(icon(match (many, on) { (true, true) => "pass-filled", (false, true) => "circle-filled", _ => "circle-large" }, 14., if on { clay() } else { u.dim })))
                            .child(div().flex_1().min_w_0().child(SharedString::from(label)).children(o["description"].as_str().map(|d| div().text_size(px(12.)).line_height(px(17.)).text_color(u.dim).child(SharedString::from(d.to_string())))))
                            .on_click(cx.listener(move |c, _, _, cx| { let i = c.asking(); if let Some(Msg::Ask(a)) = i.and_then(|i| c.msgs.get_mut(i)) { let p = a.picks.entry(t.clone()).or_default(); if let Some(x) = p.iter().position(|x| *x == l) { p.remove(x); } else { if !many { p.clear(); } p.push(l.clone()); } } cx.notify(); }))
                    })).children(other.into_iter().map(|o| div().px(px(8.)).text_color(clay()).child(SharedString::from(format!("Your answer: {o}")))))
            }))).child(field("Something else"))
                .child(div().flex().gap(px(7.)).child(text_button("ask-send", "Send answers", true, u).when(!ready, |d| d.opacity(0.45)).on_click(cx.listener(move |c, _, _, cx| if ready { c.reply(Reply::Yes, cx) }))).child(text_button("ask-skip", "Skip", false, u).on_click(cx.listener(|c, _, _, cx| c.reply(Reply::No, cx))))).into_any_element());
        }
        let new = a.tool == "Write" && a.pairs.first().is_some_and(|p| p.0.is_empty());
        let title = match a.tool.as_str() {
            "Edit" | "MultiEdit" => format!("Make this edit to {}?", name_of(std::path::Path::new(&what))), "Write" if new => format!("Create {what}?"), "Write" => format!("Replace what's in {what}?"),
            "Bash" => "Allow this command?".into(), "WebFetch" => "Allow reading this page?".into(), "WebSearch" => "Allow this web search?".into(), "ExitPlanMode" => "Go ahead with this plan?".into(), "Read" => format!("Allow reading {what}?"), t => format!("Allow {}?", gist(t, &a.input, &self.cwd).0),
        };
        let given = match a.tool.as_str() { "Bash" => a.input["command"].as_str().map(String::from), "Edit" | "MultiEdit" | "Write" | "ExitPlanMode" | "Read" => None, "WebFetch" => a.input["url"].as_str().map(String::from), _ => serde_json::to_string_pretty(&a.input).ok() };
        let many = a.parts.len() > 1;
        let edits = !a.parts.is_empty();
        let waiting = self.msgs.iter().filter(|m| matches!(m, Msg::Ask(a) if a.answer.is_none())).count();
        Some(card
            .child(div().flex().items_center().gap(px(8.)).child(div().flex_1().min_w_0().font_weight(FontWeight::SEMIBOLD).child(SharedString::from(title))).when(waiting > 1, |d| d.child(div().text_size(px(12.)).text_color(u.dim).child(format!("1 of {waiting}")))).when(edits, |d| d.child(div().id("whole").flex_none().p(px(4.)).rounded(px(5.)).hover(|s| s.bg(u.hover)).child(icon("diff-sidebyside", 14., u.dim)).tooltip(tip("Compare the whole file")).on_click(cx.listener(|c, _, _, cx| c.look_at_ask(cx))))))
            // The whole command: what is allowed must be what is seen.
            .children(given.map(mono))
            .children(a.input["description"].as_str().filter(|_| a.tool == "Bash").map(|d| div().text_size(px(12.)).text_color(u.dim).child(SharedString::from(d.to_string()))))
            .when(edits, |d| d.child(div().id("parts").max_h(px(320.)).overflow_y_scroll().flex().flex_col().gap(px(7.)).children(a.parts.iter().enumerate().map(|(k, p)| {
                let on = a.keep[k];
                div().rounded(px(5.)).border_1().border_color(u.input_border).overflow_hidden()
                    .when(many, |d| d.child(div().flex().items_center().gap(px(6.)).px(px(8.)).h(px(26.)).text_size(px(12.)).text_color(u.dim).child(div().flex_1().child(if on { format!("Change {} of {}", k + 1, a.parts.len()) } else { format!("Change {} of {}, left out", k + 1, a.parts.len()) }))
                        .child(div().id(("part", k)).flex().items_center().gap(px(4.)).px(px(7.)).h(px(20.)).rounded(px(4.)).cursor_pointer().hover(|s| s.bg(u.hover)).child(icon(if on { "close" } else { "check" }, 12., if on { u.deleted } else { u.added })).child(if on { "Leave out" } else { "Put back" })
                            .on_click(cx.listener(move |c, _, _, cx| { let i = c.asking(); if let Some(Msg::Ask(a)) = i.and_then(|i| c.msgs.get_mut(i)) { a.keep[k] = !a.keep[k]; } c.choice = 0; cx.notify(); })))))
                    .child(diff_view(p, 400, u).when(!on, |d| d.opacity(0.35)))
            }))))
            .child(div().flex().flex_col().gap(px(5.)).children(Self::replies(a).into_iter().enumerate().map(|(n, (r, label))| {
                let on = n == self.choice;
                let none = edits && !a.keep.iter().any(|k| *k) && r == Reply::Yes;
                div().id(("reply", n)).flex().items_center().gap(px(9.)).px(px(9.)).min_h(px(28.)).py(px(4.)).rounded(px(5.)).cursor_pointer().when(none, |d| d.opacity(0.45)).map(|d| if on { d.bg(u.button).text_color(u.button_fg).font_weight(FontWeight::SEMIBOLD) } else { d.border_1().border_color(u.input_border).hover(|s| s.bg(u.hover)) })
                    .child(div().flex_none().text_size(px(12.)).opacity(0.7).child(format!("{}", n + 1))).child(div().flex_1().min_w_0().child(SharedString::from(label)))
                    .on_click(cx.listener(move |c, _, _, cx| if !none { c.reply(r, cx) }))
            })).child(field("instead")))
            .child(div().text_size(px(11.5)).text_color(u.dim).child("Esc to say no")).into_any_element())
    }

    /// What Claude changed in this conversation: a line that opens into the list of files.
    fn review_strip(&self, u: &Ui, cx: &mut Context<Self>) -> Option<AnyElement> {
        let v = self.review();
        if v.is_empty() { return None; }
        let (a, d) = v.iter().fold((0, 0), |n, t| (n.0 + t.count.0, n.1 + t.count.1));
        let counts = |a: usize, d: usize| div().flex().flex_none().gap(px(5.)).text_size(px(12.)).when(a > 0, |x| x.child(div().text_color(u.added).child(format!("+{a}")))).when(d > 0, |x| x.child(div().text_color(u.deleted).child(format!("−{d}"))));
        let open = self.reviewing;
        let first = v[0].path.clone();
        Some(div().mx(px(12.)).mb(px(6.)).max_w(px(836.)).rounded(px(8.)).border_1().border_color(u.input_border).bg(u.input_bg.opacity(0.6)).overflow_hidden()
            .child(div().flex().items_center().gap(px(7.)).h(px(30.)).pl(px(8.)).pr(px(5.)).text_size(px(12.5)).child(div().id("rv").flex().flex_1().min_w_0().items_center().gap(px(6.)).cursor_pointer().child(icon(if open { "chevron-down" } else { "chevron-right" }, 13., u.dim)).child(if v.len() == 1 { "1 file changed".to_string() } else { format!("{} files changed", v.len()) }).child(counts(a, d)).on_click(cx.listener(|c, _, _, cx| { c.reviewing = !c.reviewing; if c.reviewing { c.recount(cx); } cx.notify(); })))
                .child(div().id("rv-undo").px(px(8.)).h(px(22.)).flex().items_center().rounded(px(5.)).cursor_pointer().text_color(u.dim).hover(|s| s.bg(u.hover)).child("Undo all").on_click(cx.listener(|c, _, _, cx| c.undo(None, cx))))
                .child(div().id("rv-go").px(px(8.)).h(px(22.)).flex().items_center().rounded(px(5.)).cursor_pointer().bg(u.active).text_color(u.active_fg).child("Review").on_click(cx.listener(move |c, _, _, cx| { c.reviewing = true; c.recount(cx); c.look_at_change(&first, cx); cx.notify(); }))))
            .when(open, |x| x.child(div().id("rv-list").max_h(px(190.)).overflow_y_scroll().border_t_1().border_color(u.input_border).py(px(3.)).children(v.iter().enumerate().map(|(i, t)| {
                let (p, q) = (t.path.clone(), t.path.clone());
                let name = name_of(&t.path);
                let dir = t.path.strip_prefix(&self.cwd).unwrap_or(&t.path).parent().map(|p| p.display().to_string()).unwrap_or_default();
                let gone = !t.path.exists();
                div().id(("rf", i)).group("rf").flex().items_center().gap(px(6.)).h(px(25.)).mx(px(4.)).px(px(6.)).rounded(px(5.)).cursor_pointer().text_size(px(12.5)).hover(|s| s.bg(u.hover)).child(crate::icons::file_icon(cx, &name, None)).child(div().flex_none().when(gone, |d| d.line_through()).child(SharedString::from(name))).child(div().flex_1().min_w_0().truncate().text_size(px(11.5)).text_color(u.dim).child(SharedString::from(dir)))
                    .child(match t.was { Was::Unknown => div().text_size(px(11.5)).text_color(u.dim).child("changed"), Was::New if t.count == (0, 0) => div().text_size(px(11.5)).text_color(u.dim).child("new"), _ => counts(t.count.0, t.count.1) })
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
        let (t, ok) = match &self.naming { Some(Naming::Group(_)) => ("New group", "Create"), Some(Naming::Regroup(_)) => ("Rename group", "Rename"), _ => ("Rename conversation", "Rename") };
        let ready = crate::talks::tidy(&self.name.read(cx).text()).is_some();
        div().absolute().left(px(10.)).right(px(10.)).top(px(38.)).occlude().p(px(10.)).flex().flex_col().gap(px(8.)).rounded(px(8.)).bg(u.widget).border_1().border_color(u.widget_border).shadow_lg().text_size(px(12.5))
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
        div().absolute().left(px(10.)).right(px(10.)).bottom(relative(1.)).mb(px(-4.)).occlude().rounded(px(8.)).bg(u.widget).border_1().border_color(u.widget_border).shadow_lg().text_size(px(12.5)).p(px(12.)).flex().flex_col().gap(px(7.)).on_mouse_down_out(cx.listener(|c, _, _, cx| { c.pop = None; cx.notify(); }))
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
    fn pop_view(&self, u: &Ui, cx: &mut Context<Self>) -> Option<AnyElement> {
        let p = self.pop?;
        if p == Pop::Name { return Some(self.name_view(u, cx)); }
        if p == Pop::Figures { return Some(self.figures_view(u, cx)); }
        let mut v = self.entries(cx);
        // The efforts are short words, and go beside each other.
        let efforts = v.split_off(v.iter().position(|e| matches!(e.act, Do::Effort(_))).unwrap_or(v.len()));
        let before = v.len();
        let none = v.is_empty().then(|| match p { Pop::Sessions if self.history.is_none() => "Loading…", Pop::Sessions => "No conversations here", Pop::Files => "No file matches", _ if offers().0.is_empty() => "Asking Claude Code…", _ => "Nothing matches" });
        let card = div().absolute().left(px(10.)).map(|d| if matches!(p, Pop::Modes | Pop::Models) { d.w(px(310.)).max_w(relative(0.94)) } else { d.right(px(10.)) }).occlude().rounded(px(8.)).bg(u.widget).border_1().border_color(u.widget_border).shadow_lg().overflow_hidden().text_size(px(12.5)).on_mouse_down_out(cx.listener(|c, _, _, cx| { c.pop = None; cx.notify(); }))
            .map(|d| if matches!(p, Pop::Sessions | Pop::Name) { d.top(px(38.)) } else { d.bottom(relative(1.)).mb(px(-4.)) })
            .when(p == Pop::Sessions || p == Pop::Slash && self.menu, |d| d.child(div().px(px(10.)).py(px(7.)).border_b_1().border_color(u.widget_border).child(self.find.clone())))
            .child(div().id("pop").max_h(px(330.)).overflow_y_scroll().track_scroll(&self.pop_scroll).p(px(4.)).children(none.map(|t| div().p(px(8.)).text_color(u.dim).child(t))).children(v.into_iter().enumerate().map(|(i, e)| {
                let sel = i == self.at;
                let wide = matches!(p, Pop::Modes | Pop::Models);
                let act = e.act.clone();
                let (head, of) = (e.head.clone(), e.grouped.then(|| e.head.clone()).flatten());
                let own = if let Do::Session(id, t) = &e.act { Some((id.clone(), t.clone())) } else { None };
                div().children(head.map(|h| div().flex().items_center().gap(px(5.)).px(px(8.)).pt(px(6.)).pb(px(2.)).text_size(px(11.)).text_color(u.dim).when(of.is_some(), |d| d.child(icon("folder", 12., u.dim))).child(SharedString::from(h))
                        .when_some(of, |d, g| d.on_mouse_down(MouseButton::Right, cx.listener(move |c, e: &MouseDownEvent, window, cx| { cx.stop_propagation(); c.group_menu(g.clone(), e.position, window, cx); })))))
                    .child(div().id(("pop", i)).group("pe").flex().items_center().gap(px(8.)).px(px(8.)).min_h(px(26.)).py(px(3.)).rounded(px(5.)).cursor_pointer().map(|d| if sel { d.bg(u.active).text_color(u.active_fg) } else { d.hover(|s| s.bg(u.hover)) })
                        .child(if p == Pop::Files && e.icon == "file" { crate::icons::file_icon(cx, &e.label, None).into_any_element() } else { icon(e.icon, 14., u.dim).into_any_element() })
                        .map(|d| if wide { d.child(div().flex_1().min_w_0().child(SharedString::from(e.label)).when(!e.detail.is_empty(), |d| d.child(div().text_size(px(11.5)).line_height(px(16.)).text_color(u.dim).child(SharedString::from(e.detail))))) }
                            else if p == Pop::Sessions { d.child(div().flex_1().min_w_0().truncate().child(SharedString::from(e.label))).child(div().flex_none().text_size(px(11.5)).text_color(u.dim).child(SharedString::from(e.detail))) }
                            else if p == Pop::Slash && !matches!(e.act, Do::Command(_)) { d.child(div().flex_1().min_w_0().truncate().child(SharedString::from(e.label))).child(div().flex_none().max_w(relative(0.5)).truncate().text_size(px(11.5)).text_color(u.dim).child(SharedString::from(e.detail))) }
                            else { d.child(div().flex_none().max_w(relative(0.6)).truncate().child(SharedString::from(e.label))).child(div().flex_1().min_w_0().truncate().text_size(px(11.5)).text_color(u.dim).child(SharedString::from(e.detail))) })
                        .when_some(own.clone(), |d, (id, t)| { let away = self.past(&id).is_some_and(|p| p.away); let (a, b, n) = (id.clone(), id.clone(), t.clone());
                            let small = |k: &'static str, ic: &'static str, tx: &'static str| div().id(k).p(px(2.)).rounded(px(4.)).opacity(0.).group_hover("pe", |s| s.opacity(1.)).hover(|s| s.bg(u.hover)).child(icon(ic, 13., u.dim)).tooltip(tip(tx));
                            d.on_mouse_down(MouseButton::Right, cx.listener({ let id = id.clone(); move |c, e: &MouseDownEvent, window, cx| { cx.stop_propagation(); c.talk_menu(id.clone(), e.position, window, cx); } }))
                                .child(small("rename", "edit", "Rename").on_click(cx.listener(move |c, _, window, cx| { cx.stop_propagation(); c.ask_name(Naming::Talk(a.clone()), &n, window, cx); })))
                                .child(small("away", if away { "discard" } else { "archive" }, if away { "Take out of the archive" } else { "Archive" }).on_click(cx.listener(move |c, _, _, cx| { cx.stop_propagation(); c.mark(vec![b.clone()], |m| m.away = !away, cx); })))
                                .child(div().id("beside").p(px(2.)).rounded(px(4.)).opacity(0.).group_hover("pe", |s| s.opacity(1.)).hover(|s| s.bg(u.hover)).child(icon("open-in-window", 13., u.dim)).tooltip(tip("Open in a tab")).on_click(cx.listener(move |c, _, _, cx| { cx.stop_propagation(); c.pop = None; cx.emit(Out::Tab(Some((id.clone(), t.clone())))); cx.notify(); }))) })
                        .when(e.on, |d| d.child(icon("check", 14., clay())))
                        .on_click(cx.listener(move |c, _, window, cx| c.act(act.clone(), window, cx))))
            }))).when(!efforts.is_empty(), |d| d.child(div().mt(px(4.)).pt(px(5.)).px(px(8.)).pb(px(5.)).border_t_1().border_color(u.widget_border)
                .child(div().text_size(px(11.)).text_color(u.dim).pb(px(4.)).child("Effort"))
                .child(div().flex().flex_wrap().gap(px(3.)).children(efforts.into_iter().enumerate().map(|(i, e)| { let (sel, act) = (before + i == self.at, e.act.clone());
                    div().id(("eff", i)).px(px(7.)).h(px(22.)).flex().items_center().rounded(px(5.)).border_1().cursor_pointer().text_size(px(12.)).border_color(if sel { u.accent } else if e.on { clay() } else { u.widget_border }).map(|d| if e.on { d.bg(clay().opacity(0.18)).text_color(u.text) } else { d.hover(|s| s.bg(u.hover)) })
                        .child(SharedString::from(e.label)).on_click(cx.listener(move |c, _, window, cx| c.act(act.clone(), window, cx))) })))));        Some(card.into_any_element())
    }
}

fn diff_view(d: &Lines, max: usize, u: &Ui) -> Div {
    let more = d.len().saturating_sub(max);
    div().py(px(3.)).font_family("Geist Mono").text_size(px(11.5)).line_height(px(17.)).overflow_hidden().children(d.iter().take(max).map(|(k, t)| {
        let (bg, fg) = match k { '+' => (u.added.opacity(0.14), u.fg), '-' => (u.deleted.opacity(0.16), u.fg), _ => (transparent_black(), u.dim) };
        div().flex().bg(bg).text_color(fg).whitespace_nowrap().child(div().w(px(20.)).flex_none().text_center().text_color(match k { '+' => u.added, '-' => u.deleted, _ => u.dim }).child(match k { '+' => "+", '-' => "−", _ => " " })).child(SharedString::from(t.replace('\t', "    ")))
    })).when(more > 0, |x| x.child(div().px(px(20.)).text_color(u.dim).child(format!("{more} more lines"))))
}

impl Render for Claude {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement { crate::drawn("claude");
        let u = ui(cx);
        // A question takes the keyboard if this conversation had it and nothing is half written, and gives it back.
        if std::mem::take(&mut self.grab) && self.has_focus(window, cx) && self.input.read(cx).text().is_empty() {
            let me = cx.weak_entity();
            window.defer(cx, move |window, cx| { let _ = me.update(cx, |c, cx| c.focus(window, cx)); });
        }
        let head = |id: &'static str, ic: &'static str, t: &'static str| div().id(id).p(px(5.)).rounded(px(5.)).hover(|s| s.bg(u.hover)).child(icon(ic, 15., u.dim)).tooltip(tip(t));
        let empty = self.msgs.is_empty();
        let middle = if empty {
            let missing = self.installed == Some(false);
            div().flex_1().min_h_0().flex().flex_col().items_center().justify_center().gap(px(10.)).px(px(28.)).child(self.comet.clone())
                .child(div().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).child(if missing { "Claude Code isn't installed" } else { "What shall we make?" }))
                .child(div().text_center().text_size(px(12.5)).line_height(px(18.)).text_color(u.dim).child(if missing { "Kalpa Code uses the claude program from Anthropic." } else { "Type / for commands and @ to mention a file. You approve what Claude changes." }))
                .when(missing, |d| d.child(text_button("install", "Install in the terminal", true, &u).mt(px(6.)).on_click(cx.listener(|_, _, _, cx| cx.emit(Out::Install)))))
                .into_any_element()
        } else { div().flex_1().min_h_0().child(list(self.list.clone(), cx.processor(|c: &mut Self, i, w, cx| c.row(i, w, cx))).size_full()).into_any_element() };
        let mode = MODES[self.mode];
        let chip = self.context.file.as_ref().map(|f| { let n = name_of(f); match self.context.lines { Some((a, z)) if a != z => format!("{n}#{a}-{z}"), Some((a, _)) => format!("{n}#{a}"), None => n } });
        let asking = self.asking().is_some();
        let has = !self.input.read(cx).text().trim().is_empty() || !self.images.is_empty();
        let lit = self.input.read(cx).focus.is_focused(window);
        let busy = self.busy;
        let secs = self.since.elapsed().as_secs();
        if !self.looked && self.installed == Some(true) { let me = cx.weak_entity(); window.defer(cx, move |_, cx| { let _ = me.update(cx, |c, cx| c.look_once(cx)); }); }
        let ((used, max), cache) = (self.room(), self.figures.cache);
        let full = percent(used, max);
        let model = Some(self.model_name()).filter(|m| !m.is_empty()).unwrap_or_else(|| "Model".into());
        let model = if self.effort.is_empty() { model } else { format!("{model} · {}", effort_name(&self.effort)) };
        let (chat, dictates) = (self.talk.as_ref().is_some_and(|t| t.chat), self.talk.as_ref().is_some_and(|t| !t.chat));
        // The box's edge tells what Claude may do.
        let edge = match self.mode { 1 => u.text, 2 => u.info, 3 => u.warn, _ => clay() };
        let small = |id: &'static str| div().id(id).flex().flex_none().items_center().gap(px(5.)).px(px(6.)).h(px(24.)).rounded(px(5.)).cursor_pointer().hover(|s| s.bg(u.hover));
        let low = |id: &'static str| small(id).h(px(20.)).px(px(5.));
        let pops = self.pop.is_some();
        let on_pop = self.pop_view(&u, cx);
        let (top, over) = if matches!(self.pop, Some(Pop::Sessions | Pop::Name)) { (on_pop, None) } else { (None, on_pop) };
        div().relative().size_full().flex().flex_col().bg(if self.tab { u.bg } else { u.side_bg }).text_color(u.side_fg).text_size(px(13.)).font_family("Geist")
            .when(pops, |d| d.capture_action(cx.listener(|c, _: &editor::Up, _, cx| { cx.stop_propagation(); c.pop_step(-1, cx) })).capture_action(cx.listener(|c, _: &editor::Down, _, cx| { cx.stop_propagation(); c.pop_step(1, cx) }))
                .capture_action(cx.listener(|c, _: &editor::Newline, window, cx| { cx.stop_propagation(); c.pop_pick(window, cx) })).capture_action(cx.listener(|c, _: &editor::Tab, window, cx| { cx.stop_propagation(); c.pop_pick(window, cx) }))
                .capture_action(cx.listener(|c, _: &editor::Escape, window, cx| { cx.stop_propagation(); if c.pop == Some(Pop::Name) { return c.name_done(window, cx); } c.pop = None; c.focus(window, cx) })))
            .capture_action(cx.listener(|c, _: &editor::Outdent, _, cx| { cx.stop_propagation(); c.cycle_mode(cx) }))
            .capture_action(cx.listener(|c, _: &editor::Paste, window, cx| if c.input.read(cx).focus.is_focused(window) && c.paste(cx) { cx.stop_propagation() }))
            .on_drop(cx.listener(|c, p: &ExternalPaths, _, cx| c.attach(p.paths().to_vec(), cx)))
            .child(div().flex().flex_none().items_center().gap(px(2.)).h(px(36.)).pl(px(8.)).pr(px(6.)).when(!self.tab, |d| d.border_b_1().border_color(u.border))
                .child(div().id("title").flex().min_w_0().items_center().gap(px(4.)).px(px(7.)).h(px(25.)).rounded(px(5.)).cursor_pointer().hover(|s| s.bg(u.hover)).font_weight(FontWeight::MEDIUM).child(div().min_w_0().truncate().child(SharedString::from(if self.title.is_empty() { "Claude Code".into() } else { self.title.clone() }))).child(icon("chevron-down", 13., u.dim)).when(!pops, |d| d.tooltip(tip("Past conversations"))).on_click(cx.listener(|c, _, window, cx| c.open_pop(Pop::Sessions, window, cx))))
                .child(div().flex_1())
                .child(head("beside", "split-horizontal", "New conversation in a tab beside (⇧⌘Esc)").on_click(cx.listener(|_, _, _, cx| cx.emit(Out::Tab(None))))).child(head("new", "add", "New conversation").on_click(cx.listener(|c, _, w, cx| c.fresh(w, cx)))))
            .child(middle)
            .when(busy && !asking, |d| d.child(div().flex_none().w_full().max_w(px(860.)).mx_auto().flex().items_center().gap(px(7.)).px(px(13.)).h(px(28.)).text_color(clay()).when(!empty, |d| d.child(div().size(px(20.)).child(self.tiny.clone()))).child(format!("{}…", VERBS[(self.msgs.len() + secs as usize / 20) % VERBS.len()])).when(secs > 4, |d| d.child(div().text_size(px(12.)).text_color(u.dim).child(format!("{secs}s · esc to stop"))))))
            .child(div().flex_none().w_full().max_w(px(860.)).mx_auto().children(self.review_strip(&u, cx)).children(self.ask_card(&u, cx)).when(!asking, |d| d.child(div().relative().px(px(12.)).pb(px(6.)).children(over).children(self.talk_strip(&u, cx)).child(div().rounded(px(9.)).border_1().border_color(if lit { edge.opacity(0.7) } else { u.input_border }).bg(u.input_bg)
                .when(!self.images.is_empty(), |d| d.child(div().flex().flex_wrap().gap(px(6.)).px(px(10.)).pt(px(9.)).children(self.images.iter().enumerate().map(|(i, p)| div().id(("pic", i)).group("pic").relative().rounded(px(5.)).border_1().border_color(u.input_border).overflow_hidden().child(img(p.clone()).h(px(48.)).max_w(px(120.)).object_fit(ObjectFit::ScaleDown)).child(div().id("x").absolute().top(px(2.)).right(px(2.)).rounded_full().bg(u.widget).opacity(0.).group_hover("pic", |s| s.opacity(1.)).child(icon("close", 12., u.text)).on_click(cx.listener(move |c, _, _, cx| { c.images.remove(i); cx.notify(); })))))))
                .child(div().px(px(11.)).pt(px(9.)).pb(px(6.)).child(self.input.clone()))
                .child(div().flex().items_center().gap(px(2.)).px(px(5.)).py(px(4.)).border_t_1().border_color(u.input_border.opacity(0.6)).text_size(px(12.)).text_color(u.dim)
                    .child(small("att").child(icon("add", 14., u.dim)).tooltip(tip("Attach a file or picture")).on_click(cx.listener(|c, _, window, cx| c.act(Do::Attach, window, cx))))
                    .child(small("sl").child(div().w(px(14.)).text_center().font_weight(FontWeight::SEMIBOLD).child("/")).tooltip(tip("Commands and options")).on_click(cx.listener(|c, _, window, cx| c.open_pop(Pop::Slash, window, cx))))
                    .when_some(chip, |d, c| d.child(div().id("ctx").flex().min_w(px(25.)).overflow_hidden().items_center().gap(px(5.)).px(px(6.)).h(px(24.)).rounded(px(5.)).cursor_pointer().hover(|s| s.bg(u.hover)).when(!self.share, |d| d.opacity(0.5)).child(icon(if self.share { "eye" } else { "eye-closed" }, 13., u.dim)).child(div().truncate().child(SharedString::from(c))).tooltip(tip("Tell Claude what you have open")).on_click(cx.listener(|c, _, _, cx| { c.share = !c.share; cx.notify(); }))))
                    .child(div().flex_1())
                    .child(small("mic").px(px(5.)).when(dictates, |d| d.bg(clay().opacity(0.2))).child(icon(if dictates { "mic-filled" } else { "mic" }, 14., if dictates { clay() } else { u.dim })).tooltip(tip(if dictates { "Stop dictating (esc)" } else { "Dictate" })).on_click(cx.listener(|c, _, window, cx| c.act(Do::Talk(false), window, cx))))
                    .child(small("chat").px(px(5.)).when(chat, |d| d.bg(clay().opacity(0.2))).child(icon("pulse", 14., if chat { clay() } else { u.dim })).tooltip(tip(if chat { "End the voice chat (esc)" } else { "Talk with Claude" })).on_click(cx.listener(|c, _, window, cx| c.act(Do::Talk(true), window, cx))))
                    .child(div().id("go").flex_none().ml(px(3.)).size(px(25.)).rounded(px(6.)).flex().items_center().justify_center().cursor_pointer().map(|d| if busy && !has { d.bg(clay()).child(div().size(px(9.)).rounded(px(1.5)).bg(white())).tooltip(tip("Stop (esc)")).on_click(cx.listener(|c, _, _, cx| c.stop(cx))) }
                        else { d.bg(if has { clay() } else { clay().opacity(0.4) }).child(icon("arrow-up", 14., white())).tooltip(tip("Send (↩)")).on_click(cx.listener(|c, _, _, cx| c.send(cx))) }))))
                // Always there: the model, what Claude may do, how full the conversation is, and how long it stays quick to go on with.
                .child(div().flex().items_center().gap(px(1.)).h(px(24.)).pt(px(4.)).text_size(px(11.5)).text_color(u.dim)
                    .child(low("model").flex_shrink(1.).min_w(px(56.)).overflow_hidden().gap(px(3.)).child(div().min_w_0().truncate().child(SharedString::from(model))).child(icon("chevron-down", 11., u.dim)).tooltip(tip("Switch model or effort")).on_click(cx.listener(|c, _, window, cx| c.open_pop(Pop::Models, window, cx))))
                    .child(low("mode").flex_shrink(2.).min_w(px(25.)).overflow_hidden().child(icon(mode.2, 12., u.dim)).child(div().min_w_0().truncate().child(mode.1)).tooltip(tip("What Claude may do (⇧Tab)")).on_click(cx.listener(|c, _, window, cx| c.open_pop(Pop::Modes, window, cx))))
                    .child(div().flex_1())
                    .child(low("room").child(Self::bar(full, Some(if self.tab { 70. } else { 34. }), &u)).child(if max > 0 { if self.tab { format!("{full}% of {}", short(max)) } else { format!("{full}%") } } else if used > 0 { format!("{} tokens", short(used)) } else { "Context".into() }).tooltip(tip("Context and usage")).on_click(cx.listener(|c, _, window, cx| c.open_pop(Pop::Figures, window, cx))))
                    .children(cache.map(|c| { let left = c.left(); let gone = left.is_zero(); low("cache").gap(px(3.)).when(!gone && left.as_secs() <= 60, |d| d.text_color(u.warn)).child(icon("clockface", 12., if !gone && left.as_secs() <= 60 { u.warn } else { u.dim })).child(if gone { "Expired".into() } else { left_name(left) }).tooltip(tip(if gone { "The prompt cache expired. Your next message takes longer and uses more of your plan" } else { "Until the prompt cache expires" })).on_click(cx.listener(|c, _, window, cx| c.open_pop(Pop::Figures, window, cx))) }))))))
            .children(top)
    }
}
/// `3h 20m` or `5d 2h`.
fn span(s: u64) -> String { match s { 0..3600 => format!("{}m", s.div_ceil(60)), 3600..86400 => format!("{}h {}m", s / 3600, s % 3600 / 60), _ => format!("{}d {}h", s / 86400, s % 86400 / 3600) } }
