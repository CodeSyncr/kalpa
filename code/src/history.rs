//! Git beyond the list of changes: history, stashes, comparing two versions, amending, cloning and who wrote what.
use crate::{buffer::Buffer, config::Settings, editor::Editor, git::{self, Commit, Doing, Stash, Touched}, icons::{file_icon, icon}, menu::Items, palette::Palette, side::{state_color, text_button, wide}, theme::{self, Ui, ui}, workspace::*};
use gpui::{prelude::*, *};
use serde_json::json;
use std::{cell::RefCell, ops::Range, path::{Path, PathBuf}, rc::Rc};

#[derive(Clone, Copy, PartialEq, Default)]
pub enum View { #[default] Changes, History, Stashes }
/// What the history and stash lists hold, and which of their rows is unfolded.
#[derive(Default)]
pub struct Past { pub view: View, all: bool, log: Rc<Vec<Commit>>, more: bool, busy: bool, file: Option<PathBuf>, open: Option<(String, Option<Rc<Vec<Touched>>>)>, stashes: Rc<Vec<Stash>>, job: u64 }

/// Two versions of a file, side by side or one above the other.
pub struct DiffView { pub path: PathBuf, pub title: String, note: String, old: String, new: String, pub left: Option<Entity<Editor>>, pub right: Entity<Editor>, stops: Vec<usize>,
    /// The conversation these changes are from, when they can be undone one by one.
    pub from: Option<WeakEntity<crate::claude::Claude>> }
impl DiffView { pub fn has(&self, e: &Entity<Editor>) -> bool { self.right == *e || self.left.as_ref() == Some(e) } }

#[derive(Clone)]
enum Row { Commit(Commit), About(String), Stash(Stash), File(Touched, String, String), Note(SharedString), More }

/// The id of the commit a stash was made on.
fn under(id: &str) -> String { format!("{id}^1") }

impl Workspace {
    fn repo(&self) -> Option<PathBuf> { self.git.as_ref().map(|g| g.repo.clone()) }
    fn sure(&mut self, title: &str, about: &str, yes: &'static str, act: Act, window: &mut Window, cx: &mut Context<Self>) {
        let ask = window.prompt(PromptLevel::Warning, title, Some(about), &[yes, "Cancel"], cx);
        cx.spawn_in(window, async move |this, cx| if ask.await == Ok(0) { let _ = this.update_in(cx, |w, window, cx| act(w, window, cx)); }).detach();
    }
    fn git_say(&mut self, args: &[&str], done: &'static str, window: &mut Window, cx: &mut Context<Self>) { self.git_do(args.iter().map(|s| s.to_string()).collect(), Some(Rc::new(move |w, _, cx| w.toast(done, false, cx))), window, cx) }

    // ---- history and stashes ----

    pub fn show_past(&mut self, v: View, file: Option<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        (self.past.view, self.past.file, self.past.open) = (v, file, None);
        self.past.log = Default::default();
        if !(self.side_open && self.side == Side::Git) { self.show_side(Side::Git, window, cx); }
        self.load_past(false, cx);
    }
    pub fn load_past(&mut self, more: bool, cx: &mut Context<Self>) {
        let Some(repo) = self.repo() else { return };
        self.past.job += 1;
        let (job, view, file, all) = (self.past.job, self.past.view, self.past.file.clone(), self.past.all);
        match view {
            View::Changes => {}
            View::History => {
                let skip = if more { self.past.log.len() } else { 0 };
                self.past.busy = true;
                let work = cx.background_spawn(async move { git::log(&repo, file.as_deref(), all, skip) });
                cx.spawn(async move |this, cx| { let r = work.await; let _ = this.update(cx, |w, cx| if w.past.job == job {
                    w.past.busy = false;
                    // Before the first commit there is no history, which isn't a mistake.
                    let v = r.unwrap_or_default();
                    w.past.more = v.len() == git::PAGE;
                    w.past.log = Rc::new(if more { w.past.log.iter().cloned().chain(v).collect() } else { v });
                    cx.notify();
                }); }).detach();
            }
            View::Stashes => {
                let work = cx.background_spawn(async move { git::stashes(&repo) });
                cx.spawn(async move |this, cx| { let v = work.await; let _ = this.update(cx, |w, cx| if w.past.job == job { w.past.stashes = Rc::new(v); cx.notify(); }); }).detach();
            }
        }
        cx.notify();
    }
    fn unfold(&mut self, id: String, parent: String, stash: bool, cx: &mut Context<Self>) {
        if self.past.open.as_ref().is_some_and(|o| o.0 == id) { self.past.open = None; return cx.notify(); }
        let Some(repo) = self.repo() else { return };
        self.past.open = Some((id.clone(), None));
        let i = id.clone();
        let work = cx.background_spawn(async move {
            let mut v = git::touched(&repo, &i, &parent).unwrap_or_default();
            // New files that were stashed are in a commit of their own.
            if stash { v.extend(git::touched(&repo, &format!("{i}^3"), "").unwrap_or_default().into_iter().map(|t| Touched { how: 'U', ..t })); }
            v
        });
        cx.spawn(async move |this, cx| { let v = work.await; let _ = this.update(cx, |w, cx| if let Some(o) = w.past.open.as_mut().filter(|o| o.0 == id) { o.1 = Some(Rc::new(v)); cx.notify(); }); }).detach();
        cx.notify();
    }
    fn open_touched(&mut self, t: Touched, id: String, parent: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(repo) = self.repo() else { return };
        let (path, note) = (repo.join(&t.path), id.chars().take(7).collect::<String>());
        let work = cx.background_spawn(async move {
            let old = if parent.is_empty() || matches!(t.how, 'A' | 'U') { String::new() } else { git::shown(&repo, &parent, &t.from)? };
            let new = if t.how == 'D' { String::new() } else { git::shown(&repo, &if t.how == 'U' { format!("{id}^3") } else { id }, &t.path)? };
            anyhow::Ok((old, new))
        });
        cx.spawn_in(window, async move |this, cx| { let r = work.await; let _ = this.update_in(cx, |w, window, cx| match r { Ok((o, n)) => w.open_pair(path, note, o, n, None, window, cx), Err(e) => w.toast(format!("{}: {e}", name_of(&path)), false, cx) }); }).detach();
    }
    fn commit_menu(&mut self, c: &Commit, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let (id, short) = (c.id.clone(), c.short.clone());
        let [a, b, p, r] = std::array::from_fn(|_| id.clone());
        let repo = self.repo().unwrap_or_default();
        let merge = c.parent.is_empty();
        let m = Items::default().copy("Copy Commit ID", id.clone()).add("Copy Message", move |_, _, cx| { let t = git::message(&repo, &a); cx.write_to_clipboard(ClipboardItem::new_string(t)) }).line()
            .add("Create Branch Here…", move |w, window, cx| { let b = b.clone(); Palette::ask(w, "Name of the new branch", "", ("Create branch", "", false), Rc::new(move |t: String| { let (b, t) = (b.clone(), t.replace(' ', "-")); Rc::new(move |w, window, cx| if t.starts_with('-') { w.toast("A branch name can't start with a dash", false, cx) } else { w.git_do(vec!["switch".into(), "-c".into(), t.clone(), b.clone()], None, window, cx) }) }), window, cx) })
            .add("Cherry-Pick", move |w, window, cx| w.git_say(&["cherry-pick", &p], "Copied the commit onto this branch", window, cx))
            .add_if(!merge, "Revert…", move |w, window, cx| { let r = r.clone(); w.sure(&format!("Revert {short}?"), "This makes a new commit that undoes it. The old commit stays in the history.", "Revert", Rc::new(move |w, window, cx| w.git_say(&["revert", "--no-edit", &r], "Reverted", window, cx)), window, cx) });
        self.open_menu(at, m, window, cx);
    }
    /// Runs something on a stash, unless the list has changed since it was read.
    fn stash_do(&mut self, how: &'static str, s: &Stash, window: &mut Window, cx: &mut Context<Self>) {
        let Some(repo) = self.repo() else { return };
        let name = format!("stash@{{{}}}", s.at);
        if git::run(&repo, &["rev-parse", &name]).ok().as_deref().map(str::trim) != Some(&s.id) { self.load_past(false, cx); return self.toast("The stashes have changed. Try again.", false, cx); }
        let done = match how { "apply" => "Brought back, and kept in the list", "pop" => "Brought back", _ => "Deleted the stash" };
        if how == "drop" { return self.sure(&format!("Delete “{}”?", s.title), "The changes in this stash will be gone.", "Delete", Rc::new(move |w, window, cx| w.git_say(&["stash", "drop", "-q", &name], done, window, cx)), window, cx); }
        self.git_say(&["stash", how, &name], done, window, cx)
    }
    pub fn ask_stash(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(g) = &self.git else { return };
        if g.staged.is_empty() && g.changes.is_empty() { return self.toast("There is nothing to stash", false, cx); }
        Palette::ask(self, "A name for the stash, or nothing", "", ("Stash", "every change, new files too", true), Rc::new(|t: String| Rc::new(move |w, window, cx| { let mut a = vec!["stash", "push", "--include-untracked"]; if !t.is_empty() { a.extend(["-m", &t]); } w.git_say(&a, "Stashed. The changes are in the Stashes list.", window, cx) })), window, cx);
    }

    // ---- commits ----

    fn on_remote(&self) -> bool { self.git.as_ref().is_some_and(|g| g.upstream && g.ahead == 0) }
    pub fn amend(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(g) = &self.git else { return };
        let msg = self.commit.read(cx).text();
        let (bare, loose) = (msg.trim().is_empty(), g.staged.is_empty() && !g.changes.is_empty());
        if bare && g.staged.is_empty() && g.changes.is_empty() { return self.toast("Change something, or write a new message, then amend", false, cx); }
        let go: Act = Rc::new(move |w, window, cx| {
            let mut a = vec!["commit".to_string(), "--amend".into()];
            if bare { a.push("--no-edit".into()); } else { a.extend(["-m".into(), msg.clone()]); }
            w.git_do(a, Some(Rc::new(|w, _, cx| { w.commit.clone().update(cx, |e, cx| e.set_text("", cx)); w.toast("Amended the last commit", false, cx) })), window, cx)
        });
        // With nothing staged and no new message, the changes must be what is meant.
        let go: Act = if bare && loose { Rc::new(move |w, window, cx| w.git_do(vec!["add".into(), "-A".into()], Some(go.clone()), window, cx)) } else { go };
        if self.on_remote() { return self.sure("Amend a commit that is already pushed?", "Others may have it. The remote will refuse your next push until the two are brought together.", "Amend Anyway", go, window, cx); }
        if bare && loose { return self.sure("Add every change to the last commit?", "Nothing is staged, so all of them will go in.", "Add All", go, window, cx); }
        go(self, window, cx)
    }
    pub fn undo_commit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(repo) = self.repo() else { return };
        let msg = git::message(&repo, "HEAD");
        let go: Act = Rc::new(move |w, window, cx| { let msg = msg.clone(); w.git_do(["reset", "--soft", "HEAD~1"].map(String::from).to_vec(), Some(Rc::new(move |w, _, cx| { let m = msg.clone(); w.commit.clone().update(cx, |e, cx| if e.text().trim().is_empty() { e.set_text(&m, cx) }); w.toast("Undid the last commit. Its changes are staged.", false, cx) })), window, cx) });
        if self.on_remote() { return self.sure("Undo a commit that is already pushed?", "It stays on the remote, so the two will disagree. Reverting it is safer.", "Undo Anyway", go, window, cx); }
        go(self, window, cx)
    }
    pub fn commit_and_push(&mut self, window: &mut Window, cx: &mut Context<Self>) { self.after_commit = true; self.do_commit(window, cx) }
    pub fn push(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(g) = &self.git else { return };
        let a: Vec<String> = if g.upstream { vec!["push".into()] } else { ["push", "-u", "origin", &g.branch].map(String::from).to_vec() };
        self.git_do(a, Some(Rc::new(|w, _, cx| w.toast("Pushed", false, cx))), window, cx)
    }
    pub fn git_menu(&mut self, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let on = Settings::get(cx).bool(BLAME, false);
        let m = Items::default().add("Commit and Push", |w, window, cx| w.commit_and_push(window, cx)).add("Amend Last Commit", |w, window, cx| w.amend(window, cx)).add("Undo Last Commit", |w, window, cx| w.undo_commit(window, cx)).line()
            .add("Stash Changes…", |w, window, cx| w.ask_stash(window, cx)).add("Fetch", |w, window, cx| w.git_say(&["fetch"], "Fetched", window, cx)).line()
            .add("Clone Repository…", |w, window, cx| w.ask_clone(window, cx)).add(if on { "Hide Line Authors" } else { "Show Line Authors" }, |w, _, cx| w.toggle_blame(cx));
        self.open_menu(at, m, window, cx);
    }

    // ---- conflicts ----

    pub fn open_conflict(&mut self, p: &Path, window: &mut Window, cx: &mut Context<Self>) {
        if !p.is_file() { return self.toast(format!("One side deleted {}. Stage it to accept that, or discard to bring it back.", name_of(p)), false, cx); }
        if let Some(e) = self.open(p, None, false, window, cx) { e.update(cx, |e, cx| if let Some(l) = e.first_conflict() { e.go_to(l, 0, cx) }); }
    }
    /// Stages a file, but not one that still has both sides in it without asking.
    pub fn stage(&mut self, p: &Path, c: char, window: &mut Window, cx: &mut Context<Self>) {
        let f = p.to_string_lossy().into_owned();
        let go: Act = Rc::new(move |w, window, cx| w.git_do(vec!["add".into(), "-A".into(), "--".into(), f.clone()], None, window, cx));
        if c == '!' && std::fs::read_to_string(p).is_ok_and(|t| !Buffer::new(&t).conflicts().is_empty()) { return self.sure(&format!("{} still has conflicts", name_of(p)), "Staging it now would commit both sides and the marks between them.", "Stage Anyway", go, window, cx); }
        go(self, window, cx)
    }
    /// Takes one side for a whole file.
    pub fn take_side(&mut self, p: &Path, ours: bool, window: &mut Window, cx: &mut Context<Self>) {
        let f = p.to_string_lossy().into_owned();
        let g = f.clone();
        self.git_do(vec!["checkout".into(), if ours { "--ours" } else { "--theirs" }.into(), "--".into(), f], Some(Rc::new(move |w, window, cx| w.git_do(vec!["add".into(), "--".into(), g.clone()], None, window, cx))), window, cx)
    }
    pub fn doing_view(&self, d: Doing, u: &Ui, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let left = self.git.as_ref().map_or(0, |g| g.changes.iter().filter(|c| c.1 == '!').count());
        div().mx(px(12.)).mb(px(9.)).p(px(9.)).flex().flex_col().gap(px(8.)).rounded(px(8.)).bg(u.warn.opacity(0.10)).border_1().border_color(u.warn.opacity(0.35)).text_size(px(12.))
            .child(div().child(SharedString::from(format!("{}. {}", d.name(), match left { 0 => "Nothing is left to settle.".into(), 1 => "1 file has conflicts.".to_string(), n => format!("{n} files have conflicts.") }))))
            .child(div().flex().gap(px(6.)).child(text_button("go-on", "Continue", left == 0, u).on_click(cx.listener(move |w, _, window, cx| {
                if left > 0 { return w.toast("Settle the files marked ! and stage them first", false, cx); }
                if d == Doing::Merge { w.git_say(&["commit", "--no-edit"], "Merged", window, cx) } else { w.git_say(&[d.verb(), "--continue"], "Done", window, cx) }
            }))).child(text_button("give-up", "Abort", false, u).on_click(cx.listener(move |w, _, window, cx| w.sure(&format!("Stop {}?", d.name().to_lowercase()), "Everything goes back to how it was before, including conflicts you have settled.", "Abort", Rc::new(move |w, window, cx| w.git_say(&[d.verb(), "--abort"], "Went back to how it was", window, cx)), window, cx)))))
    }

    // ---- cloning ----

    pub fn ask_clone(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        Palette::ask(self, "Address of the repository, or name/repo on GitHub", "", ("Clone", "then choose where to put it", false), Rc::new(|t: String| Rc::new(move |w, window, cx| {
            let url = git::clone_url(&t);
            let Some(name) = git::clone_name(&url) else { return w.toast("That isn't the address of a repository", false, cx) };
            // The system's folder picker can't be driven by a test.
            #[cfg(feature = "shot")]
            if let Ok(d) = std::env::var("KALPA_CODE_CLONE_TO") { return w.clone_into(url, PathBuf::from(d), name, window, cx); }
            w.pick_paths(true, window, cx, move |w, v, window, cx| if let Some(d) = v.into_iter().next() { w.clone_into(url.clone(), d, name.clone(), window, cx) })
        })), window, cx);
    }
    fn clone_into(&mut self, url: String, dir: PathBuf, name: String, window: &mut Window, cx: &mut Context<Self>) {
        let to = dir.join(&name);
        if to.exists() { return self.toast(format!("There is already a {name} in {}", name_of(&dir)), false, cx); }
        self.toast(format!("Cloning {name}…"), false, cx);
        let work = cx.background_spawn(async move { git::run(&dir, &["clone", "--", &url, &name]).map(|_| to) });
        cx.spawn_in(window, async move |this, cx| {
            let to = match work.await { Ok(t) => t, Err(e) => { let _ = this.update(cx, |w, cx| w.toast(format!("It wasn't cloned: {e}"), true, cx)); return; } };
            let Ok(ask) = this.update_in(cx, |_, window, cx| window.prompt(PromptLevel::Info, &format!("Open {}?", name_of(&to)), Some("It has been cloned."), &["Open", "Not Now"], cx)) else { return };
            if ask.await == Ok(0) { let _ = this.update_in(cx, |w, window, cx| w.go_folder(vec![to], window, cx)); }
        }).detach();
    }

    // ---- who wrote what ----

    pub fn toggle_blame(&mut self, cx: &mut Context<Self>) {
        let on = !Settings::get(cx).bool(BLAME, false);
        Settings::set(cx, BLAME, json!(on));
        for e in self.editors() { e.update(cx, |e, cx| { e.blame = None; cx.notify(); }); }
        if let Some(e) = self.editor() { self.blame_for(&e, cx); }
    }
    pub fn blame_for(&mut self, e: &Entity<Editor>, cx: &mut Context<Self>) {
        if !Settings::get(cx).bool(BLAME, false) { return; }
        let Some(g) = &self.git else { return };
        // Only files that are in front, as this can take git a while.
        if !self.groups.iter().any(|g| matches!(g.tabs.get(g.at), Some(Tab::Editor(x)) if x == e)) { return; }
        let r = e.read(cx);
        let (version, text, path) = { let b = r.buf.borrow(); if b.lines() > 30_000 { return; } (b.version, b.bytes(), b.path.clone()) };
        let Some(p) = path.filter(|p| p.starts_with(&g.repo) && !g.changes.iter().any(|c| c.0 == *p && c.1 == 'U')) else { return };
        let work = cx.background_spawn(async move { git::blame(&p, text, version) });
        let e = e.downgrade();
        cx.spawn(async move |_, cx| if let Ok(b) = work.await { let _ = e.update(cx, |e, cx| { e.blame = Some(Rc::new(b)); cx.notify(); }); }).detach();
    }

    // ---- comparing ----

    pub fn open_diff(&mut self, p: &Path, staged: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(g) = &self.git else { return };
        let how = if staged { &g.staged } else { &g.changes }.iter().find(|c| c.0 == p).map_or('M', |c| c.1);
        if how == '!' { return self.open_conflict(p, window, cx); }
        if how == 'U' { self.open(p, None, true, window, cx); return; }
        let (repo, path) = (g.repo.clone(), p.to_path_buf());
        let from = if staged { g.from.get(p).cloned() } else { None }.unwrap_or(path.clone());
        let q = path.clone();
        let work = cx.background_spawn(async move {
            let rel = |p: &Path| p.strip_prefix(&repo).unwrap_or(p).to_string_lossy().into_owned();
            let old = git::shown(&repo, if staged { "HEAD" } else { ":" }, &rel(&from))?;
            let new = if staged { git::shown(&repo, ":", &rel(&q))? } else if how == 'D' { String::new() } else { let b = std::fs::read(&q)?; anyhow::ensure!(!b.contains(&0) && b.len() < 8 << 20, "it isn't a text file, or is too large to compare"); String::from_utf8_lossy(&b).into_owned() };
            anyhow::Ok((old, new))
        });
        let note = if staged { "staged" } else { "not staged" }.to_string();
        cx.spawn_in(window, async move |this, cx| { let r = work.await; let _ = this.update_in(cx, |w, window, cx| match r { Ok((o, n)) => w.open_pair(path, note, o, n, None, window, cx), Err(e) => w.toast(format!("{}: {e}", name_of(&path)), false, cx) }); }).detach();
    }
    pub fn open_claude_diff(&mut self, path: PathBuf, note: &str, old: String, new: String, from: Option<WeakEntity<crate::claude::Claude>>, window: &mut Window, cx: &mut Context<Self>) { self.open_pair(path, note.into(), old, new, from, window, cx) }
    fn open_pair(&mut self, path: PathBuf, note: String, old: String, new: String, from: Option<WeakEntity<crate::claude::Claude>>, window: &mut Window, cx: &mut Context<Self>) {
        let work = cx.background_spawn(async move { let p = git::pair(&old, &new); (p, old, new) });
        cx.spawn_in(window, async move |this, cx| { let (p, old, new) = work.await; let _ = this.update_in(cx, |w, window, cx| {
            let d = w.build_pair(path, note, p, old, new, from, window, cx);
            let g = &mut w.groups[w.group];
            if let Some(i) = g.tabs.iter().position(|t| matches!(t, Tab::Diff(..))) { g.tabs[i] = Tab::Diff(d); g.at = i; w.focus_tab(window, cx); } else { w.show(Tab::Diff(d), window, cx); }
        }); }).detach();
    }
    fn build_pair(&mut self, path: PathBuf, note: String, p: git::Pair, old: String, new: String, from: Option<WeakEntity<crate::claude::Claude>>, window: &mut Window, cx: &mut Context<Self>) -> Rc<DiffView> {
        let lang = theme::lang(cx).detect_language(&name_of(&path)).unwrap_or("text".into());
        let mut make = |(text, sheet): (String, crate::editor::Sheet), window: &mut Window, cx: &mut Context<Self>| {
            let mut b = Buffer::new(&text);
            b.lang = lang.clone();
            let e = self.make_editor(Rc::new(RefCell::new(b)), window, cx);
            e.update(cx, |e, _| { e.read_only = true; e.wrap = false; e.sheet = Some(Rc::new(sheet)); });
            e
        };
        let side = Settings::get(cx).bool(BESIDE, true);
        let (left, right, stops) = if side { (Some(make(p.left, window, cx)), make(p.right, window, cx), p.stops.0) } else { (None, make(p.one, window, cx), p.stops.1) };
        if let Some(l) = &left {
            for (a, b) in [(l, &right), (&right, l)] { let b = b.downgrade(); cx.observe(a, move |_, a, cx| { let s = a.read(cx).scroll; let _ = b.update(cx, |b, cx| b.scroll_with(s, cx)); }).detach(); }
        }
        if let Some(l) = stops.first() { right.update(cx, |e, cx| e.go_to(*l, 0, cx)); }
        Rc::new(DiffView { title: format!("{} ({note})", name_of(&path)), path, note, old, new, left, right, stops, from })
    }
    /// Puts one of Claude's changes back: the one the cursor is at, or the nearest before it.
    fn undo_part(&mut self, d: &Rc<DiffView>, window: &mut Window, cx: &mut Context<Self>) {
        let l = d.right.read(cx).cursor().0;
        let k = d.stops.iter().rposition(|s| *s <= l).unwrap_or(0);
        if self.editors().iter().any(|e| { let b = e.read(cx).buf.borrow(); b.dirty() && b.path.as_ref() == Some(&d.path) }) { return self.toast(format!("{} has changes you haven't saved. Save or undo those first.", name_of(&d.path)), true, cx); }
        let now = std::fs::read(&d.path).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
        if now != d.new { self.toast(format!("{} has changed since, so here it is afresh", name_of(&d.path)), false, cx); return self.open_pair(d.path.clone(), d.note.clone(), d.old.clone(), now, d.from.clone(), window, cx); }
        // On huge files the view may have grouped the changes more roughly; undoing by number would hit the wrong one.
        if crate::hunks::parts(&d.old, &d.new).len() != d.stops.len() { return self.toast("This file is too different to undo one change at a time. Undo the whole file from Claude's list instead.", true, cx); }
        let new = crate::hunks::merge(&d.old, &d.new, |i| i != k);
        if let Err(e) = crate::config::write_atomic(&d.path, new.as_bytes()) { return self.toast(e.to_string(), true, cx); }
        self.check_disk(cx);
        self.refresh_git(cx);
        if let Some(c) = d.from.as_ref().and_then(|c| c.upgrade()) { c.update(cx, |c, cx| c.recount(cx)); }
        self.open_pair(d.path.clone(), d.note.clone(), d.old.clone(), new, d.from.clone(), window, cx);
    }
    /// Moves to the next change, or the one before.
    fn diff_step(&mut self, by: isize, cx: &mut Context<Self>) {
        let Some(Tab::Diff(d)) = self.tab().cloned() else { return };
        let l = d.right.read(cx).cursor().0;
        let to = if by > 0 { d.stops.iter().find(|s| **s > l) } else { d.stops.iter().rev().find(|s| **s < l) };
        if let Some(t) = to { d.right.update(cx, |e, cx| e.go_to(*t, 0, cx)); }
    }
    pub fn diff_view(&self, d: &Rc<DiffView>, u: &Rc<Ui>, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let n = d.stops.len();
        let side = d.left.is_some();
        let (d1, p) = (d.clone(), d.path.clone());
        let added = d.right.read(cx).sheet.as_ref().map_or(0, |s| s.kinds.iter().filter(|k| **k == '+').count());
        let gone = d.left.as_ref().unwrap_or(&d.right).read(cx).sheet.as_ref().map_or(0, |s| s.kinds.iter().filter(|k| **k == '-').count());
        div().size_full().flex().flex_col()
            .child(div().flex().flex_none().items_center().gap(px(7.)).h(px(30.)).pl(px(13.)).pr(px(8.)).border_b_1().border_color(u.border).text_size(px(12.)).text_color(u.dim)
                .child(div().min_w_0().truncate().text_color(u.text).child(SharedString::from(self.relative(&d.path)))).child(div().flex_none().child(SharedString::from(d.note.clone())))
                .child(div().flex_none().text_color(u.added).child(format!("+{added}"))).child(div().flex_none().text_color(u.deleted).child(format!("−{gone}")))
                .when(n == 0, |x| x.child("The two are the same")).child(div().flex_1())
                .when(d.from.is_some() && n > 0, |x| x.child(div().id("du").px(px(8.)).h(px(22.)).flex().flex_none().items_center().gap(px(5.)).rounded(px(5.)).cursor_pointer().hover(|s| s.bg(u.hover)).child(icon("discard", 13., u.dim)).child("Undo this change").tooltip(tip("Puts back the change the cursor is at")).on_click(cx.listener({ let d = d.clone(); move |w, _, window, cx| w.undo_part(&d, window, cx) }))))
                .child(button("dp", "arrow-up", "Previous change", u).on_click(cx.listener(|w, _, _, cx| w.diff_step(-1, cx)))).child(button("dn", "arrow-down", "Next change", u).on_click(cx.listener(|w, _, _, cx| w.diff_step(1, cx))))
                .child(button("ds", if side { "diff-single" } else { "split-horizontal" }, if side { "Show in one column" } else { "Show side by side" }, u).on_click(cx.listener(move |w, _, window, cx| { Settings::set(cx, BESIDE, json!(!side)); w.open_pair(d1.path.clone(), d1.note.clone(), d1.old.clone(), d1.new.clone(), d1.from.clone(), window, cx) })))
                .child(button("do", "go-to-file", "Open the file", u).on_click(cx.listener(move |w, _, window, cx| if p.is_file() { w.open(&p, None, false, window, cx); } else { w.toast("The file isn't there any more", false, cx) }))))
            .child(div().flex_1().min_h_0().w_full().flex().when_some(d.left.clone(), |x, l| x.child(div().flex_1().min_w_0().h_full().border_r_1().border_color(u.border).child(l))).child(div().flex_1().min_w_0().h_full().child(d.right.clone())))
    }

    // ---- the lists ----

    pub fn past_tabs(&self, u: &Ui, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = |id: &'static str, n: &'static str, v: View, cx: &mut Context<Self>| { let (on, h, a) = (self.past.view == v, u.hover, u.active); div().id(id).flex_1().flex().items_center().justify_center().h(px(24.)).rounded(px(6.)).text_size(px(12.)).text_color(if on { u.text } else { u.dim }).map(|d| if on { d.bg(a) } else { d.hover(move |s| s.bg(h)) }).child(n).on_click(cx.listener(move |w, _, window, cx| w.show_past(v, None, window, cx))) };
        div().flex().flex_none().gap(px(3.)).mx(px(12.)).mb(px(9.)).p(px(2.)).rounded(px(8.)).bg(u.input_bg.opacity(0.6)).child(t("pc", "Changes", View::Changes, cx)).child(t("ph", "History", View::History, cx)).child(t("ps2", "Stashes", View::Stashes, cx))
    }
    pub fn past_list(&self, u: &Rc<Ui>, cx: &mut Context<Self>) -> AnyElement {
        let p = &self.past;
        let mut rows: Vec<Row> = vec![];
        let files = |rows: &mut Vec<Row>, id: &str, parent: String| match p.open.as_ref().filter(|o| o.0 == id).map(|o| &o.1) {
            Some(None) => rows.push(Row::Note("Loading…".into())),
            Some(Some(v)) if v.is_empty() => rows.push(Row::Note("No files changed".into())),
            Some(Some(v)) => {
                const SHOWN: usize = 2000;
                rows.extend(v.iter().take(SHOWN).map(|t| Row::File(t.clone(), id.into(), parent.clone())));
                if v.len() > SHOWN { rows.push(Row::Note(format!("… and {} more files", v.len() - SHOWN).into())); }
            }
            None => {}
        };
        let now = git::now();
        if p.view == View::History {
            for c in p.log.iter() { rows.push(Row::Commit(c.clone())); if p.open.as_ref().is_some_and(|o| o.0 == c.id) { rows.push(Row::About(format!("{}, {}  ·  {}", c.who, git::ago(c.at, now), c.short))); } files(&mut rows, &c.id, c.parent.clone()); }
            if p.more { rows.push(Row::More); }
        } else { for s in p.stashes.iter() { rows.push(Row::Stash(s.clone())); files(&mut rows, &s.id, under(&s.id)); } }
        let none = rows.is_empty().then(|| if p.busy { "Loading…" } else if p.view == View::History { if p.file.is_some() { "No commits have changed this file" } else { "There are no commits yet" } } else { "No stashes. Stash your changes to put them aside and get a clean start." });
        let list = uniform_list("past", rows.len(), cx.processor(move |w: &mut Self, r: Range<usize>, _, cx| { let u = ui(cx); r.filter_map(|i| {
            let open = |id: &str| w.past.open.as_ref().is_some_and(|o| o.0 == id);
            let h = u.hover;
            let base = div().id(("past", i)).group("pr").flex().items_center().gap(px(6.)).h(px(24.)).mx(px(5.)).px(px(7.)).rounded(px(5.)).text_size(px(12.5)).hover(move |s| s.bg(h));
            Some(match rows.get(i)?.clone() {
                Row::Commit(c) => {
                    let (a, on) = (c.clone(), open(&c.id));
                    let about = format!("{}\n{}, {}  ·  {}", c.title, c.who, git::ago(c.at, now), c.short);
                    base.child(icon(if on { "chevron-down" } else { "git-commit" }, 13., u.dim)).child(div().flex_1().min_w_0().truncate().child(SharedString::from(c.title.clone())))
                        .children(c.refs.iter().take(2).map(|r| div().flex_none().max_w(px(84.)).truncate().px(px(5.)).rounded(px(4.)).bg(u.accent.opacity(0.18)).text_color(u.accent).text_size(px(10.5)).child(SharedString::from(r.trim_start_matches("tag: ").to_string()))))
                        .when(c.refs.is_empty(), |d| d.child(div().flex_none().max_w(px(76.)).truncate().text_size(px(11.)).text_color(u.dim).child(SharedString::from(c.who.clone()))))
                        .tooltip(tip(about)).on_mouse_down(MouseButton::Right, cx.listener(move |w, e: &MouseDownEvent, window, cx| w.commit_menu(&a, e.position, window, cx))).on_click(cx.listener(move |w, _, _, cx| w.unfold(c.id.clone(), c.parent.clone(), false, cx)))
                }
                Row::Stash(s) => {
                    let [a, b, c] = std::array::from_fn(|_| s.clone());
                    let hid = |d: Stateful<Div>| div().opacity(0.).group_hover("pr", |s| s.opacity(1.)).child(d.p(px(2.)));
                    base.child(icon(if open(&s.id) { "chevron-down" } else { "archive" }, 13., u.dim)).child(div().flex_1().min_w_0().truncate().child(SharedString::from(s.title.clone())))
                        .child(hid(button("sa", "git-stash-apply", "Bring back and keep", &u).on_click(cx.listener(move |w, _, window, cx| { cx.stop_propagation(); w.stash_do("apply", &a, window, cx) })))).child(hid(button("sp", "git-stash-pop", "Bring back and remove from the list", &u).on_click(cx.listener(move |w, _, window, cx| { cx.stop_propagation(); w.stash_do("pop", &b, window, cx) })))).child(hid(button("sd", "trash", "Delete", &u).on_click(cx.listener(move |w, _, window, cx| { cx.stop_propagation(); w.stash_do("drop", &c, window, cx) }))))
                        .tooltip(tip(format!("{}\n{}", s.title, git::ago(s.time, now)))).on_click(cx.listener(move |w, _, _, cx| w.unfold(s.id.clone(), under(&s.id), true, cx)))
                }
                Row::File(t, id, parent) => {
                    let (name, dir) = t.path.rsplit_once('/').map_or((t.path.clone(), String::new()), |(d, n)| (n.into(), d.into()));
                    let path = w.repo().unwrap_or_default().join(&t.path);
                    base.pl(px(26.)).child(file_icon(cx, &name, None)).child(div().flex_none().max_w(px(150.)).truncate().when(t.how == 'D', |d| d.line_through()).child(SharedString::from(name))).child(div().flex_1().min_w_0().truncate().text_size(px(11.)).text_color(u.dim).child(SharedString::from(dir))).child(div().flex_none().w(px(14.)).text_center().text_size(px(11.5)).font_weight(FontWeight::MEDIUM).text_color(state_color(t.how, &u)).child(t.how.to_string()))
                        .on_mouse_down(MouseButton::Right, cx.listener(move |w, e: &MouseDownEvent, window, cx| { let q = path.clone(); let m = Items::default().add_if(path.is_file(), "Open File", move |w, window, cx| { w.open(&q, None, false, window, cx); }); let m = w.path_items(m, &path); w.open_menu(e.position, m, window, cx) }))
                        .on_click(cx.listener(move |w, _, window, cx| w.open_touched(t.clone(), id.clone(), parent.clone(), window, cx)))
                }
                Row::About(t) => base.pl(px(26.)).text_size(px(11.5)).text_color(u.dim).child(div().min_w_0().truncate().child(SharedString::from(t))),
                Row::Note(t) => base.pl(px(26.)).text_color(u.dim).child(t),
                Row::More => base.justify_center().text_color(u.link).child(if w.past.busy { "Loading…" } else { "Show older commits" }).on_click(cx.listener(|w, _, _, cx| if !w.past.busy { w.load_past(true, cx) })),
            })
        }).map(wide).collect::<Vec<_>>() })).size_full();
        div().size_full().flex().flex_col()
            .when_some(p.file.clone(), |d, f| d.child(div().flex().flex_none().items_center().gap(px(6.)).mx(px(12.)).mb(px(6.)).text_size(px(12.)).child(file_icon(cx, &name_of(&f), None)).child(div().flex_1().min_w_0().truncate().child(SharedString::from(format!("History of {}", name_of(&f))))).child(button("pf", "close", "Show every commit", u).on_click(cx.listener(|w, _, window, cx| w.show_past(View::History, None, window, cx))))))
            .when(p.view == View::History && p.file.is_none(), |d| d.child(div().flex().flex_none().gap(px(6.)).px(px(12.)).pb(px(6.)).children([("This branch", false), ("All branches", true)].map(|(t, all)| {
                let h = u.hover;
                div().id(t).px(px(7.)).py(px(2.)).rounded(px(5.)).text_size(px(11.5)).map(|d| if p.all == all { d.bg(u.active).text_color(u.text) } else { d.text_color(u.dim).hover(move |s| s.bg(h)) }).child(t)
                    .on_click(cx.listener(move |w, _, window, cx| if w.past.all != all { w.past.all = all; w.show_past(View::History, None, window, cx) }))
            }))))
            .when(p.view == View::Stashes, |d| d.child(div().px(px(12.)).pb(px(9.)).child(text_button("st", "Stash Changes…", true, u).on_click(cx.listener(|w, _, window, cx| w.ask_stash(window, cx))))))
            .when_some(none, |d, t| d.child(div().px(px(16.)).py(px(4.)).text_size(px(12.5)).text_color(u.dim).child(t)))
            .child(div().flex_1().min_h_0().child(list)).into_any_element()
    }
}
/// VS Code's own names for these settings.
pub const BLAME: &str = "git.blame.editorDecoration.enabled";
const BESIDE: &str = "diffEditor.renderSideBySide";
