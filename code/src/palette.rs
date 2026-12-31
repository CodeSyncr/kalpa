//! The box at the top: files, commands, lines, symbols, themes and other lists.
use crate::{claude, config::Settings, editor::{self, Editor, Event as EdEvent, Mode}, extensions::Installed, git, icons::{file_icon, icon}, lsp, theme::{self, Ui, ui}, workspace::*};
use gpui::{prelude::*, *};
use serde_json::{Value, json};
use std::{path::PathBuf, rc::Rc, time::Duration};

#[derive(Clone)]
pub struct Item { label: String, detail: String, key: String, icon: Pic, act: Act }
impl Item { pub fn new(label: String, detail: String, icon: Pic, act: Act) -> Self { Item { label, detail, key: String::new(), icon, act } } }
#[derive(Clone)]
pub enum Pic { File(String), Icon(&'static str), /// One of several that can be chosen together, by its place among them.
    Tick(usize), None }
pub struct Palette { kind: String, field: Entity<Editor>, items: Vec<Item>, at: usize, scroll: UniformListScrollHandle, files: Option<Rc<Vec<(String, PathBuf)>>>, symbols: Option<Vec<(String, String, (usize, usize))>>, branches: Vec<String>, theme: String, loading: bool, fixed: Vec<Item>, ticks: Vec<bool>, go: Option<Go>, verb: Verb, all: Vec<Named>, /// What the names of the whole project were last asked for, and the question on its way.
    asked: Option<String>, asking: Option<Task<()>>, _sub: Subscription }
/// Something with a name, anywhere in the project.
struct Named { name: String, up: String, path: PathBuf, at: (usize, usize), kind: u64 }

/// What to do with the text that was typed.
type Go = Rc<dyn Fn(String) -> Act>;
/// How the choice reads: what comes before the text, a note, and whether no text at all will do.
type Verb = (&'static str, &'static str, bool);

impl Palette {
    pub fn id(&self) -> EntityId { self.field.entity_id() }
    /// A list made by someone else, to filter and choose from.
    pub fn choose(w: &mut Workspace, hint: &str, items: Vec<Item>, window: &mut Window, cx: &mut Context<Workspace>) {
        Self::open(w, "list ", window, cx);
        if let Some(p) = &mut w.palette { p.fixed = items; let h = hint.to_string(); p.field.update(cx, |f, _| f.placeholder = h.into()); }
        w.fill_palette(cx);
    }
    /// The same, to choose any number. The first line says that it's enough.
    pub fn choose_some(w: &mut Workspace, hint: &str, items: Vec<(String, String, bool)>, done: impl Fn(Vec<usize>) + 'static, window: &mut Window, cx: &mut Context<Workspace>) {
        let done = Rc::new(done);
        let end: Act = Rc::new(move |w, _, _| done(w.ticked.take().unwrap_or_default()));
        let ticks = items.iter().map(|i| i.2).collect();
        let all = std::iter::once(Item::new(String::new(), "Return".into(), Pic::Icon("arrow-right"), end)).chain(items.into_iter().enumerate().map(|(n, i)| Item::new(i.0, i.1, Pic::Tick(n), Rc::new(|_, _, _| {})))).collect();
        Self::choose(w, hint, all, window, cx);
        if let Some(p) = &mut w.palette { p.kind = "ticks".into(); p.ticks = ticks; }
        w.fill_palette(cx);
    }
    /// Asks for a line of text, starting from `text`.
    pub fn ask(w: &mut Workspace, hint: &str, text: &str, verb: Verb, go: Go, window: &mut Window, cx: &mut Context<Workspace>) {
        Self::open(w, "ask ", window, cx);
        if let Some(p) = &mut w.palette { p.go = Some(go); p.verb = verb; let (h, t) = (hint.to_string(), text.to_string()); p.field.update(cx, |f, cx| { f.placeholder = h.into(); f.set_text(&t, cx); let n = f.buf.borrow().len(); f.sels = vec![crate::buffer::Sel::new(0, n)]; }); }
        w.fill_palette(cx);
    }
    /// `kind` is what VS Code types into the box (`>`, `:`, `@`) or a word for a list of its own.
    pub fn open(w: &mut Workspace, kind: &str, window: &mut Window, cx: &mut Context<Workspace>) {
        let listing = kind.ends_with(' ');
        let hint = match kind { "theme " => "Choose a color theme (↑ and ↓ preview it)", "icons " => "Choose file icons", "branch " => "Switch to a branch, or type a new name", "recent " => "Open a recent folder", "lang " => "Choose a language", _ => "Go to a file. Type > for commands, : for a line, @ or # for symbols" };
        let field = cx.new(|cx| { let mut e = Editor::field(Mode::Line, hint, window, cx); if !listing && !kind.is_empty() { e.set_text(kind, cx); } e });
        let sub = cx.subscribe_in(&field, window, |w, _, e, window, cx| match e {
            EdEvent::Changed => { if let Some(p) = &mut w.palette { p.at = 0; } w.fill_palette(cx); }
            EdEvent::Down => w.move_palette(1, cx),
            EdEvent::Up => w.move_palette(-1, cx),
            EdEvent::Submit => w.pick(None, window, cx),
            EdEvent::Cancel => w.leave_palette(window, cx),
            _ => {}
        });
        window.focus(&field.read(cx).focus.clone(), cx);
        let theme = ui(cx).name.clone();
        w.close_menu(window, cx);
        w.palette = Some(Palette { kind: if listing { kind.trim().into() } else { String::new() }, field, items: vec![], at: 0, scroll: UniformListScrollHandle::new(), files: None, symbols: None, branches: vec![], theme, loading: false, fixed: vec![], ticks: vec![], go: None, verb: ("", "", false), all: vec![], asked: None, asking: None, _sub: sub });
        if kind == "branch " && let Some(repo) = w.git.as_ref().map(|g| g.repo.clone()) {
            let work = cx.background_spawn(async move { git::run(&repo, &["branch", "--sort=-committerdate", "--format=%(refname:short)"]).unwrap_or_default() });
            cx.spawn(async move |this, cx| { let s = work.await; let _ = this.update(cx, |w, cx| { if let Some(p) = &mut w.palette { p.branches = s.lines().map(String::from).collect(); } w.fill_palette(cx); }); }).detach();
        }
        w.fill_palette(cx);
        if kind == "theme " && let Some(p) = &mut w.palette { let n = p.theme.clone(); p.at = p.items.iter().position(|i| i.label == n).unwrap_or(0); p.scroll.scroll_to_item(p.at, ScrollStrategy::Center); }
    }
}

impl Workspace {
    fn load_files(&mut self, cx: &mut Context<Self>) {
        let Some(p) = &mut self.palette else { return };
        if p.loading { return; }
        p.loading = true;
        let roots = self.roots.clone();
        let work = cx.background_spawn(async move {
            let many = roots.len() > 1;
            let mut v = vec![];
            for r in &roots {
                for rel in crate::side::files_in(r, false) { let p = r.join(&rel); v.push((if many { format!("{}/{rel}", name_of(r)) } else { rel }, p)); }
            }
            v
        });
        cx.spawn(async move |this, cx| { let v = work.await; let _ = this.update(cx, |w, cx| { if let Some(p) = &mut w.palette { p.files = Some(Rc::new(v)); } w.fill_palette(cx); }); }).detach();
    }
    fn load_symbols(&mut self, cx: &mut Context<Self>) {
        let Some(p) = &mut self.palette else { return };
        if p.loading { return; }
        p.loading = true;
        let ask = self.editor().and_then(|e| { let r = e.read(cx); let s = r.server.clone()?; r.sync(&s); let u = lsp::uri(r.buf.borrow().path.as_ref()?); Some(s.request("textDocument/documentSymbol", json!({"textDocument":{"uri":u}}))) });
        cx.spawn(async move |this, cx| {
            let v = match ask { Some(a) => a.await.unwrap_or_default(), None => Value::Null };
            fn walk(v: &Value, up: &str, out: &mut Vec<(String, String, (usize, usize))>) { for s in v.as_array().into_iter().flatten() { let n = s["name"].as_str().unwrap_or("").to_string(); let r = if s["selectionRange"].is_object() { &s["selectionRange"] } else { &s["location"]["range"] }; out.push((n.clone(), up.into(), (r["start"]["line"].as_u64().unwrap_or(0) as usize, r["start"]["character"].as_u64().unwrap_or(0) as usize))); walk(&s["children"], &n, out); } }
            let mut out = vec![];
            walk(&v, "", &mut out);
            let _ = this.update(cx, |w, cx| { if let Some(p) = &mut w.palette { p.symbols = Some(out); } w.fill_palette(cx); });
        }).detach();
    }
    /// Asks the language tools for names anywhere in the project, once the typing rests.
    fn load_named(&mut self, q: String, cx: &mut Context<Self>) {
        let Some(p) = &mut self.palette else { return };
        p.asked = Some(q.clone());
        if q.is_empty() { p.asking = None; return; }
        p.asking = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(120)).await;
            let Ok(asks) = this.update(cx, |w, cx| {
                for e in w.editors() { e.read(cx).sync_all(); }
                w.running().into_iter().filter(|s| s.can("/workspaceSymbolProvider")).map(|s| s.request("workspace/symbol", json!({"query": q}))).collect::<Vec<_>>()
            }) else { return };
            let mut all = vec![];
            for r in futures::future::join_all(asks).await.into_iter().flatten() { for s in r.as_array().into_iter().flatten() {
                let (at, n) = (&s["location"]["range"]["start"], |v: &Value| v.as_u64().unwrap_or(0) as usize);
                let Some(path) = s["location"]["uri"].as_str().and_then(lsp::from_uri) else { continue };
                all.push(Named { name: s["name"].as_str().unwrap_or("").into(), up: s["containerName"].as_str().unwrap_or("").into(), path, at: (n(&at["line"]), n(&at["character"])), kind: s["kind"].as_u64().unwrap_or(0) });
            } }
            // The same order each time, whatever order they came in. Of names that are alike, types and functions are looked for most.
            all.sort_by_cached_key(|s: &Named| (match s.kind { 5 | 10 | 11 | 23 => 0, 6 | 9 | 12 => 1, _ => 2 }, s.path.clone(), s.at));
            let _ = this.update(cx, |w, cx| { if let Some(p) = &mut w.palette { p.all = all; p.asking = None; } w.fill_palette(cx); });
        }));
    }
    pub fn fill_palette(&mut self, cx: &mut Context<Self>) {
        let Some(p) = &self.palette else { return };
        let (kind, text) = (p.kind.clone(), p.field.read(cx).text());
        let mut v: Vec<(i32, Item)> = vec![];
        let item = |label: String, detail: String, icon: Pic, act: Act| Item { label, detail, key: String::new(), icon, act };
        let mut need = 0;
        match (kind.as_str(), text.chars().next()) {
            ("theme", _) => for (n, t) in theme::list(cx).into_iter().enumerate() { if let Some(s) = editor::fuzzy(&text, &t.label) { let l = t.label.clone(); v.push((s * 1000 - n as i32, item(t.label, if t.dark { "dark" } else { "light" }.into(), Pic::Icon("color-mode"), Rc::new(move |_, _, cx| Settings::set(cx, "workbench.colorTheme", json!(l)))))); } },
            ("icons", _) => { let set = cx.global::<Installed>().0.clone(); for e in set { for t in e.contrib("iconThemes") { let id = t["id"].as_str().unwrap_or("").to_string(); let l = e.nls(t["label"].as_str().unwrap_or(&id)); if let Some(s) = editor::fuzzy(&text, &l) { v.push((s, item(l, e.name(), Pic::Icon("file"), Rc::new(move |w, _, cx| { Settings::set(cx, "workbench.iconTheme", json!(id)); w.reload_settings(cx); })))); } } } }
            ("recent", _) => for (n, r) in Self::recent().into_iter().enumerate() { let l = r.iter().map(|p| name_of(p)).collect::<Vec<_>>().join(" + "); if let Some(s) = editor::fuzzy(&text, &l) { let d = self.relative(&r[0]); v.push((s * 1000 - n as i32, item(l, d, Pic::Icon("folder"), Rc::new(move |w, window, cx| w.go_folder(r.clone(), window, cx))))); } },
            ("lang", _) => for l in theme::lang(cx).languages() { let n = lang_name(&l); if let Some(s) = editor::fuzzy(&text, &n).max(editor::fuzzy(&text, &l)) { v.push((s, item(n, l.clone(), Pic::Icon("symbol-misc"), Rc::new(move |w, _, cx| if let Some(e) = w.editor() { let r = theme::rules(cx, &l); e.update(cx, |e, cx| { let mut b = e.buf.borrow_mut(); b.lang = l.clone(); b.syntax = None; drop(b); e.rules = r; cx.notify(); }); })))); } },
            ("list", _) => for (n, i) in p.fixed.iter().enumerate() { if let Some(s) = editor::fuzzy(&text, &format!("{} {}", i.label, i.detail)) { v.push((if text.is_empty() { 0 } else { s * 1000 } - n as i32, i.clone())); } },
            ("ticks", _) => { let k = p.ticks.iter().filter(|t| **t).count(); for (n, i) in p.fixed.iter().enumerate() { if n == 0 { v.push((i32::MAX, Item { label: match k { 0 => "Choose nothing".into(), k => format!("Use the {k} chosen") }, ..i.clone() })); } else if let Some(s) = editor::fuzzy(&text, &format!("{} {}", i.label, i.detail)) { v.push((if text.is_empty() { 0 } else { s * 1000 } - n as i32, i.clone())); } } }
            ("ask", _) => { let t = text.trim(); if let Some(go) = p.go.as_ref().filter(|_| !t.is_empty() || p.verb.2) { v.push((0, item(format!("{} {t}", p.verb.0).trim().into(), p.verb.1.into(), Pic::Icon("arrow-right"), go(t.into())))); } }
            ("branch", _) => {
                let now = self.git.as_ref().map(|g| g.branch.clone()).unwrap_or_default();
                for (n, b) in p.branches.iter().enumerate() { if let Some(s) = editor::fuzzy(&text, b) { let c = b.clone(); v.push((s * 1000 - n as i32, item(b.clone(), if *b == now { "current".into() } else { String::new() }, Pic::Icon("git-branch"), Rc::new(move |w, window, cx| w.git_do(vec!["switch".into(), c.clone()], None, window, cx))))); } }
                let t = text.trim().replace(' ', "-");
                if !t.is_empty() && !t.starts_with('-') && !p.branches.contains(&t) { v.push((i32::MIN + 1, item(format!("Create branch {t}"), format!("from {now}"), Pic::Icon("add"), Rc::new(move |w, window, cx| w.git_do(vec!["switch".into(), "-c".into(), t.clone()], None, window, cx))))); }
            }
            (_, Some('>')) => {
                for (n, (t, a)) in crate::keys::commands().into_iter().filter(|c| c.listed && !self.palette_hides(c.id, cx)).map(|c| (c.title, c.act)).enumerate() { if let Some(s) = editor::fuzzy(text[1..].trim(), t) { let key = crate::keys::shown(&*a, cx); v.push((s * 1000 - n as i32, Item { key, ..item(t.into(), String::new(), Pic::None, Rc::new(move |_, window, cx| window.dispatch_action(a.boxed_clone(), cx))) })); } }
                for (n, (t, a)) in self.kit_commands(cx).into_iter().enumerate() { if let Some(s) = editor::fuzzy(text[1..].trim(), &t) { v.push((s * 1000 - 900 - n as i32, item(t, String::new(), Pic::None, a))); } }
            }
            (_, Some(':')) => { let mut n = text[1..].split([':', ',']).map(|s| s.trim().parse::<usize>().unwrap_or(0)); let (l, c) = (n.next().unwrap_or(0), n.next().unwrap_or(1)); if let Some(e) = self.editor() { let max = e.read(cx).buf.borrow().lines(); if l > 0 { v.push((0, item(format!("Go to line {}", l.min(max)), String::new(), Pic::Icon("arrow-right"), Rc::new(move |w, _, cx| if let Some(e) = w.editor() { e.update(cx, |e, cx| e.go_to(l - 1, c.max(1) - 1, cx)) })))); } else { v.push((0, item(format!("Type a line number from 1 to {max}"), String::new(), Pic::None, Rc::new(|_, _, _| {})))); } } }
            (_, Some('@')) => match &p.symbols { None => need = 2, Some(list) => { if list.is_empty() { v.push((0, item("No symbols: this file has no language server running".into(), String::new(), Pic::None, Rc::new(|_, _, _| {})))); } for (n, (s, up, at)) in list.iter().enumerate() { if let Some(k) = editor::fuzzy(&text[1..], s) { let (at, name) = (*at, s.clone()); v.push((if text.len() == 1 { -(n as i32) } else { k * 1000 - n as i32 }, item(s.clone(), up.clone(), Pic::Icon("symbol-method"), Rc::new(move |w, _, cx| if let Some(e) = w.editor() { e.update(cx, |e, cx| e.go_to_name(at, &name, cx)) })))); } } } },
            (_, Some('#')) => {
                let q = text[1..].trim();
                if p.asked.as_deref() != Some(q) { need = 3; }
                for (n, s) in p.all.iter().enumerate() { if let Some(k) = editor::fuzzy(q, &s.name).filter(|_| !q.is_empty()) {
                    let (path, at, name) = (s.path.clone(), s.at, s.name.clone());
                    let pic = match s.kind { 5 | 10 | 23 | 26 => "symbol-class", 11 => "symbol-interface", 7 | 8 | 22 => "symbol-field", 13 | 14 => "symbol-variable", 2..=4 => "symbol-namespace", _ => "symbol-method" };
                    let place = format!("{}:{}", self.relative(&s.path), s.at.0 + 1);
                    v.push((k * 1000 - n as i32, item(s.name.clone(), if s.up.is_empty() { place } else { format!("{}  {place}", s.up) }, Pic::Icon(pic), Rc::new(move |w, window, cx| if let Some(e) = w.open(&path, None, false, window, cx) { e.update(cx, |e, cx| e.go_to_name(at, &name, cx)) }))));
                } }
                if v.is_empty() {
                    let all: Vec<_> = self.running().into_iter().filter(|s| s.can("/workspaceSymbolProvider")).collect();
                    let t = if all.is_empty() { "Open a file of the project first, so that its language tools start" } else if q.is_empty() { "Type the name of a function, a type or anything else in the project" } else if need == 3 || p.asking.is_some() { "Looking…" } else if all.iter().any(|s| s.loading()) { "Nothing found yet. The project is still loading" } else { "Nothing in the project has this name" };
                    v.push((0, item(t.into(), String::new(), Pic::None, Rc::new(|_, _, _| {}))));
                }
                if need == 3 { let q = q.to_string(); self.load_named(q, cx); }
            }
            _ => {
                let open: Vec<PathBuf> = self.editors().iter().rev().filter_map(|e| e.read(cx).buf.borrow().path.clone()).collect();
                // `file:12` opens at a line.
                let (q, line) = match text.rsplit_once(':') { Some((a, b)) if b.is_empty() || b.parse::<usize>().is_ok() => (a, b.parse::<usize>().ok()), _ => (text.as_str(), None) };
                let go = |p: PathBuf| -> Act { Rc::new(move |w, window, cx| { w.open(&p, line.map(|l| (l.max(1) - 1, 0)), false, window, cx); }) };
                let mut best: Vec<(i32, &String, &PathBuf)> = vec![];
                match &p.files { None => need = 1, Some(f) => for (rel, path) in f.iter() {
                    let name = rel.rsplit('/').next().unwrap_or(rel);
                    let s = if q.is_empty() { Some(0) } else { match editor::fuzzy(q, name) { Some(s) => Some(s + 40), None => editor::fuzzy(q, rel) } };
                    if let Some(s) = s { best.push((s + if open.contains(path) { 30 } else { 0 }, rel, path)); }
                } }
                let by = |a: &(i32, &String, &PathBuf), b: &(i32, &String, &PathBuf)| b.0.cmp(&a.0).then(a.1.len().cmp(&b.1.len())).then(a.1.cmp(b.1));
                // Only the first ones have to be in order.
                if best.len() > 200 { best.select_nth_unstable_by(200, by); best.truncate(200); }
                best.sort_by(by);
                for (n, (_, rel, path)) in best.into_iter().enumerate() { let name = name_of(path); let d = rel.strip_suffix(&name).unwrap_or("").trim_end_matches('/').to_string(); v.push((-(n as i32), item(name.clone(), d, Pic::File(name), go(path.clone())))); }
            }
        }
        v.sort_by(|a, b| b.0.cmp(&a.0));
        if let Some(p) = &mut self.palette { p.items = v.into_iter().take(400).map(|x| x.1).collect(); p.at = p.at.min(p.items.len().saturating_sub(1)); p.scroll.scroll_to_item(p.at, ScrollStrategy::Nearest); }
        if need == 1 { self.load_files(cx); } else if need == 2 { self.load_symbols(cx); }
        cx.notify();
    }
    fn move_palette(&mut self, d: isize, cx: &mut Context<Self>) {
        let Some(p) = &mut self.palette else { return };
        let n = p.items.len();
        if n == 0 { return; }
        p.at = (p.at + n).wrapping_add_signed(d) % n;
        p.scroll.scroll_to_item(p.at, ScrollStrategy::Nearest);
        if p.kind == "theme" { let l = p.items[p.at].label.clone(); theme::apply(cx, &l); self.recolor(cx); }
        cx.notify();
    }
    fn pick(&mut self, i: Option<usize>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = &self.palette else { return };
        let Some(it) = p.items.get(i.unwrap_or(p.at)).cloned() else { return };
        if let Pic::Tick(n) = it.icon { if let Some(p) = &mut self.palette { p.ticks[n] ^= true; p.at = i.unwrap_or(p.at); window.focus(&p.field.read(cx).focus.clone(), cx); } return self.fill_palette(cx); }
        if p.kind == "ticks" { self.ticked = Some((0..p.ticks.len()).filter(|n| p.ticks[*n]).collect()); }
        let theme = p.kind == "theme";
        self.focus_back(window, cx);
        (it.act)(self, window, cx);
        if theme { self.reload_settings(cx); }
        cx.notify();
    }
    pub fn leave_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(p) = &self.palette && p.kind == "theme" { let t = p.theme.clone(); theme::apply(cx, &t); self.recolor(cx); }
        self.focus_back(window, cx);
    }
    pub fn palette_view(&self, u: &Rc<Ui>, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let p = self.palette.as_ref()?;
        let n = p.items.len();
        let q = p.field.read(cx).text();
        let q: Vec<char> = q.trim_start_matches(['>', '@', ':', '#']).to_lowercase().chars().filter(|c| !c.is_whitespace()).collect();
        let list = uniform_list("palette", n, cx.processor(move |w: &mut Self, r: std::ops::Range<usize>, _, cx| {
            let u = ui(cx);
            let Some(p) = &w.palette else { return vec![] };
            r.filter_map(|i| {
                let it = p.items.get(i)?;
                let on = i == p.at;
                // The letters that were typed, in the accent colour.
                let (mut k, mut marks) = (0, vec![]);
                for (b, c) in it.label.char_indices() { if k < q.len() && c.to_lowercase().next() == Some(q[k]) { marks.push((b..b + c.len_utf8(), HighlightStyle { color: Some(u.accent), font_weight: Some(FontWeight::SEMIBOLD), ..Default::default() })); k += 1; } }
                if k < q.len() { marks.clear(); }
                // Of a long path the end says the most: the file, and the line.
                let place = it.detail.rsplit(' ').next().is_some_and(|w| w.contains('/'));
                Some(div().id(("choice", i)).flex().items_center().gap(px(8.)).h(px(28.)).mx(px(6.)).px(px(9.)).rounded(px(6.)).text_size(px(13.)).when(on, |d| d.bg(u.active).text_color(u.active_fg)).when(!on, |d| d.hover(|s| s.bg(u.hover)))
                    .map(|d| match &it.icon { Pic::File(n) => d.child(file_icon(cx, n, None)), Pic::Icon(n) => d.child(icon(n, 15., u.dim)), Pic::Tick(n) => d.child(if p.ticks.get(*n) == Some(&true) { icon("pass-filled", 15., u.accent) } else { icon("circle-large-outline", 15., u.dim) }), Pic::None => d })
                    .child(div().flex_none().max_w(px(if place { 370. } else { 430. })).truncate().child(StyledText::new(it.label.clone()).with_highlights(marks))).child(div().flex_1().min_w_0().truncate().when(place, |d| d.text_ellipsis_start()).text_size(px(12.)).text_color(u.dim).child(SharedString::from(it.detail.clone())))
                    .when(!it.key.is_empty(), |d| d.child(div().flex_none().text_size(px(12.)).text_color(u.dim).child(SharedString::from(it.key.clone())))).on_click(cx.listener(move |w, _, window, cx| w.pick(Some(i), window, cx))))
            }).map(|d| div().w_full().flex().flex_col().child(d)).collect()
        })).track_scroll(&p.scroll).h(px(28. * n.min(13) as f32));
        let motion = Settings::get(cx).motion();
        let card = div().id("pal").occlude().w(px(620.)).max_w_full().rounded(px(13.)).bg(u.widget).border_1().border_color(u.widget_border).shadow_xl().text_color(u.text).py(px(6.)).on_mouse_down_out(cx.listener(|w, _, window, cx| w.leave_palette(window, cx)))
            .child(div().mx(px(6.)).mb(px(5.)).px(px(10.)).py(px(6.)).rounded(px(8.)).bg(u.input_bg).border_1().border_color(u.focus).child(p.field.clone())).child(list)
            .when(n == 0, |d| d.child(div().px(px(16.)).py(px(6.)).text_color(u.dim).child(if p.loading && p.files.is_none() && p.symbols.is_none() { "Looking…" } else if self.roots.is_empty() && p.kind.is_empty() { "Open a folder to find its files" } else { "Nothing matches" })));
        let ms = if motion { 170 } else { 1 };
        Some(deferred(div().absolute().top(px(6.)).left_0().right_0().flex().justify_center().px(px(20.)).child(card.with_animation("pal-in", Animation::new(Duration::from_millis(ms)).with_easing(ease_out_quint()), |d, t| d.opacity(t).mt(px(-10. * (1. - t)))))).with_priority(1))
    }
    /// Mentions the open file, and the lines selected in it, in the message being written.
    pub fn ask_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let m = self.editor().and_then(|e| { let r = e.read(cx); let b = r.buf.borrow(); let p = self.relative(b.path.as_ref()?); let s = *r.sels.last()?; let (a, z) = b.lines_of(s.start(), s.end()); Some(if s.is_empty() { p } else if a == z { format!("{p}#L{a}") } else { format!("{p}#L{a}-{z}") }) });
        self.focus_claude(&FocusClaude, window, cx);
        let c = if let Some(Tab::Claude(c)) = self.tab() { Some(c.clone()) } else { self.claude.clone() };
        if let (Some(m), Some(c)) = (m, c) { c.update(cx, |c, cx| c.mention_file(m, cx)); }
    }
    /// Sends Claude something to do, in the panel.
    pub fn ask_claude(&mut self, t: String, window: &mut Window, cx: &mut Context<Self>) {
        self.focus_claude(&FocusClaude, window, cx);
        let c = if let Some(Tab::Claude(c)) = self.tab() { Some(c.clone()) } else { self.claude.clone() };
        if let Some(c) = c { c.update(cx, |c, cx| if c.asking().is_some() { cx.emit(claude::Out::Say("Claude is waiting for an answer first".into())) } else { c.say(t, cx) }); }
    }
}
