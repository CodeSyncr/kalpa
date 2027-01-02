//! What the side bar shows, the settings page and an extension's page.
use crate::{config::{self, Settings}, editor::{Editor, Event as EdEvent, Mode}, extensions::{self, Details, Extension, Found, Installed, Support}, find::Want, icons::{FileIcons, file_icon, icon}, markdown, menu::Items, readme::Piece, theme::{self, Ui, ui}, workspace::*};
use gpui::{prelude::*, *};
use serde_json::{Value, json};
use std::{collections::{HashMap, HashSet}, ops::Range, path::{Path, PathBuf}, rc::Rc, sync::atomic::{AtomicU64, Ordering}, time::Duration};

/// Moves something to the Trash; nothing is ever deleted outright.
pub fn trash(p: &Path) -> anyhow::Result<()> { trash_all(&[p]) }
#[cfg(not(target_os = "macos"))]
fn trash_all(all: &[impl AsRef<Path>]) -> anyhow::Result<()> { Ok(trash::delete_all(all.iter().map(|p| p.as_ref()))?) }
#[cfg(target_os = "macos")]
fn trash_all(all: &[impl AsRef<Path>]) -> anyhow::Result<()> {
    if Path::new("/usr/bin/trash").exists() {
        for v in all.chunks(500) {
            let o = config::command("/usr/bin/trash").arg("-s").args(v.iter().map(|p| p.as_ref())).output()?;
            anyhow::ensure!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr).trim());
        }
        return Ok(());
    }
    let bin = config::home().join(".Trash");
    for p in all {
        let name = name_of(p.as_ref());
        let to = (0..).map(|i| bin.join(if i == 0 { name.clone() } else { format!("{name} {i}") })).find(|p| !p.exists()).unwrap();
        std::fs::rename(p, to)?;
    }
    Ok(())
}
pub fn state_color(c: char, u: &Ui) -> Hsla { match c { 'U' | 'A' => u.added, 'D' | '!' => u.deleted, _ => u.modified } }
pub fn text_button(id: impl Into<ElementId>, t: impl Into<SharedString>, main: bool, u: &Ui) -> Stateful<Div> {
    let (bg, fg, h) = if main { (u.button, u.button_fg, u.button_hover) } else { (u.input_bg, u.text, u.hover) };
    div().id(id).flex().flex_none().items_center().justify_center().h(px(28.)).px(px(13.)).rounded(px(7.)).bg(bg).text_color(fg).text_size(px(12.5)).when(!main, |d| d.border_1().border_color(u.input_border)).hover(move |s| s.bg(h)).child(t.into())
}
/// A list row is only as wide as its text unless something stretches it.
/// Whether an extension works here.
fn verdict(ok: bool, u: &Ui) -> Div {
    let (ic, c, t) = if ok { ("check", u.added, "Supported") } else { ("circle-slash", u.dim, "Not supported") };
    div().flex().flex_none().items_center().gap(px(4.)).h(px(18.)).px(px(6.)).rounded(px(5.)).bg(c.opacity(0.14)).text_color(c).text_size(px(11.)).font_weight(FontWeight::MEDIUM).child(icon(ic, 11., c)).child(t)
}
pub fn wide(e: impl IntoElement) -> Div { div().w_full().flex().flex_col().child(e) }
fn boxed(e: &Entity<Editor>, u: &Ui) -> Div { div().px(px(8.)).py(px(4.)).rounded(px(7.)).bg(u.input_bg).border_1().border_color(u.input_border).text_size(px(12.5)).child(e.clone()) }

/// Everything in a folder that Git doesn't ignore, by its path from there. Folders end with a slash, if they are wanted too.
pub fn files_in(r: &Path, folders: bool) -> Vec<String> {
    use ignore::WalkState::{Continue, Quit};
    const MOST: usize = 100_000;
    let (n, all) = (AtomicU64::new(0), std::sync::Mutex::new(vec![]));
    struct Part<'a>(Vec<String>, &'a std::sync::Mutex<Vec<String>>);
    impl Drop for Part<'_> { fn drop(&mut self) { self.1.lock().unwrap().append(&mut self.0); } }
    ignore::WalkBuilder::new(r).hidden(false).filter_entry(|e| e.file_name() != ".git").build_parallel().run(|| {
        let (mut mine, n) = (Part(vec![], &all), &n);
        Box::new(move |f| {
            let Ok(f) = f else { return Continue };
            let dir = f.file_type().is_some_and(|t| t.is_dir());
            if f.depth() == 0 || dir && !folders || !dir && !folders && !f.file_type().is_some_and(|t| t.is_file()) { return Continue; }
            let mut s = f.path().strip_prefix(r).unwrap_or(f.path()).display().to_string();
            if dir { s.push('/'); }
            mine.0.push(s);
            if n.fetch_add(1, Ordering::Relaxed) as usize + 1 >= MOST { Quit } else { Continue }
        })
    });
    let mut v = all.into_inner().unwrap();
    v.sort_unstable();
    v
}
const HITS: usize = 5000;
/// The files that a search looks through, in order.
fn walk(roots: &[PathBuf], globs: &str) -> Result<impl Iterator<Item = PathBuf> + use<>, String> {
    let mut walks = vec![];
    for r in roots {
        let mut o = ignore::overrides::OverrideBuilder::new(r);
        for g in globs.split(',').map(str::trim).filter(|g| !g.is_empty()) { o.add(g).map_err(|e| e.to_string())?; }
        walks.push(ignore::WalkBuilder::new(r).hidden(false).overrides(o.build().map_err(|e| e.to_string())?).filter_entry(|e| e.file_name() != ".git").sort_by_file_path(|a, b| a.cmp(b)).build());
    }
    Ok(walks.into_iter().flatten().flatten().filter(|f| f.file_type().is_some_and(|t| t.is_file())).map(|f| f.into_path()))
}
/// Does something with each file, on all cores, until it has found so many things. What comes out is the same as if
/// they were taken one after the other.
fn each_file<T: Send>(files: impl Iterator<Item = PathBuf>, most: usize, stop: impl Fn() -> bool + Sync, work: impl Fn(&Path) -> (usize, Option<T>) + Sync) -> Vec<T> {
    let (tx, rx) = std::sync::mpsc::sync_channel::<(usize, PathBuf)>(512);
    let (rx, found, n) = (std::sync::Mutex::new(rx), std::sync::Mutex::new(vec![]), std::sync::atomic::AtomicUsize::new(0));
    std::thread::scope(|s| {
        for _ in 0..std::thread::available_parallelism().map_or(4, |n| n.get()) {
            s.spawn(|| loop {
                let Ok((i, f)) = ({ let r = rx.lock().unwrap(); r.recv() }) else { return };
                if stop() { continue; }
                let (k, v) = work(&f);
                n.fetch_add(k, Ordering::Relaxed);
                if let Some(v) = v { found.lock().unwrap().push((i, v)); }
            });
        }
        // Everything up to the last one handed out is looked through, so what is left out comes after all that is found.
        for (i, f) in files.enumerate() { if stop() || n.load(Ordering::Relaxed) >= most || tx.send((i, f)).is_err() { break; } }
        drop(tx);
    });
    if stop() { return vec![]; }
    let mut v = found.into_inner().unwrap();
    v.sort_unstable_by_key(|x| x.0);
    v.into_iter().map(|x| x.1).collect()
}
pub fn find_in(roots: &[PathBuf], globs: &str, want: &Want, open: &HashMap<PathBuf, String>, stop: impl Fn() -> bool + Sync) -> Result<Vec<Hit>, String> {
    let v = each_file(walk(roots, globs)?, HITS, stop, |f| { let v = find_one(f, want, open.get(f)); (v.len(), (!v.is_empty()).then_some(v)) });
    Ok(v.into_iter().flatten().take(HITS).collect())
}
/// What a file says, if it is a text and not too big to look through.
fn text_of(f: &Path) -> Option<String> {
    if f.metadata().is_ok_and(|m| m.len() > 8 << 20) { return None; }
    String::from_utf8(std::fs::read(f).ok()?).ok()
}
fn find_one(f: &Path, want: &Want, open: Option<&String>) -> Vec<Hit> {
    let mut out = vec![];
    let read;
    let text: &str = match open { Some(t) => t, None => { read = text_of(f).unwrap_or_default(); &read } };
    // The line that the match is in or begins in, its number, and how many there were in it so far.
    let (mut a, mut z, mut n, mut same, mut fine) = (0, 0, 0, 0, open.is_some());
    for m in want.each(text) {
        // Not a text, after all.
        if !std::mem::replace(&mut fine, true) && text.contains('\0') { return out; }
        if m.start >= z {
            let b = text[..m.start].rfind('\n').map_or(0, |i| i + 1);
            n += text[a..b].bytes().filter(|b| *b == b'\n').count();
            (a, z, same) = (b, text[b..].find('\n').map_or(text.len(), |i| b + i), 0);
        }
        same += 1;
        if same > 20 { continue; }
        let l = text[a..z].strip_suffix('\r').unwrap_or(&text[a..z]);
        let at = (m.start - a).min(l.len())..(m.end - a).min(l.len());
        // Show the match near the start of a narrow row.
        let from = l[..at.start].char_indices().rev().nth(28).map_or(0, |x| x.0);
        let shown = l[from..].trim_start();
        let cut = l.len() - shown.len();
        let shown: String = shown.chars().take(240).collect();
        let mark = at.start.saturating_sub(cut).min(shown.len())..at.end.saturating_sub(cut).min(shown.len());
        out.push(Hit { path: f.into(), line: n, col: l[..at.start].chars().count(), len: text[m].chars().count(), mark, text: shown });
        if out.len() >= HITS { break; }
    }
    out
}
/// What became of one file when everything was to be replaced. One that is open with unsaved changes is left for its editor.
enum Swapped { Open(PathBuf), Done(usize), Bad(PathBuf) }
fn swap_one(f: &Path, want: &Want, with: &str, open: &HashSet<PathBuf>) -> Option<Swapped> {
    if open.contains(f) { return Some(Swapped::Open(f.into())); }
    let t = text_of(f)?;
    want.each(&t).next()?;
    if t.contains('\0') { return None; }
    let (new, n) = want.swap(&t, with);
    Some(if new == t || config::write_atomic(f, new.as_bytes()).is_ok() { Swapped::Done(n) } else { Swapped::Bad(f.into()) })
}

impl Workspace {
    pub fn sidebar(&self, u: &Rc<Ui>, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        match self.side { Side::Files => self.files_side(u, cx).into_any_element(), Side::Search => self.search_side(u, cx).into_any_element(), Side::Git => self.git_side(u, cx).into_any_element(), Side::Debug => self.debug_side(u, window, cx).into_any_element(), Side::Extensions => self.ext_side(u, cx).into_any_element(), Side::Plugin(id) => self.shelf_side(id, u, cx) }
    }
    pub fn head(&self, t: impl Into<SharedString>, u: &Ui) -> Div { div().flex().flex_none().items_center().gap(px(1.)).h(px(36.)).pl(px(16.)).pr(px(8.)).text_size(px(12.)).font_weight(FontWeight::MEDIUM).text_color(u.dim).child(div().flex_1().truncate().child(t.into())) }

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
            .child(div().id("treebox").flex_1().min_h_0().track_focus(&self.tree_focus).on_key_down(cx.listener(Self::tree_key)).on_mouse_down(MouseButton::Right, cx.listener(|w, e: &MouseDownEvent, window, cx| { let r = w.roots[0].clone(); w.tree_menu(r, true, e.position, window, cx); })).child(list))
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
        div().id(("path", i)).relative().flex().items_center().gap(px(5.)).h(px(24.)).mx(px(5.)).pr(px(8.)).pl(px(e.depth as f32 * 12. + 6.)).rounded(px(5.)).text_size(px(13.)).when(on, |d| d.bg(u.active).text_color(u.active_fg)).when(!on, |d| d.hover(|s| s.bg(u.hover))).when(e.root, |d| d.font_weight(FontWeight::SEMIBOLD))
            .children((1..e.depth + 1).map(|k| div().absolute().top_0().bottom_0().left(px(k as f32 * 12. + 1.)).w(px(1.)).bg(u.border.opacity(0.0)).group_hover("tree", |s| s.bg(u.border))))
            .child(div().w(px(16.)).flex_none().when(e.dir, |d| d.child(icon(if open { "chevron-down" } else { "chevron-right" }, 15., u.dim))))
            .when(!(e.root || e.dir && cx.global::<FileIcons>().font), |d| d.child(file_icon(cx, &name, e.dir.then_some(open))))
            .child(div().flex_1().min_w_0().truncate().when_some(st.filter(|_| !on || bad), |d, c| d.text_color(state_color(c, &u))).when(bad, |d| d.text_color(u.error)).child(SharedString::from(name)))
            .when_some(st, |d, c| d.child(div().flex_none().text_size(px(11.)).text_color(state_color(c, &u)).child(if c == '·' { "•".into() } else { c.to_string() })))
            .on_mouse_down(MouseButton::Right, cx.listener(move |w, e: &MouseDownEvent, window, cx| { cx.stop_propagation(); w.picked = Some(q.clone()); w.tree_menu(q.clone(), false, e.position, window, cx); }))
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
            ("backspace", Some(c)) if e.keystroke.modifiers.secondary(cx) => self.delete(c.path, window, cx),
            _ if e.keystroke.modifiers.secondary(cx) || e.keystroke.modifiers.control => return,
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
    fn tree_menu(&mut self, p: PathBuf, blank: bool, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let root = self.roots.contains(&p);
        let dir = if p.is_dir() { p.clone() } else { p.parent().unwrap_or(&p).to_path_buf() };
        let (d1, d2, d3) = (dir.clone(), dir.clone(), dir);
        let m = Items::default().when(p.is_file(), |m| { let (a, b) = (p.clone(), p.clone()); m.add("Open", move |w, window, cx| { w.open(&a, None, false, window, cx); }).add("Open to the Side", move |w, window, cx| w.open_beside(&b, window, cx)).line() })
            .add("New File…", move |w, window, cx| w.start_naming(d1.clone(), Some(false), window, cx)).add("New Folder…", move |w, window, cx| w.start_naming(d2.clone(), Some(true), window, cx)).line()
            .add("Open in Terminal", move |w, window, cx| w.terminal_in(&d3, window, cx));
        let m = self.path_items(m, &p).line();
        let m = if !blank && !root { let q = p.clone(); m.add("Rename…", move |w, window, cx| w.start_naming(q.clone(), None, window, cx)).add("Move to Trash", move |w, window, cx| w.delete(p.clone(), window, cx)) }
            else { m.add("Add Folder to Workspace…", |_, window, cx| window.dispatch_action(Box::new(AddFolder), cx)).when(root && self.roots.len() > 1, |m| m.add("Remove Folder from Workspace", move |w, window, cx| w.remove_root(&p, window, cx))) };
        self.open_menu(at, m, window, cx);
    }
    pub fn path_items(&self, m: Items, p: &Path) -> Items { let (q, r) = (p.to_path_buf(), p.to_path_buf()); m.when(p.is_file() && self.git.as_ref().is_some_and(|g| p.starts_with(&g.repo)), |m| m.add("File History", move |w, window, cx| w.show_past(crate::history::View::History, Some(r.clone()), window, cx))).add(if cfg!(target_os = "macos") { "Reveal in Finder" } else { "Show in Folder" }, move |_, _, cx| cx.reveal_path(&q)).copy("Copy Path", p.display().to_string()).copy("Copy Relative Path", self.relative(p)) }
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
            e.update(cx, |e, cx| { e.rules = r; e.server = None; e.helper = None; e.wind = None; e.lint = None; cx.notify(); });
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
        let want = match Want::new(&q, self.case, self.word, self.regex) { Ok(w) => w, Err(_) => { self.search_error = Some("This isn't a valid pattern".into()); return cx.notify(); } };
        self.searching = true;
        let globs = self.include.read(cx).text();
        let roots = self.roots.clone();
        let open: HashMap<PathBuf, String> = self.editors().iter().filter_map(|e| { let b = e.read(cx).buf.borrow(); if b.dirty() { Some((b.path.clone()?, b.rope.to_string())) } else { None } }).collect();
        let bg = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            bg.timer(Duration::from_millis(160)).await;
            if JOB.load(Ordering::Relaxed) != id { return; }
            let r = bg.spawn(async move { find_in(&roots, &globs, &want, &open, || JOB.load(Ordering::Relaxed) != id) }).await;
            let _ = this.update(cx, |w, cx| if w.search_job == id { w.searching = false; match r { Ok(v) => w.hits = Rc::new(v), Err(e) => w.search_error = Some(e) } cx.notify(); });
        }).detach();
        cx.notify();
    }
    fn replace_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Ok(want) = Want::new(&self.query.read(cx).text(), self.case, self.word, self.regex) else { return };
        let (with, roots, globs) = (self.replace.read(cx).text(), self.roots.clone(), self.include.read(cx).text());
        let mut files: Vec<PathBuf> = self.hits.iter().map(|h| h.path.clone()).collect();
        files.dedup();
        if files.is_empty() || self.replacing { return; }
        // More than the list can show: then it is done in every file that has any.
        let all = self.hits.len() >= HITS;
        let (ask, more) = if all { (format!("Replace all matches, more than {HITS}?"), "The list shows only the first of them. ") } else { (format!("Replace {} matches in {} files?", self.hits.len(), files.len()), "") };
        let ask = window.prompt(PromptLevel::Warning, &ask, Some(&format!("{more}Files are changed on disk. Undo works only in files that are open.")), &["Replace", "Cancel"], cx);
        let bg = cx.background_executor().clone();
        cx.spawn_in(window, async move |this, cx| {
            if ask.await != Ok(0) { return; }
            let Ok(open) = this.update(cx, |w, cx| {
                w.replacing = true;
                cx.notify();
                w.editors().iter().filter_map(|e| { let b = e.read(cx).buf.borrow(); if b.dirty() { b.path.clone() } else { None } }).collect::<HashSet<PathBuf>>()
            }) else { return };
            let want = std::sync::Arc::new(want);
            let (w2, with2) = (want.clone(), with.clone());
            let r = bg.spawn(async move {
                let files: Box<dyn Iterator<Item = PathBuf>> = if all { Box::new(walk(&roots, &globs).ok()?) } else { Box::new(files.into_iter()) };
                Some(each_file(files, usize::MAX, || false, |f| (0, swap_one(f, &w2, &with2, &open))))
            }).await.unwrap_or_default();
            let _ = this.update(cx, |w, cx| {
                w.replacing = false;
                let (mut n, mut files, mut bad) = (0, 0, vec![]);
                for s in r { match s {
                    // It keeps its other changes, and isn't saved for you.
                    Swapped::Open(p) => if let Some(e) = w.editors().into_iter().find(|e| e.read(cx).buf.borrow().path.as_ref() == Some(&p)) {
                        let (t, k) = want.swap(&e.read(cx).text(), &with);
                        if k > 0 { e.update(cx, |e, cx| e.reload(&t, cx)); e.read(cx).buf.borrow_mut().mark_unsaved(); (n, files) = (n + k, files + 1); }
                    },
                    Swapped::Done(k) => (n, files) = (n + k, files + 1),
                    Swapped::Bad(p) => bad.push(name_of(&p)),
                } }
                let more = bad.len().saturating_sub(5);
                bad.truncate(5);
                w.toast(format!("Replaced {n} matches in {files} files{}", if bad.is_empty() { String::new() } else { format!(". These couldn't be changed: {}{}", bad.join(", "), if more > 0 { format!(" and {more} more") } else { String::new() }) }), !bad.is_empty(), cx);
                w.check_disk(cx);
                w.search(cx);
            });
        }).detach();
    }
    /// What the language tools and tasks found, the files with the worst first. Hints are only shown in the text.
    pub fn problems(&self, u: &Ui, cx: &mut Context<Self>) -> AnyElement {
        let mut files: Vec<(u64, PathBuf, usize)> = self.diags.iter().filter_map(|(p, d)| { let d = d.iter().map(|d| d.severity).filter(|s| *s < 4); Some((d.clone().min()?, p.clone(), d.count())) }).collect();
        if files.is_empty() { return div().px(px(16.)).py(px(8.)).text_size(px(12.5)).text_color(u.dim).child("No problems found in open files").into_any_element(); }
        files.sort_unstable();
        // One row for each file, then its problems.
        let mut rows: Vec<(usize, Option<usize>)> = vec![];
        for (k, (_, p, _)) in files.iter().enumerate() {
            rows.push((k, None));
            if self.folded.contains(p) { continue; }
            let d = &self.diags[p];
            let mut of: Vec<usize> = (0..d.len()).filter(|i| d[*i].severity < 4).collect();
            of.sort_by_key(|i| (d[*i].severity, d[*i].start));
            rows.extend(of.into_iter().map(|i| (k, Some(i))));
        }
        uniform_list("problems", rows.len(), cx.processor(move |w: &mut Self, r: Range<usize>, _, cx| { let u = ui(cx); r.filter_map(|i| {
            let (k, at) = *rows.get(i)?;
            let (_, p, n) = files.get(k)?.clone();
            let base = div().id(("problem", i)).flex().items_center().h(px(23.)).mx(px(8.)).px(px(5.)).rounded(px(5.)).text_size(px(12.5)).hover(|s| s.bg(u.hover));
            let Some(x) = at else {
                let name = name_of(&p);
                return Some(base.gap(px(5.)).child(icon(if w.folded.contains(&p) { "chevron-right" } else { "chevron-down" }, 14., u.dim)).child(file_icon(cx, &name, None)).child(div().flex_none().child(SharedString::from(name))).child(div().min_w_0().truncate().text_size(px(11.5)).text_color(u.dim).child(SharedString::from(w.relative(p.parent().unwrap_or(&p))))).child(badge(n, &u))
                    .on_click(cx.listener(move |w, _, _, cx| { if !w.folded.remove(&p) { w.folded.insert(p.clone()); } cx.notify(); })));
            };
            let x = w.diags.get(&p)?.get(x)?;
            let (at, m) = (x.start, x.message.clone());
            let (ic, c) = match x.severity { 1 => ("error", u.error), 2 => ("warning", u.warn), _ => ("info", u.info) };
            Some(base.gap(px(7.)).pl(px(28.)).child(icon(ic, 14., c)).child(div().min_w_0().truncate().child(SharedString::from(m.lines().next().unwrap_or("").to_string()))).child(div().flex_none().text_color(u.dim).child(SharedString::from(format!("{} [Ln {}, Col {}]", x.source, at.0 + 1, at.1 + 1))))
                .on_mouse_down(MouseButton::Right, { let p = p.clone(); cx.listener(move |w, e: &MouseDownEvent, window, cx| {
                    let (p, q, t) = (p.clone(), p.clone(), m.clone());
                    let i = Items::default().add("Go to Problem", move |w, window, cx| { w.open(&p, Some(at), true, window, cx); }).copy("Copy Message", m.clone()).line()
                        .add("Fix with Claude", move |w, window, cx| { let t = format!("Fix this problem in @{} at line {}: {t}", w.relative(&q), at.0 + 1); w.ask_claude(t, window, cx) });
                    w.open_menu(e.position, i, window, cx);
                }) })
                .on_click(cx.listener(move |w, _, window, cx| { w.open(&p, Some(at), true, window, cx); })))
        }).map(wide).collect::<Vec<_>>() })).size_full().into_any_element()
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
            let (p2, line) = (h.path.clone(), (!head).then(|| h.text.trim().to_string()));
            let base = div().id(("hit", i)).on_mouse_down(MouseButton::Right, cx.listener(move |w, e: &MouseDownEvent, window, cx| { let p = p2.clone(); let m = Items::default().add("Open", move |w, window, cx| { w.open(&p, None, false, window, cx); }); let m = match &line { Some(t) => m.copy("Copy Line", t.clone()), None => m }; let m = w.path_items(m.line(), &p2); w.open_menu(e.position, m, window, cx); })).flex().items_center().gap(px(5.)).h(px(23.)).mx(px(5.)).px(px(5.)).rounded(px(5.)).text_size(px(12.5)).hover(|s| s.bg(u.hover));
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
        let note = if let Some(e) = &self.search_error { e.clone() } else if self.replacing { "Replacing…".into() } else if self.searching { "Searching…".into() } else if self.query.read(cx).text().is_empty() { String::new() } else if files == 0 { "Nothing found".into() } else { format!("{}{} results in {files} files", self.hits.len(), if self.hits.len() >= 5000 { "+" } else { "" }) };
        div().size_full().flex().flex_col().child(self.head("Search", u))
            .child(div().flex().flex_col().gap(px(6.)).px(px(12.)).pb(px(8.))
                .child(boxed(&self.query, u).flex().items_center().gap(px(1.)).child(div().flex_1()).child(flag("fc", "case-sensitive", "Match case", self.case).on_click(cx.listener(|w, _, _, cx| { w.case = !w.case; w.search(cx) }))).child(flag("fw", "whole-word", "Whole word", self.word).on_click(cx.listener(|w, _, _, cx| { w.word = !w.word; w.search(cx) }))).child(flag("fr", "regex", "Regular expression", self.regex).on_click(cx.listener(|w, _, _, cx| { w.regex = !w.regex; w.search(cx) }))))
                .child(div().flex().items_center().gap(px(4.)).child(boxed(&self.replace, u).flex_1().min_w_0()).child(button("ra", "replace-all", "Replace all", u).on_click(cx.listener(|w, _, window, cx| w.replace_all(window, cx)))))
                .child(boxed(&self.include, u)).when(!note.is_empty(), |d| d.child(div().text_size(px(12.)).text_color(if self.search_error.is_some() { u.error } else { u.dim }).child(SharedString::from(note)))))
            .child(div().flex_1().min_h_0().child(list))
    }

    // ---- source control ----

    pub fn do_commit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let push = std::mem::take(&mut self.after_commit);
        let Some(g) = &self.git else { return };
        let msg = self.commit.read(cx).text();
        if msg.trim().is_empty() { return self.toast("Write a message for the commit first", false, cx); }
        if g.staged.is_empty() && g.changes.is_empty() { return self.toast("There is nothing to commit", false, cx); }
        let go: Act = Rc::new(move |w, window, cx| { let done: Act = Rc::new(move |w, window, cx| { w.commit.clone().update(cx, |e, cx| e.set_text("", cx)); if push { w.push(window, cx) } else { w.toast("Committed", false, cx) } }); w.git_do(vec!["commit".into(), "-m".into(), msg.clone()], Some(done), window, cx) });
        if !g.staged.is_empty() { return go(self, window, cx); }
        let n = g.changes.len();
        let ask = window.prompt(PromptLevel::Info, "Nothing is staged. Commit every change?", Some(&if n == 1 { "1 file will be committed.".to_string() } else { format!("{n} files will be committed.") }), &["Commit All", "Cancel"], cx);
        cx.spawn_in(window, async move |this, cx| if ask.await == Ok(0) { let _ = this.update_in(cx, |w, window, cx| w.git_do(vec!["add".into(), "-A".into()], Some(go), window, cx)); }).detach();
    }
    fn discard(&mut self, mut v: Vec<(PathBuf, char)>, window: &mut Window, cx: &mut Context<Self>) {
        // Git gives nothing back as long as one of the files has conflicts.
        if v.len() > 1 { v.retain(|x| x.1 != '!'); }
        if v.is_empty() { return self.toast("These files have conflicts. Choose a side for each of them first.", false, cx); }
        let what = if v.len() == 1 { format!("Discard the changes in {}?", name_of(&v[0].0)) } else { format!("Discard the changes in {} files?", v.len()) };
        let ask = window.prompt(PromptLevel::Warning, &what, Some("Changes to tracked files can't be brought back. New files go to the Trash."), &["Discard", "Cancel"], cx);
        cx.spawn_in(window, async move |this, cx| if ask.await == Ok(0) {
            let _ = this.update_in(cx, |w, window, cx| w.git_work(true, move |repo| {
                let part = |new: bool| v.iter().filter(|x| (x.1 == 'U') == new).map(|x| x.0.clone()).collect::<Vec<_>>();
                trash_all(&part(true))?;
                crate::git::run_on(repo, &["restore"], &part(false))
            }, None, window, cx));
        }).detach();
    }
    fn git_side(&self, u: &Rc<Ui>, cx: &mut Context<Self>) -> AnyElement {
        let Some(g) = &self.git else {
            let any = !self.roots.is_empty();
            if any && self.git_of.as_ref() != Some(&self.roots) { return div().size_full().flex().flex_col().child(self.head("Source control", u)).child(div().px(px(16.)).text_color(u.dim).child("Reading changes…")).into_any_element(); }
            return div().size_full().flex().flex_col().child(self.head("Source control", u)).child(div().px(px(16.)).flex().flex_col().gap(px(12.)).child(div().text_color(u.dim).child(if any { "This folder isn't in a git repository." } else { "Open a folder to see its changes." })).when(any, |d| d.child(text_button("gi", "Initialize Repository", true, u).on_click(cx.listener(|w, _, _, cx| { if let Err(e) = crate::git::run(&w.roots[0], &["init"]) { w.toast(e.to_string(), true, cx); } w.refresh_git(cx); })))).child(text_button("gc", "Clone Repository…", !any, u).on_click(cx.listener(|w, _, window, cx| w.ask_clone(window, cx))))).into_any_element();
        };
        let clean = g.staged.is_empty() && g.changes.is_empty();
        // First what is staged, if anything is, then the other changes, each under a heading.
        let top = if g.staged.is_empty() { 0 } else { g.staged.len() + 1 };
        let list = uniform_list("changes", top + 1 + g.changes.len(), cx.processor(move |w: &mut Self, r: Range<usize>, _, cx| { let u = ui(cx); let Some(g) = &w.git else { return vec![] }; r.filter_map(|i| {
            let staged = i < top;
            let (all, at) = if staged { (&g.staged, i) } else { (&g.changes, i - top) };
            let n = all.len();
            let base = div().id(("change", i)).group("ch").flex().items_center().gap(px(5.)).h(px(24.)).mx(px(5.)).px(px(7.)).rounded(px(5.)).text_size(px(12.5));
            let hid = |d: Stateful<Div>| div().opacity(0.).group_hover("ch", |s| s.opacity(1.)).child(d.p(px(2.)));
            Some(match at {
                0 if staged => base.font_weight(FontWeight::MEDIUM).child("Staged").child(div().flex_1()).child(hid(button("ua", "remove", "Unstage all", &u)).on_mouse_down(MouseButton::Left, cx.listener(|w, _, window, cx| w.git_do(vec!["reset".into(), "-q".into()], None, window, cx)))).child(pill(n.to_string(), &u)),
                0 => base.font_weight(FontWeight::MEDIUM).child("Changes").child(div().flex_1()).child(hid(button("da", "discard", "Discard all", &u)).on_mouse_down(MouseButton::Left, cx.listener(|w, _, window, cx| if let Some(v) = w.git.as_ref().map(|g| g.changes.clone()).filter(|v| !v.is_empty()) { w.discard(v, window, cx) }))).child(hid(button("sa", "add", "Stage all", &u)).on_mouse_down(MouseButton::Left, cx.listener(|w, _, window, cx| w.git_do(vec!["add".into(), "-A".into()], None, window, cx)))).child(pill(n.to_string(), &u)),
                _ => {
                    let (p, c) = all.get(at - 1)?.clone();
                    let (f, name) = (p.to_string_lossy().into_owned(), name_of(&p));
                    let dir = p.parent().and_then(|d| d.strip_prefix(&g.repo).ok()).map(|d| d.to_string_lossy().into_owned()).unwrap_or_default();
                    let (f2, p2, p4) = (f.clone(), p.clone(), p.clone());
                    let (f3, p3) = (f.clone(), p.clone());
                    let base = base.on_mouse_down(MouseButton::Right, cx.listener(move |w, e: &MouseDownEvent, window, cx| {
                        let (a, b, d, f) = (p3.clone(), p3.clone(), p3.clone(), f3.clone());
                        let m = Items::default().when(c == '!', |m| { let (x, y) = (p3.clone(), p3.clone()); m.add("Accept All Current", move |w, window, cx| w.take_side(&x, true, window, cx)).add("Accept All Incoming", move |w, window, cx| w.take_side(&y, false, window, cx)).line() }).add_if(c != '!', "Open Changes", move |w, window, cx| w.open_diff(&a, staged, window, cx)).add_if(c != 'D', "Open File", move |w, window, cx| { w.open(&b, None, false, window, cx); }).line()
                            .add(if staged { "Unstage" } else { "Stage" }, { let p = p3.clone(); move |w, window, cx| if staged { w.git_do(vec!["reset".into(), "-q".into(), "--".into(), f.clone()], None, window, cx) } else { w.stage(&p, c, window, cx) } })
                            .when(!staged, |m| m.add("Discard Changes…", move |w, window, cx| w.discard(vec![(d.clone(), c)], window, cx))).line();
                        let m = w.path_items(m, &p3);
                        w.open_menu(e.position, m, window, cx);
                    }));
                    // The buttons lie over the end of the text, so that they take no room until they are wanted.
                    let acts = div().absolute().right(px(24.)).top_0().h_full().opacity(0.).group_hover("ch", |s| s.opacity(1.)).bg(u.side_bg).child(div().h_full().flex().items_center().gap(px(5.)).pl(px(5.)).bg(u.hover)
                        .when(!staged, |d| d.child(button("d", "discard", "Discard", &u).p(px(2.)).on_click(cx.listener(move |w, _, window, cx| { cx.stop_propagation(); w.discard(vec![(p2.clone(), c)], window, cx) }))))
                        .child(button("s", if staged { "remove" } else { "add" }, if staged { "Unstage" } else { "Stage" }, &u).p(px(2.)).on_click(cx.listener(move |w, _, window, cx| { cx.stop_propagation(); if staged { w.git_do(vec!["reset".into(), "-q".into(), "--".into(), f2.clone()], None, window, cx) } else { w.stage(&p4, c, window, cx) } }))));
                    base.relative().hover(|s| s.bg(u.hover)).child(file_icon(cx, &name, None)).child(div().min_w_0().truncate().when(c == 'D', |d| d.line_through()).child(SharedString::from(name))).child(div().flex_1().min_w_0().truncate().text_size(px(11.)).text_color(u.dim).child(SharedString::from(dir)))
                        .child(div().flex_none().w(px(14.)).text_center().text_size(px(11.5)).font_weight(FontWeight::MEDIUM).text_color(state_color(c, &u)).child(c.to_string())).child(acts).on_click(cx.listener(move |w, _, window, cx| w.open_diff(&p, staged, window, cx)))
                }
            })
        }).map(wide).collect::<Vec<_>>() })).size_full();
        let (up, view, doing) = (g.upstream, self.past.view, g.doing);
        div().size_full().flex().flex_col()
            .child(self.head("Source control", u).child(button("pl", "repo-pull", "Pull", u).on_click(cx.listener(|w, _, window, cx| w.pull(&["--ff-only"], window, cx))))
                .child(button("ps", if up { "repo-push" } else { "cloud-upload" }, if up { "Push" } else { "Publish branch" }, u).on_click(cx.listener(|w, _, window, cx| w.push(window, cx)))).child(button("rf", "refresh", "Refresh", u).on_click(cx.listener(|w, _, _, cx| { w.refresh_git(cx); w.load_past(false, cx) })))
                .child(button("gm", "ellipsis", "More", u).on_click(cx.listener(|w, e: &ClickEvent, window, cx| w.git_menu(e.position(), window, cx)))))
            .child(self.past_tabs(u, cx)).when_some(doing, |d, x| d.child(self.doing_view(x, u, cx)))
            .map(|d| if view != crate::history::View::Changes { d.child(div().flex_1().min_h_0().child(self.past_list(u, cx))) } else { d
                .child(div().flex().flex_col().gap(px(7.)).px(px(12.)).pb(px(10.)).child(boxed(&self.commit, u)).child(div().flex().gap(px(1.)).child(text_button("cm", if self.git_busy > 0 { "Working…" } else { "Commit" }, true, u).flex_1().rounded_r(px(0.)).when(clean, |d| d.opacity(0.5)).on_click(cx.listener(|w, _, window, cx| if w.git_busy == 0 { w.do_commit(window, cx) })))
                    .child(div().id("cmore").flex().items_center().justify_center().w(px(26.)).h(px(28.)).rounded_r(px(7.)).bg(u.button).hover({ let h = u.button_hover; move |s| s.bg(h) }).child(icon("chevron-down", 13., u.button_fg)).tooltip(tip("More ways to commit")).on_click(cx.listener(|w, e: &ClickEvent, window, cx| w.git_menu(e.position(), window, cx))))))
                .child(div().flex_1().min_h_0().child(list)) }).into_any_element()
    }

    // ---- extensions ----

    pub fn find_extensions(&mut self, cx: &mut Context<Self>) {
        self.ext_job += 1;
        let job = self.ext_job;
        let q = self.ext_query.read(cx).text().trim().to_string();
        let (zed, kind) = (self.zed.on, self.zed.kind);
        if q.is_empty() && !zed { self.found.clear(); self.ext_busy = None; return cx.notify(); }
        self.ext_busy = Some(if q.is_empty() { "Loading Zed's list…" } else { "Searching…" }.into());
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(if q.is_empty() { 0 } else { 350 })).await;
            if this.update(cx, |w, _| w.ext_job != job).unwrap_or(true) { return; }
            let r = cx.background_spawn(async move { if zed { crate::zed::search(&q, kind) } else { extensions::search(&q) } }).await;
            let _ = this.update(cx, |w, cx| if w.ext_job == job { w.ext_busy = match r { Ok(v) => { let e = v.is_empty(); w.found = v; if zed { w.zed_facts(); w.zed_top.scroll_to_item(0, ScrollStrategy::Top); } else { w.look_up(job, cx); } e.then(|| "Nothing found".into()) } Err(_) => { w.found.clear(); Some(if zed { "Zed's list can't be reached" } else { "The marketplace can't be reached" }.into()) } }; cx.notify(); });
        }).detach();
        cx.notify();
    }
    /// Finds the icon of each result and whether it is supported, a few at a time.
    fn look_up(&mut self, job: u64, cx: &mut Context<Self>) {
        let todo: std::collections::VecDeque<Found> = self.found.iter().filter(|f| !self.facts.contains_key(&f.id.to_lowercase())).cloned().collect();
        let todo = Rc::new(std::cell::RefCell::new(todo));
        for _ in 0..6 {
            let todo = todo.clone();
            cx.spawn(async move |this, cx| loop {
                let Some(f) = todo.borrow_mut().pop_front() else { return };
                let id = f.id.to_lowercase();
                let r = cx.background_spawn(async move { extensions::look(&f) }).await;
                let Ok(true) = this.update(cx, |w, cx| { w.facts.insert(id, r); cx.notify(); w.ext_job == job }) else { return };
            }).detach();
        }
    }
    /// Zed's list says by itself what most of them are.
    fn zed_facts(&mut self) { for f in &self.found { if let Some(ok) = crate::zed::fits(&f.id) { self.facts.insert(f.id.clone(), extensions::Facts { ok: Some(ok), icon: None }); } } }
    /// Looks into those on the screen that the list says nothing about.
    fn zed_look(&mut self, r: Range<usize>, cx: &mut Context<Self>) {
        for f in self.found.get(r).unwrap_or(&[]).to_vec() {
            if self.facts.contains_key(&f.id) { continue; }
            self.facts.insert(f.id.clone(), Default::default());
            cx.spawn(async move |this, cx| { let id = f.id.clone(); let r = cx.background_spawn(async move { crate::zed::look(&f) }).await; let _ = this.update(cx, |w, cx| { w.facts.insert(id, r); cx.notify(); }); }).detach();
        }
    }
    fn pick_list(&mut self, zed: bool, kind: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        if zed != self.zed.on { self.found.clear(); }
        self.zed = crate::zed::Shelf { on: zed, kind };
        self.ext_query.clone().update(cx, |e, cx| { e.placeholder = if zed { "Search Zed's extensions" } else { "Search the marketplace" }.into(); cx.notify(); });
        window.focus(&self.ext_query.focus_handle(cx), cx);
        self.find_extensions(cx);
    }
    /// What Kalpa's own library has, to show where nothing is searched for.
    pub fn look_at_library(&mut self, cx: &mut Context<Self>) {
        let work = cx.background_spawn(async { crate::library::all() });
        cx.spawn(async move |this, cx| if let Ok(v) = work.await { let _ = this.update(cx, |w, cx| { for e in v.iter() { w.facts.entry(e.id.clone()).or_default().ok = Some(true); } w.shelf = v.iter().map(|e| e.found()).collect(); cx.notify(); }); }).detach();
    }
    pub fn find_and_show(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        let (name, work) = (id.clone(), cx.background_spawn(async move { extensions::find(&id) }));
        cx.spawn_in(window, async move |this, cx| { let r = work.await; let _ = this.update_in(cx, |w, window, cx| match r { Ok(f) => w.show_extension(f, window, cx), Err(e) => w.toast(format!("{name} can't be shown: {e}"), true, cx) }); }).detach();
    }
    /// The same for the ones that are installed, from what is on this Mac.
    pub fn look_at_installed(&mut self, cx: &mut Context<Self>) {
        let v: Vec<Rc<Extension>> = cx.global::<Installed>().0.iter().filter(|e| !e.builtin && !self.facts.contains_key(&e.id())).cloned().collect();
        cx.spawn(async move |this, cx| for e in v { let r = extensions::look_installed(&e); if this.update(cx, |w, cx| { w.facts.insert(e.id(), r); cx.notify(); }).is_err() { return; } cx.background_executor().timer(Duration::from_millis(1)).await; }).detach();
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
    /// Opens a ticket for an extension that doesn't work here: the one somebody made before, or else a new one.
    fn ask_for(&mut self, f: Found, cx: &mut Context<Self>) {
        if self.ticket.is_some() { return; }
        self.ticket = Some(f.id.clone());
        cx.notify();
        let id = f.id.clone();
        let look = cx.background_spawn(async move { crate::ticket::asked(&id) });
        // Without an answer it is a new one: that somebody asked before is only good to know.
        let late = cx.background_executor().timer(std::time::Duration::from_secs(6));
        cx.spawn(async move |this, cx| {
            let found = match futures::future::select(look, late).await { futures::future::Either::Left((r, _)) => r, _ => None };
            let _ = this.update(cx, |w, cx| {
                w.ticket = None;
                if found.is_some() { w.toast(format!("Someone has asked for {} already. Add a thumbs up to their ticket so that it counts.", f.name), false, cx); }
                crate::ticket::open(&found.unwrap_or_else(|| crate::ticket::new(&f)), cx);
                cx.notify();
            });
        }).detach();
    }
    fn show_extension(&mut self, f: Found, window: &mut Window, cx: &mut Context<Self>) {
        let id = f.id.to_lowercase();
        if crate::library::known(&id).is_some() { self.facts.entry(id.clone()).or_default().ok = Some(true); }
        if !self.facts.contains_key(&id) && !f.manifest_url.is_empty() {
            let (g, id) = (f.clone(), id.clone());
            let work = cx.background_spawn(async move { extensions::look(&g) });
            cx.spawn(async move |this, cx| { let r = work.await; let _ = this.update(cx, |w, cx| { w.facts.insert(id, r); cx.notify(); }); }).detach();
        }
        if self.details.get(&id).is_none_or(|d| d.failed) {
            // Only the pages that are open keep what they show.
            let open: Vec<String> = self.groups.iter().flat_map(|g| &g.tabs).filter_map(|t| if let Tab::Extension(f) = t { Some(f.id.to_lowercase()) } else { None }).collect();
            self.details.retain(|k, _| open.contains(k));
            let here = Self::installed(&f.id, cx).map(|e| extensions::details_installed(&e));
            let real = f.id.clone();
            let work = cx.background_spawn(async move { extensions::details(&real) });
            cx.spawn(async move |this, cx| {
                let d = work.await.ok().or(here).unwrap_or_else(|| Details { failed: true, ..Default::default() });
                let pics: Vec<String> = d.readme.iter().filter_map(|p| if let Piece::Picture(u) = p { Some(u.clone()) } else { None }).take(12).collect();
                if this.update(cx, |w, cx| { w.details.insert(id.clone(), d); cx.notify(); }).is_err() { return; }
                for u in pics {
                    let v = u.clone();
                    let Ok(p) = cx.background_spawn(async move { extensions::readme_picture(&v) }).await else { continue };
                    let Ok(true) = this.update(cx, |w, cx| { cx.notify(); w.details.get_mut(&id).map(|d| d.pictures.insert(u, p)).is_some() || w.details.contains_key(&id) }) else { return };
                }
            }).detach();
        }
        self.show(Tab::Extension(f), window, cx);
    }
    fn ext_side(&self, u: &Rc<Ui>, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let mine: Vec<Found> = cx.global::<Installed>().0.iter().filter(|e| !e.builtin).map(|e| Found { id: e.id(), name: e.name(), publisher: if crate::library::ours(&e.id()) { "Kalpa".into() } else if crate::zed::theirs(&e.id()) { e.text("author") } else { e.text("publisher") }, about: e.text("description"), downloads: 0, version: e.text("version"), manifest_url: String::new(), download: String::new(), icon: None }).collect();
        let (zed, kind) = (self.zed.on, self.zed.kind);
        let asked = zed || !self.ext_query.read(cx).text().trim().is_empty();
        let list = if zed { vec![] } else if asked { self.found.clone() } else { mine };
        let none = list.is_empty() && !asked;
        // Under what is installed: what else Kalpa's library has.
        let own = list.len();
        let mut list = list;
        if !asked { list.extend(self.shelf.iter().filter(|f| Self::installed(&f.id, cx).is_none()).cloned()); }
        let chip = |t: &'static str, on: bool, u: &Ui| { let (h, a) = (u.hover, u.active); div().id(t).px(px(9.)).py(px(3.)).rounded(px(12.)).border_1().border_color(if on { u.accent } else { u.input_border }).text_size(px(12.)).when(on, |d| d.bg(a)).when(!on, |d| d.hover(move |s| s.bg(h))).child(t) };
        let half = |t: &'static str, on: bool, u: &Ui| { let h = u.hover; div().id(t).flex_1().flex().justify_center().py(px(4.)).rounded(px(5.)).text_size(px(12.)).map(|d| if on { d.bg(u.active).text_color(u.active_fg).font_weight(FontWeight::MEDIUM) } else { d.text_color(u.dim).hover(move |s| s.bg(h)) }).child(t) };
        div().size_full().flex().flex_col().child(self.head("Extensions", u).child(button("vi", "cloud-download", "Import from VS Code", u).on_click(|_, w, cx| w.dispatch_action(Box::new(ImportVsCode), cx))).child(button("vx", "package", "Install from a .vsix file", u).on_click(|_, w, cx| w.dispatch_action(Box::new(InstallVsix), cx))))
            .child(div().px(px(12.)).pb(px(8.)).flex().flex_col().gap(px(8.)).child(boxed(&self.ext_query, u))
                .child(div().flex().gap(px(2.)).p(px(2.)).rounded(px(7.)).border_1().border_color(u.input_border).child(half("VS Code", !zed, u).on_click(cx.listener(|w, _, window, cx| if w.zed.on { w.pick_list(false, "", window, cx) }))).child(half("Zed", zed, u).on_click(cx.listener(|w, _, window, cx| if !w.zed.on { w.pick_list(true, "", window, cx) }))))
                .when(zed, |d| d.child(div().flex().flex_wrap().gap(px(6.)).children([("All", ""), ("Themes", "themes"), ("Icons", "icon-themes"), ("Snippets", "snippets")].map(|(t, k)| chip(t, k == kind, u).on_click(cx.listener(move |w, _, window, cx| w.pick_list(true, k, window, cx)))))))
                .when_some(self.ext_busy.clone(), |d, t| d.child(div().text_size(px(12.)).text_color(u.dim).child(SharedString::from(t))))
                .when(!asked, |d| d.child(div().flex().gap(px(6.)).children(["Themes", "Icons", "Snippets"].map(|t| chip(t, false, u).on_click(cx.listener(move |w, _, _, cx| { let q = match t { "Icons" => "icon theme", "Themes" => "theme", _ => "snippets" }; w.ext_query.clone().update(cx, |e, cx| e.set_text(q, cx)); w.find_extensions(cx); })))))))
            .when(none, |d| d.child(div().px(px(16.)).text_size(px(12.5)).text_color(u.dim).child("Nothing is installed yet. VS Code extensions with themes, icons, snippets or languages work here, and so do some that run code. A badge says which.")))
            .when(zed, |d| d.child(uniform_list("zed", self.found.len(), cx.processor(|w: &mut Self, r: Range<usize>, _, cx| { let u = ui(cx); w.zed_look(r.clone(), cx); r.filter_map(|i| { let f = w.found.get(i)?.clone(); Some(w.ext_row(i, f, true, &u, cx)) }).collect::<Vec<_>>() })).track_scroll(&self.zed_top).flex_1().min_h_0().px(px(6.))))
            .when(!zed, |d| d.child(div().id("exts").flex_1().min_h_0().overflow_y_scroll().px(px(6.)).children(list.into_iter().enumerate().flat_map(|(i, f)| {
                let title = (i == own && !asked).then(|| div().px(px(8.)).pt(px(14.)).pb(px(4.)).text_size(px(12.)).font_weight(FontWeight::SEMIBOLD).text_color(u.dim).child("From Kalpa's library").into_any_element());
                title.into_iter().chain([self.ext_row(i, f, asked, u, cx)])
            }))))
    }
    fn ext_row(&self, i: usize, f: Found, asked: bool, u: &Rc<Ui>, cx: &mut Context<Self>) -> AnyElement {
        let has = Self::installed(&f.id, cx).is_some();
        let ok = self.facts.get(&f.id.to_lowercase()).and_then(|x| x.ok);
        let (g, h, k, t) = (f.clone(), f.clone(), f.clone(), f.clone());
        let row = div().id(("ext", i)).w_full().flex().gap(px(10.)).p(px(8.)).rounded(px(8.)).hover(|s| s.bg(u.hover)).child(self.tile(&f.id, &f.name, 40., u))
            .child(div().flex_1().min_w_0().flex().flex_col().gap(px(2.)).child(div().truncate().font_weight(FontWeight::MEDIUM).child(SharedString::from(f.name.clone()))).child(div().truncate().text_size(px(12.)).text_color(u.dim).child(SharedString::from(f.about.clone())))
                .child(div().flex().items_center().gap(px(8.)).text_size(px(11.5)).text_color(u.dim).child(div().flex_1().min_w_0().truncate().child(SharedString::from(f.publisher.clone()))).when(f.downloads > 0, |d| d.child(icon("cloud-download", 11., u.dim)).child(SharedString::from(count(f.downloads)))))
                .child(div().flex().items_center().h(px(22.)).children(ok.map(|ok| verdict(ok, u))).child(div().flex_1()).when(!has && ok == Some(true) && !matches!(extensions::support(&f.id, &Value::Null), Support::Server(..)), |d| d.child(text_button("i", "Install", true, u).h(px(20.)).px(px(8.)).text_size(px(11.5)).on_click(cx.listener(move |w, _, _, cx| { cx.stop_propagation(); w.install(g.clone(), cx) })))).when(has && asked, |d| d.child(div().text_size(px(11.5)).text_color(u.dim).child("Installed")))))
            .on_mouse_down(MouseButton::Right, cx.listener(move |w, e: &MouseDownEvent, window, cx| { let (a, t, id) = (k.clone(), t.clone(), k.id.clone()); let m = Items::default().add("Show Details", move |w, window, cx| w.show_extension(a.clone(), window, cx)).when(ok == Some(false), |m| m.add("Ask for Support on GitHub", move |w, _, cx| w.ask_for(t.clone(), cx))).copy("Copy Extension ID", k.id.clone()).when(has, |m| m.line().add("Uninstall", move |w, _, cx| w.uninstall(&id, cx))); w.open_menu(e.position, m, window, cx); }))
            .on_click(cx.listener(move |w, _, window, cx| w.show_extension(h.clone(), window, cx)));
        row.into_any_element()
    }
    fn tile(&self, id: &str, name: &str, size: f32, u: &Ui) -> AnyElement {
        if let Some(p) = self.facts.get(&id.to_lowercase()).and_then(|f| f.icon.clone()) { return img(p).flex_none().size(px(size)).object_fit(ObjectFit::Contain).into_any_element(); }
        let k = name.bytes().map(|b| b as usize).sum::<usize>() % 6 + 1; let c = u.ansi[k]; div().flex_none().size(px(size)).rounded(px(size * 0.24)).bg(c.opacity(0.2)).text_color(c).flex().items_center().justify_center().text_size(px(size * 0.46)).line_height(px(size)).font_weight(FontWeight::SEMIBOLD).child(name.chars().find(|c| c.is_alphanumeric()).unwrap_or('E').to_uppercase().to_string()).into_any_element()
    }
    pub fn extension_page(&self, f: &Found, u: &Rc<Ui>, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let mine = Self::installed(&f.id, cx);
        let key = f.id.to_lowercase();
        let ok = self.facts.get(&key).and_then(|x| x.ok);
        let d = self.details.get(&key);
        // These come as programs of their own, which Kalpa Code talks to without the extension.
        let program = if let Support::Server(b, on) = extensions::support(&f.id, &Value::Null) { Some((b, on)) } else { None };
        let themes: Vec<String> = mine.as_ref().map(|e| e.contrib("themes").iter().map(|t| e.nls(t["label"].as_str().unwrap_or(""))).collect()).unwrap_or_default();
        let icons: Vec<(String, String)> = mine.as_ref().map(|e| e.contrib("iconThemes").iter().map(|t| (t["id"].as_str().unwrap_or("").into(), e.nls(t["label"].as_str().unwrap_or("")))).collect()).unwrap_or_default();
        let (g, id, t) = (f.clone(), f.id.clone(), f.clone());
        let asking = self.ticket.as_ref() == Some(&f.id);
        let downloads = d.map_or(0, |d| d.downloads).max(f.downloads);
        let head = |t: &'static str| div().text_size(px(14.)).font_weight(FontWeight::SEMIBOLD).pb(px(6.)).border_b_1().border_color(u.border).child(t);
        let link = |id: &'static str, t: &'static str, url: String| div().id(id).text_color(u.link).cursor_pointer().hover(|s| s.underline()).child(t).on_click(move |_, _, cx| cx.open_url(&url));
        let fact = |k: &'static str, v: String| (!v.is_empty()).then(|| div().flex().gap(px(10.)).child(div().w(px(82.)).flex_none().text_color(u.dim).child(k)).child(div().flex_1().min_w_0().child(SharedString::from(v))));
        let own = crate::library::ours(&f.id);
        let (site, registry) = if crate::zed::theirs(&f.id) { ("Zed page", crate::zed::page(&f.id)) } else if own { ("Web page", format!("{}/extensions/{key}", crate::library::SITE)) } else { ("Open VSX page", f.id.split_once('.').map(|(a, b)| format!("https://open-vsx.org/extension/{a}/{b}")).unwrap_or_default()) };
        let fresh = (mine.is_some() && crate::library::stale(&f.id)).then(|| f.clone());
        let readme: Vec<AnyElement> = match d {
            None => vec![div().text_color(u.dim).child("Loading details…").into_any_element()],
            Some(d) if d.failed => vec![div().text_color(u.dim).child("The details can't be loaded. Check the connection and open this page again.").into_any_element()],
            Some(d) if d.readme.is_empty() => vec![div().text_color(u.dim).child("This extension has no readme.").into_any_element()],
            Some(d) => d.readme.iter().enumerate().filter_map(|(i, p)| match p {
                Piece::Text(b) => Some(markdown::view(900 + i, b, cx).into_any_element()),
                // Pictures are kept at twice the size for sharp screens, but small ones are shown as they are.
                Piece::Picture(p) => d.pictures.get(p).map(|(p, w, _)| div().w_full().flex().child(img(p.clone()).max_w_full().w(px(w.min(620.))).object_fit(ObjectFit::Contain)).into_any_element()),
            }).collect(),
        };
        let leave = (mine.is_some() && (extensions::needs_leave(&f.id) || crate::kit::asks(&f.id))).then(|| (f.id.clone(), extensions::leave(&f.id) == Some(true)));
        div().image_cache(retain_all("extpics")).id("extpage").size_full().overflow_y_scroll().child(div().p(px(30.)).max_w(px(1040.)).flex().flex_col().gap(px(22.))
            .child(div().flex().gap(px(22.)).child(self.tile(&f.id, &f.name, 96., u)).child(div().flex_1().min_w_0().flex().flex_col().gap(px(6.)).child(div().flex().flex_wrap().items_center().gap(px(10.)).child(div().text_size(px(24.)).line_height(px(30.)).font_weight(FontWeight::SEMIBOLD).child(SharedString::from(f.name.clone()))).children(ok.map(|ok| verdict(ok, u))))
                .child(div().flex().flex_wrap().items_center().gap(px(12.)).text_color(u.dim).child(SharedString::from(f.publisher.clone())).when(downloads > 0, |x| x.child(div().flex().items_center().gap(px(4.)).child(icon("cloud-download", 13., u.dim)).child(SharedString::from(count(downloads))))).children(d.and_then(|d| d.rating).map(|r| div().flex().items_center().gap(px(4.)).child(icon("star-full", 13., u.warn)).child(format!("{r:.1}")))).child(SharedString::from(format!("v{}", f.version))))
                .child(SharedString::from(f.about.clone()))
                .child(div().flex().items_center().gap(px(10.)).mt(px(4.)).children(if mine.is_some() { Some(text_button("un", "Uninstall", false, u).on_click(cx.listener(move |w, _, _, cx| w.uninstall(&id, cx)))) } else if ok == Some(true) && program.is_none() { Some(text_button("in", "Install", true, u).on_click(cx.listener(move |w, _, _, cx| w.install(g.clone(), cx)))) } else { None })
                    .when(ok == Some(false), |d| d.child(text_button("ask", if asking { "Opening GitHub…" } else { "Ask for support" }, false, u).on_click(cx.listener(move |w, _, _, cx| w.ask_for(t.clone(), cx)))).child(div().flex_1().min_w_0().text_size(px(12.)).text_color(u.dim).child("Opens a ticket on GitHub for you to check and send")))
                    .children(fresh.map(|f| text_button("fresh", "Update", true, u).on_click(cx.listener(move |w, _, _, cx| w.install(f.clone(), cx)))))
                    .children(leave.map(|(id, yes)| text_button(("leave", yes as usize), if yes { "Stop allowing" } else { "Allow" }, !yes, u).tooltip(tip(if yes { "It no longer runs until you allow it again" } else { "Then it can change your files, start programs and use the network" })).on_click(cx.listener(move |w, _, _, cx| w.change_leave(&id, !yes, cx)))))
                    .children(program.map(|(b, on)| div().text_size(px(12.)).text_color(u.dim).child(if on { format!("Built in, using {b} on this Mac") } else { format!("Built in. Install {b} on this Mac to use it") }))))))
            .when(!themes.is_empty(), |d| d.child(div().flex().flex_col().gap(px(8.)).child(div().font_weight(FontWeight::SEMIBOLD).child("Color themes")).child(div().flex().flex_wrap().gap(px(7.)).children(themes.into_iter().enumerate().map(|(i, t)| text_button(("th", i), t.clone(), false, u).on_click(cx.listener(move |w, _, _, cx| { Settings::set(cx, "workbench.colorTheme", json!(t)); w.reload_settings(cx); })))))))
            .when(!icons.is_empty(), |d| d.child(div().flex().flex_col().gap(px(8.)).child(div().font_weight(FontWeight::SEMIBOLD).child("File icons")).child(div().flex().flex_wrap().gap(px(7.)).children(icons.into_iter().enumerate().map(|(i, (id, t))| text_button(("it", i), t, false, u).on_click(cx.listener(move |w, _, _, cx| { Settings::set(cx, "workbench.iconTheme", json!(id)); w.reload_settings(cx); })))))))
            .child(div().flex().flex_wrap().items_start().gap(px(34.))
                .child(div().flex_1().min_w(px(320.)).flex().flex_col().gap(px(12.)).child(head("Details")).children(readme))
                .child(div().w(px(230.)).flex_none().flex().flex_col().gap(px(22.)).text_size(px(12.5))
                    .children(d.filter(|d| !d.categories.is_empty()).map(|d| div().flex().flex_col().gap(px(9.)).child(head("Categories")).child(div().flex().flex_wrap().gap(px(6.)).children(d.categories.iter().map(|c| div().px(px(8.)).py(px(2.)).rounded(px(5.)).border_1().border_color(u.border).child(SharedString::from(c.clone())))))))
                    .child(div().flex().flex_col().gap(px(7.)).child(head("Resources")).child(link("rg", site, registry)).children(d.and_then(|d| d.repo.clone()).map(|r| link("rp", "Repository", r))))
                    .child(div().flex().flex_col().gap(px(7.)).child(head("More info")).children(fact("Identifier", f.id.clone())).children(fact("Version", f.version.clone())).children(fact("Updated", d.map(|d| d.updated.clone()).unwrap_or_default())).children(fact("Licence", d.map(|d| d.license.clone()).unwrap_or_default()))))))
    }

    // ---- settings ----

    pub fn settings(&self, u: &Rc<Ui>, _: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let s = Settings::get(cx);
        let row = |t: &'static str, d: &'static str| div().flex().items_center().gap(px(20.)).py(px(11.)).border_b_1().border_color(u.border).child(div().flex_1().min_w_0().child(div().child(t)).when(!d.is_empty(), |x| x.child(div().text_size(px(12.)).text_color(u.dim).child(d))));
        let set = |k: &'static str, v: Value| cx.listener(move |_: &mut Self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>| { Settings::set(cx, k, v.clone()); cx.refresh_windows(); });
        let toggle = |k: &'static str, or: bool| { let on = s.bool(k, or); div().id(k).flex_none().w(px(36.)).h(px(21.)).p(px(2.)).rounded(px(11.)).bg(if on { u.accent } else { u.input_border }).child(div().size(px(17.)).rounded_full().bg(white()).ml(px(if on { 15. } else { 0. }))).on_click(set(k, if on == or { json!(!on) } else { Value::Null })) };
        let step = |k: &'static str, or: f64, lo: f64, hi: f64| { let n = s.num(k, or); div().flex().flex_none().items_center().gap(px(3.)).child(button(SharedString::from(format!("{k}-")), "remove", "Less", u).on_click(set(k, json!((n - 1.).max(lo))))).child(div().w(px(30.)).text_center().child(format!("{n}"))).child(button(SharedString::from(format!("{k}+")), "add", "More", u).on_click(set(k, json!((n + 1.).min(hi))))) };
        let choice = |k: &'static str, or: &'static str, opts: &[(&'static str, &'static str)]| { let now = s.str(k, or).to_string(); div().flex().flex_none().p(px(2.)).rounded(px(8.)).bg(u.input_bg).border_1().border_color(u.input_border).children(opts.iter().map(|(v, t)| div().id(SharedString::from(format!("{k}{v}"))).px(px(10.)).py(px(2.)).rounded(px(6.)).text_size(px(12.)).when(*v == now, |d| d.bg(u.active).text_color(u.active_fg)).child(*t).on_click(set(k, json!(v))))) };
        let group = |t: &'static str| div().mt(px(26.)).mb(px(2.)).text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).child(t);
        div().id("settings").size_full().overflow_y_scroll().child(div().max_w(px(760.)).mx_auto().px(px(32.)).py(px(28.))
            .child(div().flex().items_center().child(div().flex_1().text_size(px(24.)).line_height(px(30.)).font_weight(FontWeight::SEMIBOLD).child("Settings")).child(text_button("sj", "Open settings.json", false, u).on_click(|_, w, cx| w.dispatch_action(Box::new(OpenSettingsFile), cx))))
            .child(row("Keyboard shortcuts", "").child(text_button("sk", "Open…", false, u).on_click(|_, w, cx| w.dispatch_action(Box::new(OpenKeys), cx))))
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
            .child(row("Color brackets by depth", "").child(toggle("editor.bracketPairColorization.enabled", true)))
            .child(row("Suggestions while typing", "").child(toggle("editor.quickSuggestions", true)))
            .child(row("Close brackets for me", "").child(choice("editor.autoClosingBrackets", "always", &[("always", "On"), ("never", "Off")])))
            .child(group("Files"))
            .child(row("Auto save", "Save a moment after you stop typing").child(choice("files.autoSave", "off", &[("off", "Off"), ("afterDelay", "On")])))
            .child(row("Format on save", "With an extension like Prettier, or a language server").child(toggle("editor.formatOnSave", false)))
            .child(row("Trim spaces at line ends on save", "").child(toggle("files.trimTrailingWhitespace", false)))
            .child(row("End files with a new line", "").child(toggle("files.insertFinalNewline", false)))
            .child(group("Tools"))
            .child(row("Language servers", "Errors, completion and go to definition. A server can use much more memory than the editor. Rust's starts with the project, the others with their first file, and each stops when you close its last file.").child(toggle("kalpa.languageServers", true)))
            .child(row("Offer to install language tools", "For TypeScript, JavaScript, Python and HTML. To install one yourself, run Install Language Tools from the command palette.").child(toggle("kalpa.offerLanguageTools", true)))
            .child(row("Fix problems with Claude", "A card in the editor with the file's errors and warnings, while Claude Code is signed in. Claude gets the file when you press a button on it.").child(toggle("kalpa.problemsCard", true)))
            .child(row("Look for new versions of Kalpa Code", "Once a day. It asks before it downloads one.").child(toggle("kalpa.checkForUpdates", true)))
            .child(row("Update extensions by themselves", "The ones from Kalpa's library").child(toggle("extensions.autoUpdate", true)))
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
        let re = Want::new("hello", false, false, false).unwrap();
        let v = find_in(&[d.clone()], "", &re, &HashMap::new(), || false).unwrap();
        assert_eq!(v.iter().map(|h| (name_of(&h.path), h.line, h.col, &h.text[h.mark.clone()])).collect::<Vec<_>>(), vec![("a.rs".into(), 1, 10, "hello"), ("b.txt".into(), 0, 0, "Hello")]);
        assert_eq!(find_in(&[d.clone()], "*.txt", &re, &HashMap::new(), || false).unwrap().len(), 1);
        let open = HashMap::from([(d.join("a.rs"), "nothing".to_string())]);
        assert_eq!(find_in(&[d.clone()], "", &re, &open, || false).unwrap().len(), 1);
        // Line by line, whatever the lines end with.
        std::fs::write(d.join("a.rs"), "one x\r\n\r\n  x two\r\nx\r\n").unwrap();
        let at = |q: &str| find_in(&[d.clone()], "a.rs", &Want::new(q, true, false, true).unwrap(), &HashMap::new(), || false).unwrap().iter().map(|h| (h.line, h.col, h.len)).collect::<Vec<_>>();
        assert_eq!((at("x$"), at("^x"), at(r"x\s+x"), at("x|w*")), (vec![(0, 4, 1), (3, 0, 1)], vec![(3, 0, 1)], vec![], vec![(0, 4, 1), (2, 2, 1), (2, 5, 1), (3, 0, 1)]));
        // As many as can be shown, from the start and in order.
        for i in 0..60 { std::fs::write(d.join(format!("sub/{i:02}.txt")), "y\n".repeat(100)).unwrap(); }
        let v = find_in(&[d.clone()], "", &Want::new("y", false, false, false).unwrap(), &HashMap::new(), || false).unwrap();
        assert_eq!((v.len(), name_of(&v[0].path), v[199].line, name_of(&v[4999].path)), (5000, "00.txt".into(), 99, "49.txt".into()));
        // A pattern that names a line end goes over it.
        assert_eq!(find_in(&[d.clone()], "a.rs", &Want::new(r"x\r\n", true, false, true).unwrap(), &HashMap::new(), || false).unwrap().iter().map(|h| (h.line, h.col, h.len, h.mark.clone(), &*h.text)).collect::<Vec<_>>(), [(0, 4, 3, 4..5, "one x"), (3, 0, 3, 0..1, "x")]);
        assert_eq!((files_in(&d, false).len(), &files_in(&d, true)[63..]), (63, &["sub/b.txt".to_string()][..]));
        // All of it is replaced, not only what can be shown, and only in texts. What is open is left alone.
        let (want, open) = (Want::new("(Y)|hello", false, false, true).unwrap(), HashSet::from([d.join("sub/07.txt")]));
        let v = each_file(walk(&[d.clone()], "").unwrap(), usize::MAX, || false, |f| (0, swap_one(f, &want, "$1!", &open)));
        assert_eq!((v.iter().map(|s| if let Swapped::Done(n) = s { *n } else { 0 }).sum::<usize>(), v.iter().filter(|s| matches!(s, Swapped::Open(_))).count(), v.len()), (5901, 1, 61));
        let read = |f: &str| std::fs::read(d.join(f)).unwrap();
        assert_eq!((read("sub/59.txt"), read("sub/07.txt"), read("bin"), read("sub/b.txt")), ("y!\n".repeat(100).into_bytes(), "y\n".repeat(100).into_bytes(), b"hello\0".to_vec(), b"!\n".to_vec()));
        std::fs::remove_dir_all(d).unwrap();
    }
}
