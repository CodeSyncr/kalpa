//! What the side bar shows, the settings page and an extension's page.
use crate::{config::{self, Settings}, editor::{self, Editor, Event as EdEvent, Mode}, extensions::{self, Extension, Found, Installed, Support}, icons::{FileIcons, file_icon, icon}, theme::{self, Ui, ui}, workspace::*};
use gpui::{prelude::*, *};
use serde_json::{Value, json};
use std::{collections::HashMap, ops::Range, path::{Path, PathBuf}, rc::Rc, sync::atomic::{AtomicU64, Ordering}, time::Duration};

/// Moves something to the Trash; nothing is ever deleted outright.
pub fn trash(p: &Path) -> anyhow::Result<()> {
    if Path::new("/usr/bin/trash").exists() {
        let o = config::command("/usr/bin/trash").arg(p).output()?;
        anyhow::ensure!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr).trim());
        return Ok(());
    }
    let bin = config::home().join(".Trash");
    let name = name_of(p);
    let to = (0..).map(|i| bin.join(if i == 0 { name.clone() } else { format!("{name} {i}") })).find(|p| !p.exists()).unwrap();
    Ok(std::fs::rename(p, to)?)
}
fn state_color(c: char, u: &Ui) -> Hsla { match c { 'U' | 'A' => u.added, 'D' | '!' => u.deleted, _ => u.modified } }
fn text_button(id: impl Into<ElementId>, t: impl Into<SharedString>, main: bool, u: &Ui) -> Stateful<Div> {
    let (bg, fg, h) = if main { (u.button, u.button_fg, u.button_hover) } else { (u.input_bg, u.text, u.hover) };
    div().id(id).flex().flex_none().items_center().justify_center().h(px(28.)).px(px(13.)).rounded(px(7.)).bg(bg).text_color(fg).text_size(px(12.5)).when(!main, |d| d.border_1().border_color(u.input_border)).hover(move |s| s.bg(h)).child(t.into())
}
/// A list row is only as wide as its text unless something stretches it.
fn wide(e: impl IntoElement) -> Div { div().w_full().flex().flex_col().child(e) }
fn boxed(e: &Entity<Editor>, u: &Ui) -> Div { div().px(px(8.)).py(px(4.)).rounded(px(7.)).bg(u.input_bg).border_1().border_color(u.input_border).text_size(px(12.5)).child(e.clone()) }

pub fn find_in(roots: &[PathBuf], globs: &str, re: &regex::Regex, open: &HashMap<PathBuf, String>, stop: impl Fn() -> bool) -> Result<Vec<Hit>, String> {
    let mut out = vec![];
    for r in roots {
        let mut o = ignore::overrides::OverrideBuilder::new(r);
        for g in globs.split(',').map(str::trim).filter(|g| !g.is_empty()) { o.add(g).map_err(|e| e.to_string())?; }
        let o = o.build().map_err(|e| e.to_string())?;
        for f in ignore::WalkBuilder::new(r).hidden(false).overrides(o).filter_entry(|e| e.file_name() != ".git").sort_by_file_path(|a, b| a.cmp(b)).build().flatten() {
            if stop() { return Ok(vec![]); }
            if !f.file_type().is_some_and(|t| t.is_file()) || f.metadata().is_ok_and(|m| m.len() > 8 << 20) { continue; }
            let text = match open.get(f.path()) { Some(t) => t.clone(), None => match std::fs::read(f.path()).ok().and_then(|b| String::from_utf8(b).ok()) { Some(t) if !t.contains('\0') => t, _ => continue } };
            for (n, l) in text.lines().enumerate() { for m in re.find_iter(l).take(20) {
                if m.is_empty() { continue; }
                // Show the match near the start of a narrow row.
                let from = l[..m.start()].char_indices().rev().nth(28).map_or(0, |x| x.0);
                let shown = l[from..].trim_start();
                let cut = l.len() - shown.len();
                let shown: String = shown.chars().take(240).collect();
                out.push(Hit { path: f.path().into(), line: n, col: l[..m.start()].chars().count(), len: m.as_str().chars().count(), mark: (m.start().saturating_sub(cut).min(shown.len()))..((m.end() - cut.min(m.end())).min(shown.len())), text: shown });
                if out.len() >= 5000 { return Ok(out); }
            } }
        }
    }
    Ok(out)
}

impl Workspace {
    pub fn sidebar(&self, u: &Rc<Ui>, _: &Window, cx: &mut Context<Self>) -> AnyElement {
        match self.side { Side::Files => self.files_side(u, cx).into_any_element(), Side::Search => self.search_side(u, cx).into_any_element(), Side::Git => self.git_side(u, cx).into_any_element(), Side::Extensions => self.ext_side(u, cx).into_any_element() }
    }
    fn head(&self, t: impl Into<SharedString>, u: &Ui) -> Div { div().flex().flex_none().items_center().gap(px(1.)).h(px(36.)).pl(px(16.)).pr(px(8.)).text_size(px(12.)).font_weight(FontWeight::MEDIUM).text_color(u.dim).child(div().flex_1().truncate().child(t.into())) }

    // ---- explorer ----

    fn files_side(&self, u: &Rc<Ui>, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        if self.roots.is_empty() {
            return div().size_full().flex().flex_col().child(self.head("Explorer", u)).child(div().px(px(16.)).flex().flex_col().gap(px(12.)).child(div().text_color(u.dim).child("No folder is open yet.")).child(text_button("of", "Open Folder", true, u).on_click(|_, w, cx| w.dispatch_action(Box::new(OpenFolder), cx))));
        }
        let at = self.naming.as_ref().filter(|n| n.new_dir.is_some()).map(|n| self.entries.iter().position(|e| e.path == n.at).map_or(0, |i| i + 1));
        let count = self.entries.len() + at.is_some() as usize;
        let list = uniform_list("tree", count, cx.processor(move |w: &mut Self, r: Range<usize>, _, cx| r.filter_map(|i| {
            if Some(i) == at { let n = w.naming.as_ref()?; let d = w.entries.iter().find(|e| e.path == n.at).map_or(0, |e| e.depth + 1); return Some(w.name_row(d, cx)); }
            let e = w.entries.get(i - at.is_some_and(|a| i > a) as usize)?.clone();
            if w.naming.as_ref().is_some_and(|n| n.new_dir.is_none() && n.at == e.path) { return Some(w.name_row(e.depth, cx)); }
            Some(w.tree_row(i, e, cx))
        }).map(wide).collect())).track_scroll(&self.tree_scroll).size_full();
        let title = if self.roots.len() == 1 { name_of(&self.roots[0]) } else { self.title() };
        div().size_full().flex().flex_col().group("tree")
            .child(self.head(title, u)
                .child(button("nf", "new-file", "New file", u).on_click(cx.listener(|w, _, window, cx| { let d = w.target_dir(); w.start_naming(d, Some(false), window, cx) })))
                .child(button("nd", "new-folder", "New folder", u).on_click(cx.listener(|w, _, window, cx| { let d = w.target_dir(); w.start_naming(d, Some(true), window, cx) })))
                .child(button("ca", "collapse-all", "Collapse folders", u).on_click(cx.listener(|w, _, _, cx| { w.expanded = w.roots.iter().cloned().collect(); w.refresh_tree(cx); }))))
            .child(div().id("treebox").flex_1().min_h_0().track_focus(&self.tree_focus).on_key_down(cx.listener(Self::tree_key)).on_mouse_down(MouseButton::Right, cx.listener(|w, e: &MouseDownEvent, _, cx| { let r = w.roots[0].clone(); w.tree_menu(r, true, e.position, cx); })).child(list))
    }
    fn name_row(&self, depth: usize, cx: &App) -> AnyElement {
        let u = ui(cx);
        let Some(n) = &self.naming else { return div().into_any_element() };
        let name = n.field.read(cx).text();
        let dir = n.new_dir.unwrap_or(n.at.is_dir());
        div().flex().items_center().gap(px(5.)).h(px(24.)).w_full().pl(px(depth as f32 * 12. + 28.)).pr(px(8.)).child(file_icon(cx, &name, dir.then_some(false))).child(div().flex_1().min_w_0().px(px(4.)).rounded(px(5.)).border_1().border_color(u.focus).bg(u.input_bg).child(n.field.clone())).into_any_element()
    }
    fn tree_row(&self, i: usize, e: Entry, cx: &mut Context<Self>) -> AnyElement {
        let u = ui(cx);
        let open = self.expanded.contains(&e.path);
        let on = self.picked.as_ref() == Some(&e.path);
        let name = name_of(&e.path);
        let st = self.colors.get(&e.path).copied();
        let bad = self.diags.get(&e.path).is_some_and(|d| d.iter().any(|d| d.severity == 1));
        let (p, q) = (e.path.clone(), e.path.clone());
        div().id(i).relative().flex().items_center().gap(px(5.)).h(px(24.)).mx(px(5.)).pr(px(8.)).pl(px(e.depth as f32 * 12. + 6.)).rounded(px(5.)).text_size(px(13.)).when(on, |d| d.bg(u.active).text_color(u.active_fg)).when(!on, |d| d.hover(|s| s.bg(u.hover))).when(e.root, |d| d.font_weight(FontWeight::SEMIBOLD))
            .children((1..e.depth + 1).map(|k| div().absolute().top_0().bottom_0().left(px(k as f32 * 12. + 1.)).w(px(1.)).bg(u.border.opacity(0.0)).group_hover("tree", |s| s.bg(u.border))))
            .child(div().w(px(16.)).flex_none().when(e.dir, |d| d.child(icon(if open { "chevron-down" } else { "chevron-right" }, 15., u.dim))))
            .when(!(e.root || e.dir && cx.global::<FileIcons>().font), |d| d.child(file_icon(cx, &name, e.dir.then_some(open))))
            .child(div().flex_1().min_w_0().truncate().when_some(st.filter(|_| !on || bad), |d, c| d.text_color(state_color(c, &u))).when(bad, |d| d.text_color(u.error)).child(SharedString::from(name)))
            .when_some(st, |d, c| d.child(div().flex_none().text_size(px(11.)).text_color(state_color(c, &u)).child(if c == '·' { "•".into() } else { c.to_string() })))
            .on_mouse_down(MouseButton::Right, cx.listener(move |w, e: &MouseDownEvent, _, cx| { cx.stop_propagation(); w.picked = Some(q.clone()); w.tree_menu(q.clone(), false, e.position, cx); }))
            .on_click(cx.listener(move |w, ev: &ClickEvent, window, cx| {
                w.naming = None;
                w.picked = Some(p.clone());
                if e.dir { w.toggle_dir(&p, cx); window.focus(&w.tree_focus.clone(), cx); }
                else { let keep = ev.click_count() > 1; w.open(&p, None, !keep, window, cx); if !keep { window.focus(&w.tree_focus.clone(), cx); } }
            })).into_any_element()
    }
    fn toggle_dir(&mut self, p: &Path, cx: &mut Context<Self>) { if !self.expanded.remove(p) { self.expanded.insert(p.into()); } self.refresh_tree(cx); }
    fn target_dir(&self) -> PathBuf { match &self.picked { Some(p) if p.is_dir() => p.clone(), Some(p) => p.parent().map(Path::to_path_buf).filter(|p| self.roots.iter().any(|r| p.starts_with(r))).unwrap_or(self.roots[0].clone()), None => self.roots[0].clone() } }
    fn tree_key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.naming.is_some() || self.entries.is_empty() { return; }
        let i = self.picked.as_ref().and_then(|p| self.entries.iter().position(|e| e.path == *p));
        let cur = i.map(|i| self.entries[i].clone());
        let go = |w: &mut Self, i: usize| { w.picked = Some(w.entries[i].path.clone()); w.tree_scroll.scroll_to_item(i, ScrollStrategy::Nearest); };
        match (e.keystroke.key.as_str(), cur) {
            ("backspace", Some(c)) if e.keystroke.modifiers.platform => self.delete(c.path, window, cx),
            _ if e.keystroke.modifiers.platform || e.keystroke.modifiers.control => return,
            ("down", _) => go(self, i.map_or(0, |i| (i + 1).min(self.entries.len() - 1))),
            ("up", _) => go(self, i.map_or(0, |i| i.saturating_sub(1))),
            ("right", Some(c)) if c.dir && !self.expanded.contains(&c.path) => self.toggle_dir(&c.path, cx),
            ("left", Some(c)) => if c.dir && self.expanded.contains(&c.path) { self.toggle_dir(&c.path, cx) } else if let Some(k) = self.entries.iter().position(|e| Some(e.path.as_path()) == c.path.parent()) { go(self, k) },
            ("enter" | "space", Some(c)) => if c.dir { self.toggle_dir(&c.path, cx) } else { self.open(&c.path, None, e.keystroke.key == "space", window, cx); if e.keystroke.key == "space" { window.focus(&self.tree_focus.clone(), cx); } },
            ("f2", Some(c)) if !c.root => self.start_naming(c.path, None, window, cx),
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }
    fn tree_menu(&mut self, p: PathBuf, blank: bool, at: Point<Pixels>, cx: &mut Context<Self>) {
        let root = self.roots.contains(&p);
        let dir = if p.is_dir() { p.clone() } else { p.parent().unwrap_or(&p).to_path_buf() };
        let mut v: Vec<Option<(SharedString, Act)>> = vec![];
        let mut add = |n: &'static str, f: Act| v.push(Some((n.into(), f)));
        { let d = dir.clone(); add("New File…", Rc::new(move |w, window, cx| w.start_naming(d.clone(), Some(false), window, cx))); }
        { let d = dir.clone(); add("New Folder…", Rc::new(move |w, window, cx| w.start_naming(d.clone(), Some(true), window, cx))); }
        { let p = p.clone(); add("Reveal in Finder", Rc::new(move |_, _, cx| cx.reveal_path(&p))); }
        { let d = dir.clone(); add("Open in Terminal", Rc::new(move |w, window, cx| w.terminal_in(&d, window, cx))); }
        { let p = p.clone(); add("Copy Path", Rc::new(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(p.display().to_string())))); }
        { let r = self.relative(&p); add("Copy Relative Path", Rc::new(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(r.clone())))); }
        if !blank && !root {
            { let p = p.clone(); add("Rename…", Rc::new(move |w, window, cx| w.start_naming(p.clone(), None, window, cx))); }
            add("Move to Trash", Rc::new(move |w, window, cx| w.delete(p.clone(), window, cx)));
        } else {
            add("Add Folder to Workspace…", Rc::new(|_, window, cx| window.dispatch_action(Box::new(AddFolder), cx)));
            if root && self.roots.len() > 1 { add("Remove Folder from Workspace", Rc::new(move |w, window, cx| w.remove_root(&p, window, cx))); }
        }
        self.menu = Some((at, v));
        cx.notify();
    }
    fn start_naming(&mut self, at: PathBuf, new_dir: Option<bool>, window: &mut Window, cx: &mut Context<Self>) {
        let old = if new_dir.is_none() { name_of(&at) } else { String::new() };
        let field = cx.new(|cx| { let mut e = Editor::field(Mode::Line, "", window, cx); e.set_text(&old, cx); let end = old.rfind('.').filter(|i| *i > 0).map_or(old.chars().count(), |i| old[..i].chars().count()); e.go_to_range(0..end, cx); e });
        let sub = cx.subscribe_in(&field, window, |w, f, e, window, cx| match e { EdEvent::Submit => { let t = f.read(cx).text(); w.named(t.trim(), window, cx) } EdEvent::Cancel => { w.naming = None; window.focus(&w.tree_focus.clone(), cx); cx.notify(); } _ => {} });
        window.focus(&field.read(cx).focus.clone(), cx);
        if new_dir.is_some() && self.expanded.insert(at.clone()) { self.refresh_tree(cx); }
        self.naming = Some(Naming { at, new_dir, field, _sub: sub });
        cx.notify();
    }
    fn named(&mut self, t: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(n) = self.naming.take() else { return };
        window.focus(&self.tree_focus.clone(), cx);
        cx.notify();
        if t.is_empty() { return; }
        let base = if n.new_dir.is_some() { n.at.clone() } else { n.at.parent().unwrap_or(&n.at).to_path_buf() };
        let to = base.join(t);
        // Case-only renames look like the file is already there.
        let same = std::fs::canonicalize(&to).is_ok_and(|a| n.new_dir.is_none() && std::fs::canonicalize(&n.at).is_ok_and(|b| a == b));
        let r = (|| -> std::io::Result<()> {
            if to.exists() && !same { return Err(std::io::Error::other(format!("{t} already exists"))); }
            if let Some(p) = to.parent() { std::fs::create_dir_all(p)?; }
            match n.new_dir { Some(true) => std::fs::create_dir(&to), Some(false) => std::fs::File::create_new(&to).map(drop), None => std::fs::rename(&n.at, &to) }
        })();
        if let Err(e) = r { return self.toast(e.to_string(), true, cx); }
        if n.new_dir.is_none() { self.moved(&n.at, &to, cx); }
        self.picked = Some(to.clone());
        self.refresh_tree(cx);
        if n.new_dir == Some(false) { self.open(&to, None, false, window, cx); }
    }
    /// Open files follow their file when it is renamed.
    fn moved(&mut self, from: &Path, to: &Path, cx: &mut Context<Self>) {
        for e in self.editors() {
            let b = e.read(cx).buf.clone();
            let path = b.borrow().path.clone();
            let Some(new) = path.as_ref().and_then(|p| p.strip_prefix(from).ok()).map(|r| if r.as_os_str().is_empty() { to.to_path_buf() } else { to.join(r) }) else { continue };
            if let Some(l) = theme::lang(cx).detect_language(&name_of(&new)) { let mut b = b.borrow_mut(); b.lang = l; b.syntax = None; }
            b.borrow_mut().path = Some(new);
            let l = b.borrow().lang.clone();
            let r = theme::rules(cx, &l);
            e.update(cx, |e, cx| { e.rules = r; e.server = None; cx.notify(); });
        }
    }
    fn delete(&mut self, p: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        if self.roots.contains(&p) { return; }
        let ask = window.prompt(PromptLevel::Warning, &format!("Move {} to the Trash?", name_of(&p)), Some("You can put it back from the Trash."), &["Move to Trash", "Cancel"], cx);
        cx.spawn_in(window, async move |this, cx| if ask.await == Ok(0) {
            let q = p.clone();
            let r = cx.background_spawn(async move { trash(&q) }).await;
            let _ = this.update(cx, |w, cx| { if let Err(e) = r { w.toast(e.to_string(), true, cx); } w.refresh_tree(cx); w.refresh_git(cx); });
        }).detach();
    }

    // ---- search ----

    pub fn search(&mut self, cx: &mut Context<Self>) {
        static JOB: AtomicU64 = AtomicU64::new(0);
        let id = JOB.fetch_add(1, Ordering::Relaxed) + 1;
        self.search_job = id;
        let q = self.query.read(cx).text();
        self.search_error = None;
        if q.is_empty() || self.roots.is_empty() { self.hits = Default::default(); self.searching = false; return cx.notify(); }
        let re = match editor::pattern(&q, self.case, self.word, self.regex) { Ok(r) => r, Err(_) => { self.search_error = Some("This isn't a valid pattern".into()); return cx.notify(); } };
        self.searching = true;
        let globs = self.include.read(cx).text();
        let roots = self.roots.clone();
        let open: HashMap<PathBuf, String> = self.editors().iter().filter_map(|e| { let b = e.read(cx).buf.borrow(); if b.dirty() { Some((b.path.clone()?, b.rope.to_string())) } else { None } }).collect();
        let bg = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            bg.timer(Duration::from_millis(160)).await;
            if JOB.load(Ordering::Relaxed) != id { return; }
            let r = bg.spawn(async move { find_in(&roots, &globs, &re, &open, || JOB.load(Ordering::Relaxed) != id) }).await;
            let _ = this.update(cx, |w, cx| if w.search_job == id { w.searching = false; match r { Ok(v) => w.hits = Rc::new(v), Err(e) => w.search_error = Some(e) } cx.notify(); });
        }).detach();
        cx.notify();
    }
    fn replace_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let q = self.query.read(cx).text();
        let Ok(re) = editor::pattern(&q, self.case, self.word, self.regex) else { return };
        let (with, exact) = (self.replace.read(cx).text(), !self.regex);
        let mut files: Vec<PathBuf> = self.hits.iter().map(|h| h.path.clone()).collect();
        files.dedup();
        if files.is_empty() { return; }
        let ask = window.prompt(PromptLevel::Warning, &format!("Replace {} matches in {} files?", self.hits.len(), files.len()), Some("Files are changed on disk. Undo works only in files that are open."), &["Replace", "Cancel"], cx);
        cx.spawn_in(window, async move |this, cx| if ask.await == Ok(0) { let _ = this.update_in(cx, |w, _, cx| {
            let (mut n, mut bad) = (0, vec![]);
            let sub = |t: &str| if exact { re.replace_all(t, regex::NoExpand(&with)).into_owned() } else { re.replace_all(t, with.as_str()).into_owned() };
            for f in files {
                let ed = w.editors().into_iter().find(|e| { let b = e.read(cx).buf.borrow(); b.dirty() && b.path.as_ref() == Some(&f) });
                // A file with unsaved changes keeps them, and isn't saved for you.
                if let Some(e) = ed { let t = sub(&e.read(cx).text()); e.update(cx, |e, cx| e.reload(&t, cx)); e.read(cx).buf.borrow_mut().mark_unsaved(); n += 1; continue; }
                match std::fs::read_to_string(&f).and_then(|t| config::write_atomic(&f, sub(&t).as_bytes())) { Ok(()) => n += 1, Err(_) => bad.push(name_of(&f)) }
            }
            w.toast(if bad.is_empty() { format!("Changed {n} files") } else { format!("Changed {n} files. These couldn't be changed: {}", bad.join(", ")) }, !bad.is_empty(), cx);
            w.check_disk(cx);
            w.search(cx);
        }); }).detach();
    }
    fn search_side(&self, u: &Rc<Ui>, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let flag = |id: &'static str, ic: &'static str, t: &'static str, on: bool| button(id, ic, t, u).p(px(2.)).when(on, |d| d.bg(u.accent.opacity(0.25)));
        // One row for each file, then its matches.
        let mut rows: Vec<(bool, usize, usize)> = vec![];
        let (mut i, mut files) = (0, 0);
        while i < self.hits.len() { let n = self.hits[i..].iter().take_while(|h| h.path == self.hits[i].path).count(); rows.push((true, i, n)); files += 1; if !self.shut.contains(&self.hits[i].path) { rows.extend((i..i + n).map(|k| (false, k, 0))); } i += n; }
        let count = rows.len();
        let list = uniform_list("hits", count, cx.processor(move |w: &mut Self, r: Range<usize>, _, cx| { let u = ui(cx); r.filter_map(|i| {
            let (head, k, n) = *rows.get(i)?;
            let h = w.hits.get(k)?.clone();
            let base = div().id(i).flex().items_center().gap(px(5.)).h(px(23.)).mx(px(5.)).px(px(5.)).rounded(px(5.)).text_size(px(12.5)).hover(|s| s.bg(u.hover));
            Some(if head {
                let name = name_of(&h.path);
                base.child(icon(if w.shut.contains(&h.path) { "chevron-right" } else { "chevron-down" }, 14., u.dim)).child(file_icon(cx, &name, None)).child(div().flex_none().child(SharedString::from(name))).child(div().flex_1().min_w_0().truncate().text_size(px(11.5)).text_color(u.dim).child(SharedString::from(w.relative(h.path.parent().unwrap_or(&h.path))))).child(badge(n, &u))
                    .on_click(cx.listener(move |w, _, _, cx| { if !w.shut.remove(&h.path) { w.shut.insert(h.path.clone()); } cx.notify(); }))
            } else {
                let marks = h.text.get(h.mark.clone()).map(|_| (h.mark.clone(), HighlightStyle { background_color: Some(u.accent.opacity(0.32)), ..Default::default() }));
                base.pl(px(28.)).child(div().min_w_0().truncate().font_family("Geist Mono").text_size(px(12.)).child(StyledText::new(h.text.clone()).with_highlights(marks)))
                    .on_click(cx.listener(move |w, e: &ClickEvent, window, cx| { let (a, z) = ((h.line, h.col), h.len); if let Some(e) = w.open(&h.path, Some(a), e.click_count() < 2, window, cx) { e.update(cx, |e, cx| { let s = e.buf.borrow().at(a.0, a.1); e.go_to_range(s..s + z, cx) }); } }))
            })
        }).map(wide).collect::<Vec<_>>() })).size_full();
        let note = if let Some(e) = &self.search_error { e.clone() } else if self.searching { "Searching…".into() } else if self.query.read(cx).text().is_empty() { String::new() } else if files == 0 { "Nothing found".into() } else { format!("{}{} results in {files} files", self.hits.len(), if self.hits.len() >= 5000 { "+" } else { "" }) };
        div().size_full().flex().flex_col().child(self.head("Search", u))
            .child(div().flex().flex_col().gap(px(6.)).px(px(12.)).pb(px(8.))
                .child(boxed(&self.query, u).flex().items_center().gap(px(1.)).child(div().flex_1()).child(flag("fc", "case-sensitive", "Match case", self.case).on_click(cx.listener(|w, _, _, cx| { w.case = !w.case; w.search(cx) }))).child(flag("fw", "whole-word", "Whole word", self.word).on_click(cx.listener(|w, _, _, cx| { w.word = !w.word; w.search(cx) }))).child(flag("fr", "regex", "Regular expression", self.regex).on_click(cx.listener(|w, _, _, cx| { w.regex = !w.regex; w.search(cx) }))))
                .child(div().flex().items_center().gap(px(4.)).child(boxed(&self.replace, u).flex_1().min_w_0()).child(button("ra", "replace-all", "Replace all", u).on_click(cx.listener(|w, _, window, cx| w.replace_all(window, cx)))))
                .child(boxed(&self.include, u)).when(!note.is_empty(), |d| d.child(div().text_size(px(12.)).text_color(if self.search_error.is_some() { u.error } else { u.dim }).child(SharedString::from(note)))))
            .child(div().flex_1().min_h_0().child(list))
    }

    // ---- source control ----

    pub fn do_commit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(g) = &self.git else { return };
        let msg = self.commit.read(cx).text();
        if msg.trim().is_empty() { return self.toast("Write a message for the commit first", false, cx); }
        if g.staged.is_empty() && g.changes.is_empty() { return self.toast("There is nothing to commit", false, cx); }
        let go: Act = Rc::new(move |w, window, cx| { let done: Act = Rc::new(|w, _, cx| { w.commit.clone().update(cx, |e, cx| e.set_text("", cx)); w.toast("Committed", false, cx); }); w.git_do(vec!["commit".into(), "-m".into(), msg.clone()], Some(done), window, cx) });
        if !g.staged.is_empty() { return go(self, window, cx); }
        let n = g.changes.len();
        let ask = window.prompt(PromptLevel::Info, "Nothing is staged. Commit every change?", Some(&format!("{n} files will be committed.")), &["Commit All", "Cancel"], cx);
        cx.spawn_in(window, async move |this, cx| if ask.await == Ok(0) { let _ = this.update_in(cx, |w, window, cx| w.git_do(vec!["add".into(), "-A".into()], Some(go), window, cx)); }).detach();
    }
    fn discard(&mut self, v: Vec<(PathBuf, char)>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(repo) = self.git.as_ref().map(|g| g.repo.clone()) else { return };
        let what = if v.len() == 1 { format!("Discard the changes in {}?", name_of(&v[0].0)) } else { format!("Discard the changes in {} files?", v.len()) };
        let ask = window.prompt(PromptLevel::Warning, &what, Some("Changes to tracked files can't be brought back. New files go to the Trash."), &["Discard", "Cancel"], cx);
        cx.spawn_in(window, async move |this, cx| if ask.await == Ok(0) {
            let r = cx.background_spawn(async move { for (p, c) in v { if c == 'U' { trash(&p)? } else { crate::git::run(&repo, &["restore", "--", &p.to_string_lossy()])?; } } anyhow::Ok(()) }).await;
            let _ = this.update(cx, |w, cx| { if let Err(e) = r { w.toast(e.to_string(), true, cx); } w.check_disk(cx); w.refresh_git(cx); w.redo_hunks(cx); });
        }).detach();
    }
    fn git_side(&self, u: &Rc<Ui>, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let Some(g) = &self.git else {
            let any = !self.roots.is_empty();
            return div().size_full().flex().flex_col().child(self.head("Source control", u)).child(div().px(px(16.)).flex().flex_col().gap(px(12.)).child(div().text_color(u.dim).child(if any { "This folder isn't in a git repository." } else { "Open a folder to see its changes." })).when(any, |d| d.child(text_button("gi", "Initialize Repository", true, u).on_click(cx.listener(|w, _, _, cx| { if let Err(e) = crate::git::run(&w.roots[0], &["init"]) { w.toast(e.to_string(), true, cx); } w.refresh_git(cx); })))));
        };
        let mut rows: Vec<(u8, PathBuf, char, usize)> = vec![];
        if !g.staged.is_empty() { rows.push((0, PathBuf::new(), ' ', g.staged.len())); rows.extend(g.staged.iter().map(|(p, c)| (1, p.clone(), *c, 0))); }
        rows.push((2, PathBuf::new(), ' ', g.changes.len()));
        rows.extend(g.changes.iter().map(|(p, c)| (3, p.clone(), *c, 0)));
        let clean = g.staged.is_empty() && g.changes.is_empty();
        let list = uniform_list("changes", rows.len(), cx.processor(move |_: &mut Self, r: Range<usize>, _, cx| { let u = ui(cx); r.filter_map(|i| {
            let (k, p, c, n) = rows.get(i)?.clone();
            let base = div().id(i).group("ch").flex().items_center().gap(px(5.)).h(px(24.)).mx(px(5.)).px(px(7.)).rounded(px(5.)).text_size(px(12.5));
            let f = p.to_string_lossy().into_owned();
            let hid = |d: Stateful<Div>| div().opacity(0.).group_hover("ch", |s| s.opacity(1.)).child(d.p(px(2.)));
            Some(match k {
                0 => base.font_weight(FontWeight::MEDIUM).child("Staged").child(div().flex_1()).child(hid(button("ua", "remove", "Unstage all", &u)).on_mouse_down(MouseButton::Left, cx.listener(|w, _, window, cx| w.git_do(vec!["reset".into(), "-q".into()], None, window, cx)))).child(badge(n, &u)),
                2 => base.font_weight(FontWeight::MEDIUM).child("Changes").child(div().flex_1()).child(hid(button("da", "discard", "Discard all", &u)).on_mouse_down(MouseButton::Left, cx.listener(|w, _, window, cx| if let Some(v) = w.git.as_ref().map(|g| g.changes.clone()).filter(|v| !v.is_empty()) { w.discard(v, window, cx) }))).child(hid(button("sa", "add", "Stage all", &u)).on_mouse_down(MouseButton::Left, cx.listener(|w, _, window, cx| w.git_do(vec!["add".into(), "-A".into()], None, window, cx)))).child(badge(n, &u)),
                _ => {
                    let staged = k == 1;
                    let name = name_of(&p);
                    let (f2, p2) = (f.clone(), p.clone());
                    base.hover(|s| s.bg(u.hover)).child(file_icon(cx, &name, None)).child(div().flex_none().max_w(px(190.)).truncate().when(c == 'D', |d| d.line_through()).child(SharedString::from(name))).child(div().flex_1().min_w_0())
                        .when(!staged, |d| d.child(hid(button("d", "discard", "Discard", &u).on_click(cx.listener(move |w, _, window, cx| { cx.stop_propagation(); w.discard(vec![(p2.clone(), c)], window, cx) })))))
                        .child(hid(button("s", if staged { "remove" } else { "add" }, if staged { "Unstage" } else { "Stage" }, &u).on_click(cx.listener(move |w, _, window, cx| { cx.stop_propagation(); let a: &[&str] = if staged { &["reset", "-q", "--"] } else { &["add", "-A", "--"] }; w.git_do(a.iter().map(|s| s.to_string()).chain([f2.clone()]).collect(), None, window, cx) }))))
                        .child(div().flex_none().w(px(14.)).text_center().text_size(px(11.5)).font_weight(FontWeight::MEDIUM).text_color(state_color(c, &u)).child(c.to_string())).on_click(cx.listener(move |w, _, window, cx| w.open_diff(&p, staged, window, cx)))
                }
            })
        }).map(wide).collect::<Vec<_>>() })).size_full();
        let (branch, up) = (g.branch.clone(), g.upstream);
        div().size_full().flex().flex_col()
            .child(self.head("Source control", u).child(button("pl", "repo-pull", "Pull", u).on_click(cx.listener(|w, _, window, cx| w.git_do(vec!["pull".into(), "--ff-only".into()], Some(Rc::new(|w, _, cx| w.toast("Pulled", false, cx))), window, cx))))
                .child(button("ps", if up { "repo-push" } else { "cloud-upload" }, if up { "Push" } else { "Publish branch" }, u).on_click(cx.listener(move |w, _, window, cx| { let a: Vec<String> = if up { vec!["push".into()] } else { ["push", "-u", "origin", &branch].map(String::from).to_vec() }; w.git_do(a, Some(Rc::new(|w, _, cx| w.toast("Pushed", false, cx))), window, cx) }))).child(button("rf", "refresh", "Refresh", u).on_click(cx.listener(|w, _, _, cx| w.refresh_git(cx)))))
            .child(div().flex().flex_col().gap(px(7.)).px(px(12.)).pb(px(10.)).child(boxed(&self.commit, u)).child(text_button("cm", if self.git_busy { "Working…" } else { "Commit" }, true, u).when(clean, |d| d.opacity(0.5)).on_click(cx.listener(|w, _, window, cx| if !w.git_busy { w.do_commit(window, cx) }))))
            .child(div().flex_1().min_h_0().child(list))
    }

    // ---- extensions ----

    pub fn find_extensions(&mut self, cx: &mut Context<Self>) {
        self.ext_job += 1;
        let job = self.ext_job;
        let q = self.ext_query.read(cx).text().trim().to_string();
        if q.is_empty() { self.found.clear(); self.ext_busy = None; return cx.notify(); }
        self.ext_busy = Some("Searching…".into());
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(350)).await;
            if this.update(cx, |w, _| w.ext_job != job).unwrap_or(true) { return; }
            let r = cx.background_spawn(async move { extensions::search(&q) }).await;
            let _ = this.update(cx, |w, cx| if w.ext_job == job { w.ext_busy = match r { Ok(v) => { let e = v.is_empty(); w.found = v; e.then(|| "Nothing found".into()) } Err(_) => Some("The marketplace can't be reached".into()) }; cx.notify(); });
        }).detach();
        cx.notify();
    }
    fn installed(id: &str, cx: &App) -> Option<Rc<Extension>> { cx.global::<Installed>().0.iter().find(|e| !e.builtin && e.id().eq_ignore_ascii_case(id)).cloned() }
    fn install(&mut self, f: Found, cx: &mut Context<Self>) {
        self.ext_busy = Some(format!("Installing {}…", f.name));
        cx.spawn(async move |this, cx| {
            let g = f.clone();
            let r = cx.background_spawn(async move { extensions::install(&g) }).await;
            let _ = this.update(cx, |w, cx| { w.ext_busy = None; match r { Ok(_) => { w.rescan_extensions(cx); w.toast(format!("{} is installed", f.name), false, cx) } Err(e) => w.toast(format!("{} wasn't installed: {e}", f.name), true, cx) } });
        }).detach();
        cx.notify();
    }
    fn uninstall(&mut self, id: &str, cx: &mut Context<Self>) { if let Some(e) = Self::installed(id, cx) { if let Err(e) = extensions::uninstall(&e) { self.toast(e.to_string(), true, cx); } self.rescan_extensions(cx); } }
    fn show_extension(&mut self, f: Found, window: &mut Window, cx: &mut Context<Self>) {
        if !self.manifests.contains_key(&f.id) && !f.manifest_url.is_empty() {
            let g = f.clone();
            let work = cx.background_spawn(async move { extensions::manifest(&g) });
            let id = f.id.clone();
            cx.spawn(async move |this, cx| { let m = work.await.unwrap_or_default(); let _ = this.update(cx, |w, cx| { w.manifests.insert(id, m); cx.notify(); }); }).detach();
        }
        self.show(Tab::Extension(f), window, cx);
    }
    fn ext_side(&self, u: &Rc<Ui>, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let mine: Vec<Found> = cx.global::<Installed>().0.iter().filter(|e| !e.builtin).map(|e| Found { id: e.id(), name: e.name(), publisher: e.text("publisher"), about: e.text("description"), downloads: 0, version: e.text("version"), manifest_url: String::new(), download: String::new() }).collect();
        let asked = !self.ext_query.read(cx).text().trim().is_empty();
        let list = if asked { self.found.clone() } else { mine };
        let none = list.is_empty() && !asked;
        div().size_full().flex().flex_col().child(self.head("Extensions", u).child(button("vi", "cloud-download", "Import from VS Code", u).on_click(|_, w, cx| w.dispatch_action(Box::new(ImportVsCode), cx))).child(button("vx", "package", "Install from a .vsix file", u).on_click(|_, w, cx| w.dispatch_action(Box::new(InstallVsix), cx))))
            .child(div().px(px(12.)).pb(px(8.)).flex().flex_col().gap(px(8.)).child(boxed(&self.ext_query, u)).when_some(self.ext_busy.clone(), |d, t| d.child(div().text_size(px(12.)).text_color(u.dim).child(SharedString::from(t))))
                .when(!asked, |d| d.child(div().flex().gap(px(6.)).children(["Themes", "Icons", "Snippets"].map(|t| div().id(t).px(px(9.)).py(px(3.)).rounded(px(12.)).border_1().border_color(u.input_border).text_size(px(12.)).hover(|s| s.bg(u.hover)).child(t).on_click(cx.listener(move |w, _, _, cx| { let q = match t { "Icons" => "icon theme", "Themes" => "theme", _ => "snippets" }; w.ext_query.clone().update(cx, |e, cx| e.set_text(q, cx)); w.find_extensions(cx); })))))))
            .when(none, |d| d.child(div().px(px(16.)).text_size(px(12.5)).text_color(u.dim).child("Themes, icons, snippets and languages from VS Code extensions work here. Nothing is installed yet.")))
            .child(div().id("exts").flex_1().min_h_0().overflow_y_scroll().px(px(6.)).children(list.into_iter().enumerate().map(|(i, f)| {
                let has = Self::installed(&f.id, cx).is_some();
                let (g, h) = (f.clone(), f.clone());
                div().id(i).flex().gap(px(10.)).p(px(8.)).rounded(px(8.)).hover(|s| s.bg(u.hover)).child(self.tile(&f.name, 34., u))
                    .child(div().flex_1().min_w_0().flex().flex_col().child(div().truncate().font_weight(FontWeight::MEDIUM).child(SharedString::from(f.name.clone()))).child(div().truncate().text_size(px(12.)).text_color(u.dim).child(SharedString::from(f.about.clone())))
                        .child(div().flex().items_center().gap(px(8.)).text_size(px(11.5)).text_color(u.dim).child(div().flex_1().min_w_0().truncate().child(SharedString::from(f.publisher.clone()))).when(f.downloads > 0, |d| d.child(SharedString::from(count(f.downloads)))).when(!has, |d| d.child(text_button("i", "Install", true, u).h(px(20.)).px(px(8.)).text_size(px(11.5)).on_click(cx.listener(move |w, _, _, cx| { cx.stop_propagation(); w.install(g.clone(), cx) })))).when(has && asked, |d| d.child("Installed"))))
                    .on_click(cx.listener(move |w, _, window, cx| w.show_extension(h.clone(), window, cx)))
            })))
    }
    fn tile(&self, name: &str, size: f32, u: &Ui) -> Div { let k = name.bytes().map(|b| b as usize).sum::<usize>() % 6 + 1; let c = u.ansi[k]; div().flex_none().size(px(size)).rounded(px(size * 0.24)).bg(c.opacity(0.2)).text_color(c).flex().items_center().justify_center().text_size(px(size * 0.46)).line_height(px(size)).font_weight(FontWeight::SEMIBOLD).child(name.chars().find(|c| c.is_alphanumeric()).unwrap_or('E').to_uppercase().to_string()) }
    pub fn extension_page(&self, f: &Found, u: &Rc<Ui>, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let mine = Self::installed(&f.id, cx);
        // What was installed has lost its code, so ask the manifest, which still says what it had.
        let support = mine.as_ref().map(|e| e.support()).or_else(|| self.manifests.get(&f.id).map(|m| extensions::support(&f.id, m)));
        let (ic, c, t) = match &support {
            None => ("info", u.dim, "Reading what it contains…".to_string()),
            Some(_) if mine.is_none() && self.manifests.get(&f.id).is_some_and(Value::is_null) => ("info", u.dim, "What it contains couldn't be read.".into()),
            Some(Support::Data) => ("pass", u.added, "Works fully. It has no code to run.".into()),
            Some(Support::Server(b, true)) => ("pass", u.added, format!("Already covered: Kalpa Code uses {b} on this Mac directly, so you don't need to install this.")),
            Some(Support::Server(b, false)) => ("info", u.info, format!("Kalpa Code talks to {b} directly. Install {b} on this Mac and it will be used.")),
            Some(Support::Partly) => ("warning", u.warn, "Works in part. Its themes, icons, snippets and languages work; its JavaScript doesn't run here.".into()),
            Some(Support::Code) => ("error", u.error, "Doesn't work here. It is JavaScript, and Kalpa Code has no JavaScript in it.".into()),
        };
        let themes: Vec<String> = mine.as_ref().map(|e| e.contrib("themes").iter().map(|t| e.nls(t["label"].as_str().unwrap_or(""))).collect()).unwrap_or_default();
        let icons: Vec<(String, String)> = mine.as_ref().map(|e| e.contrib("iconThemes").iter().map(|t| (t["id"].as_str().unwrap_or("").into(), e.nls(t["label"].as_str().unwrap_or("")))).collect()).unwrap_or_default();
        let (g, id) = (f.clone(), f.id.clone());
        div().id("extpage").size_full().overflow_y_scroll().child(div().p(px(34.)).max_w(px(780.)).flex().flex_col().gap(px(20.))
            .child(div().flex().gap(px(20.)).child(self.tile(&f.name, 84., u)).child(div().flex_1().min_w_0().flex().flex_col().gap(px(5.)).child(div().text_size(px(24.)).line_height(px(30.)).font_weight(FontWeight::SEMIBOLD).child(SharedString::from(f.name.clone()))).child(div().text_color(u.dim).child(SharedString::from(format!("{}, version {}{}", f.publisher, f.version, if f.downloads > 0 { format!(", {} downloads", count(f.downloads)) } else { String::new() })))).child(SharedString::from(f.about.clone()))
                .child(div().flex().mt(px(6.)).child(if mine.is_some() { text_button("un", "Uninstall", false, u).on_click(cx.listener(move |w, _, _, cx| w.uninstall(&id, cx))) } else { text_button("in", "Install", !matches!(support, Some(Support::Code | Support::Server(..))), u).on_click(cx.listener(move |w, _, _, cx| w.install(g.clone(), cx))) }))))
            .child(div().flex().items_start().gap(px(10.)).p(px(13.)).rounded(px(10.)).bg(u.side_bg).border_1().border_color(u.border).child(icon(ic, 17., c)).child(div().flex_1().min_w_0().child(SharedString::from(t))))
            .when(!themes.is_empty(), |d| d.child(div().flex().flex_col().gap(px(8.)).child(div().font_weight(FontWeight::SEMIBOLD).child("Color themes")).child(div().flex().flex_wrap().gap(px(7.)).children(themes.into_iter().enumerate().map(|(i, t)| text_button(("th", i), t.clone(), false, u).on_click(cx.listener(move |w, _, _, cx| { Settings::set(cx, "workbench.colorTheme", json!(t)); w.reload_settings(cx); })))))))
            .when(!icons.is_empty(), |d| d.child(div().flex().flex_col().gap(px(8.)).child(div().font_weight(FontWeight::SEMIBOLD).child("File icons")).child(div().flex().flex_wrap().gap(px(7.)).children(icons.into_iter().enumerate().map(|(i, (id, t))| text_button(("it", i), t, false, u).on_click(cx.listener(move |w, _, _, cx| { Settings::set(cx, "workbench.iconTheme", json!(id)); w.reload_settings(cx); }))))))))
    }

    // ---- settings ----

    pub fn settings(&self, u: &Rc<Ui>, _: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let s = Settings::get(cx);
        let row = |t: &'static str, d: &'static str| div().flex().items_center().gap(px(20.)).py(px(11.)).border_b_1().border_color(u.border).child(div().flex_1().min_w_0().child(div().child(t)).when(!d.is_empty(), |x| x.child(div().text_size(px(12.)).text_color(u.dim).child(d))));
        let set = |k: &'static str, v: Value| cx.listener(move |_: &mut Self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>| { Settings::set(cx, k, v.clone()); cx.refresh_windows(); });
        let toggle = |k: &'static str, or: bool| { let on = s.bool(k, or); div().id(k).flex_none().w(px(36.)).h(px(21.)).p(px(2.)).rounded(px(11.)).bg(if on { u.accent } else { u.input_border }).child(div().size(px(17.)).rounded_full().bg(white()).ml(px(if on { 15. } else { 0. }))).on_click(set(k, json!(!on))) };
        let step = |k: &'static str, or: f64, lo: f64, hi: f64| { let n = s.num(k, or); div().flex().flex_none().items_center().gap(px(3.)).child(button(SharedString::from(format!("{k}-")), "remove", "Less", u).on_click(set(k, json!((n - 1.).max(lo))))).child(div().w(px(30.)).text_center().child(format!("{n}"))).child(button(SharedString::from(format!("{k}+")), "add", "More", u).on_click(set(k, json!((n + 1.).min(hi))))) };
        let choice = |k: &'static str, or: &'static str, opts: &[(&'static str, &'static str)]| { let now = s.str(k, or).to_string(); div().flex().flex_none().p(px(2.)).rounded(px(8.)).bg(u.input_bg).border_1().border_color(u.input_border).children(opts.iter().map(|(v, t)| div().id(SharedString::from(format!("{k}{v}"))).px(px(10.)).py(px(2.)).rounded(px(6.)).text_size(px(12.)).when(*v == now, |d| d.bg(u.active).text_color(u.active_fg)).child(*t).on_click(set(k, json!(v))))) };
        let group = |t: &'static str| div().mt(px(26.)).mb(px(2.)).text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).child(t);
        div().id("settings").size_full().overflow_y_scroll().child(div().max_w(px(760.)).mx_auto().px(px(32.)).py(px(28.))
            .child(div().flex().items_center().child(div().flex_1().text_size(px(24.)).line_height(px(30.)).font_weight(FontWeight::SEMIBOLD).child("Settings")).child(text_button("sj", "Open settings.json", false, u).on_click(|_, w, cx| w.dispatch_action(Box::new(OpenSettingsFile), cx))))
            .child(group("Look"))
            .child(row("Color theme", "").child(text_button("st", u.name.clone(), false, u).on_click(|_, w, cx| w.dispatch_action(Box::new(PickTheme), cx))))
            .child(row("File icons", "").child(text_button("si", "Choose…", false, u).on_click(|_, w, cx| w.dispatch_action(Box::new(PickIcons), cx))))
            .child(row("Reduce motion", "Panels change at once and Ketu sits still").child(toggle("kalpa.reduceMotion", false)))
            .child(group("Editor"))
            .child(row("Font size", "").child(step("editor.fontSize", 13., 8., 40.)))
            .child(row("Tab size", "Used when a file doesn't show its own").child(step("editor.tabSize", 4., 1., 8.)))
            .child(row("Indent with spaces", "").child(toggle("editor.insertSpaces", true)))
            .child(row("Word wrap", "").child(choice("editor.wordWrap", "off", &[("off", "Off"), ("on", "On")])))
            .child(row("Minimap", "").child(toggle("editor.minimap.enabled", true)))
            .child(row("Suggestions while typing", "").child(toggle("editor.quickSuggestions", true)))
            .child(row("Close brackets for me", "").child(choice("editor.autoClosingBrackets", "always", &[("always", "On"), ("never", "Off")])))
            .child(group("Files"))
            .child(row("Auto save", "Save a moment after you stop typing").child(choice("files.autoSave", "off", &[("off", "Off"), ("afterDelay", "On")])))
            .child(row("Format on save", "Needs a language server").child(toggle("editor.formatOnSave", false)))
            .child(row("Trim spaces at line ends on save", "").child(toggle("files.trimTrailingWhitespace", false)))
            .child(row("End files with a new line", "").child(toggle("files.insertFinalNewline", false)))
            .child(group("Tools"))
            .child(row("Language servers", "Errors, completion and go to definition. A server can use much more memory than the editor. Rust's starts with the project, the others with their first file, and each stops when you close its last file.").child(toggle("kalpa.languageServers", true)))
            .child(row("Terminal font size", "").child(step("terminal.integrated.fontSize", 12., 8., 30.))))
    }
}
fn count(n: u64) -> String { match n { 0..1000 => n.to_string(), 1000..1_000_000 => format!("{}K", n / 1000), _ => format!("{:.1}M", n as f64 / 1e6) } }

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;
    #[test]
    fn finds_text_in_files() {
        let d = std::env::temp_dir().join(format!("kalpa-find-{}", std::process::id()));
        std::fs::create_dir_all(d.join("sub")).unwrap();
        std::fs::write(d.join("a.rs"), "fn héllo() {}\n  let x = hello;\n").unwrap();
        std::fs::write(d.join("sub/b.txt"), "Hello\n").unwrap();
        std::fs::write(d.join("bin"), b"hello\0").unwrap();
        let re = editor::pattern("hello", false, false, false).unwrap();
        let v = find_in(&[d.clone()], "", &re, &HashMap::new(), || false).unwrap();
        assert_eq!(v.iter().map(|h| (name_of(&h.path), h.line, h.col, &h.text[h.mark.clone()])).collect::<Vec<_>>(), vec![("a.rs".into(), 1, 10, "hello"), ("b.txt".into(), 0, 0, "Hello")]);
        assert_eq!(find_in(&[d.clone()], "*.txt", &re, &HashMap::new(), || false).unwrap().len(), 1);
        let open = HashMap::from([(d.join("a.rs"), "nothing".to_string())]);
        assert_eq!(find_in(&[d.clone()], "", &re, &open, || false).unwrap().len(), 1);
        std::fs::remove_dir_all(d).unwrap();
    }
}
