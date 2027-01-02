//! One window: its folders, tabs, side bars, panel and status bar, laid out as VS Code is.
use crate::{anim::Spring, buffer::Buffer, claude::{Claude, Out}, comet::{Comet, Mood}, config::{self, Settings}, editor::{self, Editor, Event as EdEvent, Mode}, extensions::{self, Found}, git, icons::{FileIcons, file_icon, icon}, lsp, menu::{Items, Menu}, output, palette::Palette, side::text_button, terminal::{Exited, Terminal}, theme::{self, Ui, ui}, watch};
use futures::{StreamExt, channel::mpsc};
use gpui::{prelude::*, *};
use serde_json::{Value, json};
use std::{cell::RefCell, collections::{HashMap, HashSet}, path::{Path, PathBuf}, rc::Rc, time::Duration};

actions!(kalpa, [GitHistory, GitStashes, FileHistory, GitStash, GitAmend, GitUndo, GitClone, ToggleBlame, ShowRun, DebugGo, DebugStop, DebugRestart, DebugPause, StepOver, StepInto, StepOut, ToggleBreak, PickLaunch, EditLaunch, NewWindow, OpenFolder, OpenFile, AddFolder, SaveWorkspace, OpenRecent, CloseFolder, NewFile, Save, SaveAs, SaveAll, CloseTab, CloseWindow, CloseOthers, ReopenTab, NextTab, PrevTab, SplitRight,
    ShowExplorer, ShowSearch, ShowGit, ShowExtensions, ToggleSide, TogglePanel, ToggleTerminal, NewTerminal, ShowProblems, ShowOutput, ShowDebug, ToggleClaude, FocusClaude, NewClaude, ClaudeTab, AskSelection,
    QuickOpen, Commands, GoToLine, PickTheme, PickIcons, PickBranch, OpenSettings, OpenSettingsFile, ZoomIn, ZoomOut, ZoomReset, ImportVsCode, RestartLint, InstallVsix, Welcome, About, CheckUpdates, ToggleMap, RevealInFinder, GoToSymbol, AllSymbols, PickLanguage, InstallTools, RestartPlugins, OpenKeys, OpenKeysFile, BuildTask, TestTask, RerunTask, StopTask, EditTasks, FixAll]);
/// Runs the named task, or asks which.
#[derive(Clone, PartialEq, Action)]
#[action(namespace = kalpa, no_json)]
pub struct RunTask(pub Option<SharedString>);
/// Runs a command of an extension.
#[derive(Clone, PartialEq, Action)]
#[action(namespace = kalpa, no_json)]
pub struct RunPlugin(pub &'static str);

pub struct Tip(SharedString);
impl Render for Tip { fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement { let u = ui(cx); let menu = window.root::<Workspace>().flatten().is_some_and(|w| w.read(cx).menu.is_some()); /* A menu that is open would be covered. */ div().when(!menu, |d| d.pt(px(6.)).pl(px(6.)).child(div().px(px(8.)).py(px(4.)).bg(u.widget).border_1().border_color(u.widget_border).rounded(px(6.)).shadow_md().text_size(px(12.)).text_color(u.text).font_family("Geist").child(self.0.clone()))) } }
pub fn tip(s: impl Into<SharedString>) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static { let s: SharedString = crate::keys::local(s.into()); move |_, cx| cx.new(|_| Tip(s.clone())).into() }

#[derive(Clone)]
pub enum Tab { Claude(Entity<Claude>), Editor(Entity<Editor>), Image(PathBuf), Diff(Rc<crate::history::DiffView>), Welcome, Settings, Keys, Extension(Found) }
#[derive(Default)]
pub struct Group { pub tabs: Vec<Tab>, pub at: usize, scroll: ScrollHandle }
#[derive(Clone, Copy, PartialEq)]
pub enum Side { Files, Search, Git, Debug, Extensions, /// A panel of an extension, by its name.
    Plugin(&'static str) }
#[derive(Clone, Copy, PartialEq)]
pub enum Pane { Problems, Output, Debug, Terminal }
#[derive(Clone, Copy, PartialEq)]
enum Grip { Side, Panel, Right }
#[derive(Clone)]
struct DragTab { group: usize, at: usize, name: SharedString }
impl Render for DragTab { fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement { let u = ui(cx); div().px(px(12.)).py(px(6.)).rounded(px(7.)).bg(u.widget).border_1().border_color(u.accent).text_size(px(12.5)).text_color(u.text).font_family("Geist").shadow_lg().child(self.name.clone()) } }

#[derive(Clone)]
pub struct Entry { pub path: PathBuf, pub depth: usize, pub dir: bool, pub root: bool }
pub struct Naming { pub at: PathBuf, pub new_dir: Option<bool>, pub field: Entity<Editor>, pub _sub: Subscription }
#[derive(Clone)]
pub struct Hit { pub path: PathBuf, pub line: usize, pub col: usize, pub len: usize, pub mark: std::ops::Range<usize>, pub text: String }
pub type Act = Rc<dyn Fn(&mut Workspace, &mut Window, &mut Context<Workspace>)>;
pub struct Toast { id: u64, text: String, bad: bool, pub ask: Option<Ask> }
/// What an extension wants to know, and the buttons for it.
pub struct Ask { pub by: SharedString, pub items: Vec<SharedString>, pub answer: Rc<crate::plugins::Answer> }

pub struct Workspace {
    pub focus: FocusHandle,
    pub roots: Vec<PathBuf>, pub file: Option<PathBuf>,
    pub groups: Vec<Group>, pub group: usize, closed: Vec<PathBuf>,
    pub side: Side, pub side_open: bool, side_w: f32, side_s: Spring, rail: Spring,
    pane: Pane, panel_open: bool, panel_h: f32, panel_s: Spring,
    right_open: bool, right_w: f32, right_s: Spring, grip: Option<Grip>,
    pub expanded: HashSet<PathBuf>, pub entries: Rc<Vec<Entry>>, pub picked: Option<PathBuf>, pub naming: Option<Naming>, pub tree_scroll: UniformListScrollHandle, tree_job: u64,
    pub tree_focus: FocusHandle, pub replace: Entity<Editor>, pub query: Entity<Editor>, pub include: Entity<Editor>, pub case: bool, pub word: bool, pub regex: bool, pub hits: Rc<Vec<Hit>>, pub shut: HashSet<PathBuf>, pub folded: HashSet<PathBuf>, pub searching: bool, pub replacing: bool, pub search_job: u64, pub search_error: Option<String>,
    pub git: Option<git::Status>, pub colors: HashMap<PathBuf, char>, pub commit: Entity<Editor>, /// How many git commands are at work or wait for their turn.
    pub git_busy: usize, git_turn: Option<futures::channel::oneshot::Receiver<()>>, git_asking: Option<bool>, /// The folders that `git` is about. Until git has answered for them nothing is known.
    pub git_of: Option<Vec<PathBuf>>, pub past: crate::history::Past, pub after_commit: bool, bases: HashMap<PathBuf, Rc<str>>,
    pub ext_query: Entity<Editor>, pub found: Vec<Found>, pub shelf: Vec<Found>, pub ext_busy: Option<String>, pub ticket: Option<String>, pub zed: crate::zed::Shelf, pub zed_top: UniformListScrollHandle, pub fixes: crate::fixes::Fixes, pub ext_job: u64, pub facts: HashMap<String, extensions::Facts>, pub details: HashMap<String, extensions::Details>,
    terms: Vec<Entity<Terminal>>, term: usize,
    pub debug: crate::debug::Debug,
    pub claude: Option<Entity<Claude>>, claude_busy: bool,
    pub palette: Option<Palette>, /// What was chosen in a list where several can be.
    pub ticked: Option<Vec<usize>>, pub menu: Option<Menu>, output: Entity<Editor>, channel: usize, output_rev: (usize, u64), _output: Option<Task<()>>,
    pub servers: HashMap<(&'static str, PathBuf), Rc<lsp::Server>>, pub wind: crate::tailwind::Wind, pub lint: crate::eslint::Lint, /// Servers that Kalpa's own extensions brought.
    pub kits: HashSet<&'static str>, pub dead: HashSet<&'static str>, pub offer: Option<crate::refactor::Offer>, pub refused: HashSet<&'static str>, warm: HashSet<PathBuf>, pub notes: mpsc::UnboundedSender<lsp::Note>, pub diags: HashMap<PathBuf, Vec<lsp::Diag>>, said: HashMap<&'static str, String>,
    pub keeper: crate::recover::Keeper, pub keys_page: Option<crate::shortcuts::Page>, pub task_state: crate::tasks::Tasks,
    pub plugins: crate::plugins::Plugins, pub toasts: Vec<Toast>, toast_id: u64, comet: Entity<Comet>, big: Entity<Comet>, watcher: Option<notify::RecommendedWatcher>, watch_tx: mpsc::UnboundedSender<watch::Stir>,
    later: HashMap<EntityId, Task<()>>, shown: Vec<EntityId>, tidy: Option<Task<()>>, untitled: usize, _calm: Option<Task<()>>, _subs: Vec<Subscription>, tasks: Vec<Task<()>>,
}

pub fn name_of(p: &Path) -> String { p.file_name().map_or_else(|| p.display().to_string(), |n| n.to_string_lossy().into_owned()) }

impl Workspace {
    pub fn new(open: Vec<PathBuf>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let field = |t: &str, window: &mut Window, cx: &mut Context<Self>| cx.new(|cx| Editor::field(Mode::Line, t, window, cx).stop());
        let (query, include, ext_query) = (field("Search", window, cx), field("Files to include, such as src/**/*.rs", window, cx), field("Search the marketplace", window, cx));
        let replace = field("Replace with", window, cx);
        let commit = cx.new(|cx| Editor::field(Mode::Auto, "Message (Enter to commit)", window, cx));
        let subs = vec![
            cx.subscribe_in(&query, window, |w, _, e, _, cx| if matches!(e, EdEvent::Changed | EdEvent::Submit) { w.search(cx) }),
            cx.subscribe_in(&include, window, |w, _, e, _, cx| if matches!(e, EdEvent::Changed | EdEvent::Submit) { w.search(cx) }),
            cx.subscribe_in(&ext_query, window, |w, _, e, _, cx| if matches!(e, EdEvent::Changed) { w.find_extensions(cx) }),
            cx.subscribe_in(&commit, window, |w, _, e, window, cx| if matches!(e, EdEvent::Submit) { w.do_commit(window, cx) }),
            cx.observe_window_activation(window, |w, window, cx| { if window.is_window_active() { w.refresh_git(cx); w.check_disk(cx); } cx.notify(); }),
        ];
        let (notes, mut nrx) = mpsc::unbounded::<lsp::Note>();
        let (watch_tx, mut wrx) = mpsc::unbounded::<watch::Stir>();
        let tasks = vec![
            cx.spawn_in(window, async move |this, cx| while let Some(n) = nrx.next().await {
                let mut v = vec![n];
                cx.background_executor().timer(Duration::from_millis(40)).await;
                while let Ok(n) = nrx.try_recv() { v.push(n); }
                if this.update(cx, |w, cx| { for n in v { w.note(n, cx); } cx.notify(); }).is_err() { return; }
            }),
            cx.spawn_in(window, async move |this, cx| while let Some(p) = wrx.next().await {
                let mut v = vec![p];
                cx.background_executor().timer(Duration::from_millis(180)).await;
                while let Ok(p) = wrx.try_recv() { v.push(p); }
                // Settings changed in another editor count as soon as they are written there.
                let own: Vec<_> = v.extract_if(.., |s| watch::is_own(&s.0)).collect();
                if !own.is_empty() && this.update(cx, |w, cx| w.own_changed(own.iter().any(|s| s.0.ends_with("keybindings.json")), cx)).is_err() { return; }
                if v.is_empty() { continue; }
                let (git, files) = (v.iter().any(|s| watch::of_git(&s.0)), v.iter().any(|s| !watch::of_git(&s.0)));
                let moved = v.iter().any(|s| s.1 && !watch::of_git(&s.0));
                // After a switch to another branch these can be thousands.
                let fates = cx.background_spawn(async move { watch::fates(v) }).await;
                if this.update(cx, |w, cx| {
                    if moved { w.refresh_tree(cx); }
                    if files { w.check_disk(cx); }
                    if git { w.bases.clear(); w.redo_hunks(cx); }
                    w.tell_servers(&fates, cx);
                    w.refresh_git(cx);
                }).is_err() { return; }
            }),
            // Extensions with code can wait until the window is there.
            cx.spawn_in(window, async move |this, cx| { cx.background_executor().timer(Duration::from_millis(900)).await; let _ = this.update_in(cx, |w, window, cx| w.plugins_changed(window, cx)); }),
        ];
        let log = { let mut b = Buffer::new(""); b.lang = "log".into(); cx.new(|cx| { let mut e = Editor::new(Mode::Full, Rc::new(RefCell::new(b)), window, cx); e.read_only = true; e }) };
        let (comet, big) = (cx.new(|cx| Comet::new(17., cx)), cx.new(|cx| Comet::new(168., cx)));
        let debug = crate::debug::Debug::new(window, cx);
        let subs = subs.into_iter().chain([cx.subscribe_in(&log, window, |w, _, e, window, cx| if let EdEvent::GoTo(v) = e { w.go_to(v, window, cx) }), cx.on_app_quit(|w, cx| { w.keep_or_forget(cx); w.debug_quit(); async {} })]).collect();
        let me = cx.weak_entity();
        window.on_window_should_close(cx, move |window, cx| me.update(cx, |w, cx| w.may_close(window, cx)).unwrap_or(true));
        let mut w = Workspace { focus: cx.focus_handle(), roots: vec![], file: None, groups: vec![Group::default()], group: 0, closed: vec![], side: Side::Files, side_open: true, side_w: 264., side_s: Spring::new(264., 24.), rail: Spring::new(0., 26.),
            pane: Pane::Terminal, panel_open: false, panel_h: 250., panel_s: Spring::new(0., 24.), right_open: false, right_w: 380., right_s: Spring::new(0., 24.), grip: None,
            expanded: Default::default(), entries: Default::default(), picked: None, naming: None, tree_scroll: UniformListScrollHandle::new(), tree_job: 0,
            tree_focus: cx.focus_handle(), replace, query, include, case: false, word: false, regex: false, hits: Default::default(), shut: Default::default(), folded: Default::default(), searching: false, replacing: false, search_job: 0, search_error: None,
            git: None, colors: Default::default(), commit, git_busy: 0, git_turn: None, git_asking: None, git_of: None, past: Default::default(), after_commit: false, bases: Default::default(), ext_query, found: vec![], shelf: vec![], ext_busy: None, ticket: None, zed: Default::default(), zed_top: Default::default(), fixes: crate::fixes::Fixes::new(), ext_job: 0, facts: Default::default(), details: Default::default(),
            wind: Default::default(), lint: Default::default(), kits: Default::default(), terms: vec![], term: 0, debug, claude: None, claude_busy: false, palette: None, ticked: None, menu: None, output: log, channel: 0, output_rev: (0, 0), _output: None, servers: Default::default(), dead: Default::default(), offer: None, refused: Default::default(), warm: Default::default(), notes, diags: Default::default(), said: Default::default(),
            keeper: crate::recover::Keeper::new(), keys_page: None, task_state: Default::default(), plugins: Default::default(), toasts: vec![], toast_id: 0, comet, big, watcher: None, watch_tx, later: Default::default(), shown: vec![], tidy: None, untitled: 0, _calm: None, _subs: subs, tasks };
        let (dirs, files): (Vec<_>, Vec<_>) = open.into_iter().map(|p| std::fs::canonicalize(&p).unwrap_or(p)).partition(|p| p.is_dir() || p.extension().is_some_and(|e| e == "code-workspace"));
        w.set_folders(dirs, window, cx);
        for f in files { w.open(&f, None, false, window, cx); }
        if w.groups[0].tabs.is_empty() && w.roots.is_empty() { w.groups[0].tabs.push(Tab::Welcome); w.side_open = false; w.side_s.jump(0.); }
        w.focus_tab(window, cx);
        w
    }

    // ---- folders ----

    pub fn key(&self) -> String { self.file.as_ref().map(|f| f.display().to_string()).unwrap_or_else(|| self.roots.iter().map(|r| r.display().to_string()).collect::<Vec<_>>().join("|")) }
    pub fn title(&self) -> String { match (&self.file, &self.roots[..]) { (Some(f), _) => f.file_stem().unwrap_or_default().to_string_lossy().into_owned(), (_, []) => "Kalpa Code".into(), (_, [r]) => name_of(r), (_, r) => format!("{} + {}", name_of(&r[0]), r.len() - 1) } }
    fn set_folders(&mut self, v: Vec<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        for p in v {
            if p.is_dir() { if !self.roots.contains(&p) { self.roots.push(p); } continue; }
            // A VS Code workspace file: folders relative to it.
            let Some(doc) = config::read_jsonc(&p) else { self.toast(format!("{} can't be read", name_of(&p)), true, cx); continue };
            let base = p.parent().unwrap_or(Path::new("/")).to_path_buf();
            for f in doc["folders"].as_array().into_iter().flatten().filter_map(|f| f["path"].as_str()) { let d = base.join(f); let d = std::fs::canonicalize(&d).unwrap_or(d); if d.is_dir() && !self.roots.contains(&d) { self.roots.push(d); } }
            self.file = Some(p);
        }
        if self.roots.is_empty() { return; }
        self.expanded.extend(self.roots.iter().cloned());
        window.set_window_title(&self.title());
        self.remember(cx);
        self.watch();
        self.refresh_tree(cx);
        self.refresh_git(cx);
        self.restore(window, cx);
        self.warm_up(cx);
    }
    fn watch(&mut self) {
        let tx = self.watch_tx.clone();
        let Ok(mut w) = notify::recommended_watcher(move |e: notify::Result<notify::Event>| if let Ok(e) = e { for s in watch::stirs(e) { let _ = tx.unbounded_send(s); } }) else { return };
        for r in &self.roots { let _ = notify::Watcher::watch(&mut w, r, notify::RecursiveMode::Recursive); }
        let _ = notify::Watcher::watch(&mut w, &config::data_dir(), notify::RecursiveMode::NonRecursive);
        self.watcher = Some(w);
    }
    fn remember(&self, cx: &mut Context<Self>) {
        let mut s = config::load_state();
        let me = match &self.file { Some(f) => vec![f.clone()], None => self.roots.clone() };
        let one = json!(me.iter().map(|p| p.display().to_string()).collect::<Vec<_>>());
        let mut r: Vec<Value> = s["recent"].as_array().cloned().unwrap_or_default();
        r.retain(|x| *x != one);
        r.insert(0, one);
        r.truncate(30);
        s["recent"] = json!(r);
        config::save_state(&s);
        for p in me { cx.add_recent_document(&p); }
    }
    pub fn recent() -> Vec<Vec<PathBuf>> { config::load_state()["recent"].as_array().into_iter().flatten().map(|r| r.as_array().into_iter().flatten().filter_map(Value::as_str).map(PathBuf::from).collect::<Vec<_>>()).filter(|v| !v.is_empty() && v.iter().all(|p| p.exists())).collect() }
    fn restore(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let s = config::load_state()["open"][self.key()].clone();
        if !s.is_object() { return; }
        for t in s["tabs"].as_array().into_iter().flatten().filter_map(|t| t.as_str()) { if let Some(id) = t.strip_prefix("claude:") { let c = self.make_claude(true, window, cx); c.update(cx, |c, cx| c.reopen(id.into(), String::new(), cx)); self.groups[0].tabs.push(Tab::Claude(c)); continue; } let p = PathBuf::from(t); if p.is_file() { self.open(&p, None, false, window, cx); } }
        if let Some(i) = s["at"].as_u64() { let g = &mut self.groups[0]; g.at = (i as usize).min(g.tabs.len().saturating_sub(1)); }
        for id in s["beside"].as_array().into_iter().flatten().filter_map(|t| t.as_str()?.strip_prefix("claude:")) {
            let c = self.make_claude(true, window, cx);
            c.update(cx, |c, cx| c.reopen(id.into(), String::new(), cx));
            if self.groups.len() < 2 { self.groups.push(Group::default()); }
            self.groups[1].tabs.push(Tab::Claude(c));
        }
        self.debug.load(&s["debug"]);
        for e in self.editors() { let r = e.read(cx).buf.clone(); let mut r = r.borrow_mut(); if let Some(b) = r.path.as_ref().and_then(|p| self.debug.breaks.get(p)).cloned() { let n = r.lines(); r.breaks = b.into_iter().filter(|b| b.line < n).collect(); } }
        self.expanded.extend(s["expanded"].as_array().into_iter().flatten().filter_map(Value::as_str).map(PathBuf::from));
        if let Some(n) = s["sideW"].as_f64() { self.side_w = (n as f32).clamp(170., 700.); self.side_s.jump(self.side_w); }
        if let Some(n) = s["rightW"].as_f64() { self.right_w = (n as f32).clamp(280., 900.); }
        if let Some(n) = s["panelH"].as_f64() { self.panel_h = (n as f32).clamp(100., 900.); }
        if s["claude"] == true { self.show_claude(true, window, cx); if let (Some(c), Some(id)) = (&self.claude, s["talk"].as_str()) { c.update(cx, |c, cx| c.reopen(id.into(), String::new(), cx)); } self.right_s.jump(self.right_w); }
        self.refresh_tree(cx);
    }
    pub fn save_session(&self, cx: &App) {
        if self.roots.is_empty() { return; }
        let mut s = config::load_state();
        let talk = |t: &Tab| if let Tab::Claude(c) = t { c.read(cx).session.as_ref().map(|s| format!("claude:{s}")) } else { None };
        let tabs: Vec<String> = self.groups[0].tabs.iter().filter_map(|t| talk(t).or_else(|| self.tab_path(t, cx).map(|p| p.display().to_string()))).collect();
        let beside: Vec<String> = self.groups[1..].iter().flat_map(|g| g.tabs.iter().filter_map(talk)).collect();
        let ex: Vec<String> = self.expanded.iter().take(300).map(|p| p.display().to_string()).collect();
        if !s["open"].is_object() { s["open"] = json!({}); }
        s["open"][self.key()] = json!({"beside": beside, "talk": self.claude.as_ref().and_then(|c| c.read(cx).session.clone()), "tabs": tabs, "at": self.groups[0].at, "expanded": ex, "claude": self.right_open, "sideW": self.side_w, "rightW": self.right_w, "panelH": self.panel_h, "debug": self.debug.save()});
        config::save_state(&s);
    }
    pub fn relative(&self, p: &Path) -> String {
        for r in &self.roots { if let Ok(x) = p.strip_prefix(r) { return if self.roots.len() > 1 { Path::new(&name_of(r)).join(x) } else { x.into() }.display().to_string(); } }
        p.strip_prefix(config::home()).map(|x| format!("~/{}", x.display())).unwrap_or(p.display().to_string())
    }

    pub fn refresh_tree(&mut self, cx: &mut Context<Self>) {
        self.tree_job += 1;
        let (job, roots, open) = (self.tree_job, self.roots.clone(), self.expanded.clone());
        let many = roots.len() > 1;
        let work = cx.background_spawn(async move {
            fn walk(d: &Path, depth: usize, open: &HashSet<PathBuf>, out: &mut Vec<Entry>) {
                let mut v: Vec<(bool, String, PathBuf)> = std::fs::read_dir(d).into_iter().flatten().flatten().filter(|e| !matches!(e.file_name().to_str(), Some(".git" | ".DS_Store"))).map(|e| (!e.file_type().is_ok_and(|t| t.is_dir() || t.is_symlink() && e.path().is_dir()), e.file_name().to_string_lossy().to_lowercase(), e.path())).collect();
                v.sort();
                for (file, _, path) in v { let go = !file && open.contains(&path); out.push(Entry { path: path.clone(), depth, dir: !file, root: false }); if go && depth < 60 { walk(&path, depth + 1, open, out); } }
            }
            let mut out = vec![];
            for r in &roots { if many { out.push(Entry { path: r.clone(), depth: 0, dir: true, root: true }); } if !many || open.contains(r) { walk(r, many as usize, &open, &mut out); } }
            out
        });
        cx.spawn(async move |this, cx| { let v = work.await; let _ = this.update(cx, |w, cx| if w.tree_job == job { w.entries = Rc::new(v); cx.notify(); }); }).detach();
    }
    pub fn refresh_git(&mut self, cx: &mut Context<Self>) {
        // In a big project this takes git a while. One at a time is enough, and once more after it if something changed meanwhile.
        if self.git_asking.is_some() { self.git_asking = Some(true); return; }
        self.git_asking = Some(false);
        let roots = self.roots.clone();
        let work = cx.background_spawn(async move {
            let s = roots.iter().find_map(|r| git::status(r));
            let colors = s.as_ref().map(|s| s.colors()).unwrap_or_default();
            (roots, s, colors)
        });
        cx.spawn(async move |this, cx| {
            let (roots, s, colors) = work.await;
            let _ = this.update(cx, |w, cx| {
                if w.git_asking.take() == Some(true) { w.refresh_git(cx); }
                if w.git_of.as_ref() == Some(&roots) && w.git == s { return; }
                w.git_of = Some(roots);
                w.colors = colors;
                let moved = w.git.as_ref().map(|g| &g.oid) != s.as_ref().map(|s| &s.oid);
                w.git = s;
                if moved { w.load_past(false, cx); if let Some(e) = w.editor() { w.blame_for(&e, cx); } }
                cx.notify();
            });
        }).detach();
    }
    pub fn pull(&mut self, how: &[&str], window: &mut Window, cx: &mut Context<Self>) {
        self.git_do([&["pull"], how].concat().into_iter().map(String::from).collect(), Some(Rc::new(|w, _, cx| w.toast("Pulled", false, cx))), window, cx);
    }
    /// Says what went wrong, in place of git's advice for the command line where there is something better.
    fn git_failed(&mut self, e: String, window: &mut Window, cx: &mut Context<Self>) {
        match git::trouble(&e) {
            Some(git::Trouble::Apart) => {
                let ask = window.prompt(PromptLevel::Info, "You and the remote both have new commits", Some("Merge joins them with a merge commit. Rebase puts your commits after the remote's."), &["Merge", "Rebase", "Cancel"], cx);
                cx.spawn_in(window, async move |this, cx| { let how: &[&str] = match ask.await { Ok(0) => &["--no-rebase", "--no-edit"], Ok(1) => &["--rebase"], _ => return }; let _ = this.update_in(cx, |w, window, cx| w.pull(how, window, cx)); }).detach();
            }
            Some(git::Trouble::Behind) => self.toast("The remote has commits you don't have yet. Pull, then push again.", true, cx),
            Some(git::Trouble::Conflict) => self.toast("Some files were changed on both sides. Open the ones marked ! in Source control, choose what to keep, and stage them. Then press Continue if it is shown.", true, cx),
            Some(git::Trouble::InTheWay) => self.toast("Files you have changed are in the way. Commit, stash or discard those changes, then try again.", true, cx),
            None => self.toast(e, true, cx),
        }
    }
    /// Runs a git command away from the window, and says so if it fails.
    pub fn git_do(&mut self, args: Vec<String>, done: Option<Act>, window: &mut Window, cx: &mut Context<Self>) {
        // These mostly wait for the network, and nothing else has to wait for that.
        let far = matches!(args.first().map(String::as_str), Some("push" | "pull" | "fetch"));
        self.git_work(!far, move |repo| git::run(repo, &args.iter().map(String::as_str).collect::<Vec<_>>()).map(|_| ()), done, window, cx)
    }
    /// Does something in the repository, `in_turn` once everything asked for before it is done.
    pub fn git_work(&mut self, in_turn: bool, what: impl FnOnce(&Path) -> anyhow::Result<()> + Send + 'static, done: Option<Act>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(repo) = self.git.as_ref().map(|g| g.repo.clone()) else { return };
        self.git_busy += 1;
        let (over, next) = futures::channel::oneshot::channel();
        let before = if in_turn { self.git_turn.replace(next) } else { None };
        let work = cx.background_spawn(async move { if let Some(b) = before { let _ = b.await; } let r = what(&repo); drop(over); r });
        cx.spawn_in(window, async move |this, cx| {
            let r = work.await;
            let _ = this.update_in(cx, |w, window, cx| { w.git_busy -= 1; match r { Ok(_) => if let Some(d) = done { d(w, window, cx) }, Err(e) => w.git_failed(e.to_string(), window, cx) } w.bases.clear(); w.redo_hunks(cx); w.refresh_git(cx); w.load_past(false, cx); w.check_disk(cx); cx.notify(); });
        }).detach();
        cx.notify();
    }

    // ---- tabs ----

    pub fn tab(&self) -> Option<&Tab> { let g = &self.groups[self.group]; g.tabs.get(g.at) }
    pub fn editor(&self) -> Option<Entity<Editor>> { match self.tab()? { Tab::Editor(e) => Some(e.clone()), Tab::Diff(d) => Some(d.right.clone()), _ => None } }
    pub fn editors(&self) -> Vec<Entity<Editor>> { self.groups.iter().flat_map(|g| g.tabs.iter()).filter_map(|t| match t { Tab::Editor(e) => Some(e.clone()), _ => None }).collect() }
    pub fn tab_path(&self, t: &Tab, cx: &App) -> Option<PathBuf> { match t { Tab::Editor(e) => e.read(cx).buf.borrow().path.clone(), Tab::Image(p) => Some(p.clone()), _ => None } }
    fn tab_name(&self, t: &Tab, cx: &App) -> String { match t { Tab::Editor(e) => { let b = e.read(cx).buf.clone(); let b = b.borrow(); b.path.as_ref().map(|p| name_of(p)).or(b.name.clone()).unwrap_or_else(|| { let first = b.line_text(0); let t = first.trim(); if t.is_empty() { "Untitled".into() } else { t.chars().take(28).collect() } }) } Tab::Claude(c) => { let t = &c.read(cx).title; if t.is_empty() { "Claude Code".into() } else { t.chars().take(28).collect() } } Tab::Image(p) => name_of(p), Tab::Diff(d) => d.title.clone(), Tab::Welcome => "Welcome".into(), Tab::Settings => "Settings".into(), Tab::Keys => "Keyboard Shortcuts".into(), Tab::Extension(f) => f.name.clone() } }
    fn dirty(&self, t: &Tab, cx: &App) -> bool { matches!(t, Tab::Editor(e) if e.read(cx).buf.borrow().dirty()) }
    /// Tabs that haven't been looked at lately give up their colours, which come back when they are shown.
    fn slim(&mut self, cx: &mut Context<Self>) {
        const KEEP: usize = 8;
        if let Some(e) = self.editor() { let id = e.entity_id(); self.shown.retain(|x| *x != id); self.shown.insert(0, id); }
        for id in self.shown.split_off(self.shown.len().min(KEEP)) {
            let all = self.editors();
            let Some(e) = all.iter().find(|e| e.entity_id() == id) else { continue };
            let buf = e.read(cx).buf.clone();
            if !all.iter().any(|o| self.shown.contains(&o.entity_id()) && Rc::ptr_eq(&o.read(cx).buf, &buf)) { let mut b = buf.borrow_mut(); b.syntax = None; b.layers.clear(); }
        }
        self.tidy = Some(cx.spawn(async move |_, cx| { cx.background_executor().timer(Duration::from_millis(1500)).await; cx.background_spawn(async { config::release_memory() }).await; }));
    }
    pub fn focus_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.slim(cx);
        if let Some(Tab::Claude(c)) = self.tab().cloned() { c.update(cx, |c, cx| c.focus(window, cx)); } else { let f = self.editor().map(|e| e.read(cx).focus.clone()).unwrap_or(self.focus.clone()); window.focus(&f, cx); }
        let g = &self.groups[self.group];
        g.scroll.scroll_to_item(g.at);
        self.reveal(cx);
        self.keep_safe(cx);
        self.tell_claude(cx);
        if let Some(Tab::Editor(e)) = self.tab().cloned() && { let r = e.read(cx); r.blame.as_ref().is_none_or(|b| b.version != r.buf.borrow().version) } { self.blame_for(&e, cx); }
        cx.notify();
    }
    /// Shows the open file in the explorer.
    fn reveal(&mut self, cx: &mut Context<Self>) {
        let Some(p) = self.tab().and_then(|t| self.tab_path(t, cx)) else { return };
        if self.picked.as_ref() == Some(&p) || !self.roots.iter().any(|r| p.starts_with(r)) { return; }
        let mut more = false;
        for a in p.ancestors().skip(1).take_while(|a| self.roots.iter().any(|r| a.starts_with(r))) { more |= self.expanded.insert(a.into()); }
        if more { self.refresh_tree(cx); }
        if let Some(i) = self.entries.iter().position(|e| e.path == p) { self.tree_scroll.scroll_to_item(i, ScrollStrategy::Nearest); }
        self.picked = Some(p);
    }
    pub fn show(&mut self, t: Tab, window: &mut Window, cx: &mut Context<Self>) {
        let same = |a: &Tab| match (a, &t) { (Tab::Welcome, Tab::Welcome) | (Tab::Settings, Tab::Settings) | (Tab::Keys, Tab::Keys) => true, (Tab::Extension(a), Tab::Extension(b)) => a.id == b.id, (Tab::Image(a), Tab::Image(b)) => a == b, _ => false };
        let g = &mut self.groups[self.group];
        if let Some(i) = g.tabs.iter().position(same) { g.at = i; } else { let i = (g.at + 1).min(g.tabs.len()); g.tabs.insert(i, t); g.at = i; }
        self.focus_tab(window, cx);
    }
    pub fn make_editor(&mut self, buf: Rc<RefCell<Buffer>>, window: &mut Window, cx: &mut Context<Self>) -> Entity<Editor> {
        let e = cx.new(|cx| Editor::new(Mode::Full, buf, window, cx));
        let sub = cx.subscribe_in(&e, window, |w, e, ev, window, cx| match ev {
            EdEvent::Changed => w.edited(e, window, cx),
            EdEvent::Moved => { w.tell_claude(cx); cx.notify(); }
            EdEvent::GoTo(v) => w.go_to(v, window, cx),
            EdEvent::Format(part) => w.format(e, *part, true, cx).detach(),
            EdEvent::Break(l) => w.toggle_break(e, *l, cx),
            EdEvent::BreakMenu(l, at) => w.break_menu(e, *l, *at, window, cx),
            EdEvent::Rename | EdEvent::References | EdEvent::QuickFix => w.on_refactor(e, ev, window, cx),
            EdEvent::Focused => { w.pull_errors(cx); if let Some(g) = w.groups.iter().position(|g| matches!(g.tabs.get(g.at), Some(Tab::Editor(x)) if x == e) || matches!(g.tabs.get(g.at), Some(Tab::Diff(d)) if d.has(e))) && g != w.group { w.group = g; w.tell_claude(cx); } cx.notify(); }
            _ => {}
        });
        // Lives as long as the editor does.
        cx.observe_release(&e, move |_, _, _| drop(sub)).detach();
        e
    }
    /// Goes to a place, as a language server names it.
    fn go_to(&mut self, v: &Value, window: &mut Window, cx: &mut Context<Self>) {
        let r = v.get("targetSelectionRange").or(v.get("range")).cloned().unwrap_or_default();
        let Some(p) = v["targetUri"].as_str().or(v["uri"].as_str()).and_then(lsp::from_uri) else { return };
        if let Some(e) = self.open(&p, None, true, window, cx) { e.update(cx, |e, cx| { let at = editor::lsp_range(&e.buf.borrow(), &r); e.go_to_range(at, cx); }); }
    }
    /// Opens a file, or shows it if it is open. A preview is replaced by the next one.
    pub fn open(&mut self, path: &Path, at: Option<(usize, usize)>, preview: bool, window: &mut Window, cx: &mut Context<Self>) -> Option<Entity<Editor>> {
        let path = &std::fs::canonicalize(path).unwrap_or(path.into());
        let go = |e: &Entity<Editor>, cx: &mut Context<Self>| if let Some((l, c)) = at { e.update(cx, |e, cx| e.go_to(l, c, cx)); };
        let here = self.group;
        for g in std::iter::once(here).chain(0..self.groups.len()) {
            if let Some(i) = self.groups[g].tabs.iter().position(|t| self.tab_path(t, cx).as_ref() == Some(path)) {
                self.groups[g].at = i;
                self.group = g;
                let e = self.editor();
                if let Some(e) = &e { if !preview { e.update(cx, |e, _| e.preview = false); } go(e, cx); }
                self.focus_tab(window, cx);
                return e;
            }
        }
        let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase();
        if matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "ico" | "icns" | "tiff") { self.show(Tab::Image(path.clone()), window, cx); return None; }
        let text = match std::fs::metadata(path).and_then(|m| if m.len() > 64 << 20 { Err(std::io::Error::other("larger than 64 MB")) } else { std::fs::read(path) }) {
            Ok(b) => match String::from_utf8(b) { Ok(s) if !s.contains('\0') => s, _ => { self.toast(format!("{} isn't a text file", name_of(path)), false, cx); return None; } },
            Err(e) => { self.toast(format!("{} can't be opened: {e}", name_of(path)), true, cx); return None; }
        };
        let mut b = Buffer::new(&text);
        b.path = Some(path.clone());
        let hl = theme::lang(cx);
        b.lang = hl.detect_language(&name_of(path)).or_else(|| hl.detect_language_by_first_line(&text.chars().take_while(|c| *c != '\n').take(300).collect::<String>())).unwrap_or("text".into());
        b.mark_saved();
        if let Some(v) = self.debug.breaks.get(path) { let n = b.lines(); b.breaks = v.iter().filter(|k| k.line < n).cloned().collect(); }
        let e = self.make_editor(Rc::new(RefCell::new(b)), window, cx);
        e.update(cx, |e, _| { e.preview = preview; e.diags = self.diags.get(path).cloned().unwrap_or_default(); });
        let old = self.groups[here].tabs.iter().position(|t| matches!(t, Tab::Editor(e) if e.read(cx).preview));
        let g = &mut self.groups[here];
        match old { Some(i) => { g.tabs[i] = Tab::Editor(e.clone()); g.at = i; } None => { let i = (g.at + 1).min(g.tabs.len()); g.tabs.insert(i, Tab::Editor(e.clone())); g.at = i; } }
        if let Some(i) = g.tabs.iter().position(|t| matches!(t, Tab::Welcome)) && !preview && g.tabs.len() > 1 { g.tabs.remove(i); if g.at > i { g.at -= 1; } }
        self.serve(&e, cx);
        self.hunks_for(&e, cx);
        self.mark_here(cx);
        go(&e, cx);
        self.focus_tab(window, cx);
        self.trim_servers(cx);
        Some(e)
    }
    fn new_file(&mut self, _: &NewFile, window: &mut Window, cx: &mut Context<Self>) { self.untitled += 1; let e = self.make_editor(Rc::new(RefCell::new(Buffer::new(""))), window, cx); self.show(Tab::Editor(e), window, cx); }
    fn edited(&mut self, e: &Entity<Editor>, window: &mut Window, cx: &mut Context<Self>) {
        self.feel(Mood::Typing, cx);
        self._calm = Some(cx.spawn(async move |this, cx| { cx.background_executor().timer(Duration::from_secs(2)).await; let _ = this.update(cx, |w, cx| if !w.claude_busy { w.feel(Mood::Rest, cx) }); }));
        self.keep_breaks(e, cx);
        self.keep_safe(cx);
        let buf = e.read(cx).buf.clone();
        for o in self.editors() { if &o != e && Rc::ptr_eq(&o.read(cx).buf, &buf) { o.update(cx, |_, cx| cx.notify()); } }
        let auto = Settings::get(cx).str("files.autoSave", "off") == "afterDelay";
        let wait = Settings::get(cx).num("files.autoSaveDelay", 1000.).max(200.) as u64;
        let weak = e.downgrade();
        self.later.insert(e.entity_id(), cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(220)).await;
            let Some(e) = weak.upgrade() else { return };
            let _ = this.update(cx, |w, cx| { e.read(cx).sync_all(); w.pull_errors(cx); w.hunks_for(&e, cx); w.blame_for(&e, cx); });
            if auto { cx.background_executor().timer(Duration::from_millis(wait)).await; let _ = this.update_in(cx, |w, window, cx| if e.read(cx).buf.borrow().path.is_some() { w.write(&e, false, window, cx); }); }
        }));
        cx.notify();
    }
    fn feel(&self, m: Mood, cx: &mut Context<Self>) { let m = if self.claude_busy { Mood::Thinking } else { m }; self.comet.update(cx, |c, cx| c.feel(m, cx)); }

    pub fn save(&mut self, e: Entity<Editor>, as_new: bool, then: Option<Act>, window: &mut Window, cx: &mut Context<Self>) {
        let path = e.read(cx).buf.borrow().path.clone();
        if let Some(p) = path.filter(|_| !as_new) {
            let format = { let l = e.read(cx).buf.borrow().lang.clone(); crate::format::on_save(Settings::get(cx), theme::lang_id(&l)) };
            let fix = e.read(cx).lint.is_some() && crate::eslint::on_save(&Settings::get(cx).map);
            // Someone else may have changed the file since it was read.
            let (dirty, known) = { let b = e.read(cx).buf.clone(); let b = b.borrow(); (b.dirty(), b.mtime) };
            let now = std::fs::metadata(&p).ok().and_then(|m| m.modified().ok());
            if dirty && known.is_some() && now.is_some() && now != known {
                let ask = window.prompt(PromptLevel::Warning, &format!("{} changed on disk", name_of(&p)), Some("Saving will replace what is there now."), &["Replace", "Cancel"], cx);
                cx.spawn_in(window, async move |this, cx| if ask.await == Ok(0) { let _ = this.update_in(cx, |w, window, cx| { if w.write(&e, true, window, cx) && let Some(t) = then { t(w, window, cx) } }); }).detach();
                return;
            }
            if !format && !fix { if self.write(&e, true, window, cx) && let Some(t) = then { t(self, window, cx) } return; }
            // Fixes first, so that what they leave behind is formatted too.
            let job = if fix { e.update(cx, |e, cx| e.fix_all(cx)) } else { Task::ready(()) };
            cx.spawn_in(window, async move |this, cx| { job.await; if format && let Ok(t) = this.update(cx, |w, cx| w.format(&e, false, false, cx)) { t.await; } let _ = this.update_in(cx, |w, window, cx| { if w.write(&e, true, window, cx) && let Some(t) = then { t(w, window, cx) } }); }).detach();
            return;
        }
        let dir = self.roots.first().cloned().unwrap_or(config::home());
        let ask = cx.prompt_for_new_path(&dir, None);
        cx.spawn_in(window, async move |this, cx| if let Ok(Ok(Some(p))) = ask.await {
            let _ = this.update_in(cx, |w, window, cx| {
                { let b = e.read(cx).buf.clone(); let mut b = b.borrow_mut(); b.path = Some(p.clone()); b.mark_unsaved(); b.lang = theme::lang(cx).detect_language(&name_of(&p)).unwrap_or("text".into()); b.syntax = None; }
                let lang = e.read(cx).buf.borrow().lang.clone();
                let rules = theme::rules(cx, &lang);
                e.update(cx, |e, _| { e.rules = rules; e.server = None; e.helper = None; e.wind = None; e.lint = None; });
                if w.write(&e, true, window, cx) { w.serve(&e, cx); if let Some(t) = then { t(w, window, cx) } }
            });
        }).detach();
    }
    fn write(&mut self, e: &Entity<Editor>, loud: bool, _: &mut Window, cx: &mut Context<Self>) -> bool {
        let set = Settings::get(cx);
        let (trim, last) = (set.bool("files.trimTrailingWhitespace", false), set.bool("files.insertFinalNewline", false));
        if trim || last { e.update(cx, |e, cx| {
            let t = e.text();
            let mut n: String = if trim { t.split('\n').map(str::trim_end).collect::<Vec<_>>().join("\n") } else { t.clone() };
            if last && !n.is_empty() && !n.ends_with('\n') { n.push('\n'); }
            if n != t { e.reload(&n, cx); e.buf.borrow_mut().mark_unsaved(); }
        }); }
        let buf = e.read(cx).buf.clone();
        let Some(path) = buf.borrow().path.clone() else { return false };
        let bytes = buf.borrow().bytes();
        if let Err(err) = config::write_atomic(&path, &bytes) { if loud { self.toast(format!("{} wasn't saved: {err}", name_of(&path)), true, cx); } return false; }
        buf.borrow_mut().mark_saved();
        e.update(cx, |e, cx| { e.preview = false; cx.notify(); });
        for s in e.read(cx).servers() { e.read(cx).sync(&s); s.notify("textDocument/didSave", json!({"textDocument":{"uri":lsp::uri(&path)}})); }
        self.pull_errors(cx);
        { let l = buf.borrow().lang.clone(); self.kit_saved(crate::theme::lang_id(&l), cx); }
        if path == Settings::path() { self.reload_settings(cx); }
        if path == crate::keys::path() { crate::keys::apply(cx); cx.refresh_windows(); }
        self.moved_breaks(e, cx);
        self.hunks_for(e, cx);
        self.refresh_git(cx);
        self.keep_safe(cx);
        cx.notify();
        true
    }
    pub fn reload_settings(&mut self, cx: &mut Context<Self>) { let s = Settings::load(); let (t, i) = (s.str("workbench.colorTheme", theme::DEFAULT).to_string(), s.str("workbench.iconTheme", "vs-seti").to_string()); crate::kit::user(&s.map); cx.set_global(s); let f = FileIcons::load(cx, &i); cx.set_global(f); theme::apply(cx, &t); self.recolor(cx); self.wind_settings(cx); self.lint_settings(cx); }
    pub fn recolor(&mut self, cx: &mut Context<Self>) { for e in self.editors() { e.read(cx).buf.borrow_mut().syntax = None; } cx.refresh_windows(); }

    /// Takes in settings that were changed outside, and shortcuts if they were.
    fn own_changed(&mut self, keys: bool, cx: &mut Context<Self>) {
        self.check_disk(cx);
        // What this app writes itself is known already, and what can't be read is still being written.
        if let Some(Value::Object(m)) = config::read_jsonc(&Settings::path()) && m != Settings::get(cx).map { self.reload_settings(cx); }
        if keys { crate::keys::apply(cx); cx.refresh_windows(); }
    }
    /// Takes in changes other programs made to open files.
    pub fn check_disk(&mut self, cx: &mut Context<Self>) {
        for e in self.editors() {
            let buf = e.read(cx).buf.clone();
            let (path, seen, dirty) = { let b = buf.borrow(); (b.path.clone(), b.mtime, b.dirty()) };
            let Some(p) = path else { continue };
            let now = std::fs::metadata(&p).ok().and_then(|m| m.modified().ok());
            if now.is_none() || now == seen || dirty { continue; }
            if let Ok(t) = std::fs::read_to_string(&p) { e.update(cx, |e, cx| e.reload(&t, cx)); self.moved_breaks(&e, cx); self.hunks_for(&e, cx); e.read(cx).sync_all(); self.pull_errors(cx); if p == Settings::path() { self.reload_settings(cx); } if p == crate::keys::path() { crate::keys::apply(cx); } }
        }
    }
    pub fn redo_hunks(&mut self, cx: &mut Context<Self>) { for e in self.editors() { self.hunks_for(&e, cx); } }
    fn hunks_for(&mut self, e: &Entity<Editor>, cx: &mut Context<Self>) {
        let (Some(p), rope) = ({ let b = e.read(cx).buf.borrow(); (b.path.clone(), b.rope.clone()) }) else { return };
        if rope.len_bytes() > 4 << 20 { return; }
        let base = self.bases.get(&p).cloned();
        let (e, p2) = (e.downgrade(), p.clone());
        let have = base.map(|b| b.to_string());
        let work = cx.background_spawn(async move {
            let base = have.or_else(|| git::run(p2.parent()?, &["show", &format!("HEAD:./{}", name_of(&p2))]).ok())?;
            let h = git::hunks(&base.replace("\r\n", "\n"), &rope.to_string());
            Some((base, h))
        });
        cx.spawn(async move |this, cx| { let r = work.await; let _ = this.update(cx, |w, cx| { let (b, h) = match r { Some((b, h)) => (Some(b), h), None => (None, vec![]) }; if let Some(b) = b { w.bases.insert(p, b.into()); } let _ = e.update(cx, |e, cx| if e.hunks != h { e.hunks = h; cx.notify(); }); }); }).detach();
    }

    pub fn close(&mut self, g: usize, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(t) = self.groups.get(g).and_then(|g| g.tabs.get(i)).cloned() else { return };
        if let Tab::Claude(c) = &t && c.read(cx).stops(cx) {
            let c = c.clone();
            let ask = window.prompt(PromptLevel::Warning, "Claude is still working here", Some("Closing the tab stops it. The conversation stays in the list of past ones."), &["Stop and Close", "Cancel"], cx);
            cx.spawn_in(window, async move |this, cx| if ask.await == Ok(0) { let _ = this.update_in(cx, |w, window, cx| { let at = w.groups.iter().enumerate().find_map(|(g, x)| x.tabs.iter().position(|t| matches!(t, Tab::Claude(x) if *x == c)).map(|i| (g, i))); if let Some((g, i)) = at { w.drop_tab(g, i, window, cx); } }); }).detach();
            return;
        }
        let shared = matches!(&t, Tab::Editor(e) if self.editors().iter().filter(|o| Rc::ptr_eq(&o.read(cx).buf, &e.read(cx).buf)).count() > 1);
        if self.dirty(&t, cx) && !shared {
            let Tab::Editor(e) = t else { return };
            let name = self.tab_name(&Tab::Editor(e.clone()), cx);
            let ask = window.prompt(PromptLevel::Warning, &format!("Save changes to {name}?"), Some("They will be lost if you don't save them."), &["Save", "Don't Save", "Cancel"], cx);
            cx.spawn_in(window, async move |this, cx| { let a = ask.await; let _ = this.update_in(cx, |w, window, cx| {
                let shut: Act = { let e = e.clone(); Rc::new(move |w, window, cx| w.close_editor(&e, window, cx)) };
                match a { Ok(0) => w.save(e, false, Some(shut), window, cx), Ok(1) => shut(w, window, cx), _ => {} }
            }); }).detach();
            return;
        }
        self.drop_tab(g, i, window, cx);
    }
    fn close_editor(&mut self, e: &Entity<Editor>, window: &mut Window, cx: &mut Context<Self>) { for g in 0..self.groups.len() { if let Some(i) = self.groups[g].tabs.iter().position(|t| matches!(t, Tab::Editor(x) if x == e)) { return self.drop_tab(g, i, window, cx); } } }
    fn drop_tab(&mut self, g: usize, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        let t = self.groups[g].tabs.remove(i);
        if let Some(p) = self.tab_path(&t, cx) { self.closed.push(p); }
        if let Tab::Editor(e) = &t { let r = e.read(cx); if let Some(p) = &r.buf.borrow().path && !self.editors().iter().any(|o| o != e && Rc::ptr_eq(&o.read(cx).buf, &r.buf)) {
            for s in r.servers() {
                s.notify("textDocument/didClose", json!({"textDocument":{"uri":lsp::uri(p)}}));
                // Nobody would ask about it again.
                if lsp::asks_for_errors(s.name) { self.diags.remove(p); }
            }
        } self.later.remove(&e.entity_id()); }
        let gr = &mut self.groups[g];
        if gr.at > i || gr.at >= gr.tabs.len() { gr.at = gr.at.saturating_sub(1); }
        if gr.tabs.is_empty() && self.groups.len() > 1 { self.groups.remove(g); self.group = self.group.min(self.groups.len() - 1); }
        self.trim_servers(cx);
        self.focus_tab(window, cx);
    }
    fn split(&mut self, _: &SplitRight, window: &mut Window, cx: &mut Context<Self>) {
        let Some(t) = self.tab().cloned() else { return };
        let t = match t { Tab::Editor(e) => { let (buf, s, d, h, sels, scroll) = { let r = e.read(cx); (r.buf.clone(), (r.server.clone(), r.helper.clone(), r.wind.clone(), r.lint.clone()), r.diags.clone(), r.hunks.clone(), r.sels.clone(), r.scroll) }; let n = self.make_editor(buf, window, cx); n.update(cx, |n, _| { (n.server, n.helper, n.wind, n.lint) = s; n.diags = d; n.hunks = h; n.sels = sels; n.scroll = scroll; }); Tab::Editor(n) } Tab::Claude(_) => { let c = self.make_claude(true, window, cx); Tab::Claude(c) } t => t };
        self.groups.insert(self.group + 1, Group { tabs: vec![t], ..Default::default() });
        self.group += 1;
        self.focus_tab(window, cx);
    }
    fn move_tab(&mut self, d: &DragTab, g: usize, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        if d.group >= self.groups.len() || d.at >= self.groups[d.group].tabs.len() || g >= self.groups.len() { return; }
        let t = self.groups[d.group].tabs.remove(d.at);
        let to = i.min(self.groups[g].tabs.len());
        self.groups[g].tabs.insert(to, t);
        self.groups[g].at = to;
        self.group = g;
        let from = &mut self.groups[d.group];
        from.at = from.at.min(from.tabs.len().saturating_sub(1));
        if d.group == g { self.groups[g].at = to; }
        if self.groups[d.group].tabs.is_empty() && self.groups.len() > 1 { self.groups.remove(d.group); if self.group > d.group { self.group -= 1; } }
        self.focus_tab(window, cx);
    }
    /// Whether the window may close now; if not, asks, and closes it later.
    pub fn may_close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.save_session(cx);
        let dirty: Vec<_> = self.editors().into_iter().filter(|e| e.read(cx).buf.borrow().dirty()).collect();
        if dirty.is_empty() { self.keeper.done(); return true; }
        let msg = if dirty.len() == 1 { format!("Save changes to {}?", self.tab_name(&Tab::Editor(dirty[0].clone()), cx)) } else { format!("Save changes to {} files?", dirty.len()) };
        let ask = window.prompt(PromptLevel::Warning, &msg, Some("They will be lost if you don't save them."), &["Save", "Don't Save", "Cancel"], cx);
        cx.spawn_in(window, async move |this, cx| {
            let a = ask.await;
            let _ = this.update_in(cx, |w, window, cx| match a {
                Ok(0) => {
                    let mut all = true;
                    for e in dirty { if e.read(cx).buf.borrow().path.is_some() { all &= w.write(&e, true, window, cx); } else { all = false; w.save(e, false, None, window, cx); } }
                    if all { w.keeper.done(); window.remove_window(); }
                }
                Ok(1) => { w.keeper.done(); window.remove_window() }
                _ => {}
            });
        }).detach();
        false
    }

    // ---- language servers ----

    pub fn serve(&mut self, e: &Entity<Editor>, cx: &mut Context<Self>) {
        let (path, lang) = { let b = e.read(cx).buf.borrow(); (b.path.clone(), b.lang.clone()) };
        let Some(path) = path else { return };
        if !Settings::get(cx).bool("kalpa.languageServers", true) { return; }
        let Some(top) = self.roots.iter().find(|r| path.starts_with(r)).cloned() else { return };
        for (name, args, id) in lsp::servers_for(&lang) {
            if self.dead.contains(name) || crate::tools::find(name).is_none() || e.read(cx).servers().any(|s| s.name == *name) { continue; }
            // The outermost folder of the workspace that looks like a project.
            let marks: &[&str] = match lang.as_str() { "rust" => &["Cargo.toml"], "go" => &["go.work", "go.mod"], "c" | "cpp" => &["compile_commands.json", "CMakeLists.txt"], "swift" => &["Package.swift"], _ => &[] };
            let more = crate::kit::marks(crate::theme::lang_id(&lang));
            let root = path.ancestors().skip(1).take_while(|a| a.starts_with(&top)).filter(|a| marks.iter().any(|m| a.join(m).exists()) || more.iter().any(|m| a.join(m).exists())).last().map(Path::to_path_buf);
            let root = match root { Some(r) => r, None if marks.is_empty() || lang.starts_with('c') => top.clone(), None => return };
            let s = match self.servers.get(&(*name, root.clone())) { Some(s) => s.clone(), None => match lsp::Server::start(name, args, &root, self.notes.clone()) { Ok(s) => { self.servers.insert((name, root.clone()), s.clone()); s } Err(err) => { self.dead.insert(name); self.toast(err.to_string(), true, cx); continue } } };
            self.warm.remove(&root);
            let (text, v) = { let b = e.read(cx).buf.borrow(); s.news(&path, b.version); (b.rope.to_string(), b.version + 1) };
            s.notify("textDocument/didOpen", json!({"textDocument":{"uri":lsp::uri(&path),"languageId":id,"version":v,"text":text}}));
            e.update(cx, |e, _| if lsp::helps(name) { e.helper = Some(s) } else { e.server = Some(s) });
        }
        self.blow(e, cx);
        self.lint(e, cx);
        self.pull_errors(cx);
        self.offer_tools(&lang, cx);
        self.kit_serve(crate::theme::lang_id(&lang), cx);
    }
    pub fn running(&self) -> Vec<Rc<lsp::Server>> { self.servers.values().cloned().collect() }
    pub fn dead_no_more(&mut self, name: &str) { self.dead.remove(name); }
    /// Starts rust-analyzer for Rust projects as they open, since it needs a while before it can suggest anything.
    fn warm_up(&mut self, cx: &mut Context<Self>) {
        self.warm.retain(|p| self.roots.contains(p));
        let name = "rust-analyzer";
        let new: Vec<PathBuf> = self.roots.iter().filter(|r| r.join("Cargo.toml").exists() && !self.servers.contains_key(&(name, r.to_path_buf()))).cloned().collect();
        if new.is_empty() || self.dead.contains(name) || !Settings::get(cx).bool("kalpa.languageServers", true) || config::which(name).is_none() { return; }
        for r in new { if let Ok(s) = lsp::Server::start(name, &[], &r, self.notes.clone()) { self.servers.insert((name, r.clone()), s); self.warm.insert(r); } }
    }
    /// Lets go of servers that no open file uses: rust-analyzer alone can hold a gigabyte. One that was
    /// started with its project waits for the first file.
    fn trim_servers(&mut self, cx: &mut Context<Self>) {
        let used: Vec<Rc<lsp::Server>> = self.editors().iter().flat_map(|e| e.read(cx).servers().collect::<Vec<_>>()).collect();
        self.servers.retain(|k, s| self.warm.contains(&k.1) || used.iter().any(|u| Rc::ptr_eq(u, s)));
        self.said.retain(|k, _| self.servers.keys().any(|s| s.0 == *k));
    }
    pub fn note(&mut self, n: lsp::Note, cx: &mut Context<Self>) {
        match n {
            lsp::Note::Edit(v) => self.server_edit(v, cx),
            lsp::Note::Open(u) => cx.open_url(&u),
            lsp::Note::Trouble(t) => if self.lint.complained.insert(t.clone()) { self.toast(t, false, cx) },
            lsp::Note::AskAgain => self.pull_errors(cx),
            lsp::Note::Diagnostics(by, p, v) => { let v = crate::tasks::once(lsp::merge(self.diags.get(&p).map_or(&[], |d| &d[..]), by, v)); for e in self.editors() { if e.read(cx).buf.borrow().path.as_ref() == Some(&p) { self.fixes.looked_again(&p, &e.read(cx).buf.borrow()); let v = v.clone(); e.update(cx, |e, cx| { e.diags = v; cx.notify(); }); } } if v.is_empty() { self.diags.remove(&p); } else { self.diags.insert(p, v); } }
            lsp::Note::Status(k, s) => { if s.is_empty() { self.said.remove(k); } else { self.said.insert(k, s); } }
            // One that was stopped to start another says so late.
            lsp::Note::Gone(id) => if let Some(k) = self.servers.iter().find(|s| s.1.id == id).map(|s| s.0.0) { self.servers.retain(|s, _| s.0 != k); self.said.remove(k); self.dead.insert(k); for e in self.editors() { e.update(cx, |e, _| { if e.server.as_ref().is_some_and(|s| s.name == k) { e.server = None; } if e.helper.as_ref().is_some_and(|s| s.name == k) { e.helper = None; } if e.wind.as_ref().is_some_and(|s| s.name == k) { e.wind = None; e.untint(); } if e.lint.as_ref().is_some_and(|s| s.name == k) { e.lint = None; } }); } self.toast(if k == "rust-analyzer" { "rust-analyzer isn't running, so Rust has no completion or errors here. To install it: rustup component add rust-analyzer".into() } else { format!("{k} stopped, so its completion and errors are off") }, true, cx); },
        }
    }

    // ---- side things ----

    pub fn toast(&mut self, text: impl Into<String>, bad: bool, cx: &mut Context<Self>) { self.put_toast(text.into(), bad, None, cx) }
    /// With buttons it stays until one is chosen, or it is closed.
    pub fn put_toast(&mut self, text: String, bad: bool, ask: Option<Ask>, cx: &mut Context<Self>) {
        self.toast_id += 1;
        let id = self.toast_id;
        output::say("Kalpa Code", &text);
        let stay = ask.as_ref().is_some_and(|a| !a.items.is_empty());
        self.toasts.push(Toast { id, text, bad, ask });
        if self.toasts.len() > 4 { self.toasts.remove(0); }
        cx.notify();
        if stay { return; }
        cx.spawn(async move |this, cx| { cx.background_executor().timer(Duration::from_secs(if bad { 9 } else { 5 })).await; let _ = this.update(cx, |w, cx| { w.toasts.retain(|t| t.id != id); cx.notify(); }); }).detach();
    }
    pub fn side_width(&self) -> f32 { self.side_w }
    pub fn show_side(&mut self, s: Side, window: &mut Window, cx: &mut Context<Self>) {
        if self.side_open && self.side == s && s != Side::Search { self.side_open = false; self.focus_tab(window, cx); }
        else { self.side = s; self.side_open = true; let f = match s { Side::Search => Some(&self.query), Side::Extensions => Some(&self.ext_query), Side::Git => Some(&self.commit), Side::Files | Side::Debug | Side::Plugin(_) => None }; if let Some(f) = f { let seed = if s == Side::Search { self.editor().map(|e| e.read(cx).selected()).filter(|t| !t.is_empty() && !t.contains('\n')) } else { None }; let f = f.clone(); f.update(cx, |f, cx| { if let Some(t) = seed { f.set_text(&t, cx); } }); window.focus(&f.read(cx).focus.clone(), cx); } }
        if s == Side::Git { self.refresh_git(cx); }
        if let Side::Plugin(id) = s && self.side_open { self.wake_shelf(id, window, cx); }
        if s == Side::Extensions { self.look_at_installed(cx); self.look_at_library(cx); cx.background_spawn(async { extensions::tidy() }).detach(); }
        cx.notify();
    }
    pub fn new_terminal(&mut self, run: Option<(String, Vec<String>)>, window: &mut Window, cx: &mut Context<Self>) {
        let cwd = self.roots.first().cloned().unwrap_or(config::home());
        self.start_terminal(&cwd, run, window, cx);
    }
    pub fn terminal_in(&mut self, dir: &Path, window: &mut Window, cx: &mut Context<Self>) { self.start_terminal(dir, None, window, cx) }
    pub fn start_terminal(&mut self, cwd: &Path, run: Option<(String, Vec<String>)>, window: &mut Window, cx: &mut Context<Self>) {
        let t = match Terminal::open(cwd, run, None, cx) { Ok(t) => t, Err(e) => return self.toast(format!("The terminal didn't start: {e}"), true, cx) };
        cx.subscribe_in(&t, window, |w, t, _: &Exited, window, cx| w.close_term(t, window, cx)).detach();
        cx.observe(&t, |_, _, cx| cx.notify()).detach();
        self.terms.push(t);
        self.term = self.terms.len() - 1;
        (self.pane, self.panel_open) = (Pane::Terminal, true);
        window.focus(&self.terms[self.term].read(cx).focus.clone(), cx);
        cx.notify();
    }
    /// Puts a terminal among the others. It comes into view if `show`, and takes the keyboard only if `focus`.
    pub fn add_term(&mut self, t: Entity<Terminal>, show: bool, focus: bool, window: &mut Window, cx: &mut Context<Self>) {
        cx.observe(&t, |_, _, cx| cx.notify()).detach();
        self.terms.push(t.clone());
        if show || focus { self.reveal_term(&t, cx); }
        if focus { window.focus(&t.read(cx).focus.clone(), cx); }
    }
    pub fn reveal_term(&mut self, t: &Entity<Terminal>, cx: &mut Context<Self>) { if let Some(i) = self.terms.iter().position(|x| x == t) { self.term = i; (self.pane, self.panel_open) = (Pane::Terminal, true); cx.notify(); } }
    pub fn close_term(&mut self, t: &Entity<Terminal>, window: &mut Window, cx: &mut Context<Self>) { if let Some(i) = self.terms.iter().position(|x| x == t) { self.close_terminal(i, window, cx); } }
    pub fn terms_where(&self, f: impl Fn(&Terminal) -> bool, cx: &App) -> Vec<Entity<Terminal>> { self.terms.iter().filter(|t| f(t.read(cx))).cloned().collect() }
    /// Writes every changed file that has a place on the disk. Where someone else changed one meanwhile, asks as usual.
    pub fn save_open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for e in self.editors() {
            let (dirty, p, seen) = { let b = e.read(cx).buf.borrow(); (b.dirty(), b.path.clone(), b.mtime) };
            let Some(p) = p.filter(|_| dirty) else { continue };
            let now = std::fs::metadata(&p).ok().and_then(|m| m.modified().ok());
            if now.is_none() || now == seen { self.write(&e, true, window, cx); } else { self.save(e, false, None, window, cx); }
        }
    }
    fn close_terminal(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) { 
        let t = self.terms.remove(i);
        if self.term > i { self.term -= 1; }
        self.term = self.term.min(self.terms.len().saturating_sub(1));
        self.task_ended(&t, cx);
        if self.terms.is_empty() && self.pane == Pane::Terminal { self.panel_open = false; self.focus_tab(window, cx); }
        cx.notify();
    }
    fn toggle_terminal(&mut self, _: &ToggleTerminal, window: &mut Window, cx: &mut Context<Self>) {
        if self.panel_open && self.pane == Pane::Terminal { self.panel_open = false; return self.focus_tab(window, cx); }
        if self.terms.is_empty() { return self.new_terminal(None, window, cx); }
        (self.pane, self.panel_open) = (Pane::Terminal, true);
        window.focus(&self.terms[self.term].read(cx).focus.clone(), cx);
        cx.notify();
    }
    fn show_claude(&mut self, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.right_open = on;
        if on && self.claude.is_none() { let c = self.make_claude(false, window, cx); self.claude = Some(c); self.tell_claude(cx); }
        cx.notify();
    }
    pub fn make_claude(&mut self, tab: bool, window: &mut Window, cx: &mut Context<Self>) -> Entity<Claude> {
        let cwd = self.roots.first().cloned().unwrap_or(config::home());
        let extra = self.roots.iter().skip(1).cloned().collect();
        let c = cx.new(|cx| { let mut c = Claude::new(cwd, extra, window, cx); c.tab = tab; c });
        cx.subscribe_in(&c, window, |w, c, e, window, cx| match e {
            Out::Open(p, l) => { w.beside_claude(c, window, cx); w.open(p, Some((*l, 0)), true, window, cx); }
            Out::Busy => { let on = w.claudes().iter().any(|c| c.read(cx).busy); if on != w.claude_busy { w.claude_busy = on; w.feel(if on { Mood::Thinking } else { Mood::Happy }, cx); } cx.notify(); }
            Out::Install => w.new_terminal(Some(if cfg!(windows) { (config::SHELL.into(), vec!["-NoExit".into(), "-Command".into(), "irm https://claude.ai/install.ps1 | iex".into()]) } else { (config::SHELL.into(), vec!["-lc".into(), "curl -fsSL https://claude.ai/install.sh | bash; exec \"${SHELL:-sh}\" -l".into()]) }), window, cx),
            Out::SignIn => if let Some(b) = crate::claude::program() { crate::fixes::forget_sign_in(); w.toast("Sign in to Claude in the terminal, then send your message again", false, cx); w.new_terminal(Some((b.display().to_string(), vec!["/login".into()])), window, cx) },
            Out::Terminal(what) => if let Some(b) = crate::claude::program() { w.new_terminal(Some((b.display().to_string(), vec![what.to_string()])), window, cx) },
            Out::Tab(t) => w.claude_tab(t.clone(), window, cx),
            Out::Diff { path, old, new, note, undo } => { w.beside_claude(c, window, cx); let from = undo.then(|| c.downgrade()); w.open_claude_diff(path.clone(), note, old.clone(), new.clone(), from, window, cx) }
            Out::Fork(s) => { let n = w.make_claude(true, window, cx); n.update(cx, |n, cx| n.turn_into(s.clone(), false, cx)); w.show_beside(n, window, cx); }
            Out::Rewind(v) => w.rewind_claude(c, v, cx),
            Out::Rewound => { w.check_disk(cx); w.refresh_tree(cx); w.refresh_git(cx); w.drop_claude_diff(window, cx); }
            Out::Undo(v) => w.undo_claude(c.clone(), v.clone(), window, cx),
            Out::Say(t) => w.toast(t.clone(), false, cx),
            Out::Name(id, name) => {
                let (id, name, file, me) = (id.clone(), name.clone(), c.read(cx).file_of(id), cx.weak_entity());
                // It may be open in another window.
                cx.defer(move |cx| {
                    let mut wait = false;
                    for h in cx.windows().into_iter().filter_map(|w| w.downcast::<Workspace>()) { let _ = h.update(cx, |w, _, cx| for c in w.claudes() { if c.read(cx).session.as_deref() == Some(&id) { wait |= c.update(cx, |c, cx| c.take_name(&name, cx)); } }); }
                    if !wait && let Err(e) = crate::talks::name(&file, &id, &name) { let _ = me.update(cx, |w, cx| w.toast(format!("The name couldn't be saved: {e}"), true, cx)); }
                });
            }
        }).detach();
        // Its name and state are on its tab.
        cx.observe(&c, |_, c, cx| if c.read(cx).tab { cx.notify() }).detach();
        c
    }
    /// Every conversation in this window.
    pub fn claudes(&self) -> Vec<Entity<Claude>> { self.claude.iter().cloned().chain(self.groups.iter().flat_map(|g| &g.tabs).filter_map(|t| if let Tab::Claude(c) = t { Some(c.clone()) } else { None })).collect() }
    /// A file opened from a conversation in a tab goes next to it rather than over it.
    fn beside_claude(&mut self, c: &Entity<Claude>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(g) = self.groups.iter().position(|g| matches!(g.tabs.get(g.at), Some(Tab::Claude(x)) if x == c)) else { return };
        self.group = if self.groups.len() > 1 { if g == 0 { 1 } else { g - 1 } } else { self.groups.insert(0, Group::default()); 0 };
        let _ = window; cx.notify();
    }
    /// A conversation in a tab: a new one, or a past one unless it is open already.
    /// Puts files back as they were at a message, unless that would lose what isn't saved.
    fn rewind_claude(&mut self, c: &Entity<Claude>, v: &[PathBuf], cx: &mut Context<Self>) {
        let busy = self.editors().iter().find_map(|e| { let b = e.read(cx).buf.borrow(); b.path.clone().filter(|p| b.dirty() && v.contains(p)) });
        if let Some(p) = busy { return self.toast(format!("{} has changes you haven't saved. Save or undo those first.", name_of(&p)), true, cx); }
        c.update(cx, |c, cx| c.restore_files(cx));
    }
    pub fn claude_tab(&mut self, t: Option<(String, String)>, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((id, _)) = &t {
            let at = self.groups.iter().enumerate().find_map(|(g, x)| x.tabs.iter().position(|t| matches!(t, Tab::Claude(c) if c.read(cx).session.as_deref() == Some(id))).map(|i| (g, i)));
            if let Some((g, i)) = at { self.group = g; self.groups[g].at = i; return self.focus_tab(window, cx); }
            if self.claude.as_ref().is_some_and(|c| c.read(cx).session.as_deref() == Some(id)) { self.toast("That conversation is open in the panel", false, cx); return self.focus_claude(&FocusClaude, window, cx); }
        }
        let c = self.make_claude(true, window, cx);
        if let Some((id, title)) = t { c.update(cx, |c, cx| c.reopen(id, title, cx)); }
        self.show_beside(c, window, cx);
    }
    fn show_beside(&mut self, c: Entity<Claude>, window: &mut Window, cx: &mut Context<Self>) {
        // Next to the files, so that both can be seen.
        let full = self.groups.iter().any(|g| g.tabs.iter().any(|t| !matches!(t, Tab::Welcome)));
        if self.groups.len() == 1 && full { self.groups.push(Group::default()); }
        self.group = self.groups.len() - 1;
        let g = &mut self.groups[self.group];
        g.tabs.push(Tab::Claude(c));
        g.at = g.tabs.len() - 1;
        self.focus_tab(window, cx);
        self.tell_claude(cx);
    }
    /// Puts files back as they were before Claude changed them. A file he made goes to the Trash.
    fn undo_claude(&mut self, c: Entity<Claude>, v: Vec<(PathBuf, Option<String>)>, window: &mut Window, cx: &mut Context<Self>) {
        let busy = self.editors().iter().find_map(|e| { let b = e.read(cx).buf.borrow(); b.path.clone().filter(|p| b.dirty() && v.iter().any(|x| x.0 == *p)) });
        if let Some(p) = busy { return self.toast(format!("{} has changes you haven't saved. Save or undo those first.", name_of(&p)), true, cx); }
        let what = if v.len() == 1 { name_of(&v[0].0) } else { format!("{} files", v.len()) };
        let ask = window.prompt(PromptLevel::Warning, &format!("Undo Claude's changes to {what}?"), Some("This also undoes your own changes since the conversation began. Files Claude made go to the Trash."), &["Undo", "Cancel"], cx);
        cx.spawn_in(window, async move |this, cx| {
            if ask.await != Ok(0) { return; }
            let r = cx.background_spawn(async move { v.into_iter().filter_map(|(p, was)| match was { Some(t) => config::write_atomic(&p, t.as_bytes()).err().map(|e| format!("{}: {e}", name_of(&p))), None if p.exists() => crate::side::trash(&p).err().map(|e| format!("{}: {e}", name_of(&p))), None => None }).collect::<Vec<_>>() }).await;
            let _ = this.update_in(cx, |w, window, cx| { if let Some(e) = r.first() { w.toast(e.clone(), true, cx); } w.check_disk(cx); w.refresh_tree(cx); w.refresh_git(cx); w.drop_claude_diff(window, cx); c.update(cx, |c, cx| c.recount(cx)); });
        }).detach();
    }
    fn drop_claude_diff(&mut self, window: &mut Window, cx: &mut Context<Self>) { let at = self.groups.iter().enumerate().find_map(|(g, x)| x.tabs.iter().position(|t| matches!(t, Tab::Diff(d) if d.from.is_some())).map(|i| (g, i))); if let Some((g, i)) = at { self.drop_tab(g, i, window, cx); } }
    fn tell_claude(&mut self, cx: &mut Context<Self>) {
        let all = self.claudes();
if all.is_empty() { return; }
        // Beside a conversation it is still the file in view that is meant.
        let ed = self.editor().or_else(|| if matches!(self.tab(), Some(Tab::Claude(_))) { self.groups.iter().rev().find_map(|g| if let Some(Tab::Editor(e)) = g.tabs.get(g.at) { Some(e.clone()) } else { None }) } else { None });
        let ctx = ed.map(|e| { let r = e.read(cx); let b = r.buf.borrow(); let s = r.sels.last().copied(); let t = r.selected(); crate::claude::Context_ { file: b.path.clone(), lines: s.filter(|s| !s.is_empty()).map(|s| b.lines_of(s.start(), s.end())), text: t } }).unwrap_or_default();
        for c in all { let ctx = ctx.clone(); c.update(cx, |c, cx| { c.context = ctx; cx.notify(); }); }
    }
    pub fn focus_back(&mut self, window: &mut Window, cx: &mut Context<Self>) { self.palette = None; self.focus_tab(window, cx); }
    pub fn rescan_extensions(&mut self, cx: &mut Context<Self>) { let set = extensions::scan(); extensions::load_grammars(&set, &theme::lang(cx)); let new = crate::plugins::learn(&set); cx.set_global(set); if new { crate::keys::apply(cx); } self.look_at_installed(cx); self.reload_settings(cx); cx.notify(); }
    pub fn pick_paths(&mut self, dirs: bool, window: &mut Window, cx: &mut Context<Self>, f: impl FnOnce(&mut Self, Vec<PathBuf>, &mut Window, &mut Context<Self>) + 'static) {
        let ask = cx.prompt_for_paths(PathPromptOptions { files: !dirs, directories: dirs, multiple: true, prompt: None });
        cx.spawn_in(window, async move |this, cx| if let Ok(Ok(Some(v))) = ask.await { let _ = this.update_in(cx, |w, window, cx| f(w, v, window, cx)); }).detach();
    }
    /// Opens folders here if this window has none, or in a new window.
    pub fn go_folder(&mut self, v: Vec<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        if self.roots.is_empty() { let v = v.into_iter().map(|p| std::fs::canonicalize(&p).unwrap_or(p)).collect(); self.side_open = true; self.set_folders(v, window, cx); if let Some(i) = self.groups[0].tabs.iter().position(|t| matches!(t, Tab::Welcome)) { self.drop_tab(0, i, window, cx); } self.claude = None; if self.right_open { self.show_claude(true, window, cx); } cx.notify(); }
        else { crate::open_window(v, cx); }
    }
    fn save_workspace(&mut self, _: &SaveWorkspace, window: &mut Window, cx: &mut Context<Self>) {
        let Some(r) = self.roots.first() else { return };
        let ask = cx.prompt_for_new_path(r.parent().unwrap_or(r), Some(&format!("{}.code-workspace", name_of(r))));
        cx.spawn_in(window, async move |this, cx| if let Ok(Ok(Some(p))) = ask.await { let _ = this.update_in(cx, |w, window, cx| {
            let p = if p.extension().is_none_or(|e| e != "code-workspace") { p.with_extension("code-workspace") } else { p };
            w.file = Some(p);
            if let Err(e) = w.write_workspace() { w.toast(e.to_string(), true, cx); }
            w.remember(cx);
            window.set_window_title(&w.title());
            cx.notify();
        }); }).detach();
    }
    fn write_workspace(&self) -> std::io::Result<()> {
        let Some(f) = &self.file else { return Ok(()) };
        // Keeps the settings and anything else VS Code wrote there.
        let mut doc = config::read_jsonc(f).unwrap_or(json!({"settings":{}}));
        let base = f.parent().unwrap_or(Path::new("/"));
        doc["folders"] = json!(self.roots.iter().map(|r| json!({"path": r.strip_prefix(base).map(|p| if p.as_os_str().is_empty() { ".".into() } else { p.display().to_string() }).unwrap_or(r.display().to_string())})).collect::<Vec<_>>());
        config::write_atomic(f, serde_json::to_string_pretty(&doc)?.as_bytes())
    }
    fn folders_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) { if let Err(e) = self.write_workspace() { self.toast(e.to_string(), true, cx); } self.remember(cx); self.watch(); self.refresh_tree(cx); self.refresh_git(cx); window.set_window_title(&self.title()); self.warm_up(cx); self.trim_servers(cx); cx.notify(); }
    pub fn remove_root(&mut self, p: &Path, window: &mut Window, cx: &mut Context<Self>) { self.roots.retain(|r| r != p); self.folders_changed(window, cx); }
    // ---- drawing ----

    fn title_bar(&self, u: &Ui, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let b = |id: &'static str, ic: &'static str, t: &'static str, on: bool| div().id(id).p(px(5.)).rounded(px(6.)).hover(|s| s.bg(u.hover)).child(icon(ic, 16., if on { u.title_fg } else { u.act_dim })).tooltip(tip(t)).on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
        div().id("title").flex().flex_none().items_center().h(px(38.)).w_full().bg(u.title_bg).border_b_1().border_color(u.border).text_color(u.title_fg).text_size(px(12.5))
            .on_mouse_down(MouseButton::Left, |e, w, _| if e.click_count == 2 { w.titlebar_double_click() } else { w.start_window_move() })
            .child(div().w(px(if !cfg!(target_os = "macos") { 6. } else if window.is_fullscreen() { 12. } else { 84. })).flex_none())
            // A Mac has these at the top of the screen.
            .when(!cfg!(target_os = "macos"), |d| d.child(b("mm", "menu", "Menu", true).on_click(cx.listener(|w, _, window, cx| w.main_menu(window, cx)))))
            .child(div().flex_1())
            .child(div().id("center").flex().items_center().justify_center().gap(px(7.)).w(px(420.)).min_w(px(140.)).h(px(25.)).rounded(px(8.)).border_1().border_color(u.input_border.opacity(0.7)).bg(u.input_bg.opacity(0.6)).hover(|s| s.bg(u.hover)).child(icon("search", 13., u.dim)).child(div().truncate().child(SharedString::from(self.title())))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()).on_click(cx.listener(|w, _, window, cx| Palette::open(w, "", window, cx))))
            .child(div().flex_1())
            .child(div().flex().items_center().gap(px(1.)).pr(px(8.))
                .child(b("ts", "layout-sidebar-left", "Side bar (⌘B)", self.side_open).on_click(cx.listener(|w, _, _, cx| { w.side_open = !w.side_open; cx.notify(); })))
                .child(b("tp", "layout-panel", "Panel (⌘J)", self.panel_open).on_click(cx.listener(|w, _, window, cx| w.toggle_panel(&TogglePanel, window, cx))))
                .child(b("tc", "layout-sidebar-right", "Claude Code (⌥⌘B)", self.right_open).on_click(cx.listener(|w, _, window, cx| { let on = !w.right_open; w.show_claude(on, window, cx); })))
                // Some Linux desktops leave these to the app.
                .when(!cfg!(target_os = "macos") && matches!(window.window_decorations(), Decorations::Client { .. }), |d| d
                    .child(b("wn", "chrome-minimize", "Minimize", true).ml(px(8.)).on_click(|_, w, _| w.minimize_window()))
                    .child(b("wx", if window.is_maximized() { "chrome-restore" } else { "chrome-maximize" }, "Maximize", true).on_click(|_, w, _| w.zoom_window()))
                    .child(b("wc", "chrome-close", "Close", true).on_click(|_, w, cx| w.dispatch_action(Box::new(CloseWindow), cx)))))
    }
    /// The edges by which such a window is made larger.
    fn window_edges(&self, window: &Window) -> Vec<Div> {
        if cfg!(target_os = "macos") || window.is_maximized() || window.is_fullscreen() || !matches!(window.window_decorations(), Decorations::Client { .. }) { return vec![]; }
        use ResizeEdge::*;
        let (thin, long) = (px(5.), px(14.));
        let e = |d: Div, at: ResizeEdge, c: CursorStyle| d.absolute().cursor(c).occlude().on_mouse_down(MouseButton::Left, move |_, w, _| w.start_window_resize(at));
        vec![e(div().top_0().left(long).right(long).h(thin), Top, CursorStyle::ResizeUpDown), e(div().bottom_0().left(long).right(long).h(thin), Bottom, CursorStyle::ResizeUpDown),
            e(div().left_0().top(long).bottom(long).w(thin), Left, CursorStyle::ResizeLeftRight), e(div().right_0().top(long).bottom(long).w(thin), Right, CursorStyle::ResizeLeftRight),
            e(div().top_0().left_0().w(long).h(thin), TopLeft, CursorStyle::ResizeUpLeftDownRight), e(div().top_0().right_0().w(long).h(thin), TopRight, CursorStyle::ResizeUpRightDownLeft),
            e(div().bottom_0().left_0().w(long).h(thin), BottomLeft, CursorStyle::ResizeUpRightDownLeft), e(div().bottom_0().right_0().w(long).h(thin), BottomRight, CursorStyle::ResizeUpLeftDownRight)]
    }
    /// What the menu bar of a Mac has and nothing else on the screen does. The rest is in the command palette.
    fn main_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        macro_rules! m { ($m:expr; $($n:literal $a:expr),*) => { $m$(.add($n, |_, w, cx| w.dispatch_action(Box::new($a), cx)))* } }
        let i = m!(Items::default(); "New File" NewFile, "New Window" NewWindow).line();
        let i = m!(i; "Open Folder…" OpenFolder, "Open File…" OpenFile, "Open Recent…" OpenRecent, "Clone Repository…" GitClone, "Add Folder to Workspace…" AddFolder).line();
        let i = m!(i; "Save" Save, "Save As…" SaveAs, "Save All" SaveAll).line();
        let i = m!(i; "Command Palette…" Commands, "Settings" OpenSettings, "Keyboard Shortcuts" OpenKeys, "Color Theme…" PickTheme, "Import from VS Code…" ImportVsCode).line();
        let i = m!(i; "Check for Updates…" CheckUpdates, "About Kalpa Code" About, "Quit" crate::Quit);
        self.open_menu(point(px(8.), px(36.)), i, window, cx);
    }
    fn toggle_panel(&mut self, _: &TogglePanel, window: &mut Window, cx: &mut Context<Self>) { if self.panel_open { self.panel_open = false; self.focus_tab(window, cx); } else if self.pane == Pane::Terminal { self.toggle_terminal(&ToggleTerminal, window, cx); } else { self.show_pane(self.pane, window, cx); } cx.notify(); }
    fn activity_bar(&self, u: &Ui, cx: &mut Context<Self>) -> impl IntoElement {
        let items = [(Side::Files, "files", "Explorer (⇧⌘E)"), (Side::Search, "search", "Search (⇧⌘F)"), (Side::Git, "source-control", "Source control (⌃⇧G)"), (Side::Debug, "debug-alt", "Run and debug (⇧⌘D)"), (Side::Extensions, "extensions", "Extensions (⇧⌘X)")];
        let n = self.git.as_ref().map_or(0, |g| g.staged.len() + g.changes.len());
        div().relative().flex().flex_col().flex_none().w(px(48.)).h_full().bg(u.act_bg).border_r_1().border_color(u.border)
            .when(self.side_open, |d| d.child(div().absolute().left_0().top(px(self.rail.value * 48. + 12.)).w(px(2.5)).h(px(24.)).rounded(px(2.)).bg(u.accent)))
            .children(items.into_iter().enumerate().map(|(i, (s, ic, t))| {
                let on = self.side_open && self.side == s;
                div().id(("act", i)).group("act").relative().size(px(48.)).flex().items_center().justify_center().child(icon(ic, 23., if on { u.act_fg } else { u.act_dim }).group_hover("act", |s| s.text_color(u.act_fg)))
                    .when(s == Side::Git && n > 0, |d| d.child(badge(n, u).absolute().right(px(6.)).bottom(px(8.)))).tooltip(tip(t)).on_click(cx.listener(move |w, _, window, cx| w.show_side(s, window, cx)))
            }))
            .children(self.shelf_icons(u, cx))
            .child(div().flex_1())
            .child(div().id("claude").group("act").size(px(48.)).flex().items_center().justify_center().child(icon("claude", 22., if self.right_open { u.accent } else { u.act_dim }).group_hover("act", |s| s.text_color(u.act_fg))).tooltip(tip("Claude Code (⌥⌘B)")).on_click(cx.listener(|w, _, window, cx| { let on = !w.right_open; w.show_claude(on, window, cx); if on && let Some(c) = &w.claude { c.clone().update(cx, |c, cx| c.focus(window, cx)); } })))
            .child(div().id("gear").group("act").size(px(48.)).flex().items_center().justify_center().child(icon("settings-gear", 22., u.act_dim).group_hover("act", |s| s.text_color(u.act_fg))).tooltip(tip("Settings (⌘,)")).on_click(cx.listener(|w, _, window, cx| w.show(Tab::Settings, window, cx))))
    }
    fn tab_menu(&mut self, g: usize, i: usize, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        self.group = g;
        self.groups[g].at = i;
        self.focus_tab(window, cx);
        let n = self.groups[g].tabs.len();
        let path = self.tab_path(&self.groups[g].tabs[i], cx);
        let m = Items::default().add("Close", move |w, window, cx| w.close(g, i, window, cx)).add_if(n > 1, "Close Others", move |w, window, cx| w.close_many(g, |k| k != i, window, cx))
            .add_if(i + 1 < n, "Close to the Right", move |w, window, cx| w.close_many(g, |k| k > i, window, cx)).add("Close All", move |w, window, cx| w.close_many(g, |_| true, window, cx)).line();
        let m = match &path { Some(p) => self.path_items(m, p).add("Reveal in Explorer", move |w, window, cx| { if !(w.side_open && w.side == Side::Files) { w.show_side(Side::Files, window, cx); } w.picked = None; w.reveal(cx); }).line(), None => m };
        let m = m.add("Split Right", |w, window, cx| w.split(&SplitRight, window, cx));
        self.open_menu(at, m, window, cx);
    }
    /// Closes the tabs `which` picks. Files that aren't saved stay open.
    fn close_many(&mut self, g: usize, which: impl Fn(usize) -> bool, window: &mut Window, cx: &mut Context<Self>) {
        let mut kept = 0;
        for i in (0..self.groups.get(g).map_or(0, |g| g.tabs.len())).rev().filter(|i| which(*i)) {
            let t = self.groups[g].tabs[i].clone();
            if self.dirty(&t, cx) || matches!(&t, Tab::Claude(c) if c.read(cx).stops(cx)) { kept += 1; } else { self.drop_tab(g, i, window, cx); }
        }
        if kept > 0 { self.toast(if kept == 1 { "One tab has unsaved or running work, so it stays open".to_string() } else { format!("{kept} tabs have unsaved or running work, so they stay open") }, false, cx); }
    }
    pub fn open_beside(&mut self, p: &Path, window: &mut Window, cx: &mut Context<Self>) {
        if self.groups.len() < 2 { self.split(&SplitRight, window, cx); } else { self.group = (self.group + 1) % self.groups.len(); }
        self.open(p, None, false, window, cx);
    }
    pub fn end_terminal(&mut self, window: &mut Window, cx: &mut Context<Self>) { if !self.terms.is_empty() { let i = self.term; self.close_terminal(i, window, cx) } }
    /// The names of the output channels: the app's own first, then those of extensions.
    fn channels(&self) -> Vec<SharedString> { output::CHANNELS.iter().map(|c| (*c).into()).chain(self.plugins.said.iter().map(|c| c.name.clone().into())).collect() }
    /// Shows what an extension wrote.
    pub fn show_said(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) { self.channel = output::CHANNELS.len() + i; self.show_pane(Pane::Output, window, cx); }
    /// Fills the Output panel now, and again whenever something is said while it is open.
    fn show_output(&mut self, i: usize, cx: &mut Context<Self>) {
        self.channel = i;
        self.fill_output(cx);
        self._output = Some(cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_millis(400)).await;
            let Ok(true) = this.update(cx, |w, cx| { let on = w.panel_open && w.pane == Pane::Output; if on { w.fill_output(cx); } on }) else { return };
        }));
        cx.notify();
    }
    fn fill_output(&mut self, cx: &mut Context<Self>) {
        let own = self.channel.checked_sub(output::CHANNELS.len()).map(|i| self.plugins.said.get(i));
        let now = (self.channel, match own { None => output::rev(self.channel), Some(c) => c.map_or(0, |c| c.rev) });
        if self.output_rev == now { return; }
        self.output_rev = now;
        let t = match own { None => output::text(self.channel), Some(c) => c.map_or(String::new(), |c| c.text.clone()) };
        self.output.update(cx, |e, cx| { e.read_only = false; e.set_text(&t, cx); e.buf.borrow_mut().forget(); e.read_only = true; let last = e.buf.borrow().lines() - 1; e.go_to(last, 0, cx); });
    }
    pub fn show_pane(&mut self, p: Pane, window: &mut Window, cx: &mut Context<Self>) {
        self.pane = p;
        self.panel_open = true;
        match p {
            Pane::Terminal if self.terms.is_empty() => return self.new_terminal(None, window, cx),
            Pane::Terminal => window.focus(&self.terms[self.term].read(cx).focus.clone(), cx),
            Pane::Output => { self.output_rev = (usize::MAX, 0); self.show_output(self.channel, cx); }
            _ => {}
        }
        cx.notify();
    }
    fn tab_bar(&self, g: usize, u: &Ui, cx: &mut Context<Self>) -> impl IntoElement {
        let gr = &self.groups[g];
        let live = g == self.group;
        div().flex().flex_none().h(px(36.)).w_full().bg(u.tabs_bg).child(div().id(("tabs", g)).flex().flex_1().min_w_0().h_full().overflow_x_scroll().track_scroll(&gr.scroll)
            .children(gr.tabs.iter().enumerate().map(|(i, t)| {
                let on = i == gr.at;
                let (name, dirty) = (self.tab_name(t, cx), self.dirty(t, cx));
                let path = self.tab_path(t, cx);
                let state = path.as_ref().and_then(|p| self.colors.get(p));
                let errs = path.as_ref().is_some_and(|p| self.diags.get(p).is_some_and(|d| d.iter().any(|d| d.severity == 1)));
                let preview = matches!(t, Tab::Editor(e) if e.read(cx).preview);
                let color = if errs { u.error } else { match state { Some('U' | 'A') => u.added, Some('M' | 'R') => u.modified, _ if on => u.tab_fg, _ => u.tab_dim } };
                let ic = match t { Tab::Claude(c) => icon(if c.read(cx).asking().is_some() { "bell-dot" } else if c.read(cx).busy { "loading" } else { "claude" }, 14., rgb(0xd97757).into()).into_any_element(), Tab::Welcome => icon("home", 14., u.dim).into_any_element(), Tab::Settings => icon("settings-gear", 14., u.dim).into_any_element(), Tab::Keys => icon("keyboard", 14., u.dim).into_any_element(), Tab::Extension(_) => icon("extensions", 14., u.dim).into_any_element(), Tab::Diff(..) => icon("diff", 14., u.dim).into_any_element(), Tab::Image(_) => icon("file-media", 14., u.dim).into_any_element(), Tab::Editor(_) => file_icon(cx, &name, None) };
                let drag = DragTab { group: g, at: i, name: name.clone().into() };
                div().id(("tab", i)).group("tab").relative().flex().flex_none().items_center().gap(px(6.)).h_full().pl(px(11.)).pr(px(6.)).border_r_1().border_color(u.border).text_size(px(12.5)).text_color(if live || on { color } else { color.opacity(0.75) }).when(preview, |d| d.italic())
                    .map(|d| if on { d.bg(u.tab_on).child(div().absolute().top_0().left_0().right_0().h(px(2.)).bg(if live { u.accent } else { u.border })) } else { d.border_b_1().hover(|s| s.bg(u.hover)) })
                    .child(ic).child(SharedString::from(name))
                    .child(div().id("x").relative().size(px(20.)).rounded(px(5.)).flex().items_center().justify_center().hover(|s| s.bg(u.active))
                        .when(dirty, |d| d.child(div().absolute().size(px(8.)).rounded_full().bg(u.tab_dim).group_hover("tab", |s| s.opacity(0.))))
                        .child(icon("close", 14., u.dim).opacity(if on && !dirty { 1. } else { 0. }).group_hover("tab", |s| s.opacity(1.))).on_click(cx.listener(move |w, _, window, cx| { cx.stop_propagation(); w.close(g, i, window, cx); })))
                    .when_some(path, |d, p| d.tooltip(tip(self.relative(&p))))
                    .on_mouse_down(MouseButton::Left, cx.listener(move |w, e: &MouseDownEvent, window, cx| { w.group = g; w.groups[g].at = i; if e.click_count == 2 && let Some(e) = w.editor() { e.update(cx, |e, _| e.preview = false); } w.focus_tab(window, cx); }))
                    .on_mouse_down(MouseButton::Middle, cx.listener(move |w, _, window, cx| w.close(g, i, window, cx)))
                    .on_mouse_down(MouseButton::Right, cx.listener(move |w, e: &MouseDownEvent, window, cx| w.tab_menu(g, i, e.position, window, cx)))
                    .on_drag(drag, |d, _, _, cx| cx.new(|_| d.clone())).drag_over::<DragTab>(|s, _, _, cx| s.bg(ui(cx).accent.opacity(0.18))).on_drop(cx.listener(move |w, d: &DragTab, window, cx| w.move_tab(d, g, i, window, cx)))
            }))
            .child(div().id("rest").flex_1().h_full().min_w(px(40.)).border_b_1().border_color(u.border).drag_over::<DragTab>(|s, _, _, cx| s.bg(ui(cx).accent.opacity(0.10))).on_drop(cx.listener(move |w, d: &DragTab, window, cx| w.move_tab(d, g, usize::MAX, window, cx)))))
            .child(div().flex().flex_none().items_center().px(px(6.)).border_b_1().border_color(u.border).child(div().id("split").p(px(5.)).rounded(px(5.)).hover(|s| s.bg(u.hover)).child(icon("split-horizontal", 15., u.dim)).tooltip(tip("Split right (⌘\\)")).on_click(cx.listener(move |w, _, window, cx| { w.group = g; w.split(&SplitRight, window, cx); }))))
    }
    fn group_view(&self, g: usize, u: &Rc<Ui>, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let gr = &self.groups[g];
        let t = gr.tabs.get(gr.at);
        let crumbs = t.and_then(|t| self.tab_path(t, cx)).map(|p| self.relative(&p));
        let body = match t {
            Some(Tab::Editor(e)) => e.clone().into_any_element(),
            Some(Tab::Claude(c)) => c.clone().into_any_element(),
            Some(Tab::Diff(d)) => self.diff_view(d, u, cx).into_any_element(),
            Some(Tab::Image(p)) => div().size_full().flex().items_center().justify_center().p(px(30.)).child(img(p.clone()).max_w_full().max_h_full().object_fit(ObjectFit::ScaleDown)).into_any_element(),
            Some(Tab::Welcome) => self.welcome(u, cx).into_any_element(),
            Some(Tab::Settings) => self.settings(u, window, cx).into_any_element(),
            Some(Tab::Keys) => self.shortcuts_page(u, cx),
            Some(Tab::Extension(f)) => self.extension_page(f, u, cx).into_any_element(),
            None => self.blank(u, window, cx).into_any_element(),
        };
        div().flex().flex_col().flex_1().min_w_0().h_full().bg(u.bg).when(g > 0, |d| d.border_l_1().border_color(u.border))
            .when(!gr.tabs.is_empty(), |d| d.child(self.tab_bar(g, u, cx)))
            .when_some(crumbs, |d, c| { let c = c.trim_start_matches('/'); let n = c.split('/').count(); d.child(div().flex().flex_none().items_center().gap(px(3.)).h(px(23.)).px(px(13.)).text_size(px(12.)).text_color(u.dim).overflow_hidden().children(c.split('/').enumerate().flat_map(|(i, s)| [(i > 0).then(|| icon("chevron-right", 12., u.dim).into_any_element()), Some(div().flex_none().when(i + 1 == n, |d| d.text_color(u.text)).child(SharedString::from(s.to_string())).into_any_element())]).flatten())) })
            .child(div().relative().flex_1().min_h_0().w_full().child(body).children(self.problems_card(g, u, cx)))
    }
    fn blank(&self, u: &Ui, _: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let keys: [(&str, Box<dyn Action>); 5] = [("Go to file", Box::new(QuickOpen)), ("Show all commands", Box::new(Commands)), ("Find in files", Box::new(ShowSearch)), ("Open the terminal", Box::new(ToggleTerminal)), ("Talk to Claude", Box::new(FocusClaude))];
        div().size_full().flex().flex_col().items_center().justify_center().gap(px(22.)).child(self.big.clone())
            .child(div().flex().flex_col().gap(px(8.)).text_size(px(12.5)).text_color(u.dim).children(keys.into_iter().map(|(t, a)| div().flex().gap(px(14.)).child(div().w(px(140.)).text_right().child(t)).child(div().w(px(110.)).text_color(u.text).child(SharedString::from(crate::keys::shown(&*a, cx)))))))
    }
    fn welcome(&self, u: &Ui, cx: &mut Context<Self>) -> impl IntoElement {
        let row = |id: &'static str, ic: &'static str, t: &'static str| div().id(id).flex().items_center().gap(px(10.)).h(px(32.)).px(px(9.)).ml(px(-9.)).rounded(px(7.)).cursor_pointer().hover(|s| s.bg(u.hover)).child(icon(ic, 16., u.accent)).child(t);
        let head = |t: &'static str| div().text_size(px(13.)).font_weight(FontWeight::SEMIBOLD).mb(px(6.)).child(t);
        let recent = Self::recent();
        div().id("welcome").size_full().overflow_y_scroll().child(div().min_h_full().flex().items_center().justify_center().py(px(30.)).child(div().flex().flex_col().w(px(680.)).max_w_full().px(px(24.))
            .child(div().flex().items_center().gap(px(26.)).child(self.big.clone()).child(div().flex().flex_col().gap(px(5.)).child(div().text_size(px(34.)).line_height(px(40.)).font_weight(FontWeight::SEMIBOLD).child("Kalpa Code")).child(div().text_size(px(14.)).text_color(u.dim).child("A small, quick code editor. That's Ketu, who keeps you company."))))
            .child(div().flex().gap(px(48.)).mt(px(26.)).text_size(px(13.))
                .child(div().w(px(240.)).flex_none().flex().flex_col().child(head("Start"))
                    .child(row("w1", "folder-opened", "Open a folder").on_click(cx.listener(|w, _, window, cx| w.pick_paths(true, window, cx, |w, v, window, cx| w.go_folder(v, window, cx)))))
                    .child(row("w2", "new-file", "New file").on_click(cx.listener(|w, _, window, cx| w.new_file(&NewFile, window, cx))))
                    .child(row("w3", "go-to-file", "Open a file").on_click(cx.listener(|w, _, window, cx| w.pick_paths(false, window, cx, |w, v, window, cx| for p in v { w.open(&p, None, false, window, cx); }))))
                    .child(row("w7", "repo-clone", "Clone a repository").on_click(cx.listener(|w, _, window, cx| w.ask_clone(window, cx))))
                    .child(row("w4", "claude", "Talk to Claude").on_click(cx.listener(|w, _, window, cx| w.focus_claude(&FocusClaude, window, cx))))
                    .child(row("w5", "color-mode", "Choose a theme").on_click(cx.listener(|w, _, window, cx| Palette::open(w, "theme ", window, cx))))
                    .child(row("w6", "cloud-download", "Bring settings from VS Code").on_click(cx.listener(|w, _, window, cx| w.import(&ImportVsCode, window, cx)))))
                .child(div().flex_1().min_w_0().flex().flex_col().child(head("Recent")).when(recent.is_empty(), |d| d.child(div().text_color(u.dim).child("Folders you open will be listed here"))).children(recent.into_iter().take(7).enumerate().map(|(i, v)| {
                    let (n, d) = (v.iter().map(|p| p.file_stem().unwrap_or_default().to_string_lossy().into_owned()).collect::<Vec<_>>().join(" + "), self.relative(v[0].parent().unwrap_or(&v[0])));
                    div().id(("r", i)).flex().items_baseline().gap(px(9.)).h(px(32.)).pt(px(6.)).px(px(9.)).ml(px(-9.)).rounded(px(7.)).cursor_pointer().hover(|s| s.bg(u.hover)).child(div().flex_none().text_color(u.link).child(SharedString::from(n))).child(div().flex_1().min_w_0().truncate().text_size(px(12.)).text_color(u.dim).child(SharedString::from(d))).on_click(cx.listener(move |w, _, window, cx| w.go_folder(v.clone(), window, cx)))
                }))))))
    }
    fn panel(&self, u: &Ui, cx: &mut Context<Self>) -> impl IntoElement {
        let debug = (self.pane == Pane::Debug).then(|| self.debug_pane(u, cx));
        let bad = (self.pane == Pane::Problems).then(|| self.problems(u, cx));
        let total = self.diags.values().flatten().filter(|d| d.severity < 4).count();
        let t = |id: &'static str, n: &'static str, p: Pane| { let on = self.pane == p; div().id(id).relative().h_full().flex().items_center().gap(px(6.)).px(px(9.)).text_color(if on { u.text } else { u.dim }).hover(|s| s.text_color(u.text)).child(n).when(on, |d| d.child(div().absolute().left(px(9.)).right(px(9.)).bottom_0().h(px(2.)).rounded(px(1.)).bg(u.accent))).on_click(cx.listener(move |w, _, window, cx| w.show_pane(p, window, cx))) };
        let body = match self.pane {
            Pane::Terminal => match self.terms.get(self.term) { Some(t) => div().size_full().px(px(12.)).py(px(4.)).child(t.clone()).into_any_element(), None => div().into_any_element() },
            Pane::Output => div().size_full().bg(u.bg).child(self.output.clone()).into_any_element(),
            Pane::Debug => debug.unwrap_or_else(|| div().into_any_element()),
            Pane::Problems => bad.unwrap_or_else(|| div().into_any_element()),
        };
        div().size_full().flex().flex_col().bg(u.panel_bg).border_t_1().border_color(u.border)
            .child(div().flex().flex_none().items_center().h(px(34.)).px(px(6.)).text_size(px(12.5))
                .child(t("pp", "Problems", Pane::Problems).when(total > 0, |d| d.child(badge(total, u)))).child(t("po", "Output", Pane::Output)).child(t("pd", "Debug Console", Pane::Debug)).child(t("pt", "Terminal", Pane::Terminal)).child(div().flex_1())
                .when(self.pane == Pane::Output, |d| d.child(div().id("chan").flex().items_center().gap(px(5.)).h(px(24.)).px(px(8.)).rounded(px(6.)).border_1().border_color(u.input_border).bg(u.input_bg).hover(|s| s.bg(u.hover)).child(self.channels().get(self.channel).cloned().unwrap_or_default()).child(icon("chevron-down", 13., u.dim))
                        .on_click(cx.listener(|w, e: &ClickEvent, window, cx| { let m = w.channels().into_iter().enumerate().fold(Items::default(), |m, (i, c)| m.add(c, move |w, _, cx| w.show_output(i, cx))); w.open_menu(e.position(), m, window, cx); })))
                    .child(button("co", "clear-all", "Clear the output", u).on_click(cx.listener(|w, _, _, cx| { match w.channel.checked_sub(output::CHANNELS.len()) { None => output::clear(w.channel), Some(i) => if let Some(c) = w.plugins.said.get_mut(i) { c.text.clear(); c.rev += 1; } } w.fill_output(cx); }))))
                .when(self.pane == Pane::Debug, |d| d.child(button("cd", "clear-all", "Clear the console", u).on_click(cx.listener(|w, _, _, cx| w.debug_clear(cx)))))
                .when(self.pane == Pane::Terminal, |d| d.children(self.terms.iter().enumerate().filter(|_| self.terms.len() > 1).map(|(i, t)| { let on = i == self.term; div().id(("tt", i)).group("tt").flex().items_center().gap(px(5.)).h(px(24.)).px(px(7.)).max_w(px(150.)).rounded(px(5.)).when(on, |d| d.bg(u.active)).hover(|s| s.bg(u.hover)).child(icon("terminal", 13., u.dim)).child(div().truncate().child(SharedString::from(t.read(cx).title.clone())))
                        .child(div().id("k").opacity(0.).group_hover("tt", |s| s.opacity(1.)).child(icon("close", 12., u.dim)).on_click(cx.listener(move |w, _, window, cx| { cx.stop_propagation(); w.close_terminal(i, window, cx) }))).on_click(cx.listener(move |w, _, window, cx| { w.term = i; window.focus(&w.terms[i].read(cx).focus.clone(), cx); cx.notify(); })) }))
                    .child(button("nt", "add", "New terminal (⌃⇧`)", u).on_click(cx.listener(|w, _, window, cx| w.new_terminal(None, window, cx)))).child(button("kt", "trash", "End this terminal", u).on_click(cx.listener(|w, _, window, cx| if !w.terms.is_empty() { let i = w.term; w.close_terminal(i, window, cx) }))))
                .child(button("cp", "close", "Close the panel (⌘J)", u).on_click(cx.listener(|w, _, window, cx| { w.panel_open = false; w.focus_tab(window, cx); }))))
            .child(div().flex_1().min_h_0().child(body))
    }
    pub fn check_updates(&mut self, cx: &mut Context<Self>) {
        self.toast("Looking for a new version…", false, cx);
        cx.spawn(async move |this, cx| {
            let r = crate::update::look(cx).await;
            let _ = this.update(cx, |w, cx| match r { Ok(true) => {} Ok(false) => w.toast(concat!("Kalpa Code ", env!("CARGO_PKG_VERSION"), " is the newest version"), false, cx), Err(e) => w.toast(format!("Couldn't look for a new version: {e}"), true, cx) });
        }).detach();
    }
    /// A newer version of the app: what is in it, how far it has come, and then a way to start it.
    fn update_view(&self, u: &Ui, cx: &mut Context<Self>) -> Option<AnyElement> {
        use crate::update::{self, State};
        let g = cx.try_global::<update::Updates>().filter(|g| !g.later)?;
        let begun = if let State::Found(n) = &g.state { update::begun(n) } else { 0 };
        let (title, text, notes) = match &g.state {
            State::None => return None,
            State::Found(n) => (format!("Kalpa Code {} is out", n.version), if !update::can() { format!("You have {}.", update::NOW) } else if begun > 0 { format!("You have {}. {begun} of about {} MB are here already.", update::NOW, update::size(n)) } else { format!("You have {}. About {} MB to download.", update::NOW, update::size(n)) }, n.notes.clone()),
            State::Getting(n, got) => (format!("Downloading Kalpa Code {}…", n.version), format!("{} of about {} MB. You can keep working.", got.load(std::sync::atomic::Ordering::Relaxed) >> 20, update::size(n)), vec![]),
            State::Ready(n, _) => (format!("Kalpa Code {} is ready", n.version), "It takes over the next time you quit. Restarting asks about unsaved files first.".into(), vec![]),
        };
        let (found, ready, can) = (matches!(g.state, State::Found(_)), matches!(g.state, State::Ready(..)), update::can());
        let b = |id: &'static str, t: &'static str, main: bool| div().id(id).px(px(11.)).py(px(4.)).rounded(px(6.)).text_size(px(12.)).cursor_pointer().map(|d| if main { d.bg(u.accent).text_color(u.bg).font_weight(FontWeight::MEDIUM) } else { d.text_color(u.dim).hover(|s| s.bg(u.hover)) }).child(t);
        let later = || b("up-no", "Later", false).on_click(|_, _, cx| update::put_off(cx));
        Some(div().w(px(360.)).p(px(13.)).flex().flex_col().gap(px(9.)).rounded(px(10.)).bg(u.widget).border_1().border_color(u.widget_border).shadow_lg().occlude().text_size(px(12.5))
            .child(div().font_weight(FontWeight::SEMIBOLD).child(SharedString::from(title)))
            .when(!notes.is_empty(), |d| d.child(div().flex().flex_col().gap(px(3.)).children(notes.into_iter().take(6).map(|n| div().flex().gap(px(7.)).child(div().flex_none().text_color(u.dim).child("•")).child(div().flex_1().min_w_0().child(SharedString::from(n)))))))
            .child(div().text_color(u.dim).child(SharedString::from(text)))
            .when(found, |d| d.child(div().flex().gap(px(6.)).child(if can { b("up-yes", if begun > 0 { "Continue" } else { "Update" }, true).on_click(cx.listener(|_, _, _, cx| { let r = update::get(cx); cx.spawn(async move |this, cx| if let Err(e) = r.await { let _ = this.update(cx, |w, cx| w.toast(format!("Kalpa Code wasn't updated: {e}"), true, cx)); }).detach(); })) }
                // It can't replace itself where it is.
                else { b("up-web", "Open the download page", true).on_click(|_, _, cx| { cx.open_url(crate::library::SITE); update::put_off(cx); }) }).child(later())))
            .when(ready, |d| d.child(div().flex().gap(px(6.)).child(b("up-now", "Restart now", true).on_click(cx.listener(|w, _, _, cx| { let r = w.roots.clone(); cx.defer(move |cx| update::restart(r, cx)); }))).child(later())))
            .into_any_element())
    }
    /// Offers the programs a language needs, the first time one of its files opens.
    fn offer_view(&self, u: &Ui, cx: &mut Context<Self>) -> Option<AnyElement> {
        let o = self.offer.as_ref()?;
        let mb: u32 = o.tools.iter().map(|t| t.mb).sum();
        let what = o.tools[0].about.split(':').next().unwrap_or("");
        let names = o.tools.iter().map(|t| t.name).collect::<Vec<_>>().join(" and ");
        let b = |id: &'static str, t: &'static str, main: bool| div().id(id).px(px(11.)).py(px(4.)).rounded(px(6.)).text_size(px(12.)).cursor_pointer().map(|d| if main { d.bg(u.accent).text_color(u.bg).font_weight(FontWeight::MEDIUM) } else { d.text_color(u.dim).hover(|s| s.bg(u.hover)) }).child(t);
        Some(div().w(px(360.)).p(px(13.)).flex().flex_col().gap(px(9.)).rounded(px(10.)).bg(u.widget).border_1().border_color(u.widget_border).shadow_lg().occlude().text_size(px(12.5))
            .child(div().font_weight(FontWeight::SEMIBOLD).child(SharedString::from(if o.busy { format!("Installing {what} support…") } else { format!("Install {what} support?") })))
            .child(div().text_color(u.dim).child(SharedString::from(if o.busy { format!("{} of about {mb} MB. You can keep working.", (o.got.load(std::sync::atomic::Ordering::Relaxed) >> 20).min(mb as usize)) } else { format!("Suggestions, errors and navigation, from {names}. About {mb} MB to download, and no Node.") })))
            .when(!o.busy, |d| d.child(div().flex().gap(px(6.)).child(b("tool-yes", "Install", true).on_click(cx.listener(|w, _, _, cx| if let Some(o) = &w.offer { let v = o.tools.clone(); w.install_tools(v, cx); })))
                .child(b("tool-no", "Not now", false).on_click(cx.listener(|w, _, _, cx| w.refuse_tools(cx))))
                .child(b("tool-never", "Don't ask again", false).on_click(cx.listener(|w, _, _, cx| { Settings::set(cx, "kalpa.offerLanguageTools", json!(false)); w.refuse_tools(cx); })))))
            .into_any_element())
    }
    fn status_bar(&self, u: &Ui, cx: &mut Context<Self>) -> impl IntoElement {
        let item = |id: &'static str| div().id(id).flex().flex_none().items_center().gap(px(4.)).h_full().px(px(7.)).hover(|s| s.bg(u.hover));
        let (e, w) = self.diags.values().flatten().fold((0, 0), |(e, w), d| match d.severity { 1 => (e + 1, w), 2 => (e, w + 1), _ => (e, w) });
        let ed = self.editor().map(|e| { let r = e.read(cx); let (l, c) = r.cursor(); let b = r.buf.borrow(); (l + 1, c + 1, r.selected_len(), r.sels.len(), if r.spaces { format!("Spaces: {}", r.tab) } else { format!("Tab size: {}", r.tab) }, b.eol(), b.lang.clone()) });
        let said = self.said.iter().next().map(|(k, v)| format!("{k}: {}", v.chars().take(48).collect::<String>()));
        div().flex().flex_none().items_center().h(px(24.)).w_full().bg(u.status_bg).border_t_1().border_color(u.border).text_size(px(12.)).text_color(u.status_fg)
            .child(div().pl(px(8.)).pr(px(4.)).child(self.comet.clone()))
            .when_some(self.git.as_ref(), |d, g| d.child(item("branch").child(icon("git-branch", 14., u.status_fg)).child(SharedString::from(format!("{}{}", g.branch, if g.changes.is_empty() && g.staged.is_empty() { "" } else { "*" }))).tooltip(tip("Switch branch")).on_click(cx.listener(|w, _, window, cx| Palette::open(w, "branch ", window, cx))))
                .when(g.upstream && (g.ahead > 0 || g.behind > 0), |d| d.child(item("sync").child(SharedString::from(format!("{}↓ {}↑", g.behind, g.ahead))).tooltip(tip("Open source control")).on_click(cx.listener(|w, _, window, cx| if !(w.side_open && w.side == Side::Git) { w.show_side(Side::Git, window, cx) })))))
            .child(item("probs").child(icon("error", 14., if e > 0 { u.error } else { u.status_fg })).child(format!("{e}")).child(icon("warning", 14., if w > 0 { u.warn } else { u.status_fg })).child(format!("{w}")).tooltip(tip("Problems (⇧⌘M)")).on_click(cx.listener(|w, _, _, cx| { let on = w.panel_open && w.pane == Pane::Problems; w.pane = Pane::Problems; w.panel_open = !on; cx.notify(); })))
            .children(self.plugin_items(true, u, cx))
            .when_some(said, |d, s| d.child(div().px(px(7.)).text_color(u.dim).truncate().child(SharedString::from(s))))
            .child(div().flex_1())
            .children(self.plugin_items(false, u, cx))
            .when_some(ed, |d, (l, c, n, k, ind, eol, lang)| d
                .child(item("pos").child(SharedString::from(if k > 1 { format!("{k} cursors") } else if n > 0 { format!("Ln {l}, Col {c} ({n} selected)") } else { format!("Ln {l}, Col {c}") })).tooltip(tip("Go to line (⌃G)")).on_click(cx.listener(|w, _, window, cx| Palette::open(w, ":", window, cx))))
                .child(item("ind").child(SharedString::from(ind)).tooltip(tip("Switch between spaces and tabs")).on_click(cx.listener(|w, _, _, cx| if let Some(e) = w.editor() { e.update(cx, |e, cx| { e.spaces = !e.spaces; cx.notify(); }) })))
                .child(item("enc").child("UTF-8")).child(item("eol").child(eol)).child(item("lang").child(SharedString::from(lang_name(&lang))).tooltip(tip("Change language")).on_click(cx.listener(|w, _, window, cx| Palette::open(w, "lang ", window, cx)))))
            .child(div().w(px(6.)))
    }
    pub fn focus_claude(&mut self, _: &FocusClaude, window: &mut Window, cx: &mut Context<Self>) {
        // The conversation in view is the one meant.
        if !self.right_open { let on = self.groups.iter().position(|g| matches!(g.tabs.get(g.at), Some(Tab::Claude(_)))); if let Some(g) = on { self.group = g; return self.focus_tab(window, cx); } }
        self.show_claude(true, window, cx); if let Some(c) = self.claude.clone() { c.update(cx, |c, cx| c.focus(window, cx)); } }
    fn import(&mut self, _: &ImportVsCode, window: &mut Window, cx: &mut Context<Self>) {
        let from = config::for_apps().join("Code/User/settings.json");
        let theirs = config::read_jsonc(&from);
        // Their shortcuts come over whole, but never over any made here.
        let keys = from.with_file_name("keybindings.json");
        let took = !crate::keys::path().exists() && config::read_jsonc(&keys).is_some_and(|v| v.as_array().is_some_and(|v| !v.is_empty())) && std::fs::read(&keys).is_ok_and(|b| config::write_atomic(&crate::keys::path(), &b).is_ok());
        if took { crate::keys::apply(cx); }
        let work = cx.background_spawn(async { extensions::import_from_vscode(&config::home().join(".vscode/extensions")) });
        cx.spawn_in(window, async move |this, cx| { let n = work.await; let _ = this.update_in(cx, |w, _, cx| {
            let mut k = 0;
            w.rescan_extensions(cx);
            // Settings of extensions come too, where their code runs here.
            let more: HashSet<String> = cx.global::<extensions::Installed>().0.iter().filter(|e| !e.builtin && e.support() == extensions::Support::Runs).flat_map(|e| e.settings()).map(|s| s.0).collect();
            if let Some(Value::Object(m)) = theirs { let mine = Settings::load().map; for (key, v) in m { if ["editor.", "files.", "workbench.colorTheme", "workbench.iconTheme", "terminal.integrated.fontSize"].iter().any(|p| key.starts_with(p) || more.contains(&key)) && !mine.contains_key(&key) { Settings::set(cx, &key, v); k += 1; } } }
            w.reload_settings(cx);
            w.toast(format!("Brought over {k} settings{} and {n} extensions from VS Code", if took { ", your shortcuts" } else { "" }), false, cx);
        }); }).detach();
    }
    fn zoom(&mut self, by: f64, cx: &mut Context<Self>) { let n = if by == 0. { 13. } else { (Settings::get(cx).font_size() as f64 + by).clamp(8., 40.) }; Settings::set(cx, "editor.fontSize", json!(n)); cx.refresh_windows(); }
}
pub fn lang_name(l: &str) -> String { match l { "text" => "Plain Text".into(), "cpp" => "C++".into(), "csharp" => "C#".into(), "javascript" => "JavaScript".into(), "typescript" => "TypeScript".into(), "tsx" => "TypeScript JSX".into(), "jsx" => "JavaScript JSX".into(), "shellscript" => "Shell Script".into(), l if l.len() < 5 && !matches!(l, "rust" | "ruby" | "go" | "dart" | "java" | "lua" | "make" | "less" | "diff" | "zig" | "nix") => l.to_uppercase(), l => { let mut c = l.chars(); c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default() } } }
pub fn badge(n: usize, u: &Ui) -> Div { pill(match n { 0..1000 => n.to_string(), _ => format!("{}K{}", n / 1000, if n % 1000 > 0 { "+" } else { "" }) }, u) }
pub fn pill(t: String, u: &Ui) -> Div { div().flex().items_center().justify_center().min_w(px(16.)).h(px(16.)).px(px(4.)).rounded(px(8.)).bg(u.accent).text_color(u.button_fg).text_size(px(10.)).line_height(px(16.)).font_weight(FontWeight::SEMIBOLD).child(t) }
pub fn button(id: impl Into<ElementId>, ic: &str, t: &'static str, u: &Ui) -> Stateful<Div> { let h = u.hover; div().id(id).flex_none().p(px(4.)).rounded(px(5.)).hover(move |s| s.bg(h)).child(icon(ic, 15., u.dim)).tooltip(tip(t)) }

impl Focusable for Workspace { fn focus_handle(&self, _: &App) -> FocusHandle { self.focus.clone() } }
impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement { crate::drawn("window");
        self.tell_plugins(false, cx);
        self.look_at_sign_in(cx);
        if self.plugins_wait() { cx.defer_in(window, |w, window, cx| w.leave_given(window, cx)); }
        if self.plugins_stale(cx) { cx.defer_in(window, |w, window, cx| w.plugins_changed(window, cx)); }
        let u = ui(cx);
        let motion = Settings::get(cx).motion();
        self.side_s.to(if self.side_open { self.side_w } else { 0. });
        self.panel_s.to(if self.panel_open { self.panel_h } else { 0. });
        self.right_s.to(if self.right_open { self.right_w } else { 0. });
        // A panel can go away while it is open.
        if self.rail_at(cx).is_none() { self.side = Side::Files; }
        self.rail.to(self.rail_at(cx).unwrap_or(0) as f32);
        let held = self.grip.is_some();
        for s in [&mut self.side_s, &mut self.panel_s, &mut self.right_s, &mut self.rail] { if !motion || held { let t = s.target; s.jump(t); } else if s.step() { window.request_animation_frame(); } }
        let (sw, ph, rw) = (self.side_s.value.max(0.), self.panel_s.value.max(0.), self.right_s.value.max(0.));
        let grip = |g: Grip| { let on = self.grip == Some(g); let a = u.accent; let d = div().id(match g { Grip::Side => "gs", Grip::Panel => "gp", Grip::Right => "gr" }).absolute().occlude().hover(move |s| s.bg(a.opacity(0.7))).when(on, |d| d.bg(a)).on_mouse_down(MouseButton::Left, cx.listener(move |w, _, _, cx| { w.grip = Some(g); cx.stop_propagation(); cx.notify(); }));
            match g { Grip::Side => d.top_0().bottom_0().right(px(-2.)).w(px(4.)).cursor(CursorStyle::ResizeLeftRight), Grip::Panel => d.left_0().right_0().top(px(-2.)).h(px(4.)).cursor(CursorStyle::ResizeUpDown), Grip::Right => d.top_0().bottom_0().left(px(-2.)).w(px(4.)).cursor(CursorStyle::ResizeLeftRight) } };
        let (gs, gp, gr) = (grip(Grip::Side), grip(Grip::Panel), grip(Grip::Right));
        let side = (sw > 0.5).then(|| div().relative().flex_none().h_full().w(px(sw)).child(div().size_full().overflow_hidden().bg(u.side_bg).border_r_1().border_color(u.border).child(div().w(px(self.side_w)).h_full().text_color(u.side_fg).child(self.sidebar(&u, window, cx)))).child(gs));
        let mut d = div().key_context("Workspace").track_focus(&self.focus).size_full().flex().flex_col().bg(u.bg).text_color(u.text).font_family("Geist").text_size(px(13.)).line_height(px(18.))
            .on_mouse_move(cx.listener(|w, e: &MouseMoveEvent, window, cx| {
                let Some(g) = w.grip else { if w.groups[w.group].tabs.is_empty() || matches!(w.tab(), Some(Tab::Welcome)) { w.big.update(cx, |b, cx| b.look_at(e.position, cx)); } return };
                if e.pressed_button != Some(MouseButton::Left) { w.grip = None; return cx.notify(); }
                let v = window.viewport_size();
                match g { Grip::Side => w.side_w = (f32::from(e.position.x) - 48.).clamp(170., 700.), Grip::Panel => w.panel_h = f32::from(v.height - e.position.y - px(24.)).clamp(90., f32::from(v.height) - 200.), Grip::Right => w.right_w = f32::from(v.width - e.position.x).clamp(280., (f32::from(v.width) - 400.).max(281.)) }
                cx.notify();
            }))
            // The toolkit takes nothing to be under the pointer while the last input was a key, so files dragged in
            // right after typing would be ignored. A move of the pointer puts that right.
            .child(canvas(|_, _, _| (), |_, _, window, _| window.on_mouse_event(|e: &MouseMoveEvent, phase, window, cx| if phase == DispatchPhase::Capture && window.last_input_was_keyboard() && cx.has_active_drag() {
                let e = e.clone();
                window.defer(cx, move |window, cx| { window.dispatch_event(PlatformInput::MouseMove(e), cx); });
            })).absolute().size_0())
            .on_mouse_up(MouseButton::Left, cx.listener(|w, _, _, cx| if w.grip.take().is_some() { cx.notify() }))
            .drag_over::<ExternalPaths>(|s, _, _, cx| s.bg(ui(cx).hover)).on_drop(cx.listener(|w, p: &ExternalPaths, window, cx| for f in p.paths() { if f.is_dir() { w.go_folder(vec![f.clone()], window, cx) } else { w.open(f, None, false, window, cx); } }));
        macro_rules! on { ($($a:ident => $f:expr;)*) => { $( d = d.on_action(cx.listener(|w: &mut Self, _: &$a, window: &mut Window, cx: &mut Context<Self>| { let f: fn(&mut Self, &mut Window, &mut Context<Self>) = $f; f(w, window, cx) })); )* } }
        on! {
            OpenFolder => |w, window, cx| w.pick_paths(true, window, cx, |w, v, window, cx| w.go_folder(v, window, cx));
            OpenFile => |w, window, cx| w.pick_paths(false, window, cx, |w, v, window, cx| for p in v { if p.extension().is_some_and(|e| e == "code-workspace") { w.go_folder(vec![p], window, cx) } else { w.open(&p, None, false, window, cx); } });
            AddFolder => |w, window, cx| w.pick_paths(true, window, cx, |w, v, window, cx| { if w.roots.is_empty() { return w.go_folder(v, window, cx); } for p in v { if !w.roots.contains(&p) { w.expanded.insert(p.clone()); w.roots.push(p); } } w.folders_changed(window, cx) });
            CloseFolder => |w, window, cx| { if w.may_close(window, cx) { crate::open_window(vec![], cx); window.remove_window(); } };
            CloseWindow => |w, window, cx| if w.may_close(window, cx) { window.remove_window() };
            Save => |w, window, cx| if let Some(Tab::Editor(e)) = w.tab().cloned() { w.save(e, false, None, window, cx) };
            SaveAs => |w, window, cx| if let Some(Tab::Editor(e)) = w.tab().cloned() { w.save(e, true, None, window, cx) };
            SaveAll => |w, window, cx| for e in w.editors() { if e.read(cx).buf.borrow().dirty() { w.save(e, false, None, window, cx) } };
            CloseTab => |w, window, cx| { let g = w.group; if w.groups[g].tabs.is_empty() { if w.may_close(window, cx) { window.remove_window() } return; } let i = w.groups[g].at; w.close(g, i, window, cx) };
            CloseOthers => |w, window, cx| { let g = w.group; let at = w.groups[g].at; w.close_many(g, |i| i != at, window, cx) };
            ReopenTab => |w, window, cx| if let Some(p) = w.closed.pop() { w.open(&p, None, false, window, cx); };
            NextTab => |w, window, cx| { let g = &mut w.groups[w.group]; if !g.tabs.is_empty() { g.at = (g.at + 1) % g.tabs.len(); } w.focus_tab(window, cx) };
            PrevTab => |w, window, cx| { let g = &mut w.groups[w.group]; if !g.tabs.is_empty() { g.at = (g.at + g.tabs.len() - 1) % g.tabs.len(); } w.focus_tab(window, cx) };
            ShowExplorer => |w, window, cx| w.show_side(Side::Files, window, cx);
            ShowSearch => |w, window, cx| w.show_side(Side::Search, window, cx);
            ShowGit => |w, window, cx| w.show_side(Side::Git, window, cx);
            ShowExtensions => |w, window, cx| w.show_side(Side::Extensions, window, cx);
            GitHistory => |w, window, cx| w.show_past(crate::history::View::History, None, window, cx);
            GitStashes => |w, window, cx| w.show_past(crate::history::View::Stashes, None, window, cx);
            FileHistory => |w, window, cx| if let Some(p) = w.tab().and_then(|t| w.tab_path(t, cx)) { w.show_past(crate::history::View::History, Some(p), window, cx) };
            GitStash => |w, window, cx| w.ask_stash(window, cx);
            GitAmend => |w, window, cx| w.amend(window, cx);
            GitUndo => |w, window, cx| w.undo_commit(window, cx);
            GitClone => |w, window, cx| w.ask_clone(window, cx);
            ToggleBlame => |w, _, cx| w.toggle_blame(cx);
            ShowRun => |w, window, cx| w.show_side(Side::Debug, window, cx);
            DebugGo => |w, window, cx| w.debug_go(window, cx);
            DebugStop => |w, _, cx| if w.debug.active() { w.debug_stop(cx) };
            DebugRestart => |w, window, cx| if w.debug.active() { w.debug_restart(window, cx) };
            DebugPause => |w, _, cx| w.debug_step("pause", cx);
            StepOver => |w, _, cx| w.debug_step("next", cx);
            StepInto => |w, _, cx| w.debug_step("stepIn", cx);
            StepOut => |w, _, cx| w.debug_step("stepOut", cx);
            ToggleBreak => |w, _, cx| if let Some(Tab::Editor(e)) = w.tab().cloned() { let l = e.read(cx).cursor().0; w.toggle_break(&e, l, cx) };
            PickLaunch => |w, window, cx| w.pick_launch(window, cx);
            EditLaunch => |w, window, cx| w.edit_launch(window, cx);
            BuildTask => |w, window, cx| w.group_task("build", window, cx);
            TestTask => |w, window, cx| w.group_task("test", window, cx);
            RerunTask => |w, window, cx| w.rerun_task(window, cx);
            StopTask => |w, window, cx| w.stop_task(window, cx);
            EditTasks => |w, window, cx| w.edit_tasks(window, cx);
            OpenKeys => |w, window, cx| w.open_shortcuts(window, cx);
            OpenKeysFile => |w, window, cx| { let p = crate::keys::file(); w.open(&p, None, false, window, cx); };
            ToggleSide => |w, _, cx| { w.side_open = !w.side_open; cx.notify() };
            NewTerminal => |w, window, cx| w.new_terminal(None, window, cx);
            FixAll => |w, _, cx| w.fix_all(cx);
            ShowProblems => |w, _, cx| { w.panel_open = !(w.panel_open && w.pane == Pane::Problems); w.pane = Pane::Problems; cx.notify() };
            ShowOutput => |w, window, cx| if w.panel_open && w.pane == Pane::Output { w.panel_open = false; w.focus_tab(window, cx) } else { w.show_pane(Pane::Output, window, cx) };
            ShowDebug => |w, window, cx| if w.panel_open && w.pane == Pane::Debug { w.panel_open = false; w.focus_tab(window, cx) } else { w.show_pane(Pane::Debug, window, cx) };
            ToggleClaude => |w, window, cx| { let on = !w.right_open; w.show_claude(on, window, cx); if on { w.focus_claude(&FocusClaude, window, cx) } else { w.focus_tab(window, cx) } };
            ClaudeTab => |w, window, cx| w.claude_tab(None, window, cx);
            NewClaude => |w, window, cx| { if let Some(Tab::Claude(c)) = w.tab().cloned() { return c.update(cx, |c, cx| c.fresh(window, cx)); } w.show_claude(true, window, cx); if let Some(c) = w.claude.clone() { c.update(cx, |c, cx| c.fresh(window, cx)) } };
            QuickOpen => |w, window, cx| Palette::open(w, "", window, cx);
            Commands => |w, window, cx| Palette::open(w, ">", window, cx);
            GoToLine => |w, window, cx| Palette::open(w, ":", window, cx);
            GoToSymbol => |w, window, cx| Palette::open(w, "@", window, cx);
            AllSymbols => |w, window, cx| Palette::open(w, "#", window, cx);
            PickLanguage => |w, window, cx| Palette::open(w, "lang ", window, cx);
            AskSelection => |w, window, cx| w.ask_selection(window, cx);
            PickTheme => |w, window, cx| Palette::open(w, "theme ", window, cx);
            PickIcons => |w, window, cx| Palette::open(w, "icons ", window, cx);
            PickBranch => |w, window, cx| Palette::open(w, "branch ", window, cx);
            OpenRecent => |w, window, cx| Palette::open(w, "recent ", window, cx);
            OpenSettings => |w, window, cx| w.show(Tab::Settings, window, cx);
            OpenSettingsFile => |w, window, cx| { let p = Settings::path(); if !p.exists() { let _ = config::write_atomic(&p, b"{\n}\n"); } w.open(&p, None, false, window, cx); };
            ZoomIn => |w, _, cx| w.zoom(1., cx);
            ZoomOut => |w, _, cx| w.zoom(-1., cx);
            ZoomReset => |w, _, cx| w.zoom(0., cx);
            Welcome => |w, window, cx| w.show(Tab::Welcome, window, cx);
            RestartPlugins => |w, window, cx| w.restart_plugins(window, cx);
            RestartLint => |w, _, cx| w.lint_again(cx);
            CheckUpdates => |w, _, cx| w.check_updates(cx);
            InstallVsix => |w, window, cx| w.pick_paths(false, window, cx, |w, v, _, cx| for p in v { match std::fs::read(&p).map_err(Into::into).and_then(|b| extensions::unpack(&b)) { Ok(id) => { w.rescan_extensions(cx); w.toast(format!("{id} is installed"), false, cx) } Err(e) => w.toast(format!("{}: {e}", name_of(&p)), true, cx) } });
            ToggleMap => |_, _, cx| { let on = Settings::get(cx).bool("editor.minimap.enabled", true); Settings::set(cx, "editor.minimap.enabled", json!(!on)); cx.refresh_windows() };
            RevealInFinder => |w, _, cx| if let Some(p) = w.tab().and_then(|t| w.tab_path(t, cx)) { cx.reveal_path(&p) };
            About => |_, window, cx| { let _ = window.prompt(PromptLevel::Info, "Kalpa Code", Some(concat!("Version ", env!("CARGO_PKG_VERSION"), "\nPart of Kalpa. Native Rust.")), &["OK"], cx); };
        }
        d.on_action(cx.listener(|w, t: &RunTask, window, cx| w.pick_task(t.0.as_deref(), window, cx))).on_action(cx.listener(|w, c: &RunPlugin, window, cx| w.run_plugin(None, c.0, vec![], window, cx))).on_action(cx.listener(|w, _: &InstallTools, window, cx| w.pick_tools(window, cx))).on_action(cx.listener(Self::new_file)).on_action(cx.listener(Self::split)).on_action(cx.listener(Self::toggle_panel)).on_action(cx.listener(Self::toggle_terminal)).on_action(cx.listener(Self::save_workspace)).on_action(cx.listener(|w, _: &FocusClaude, window, cx| {
                // Pressed again, it goes back to the code.
                if w.claudes().iter().any(|c| c.read(cx).has_focus(window, cx)) {
                    let g = w.groups.iter().rposition(|g| matches!(g.tabs.get(g.at), Some(Tab::Editor(_))));
                    if let Some(g) = g { w.group = g; return w.focus_tab(window, cx); }
                }
                w.focus_claude(&FocusClaude, window, cx)
            })).on_action(cx.listener(Self::import))
            .child(self.title_bar(&u, window, cx))
            .child(div().flex().flex_1().min_h_0().w_full().child(self.activity_bar(&u, cx)).children(side)
                .child(div().flex().flex_col().flex_1().min_w_0().h_full()
                    .child(div().flex().flex_1().min_h_0().w_full().children((0..self.groups.len()).map(|g| self.group_view(g, &u, window, cx).into_any_element()).collect::<Vec<_>>()))
                    .when(ph > 0.5, |d| d.child(div().relative().flex_none().w_full().h(px(ph)).child(div().size_full().overflow_hidden().child(div().h(px(self.panel_h)).w_full().child(self.panel(&u, cx)))).child(gp))))
                .when_some(self.claude.clone().filter(|_| rw > 0.5), |d, c| d.child(div().relative().flex_none().h_full().w(px(rw)).child(div().size_full().overflow_hidden().border_l_1().border_color(u.border).child(div().w(px(self.right_w)).h_full().child(c))).child(gr))))
            .child(self.status_bar(&u, cx))
            .child(div().absolute().right(px(rw + 16.)).bottom(px(38.)).flex().flex_col().gap(px(8.)).items_end().children(self.update_view(&u, cx)).children(self.offer_view(&u, cx)).children(self.toasts.iter().map(|t| { let id = t.id; div().id(("toast", id)).flex().items_start().gap(px(9.)).max_w(px(420.)).px(px(13.)).py(px(10.)).rounded(px(10.)).bg(u.widget).border_1().border_color(u.widget_border).shadow_lg().occlude().text_size(px(12.5)).child(div().pt(px(1.)).child(icon(if t.bad { "error" } else { "info" }, 15., if t.bad { u.error } else { u.accent }))).child(div().min_w_0().flex_1().flex().flex_col().gap(px(8.)).child(SharedString::from(t.text.clone())).when_some(t.ask.as_ref(), |d, a| d.child(div().flex().flex_wrap().items_center().justify_end().gap(px(6.)).child(div().flex_1().min_w_0().truncate().text_size(px(11.5)).text_color(u.dim).child(a.by.clone()))
                    .children(a.items.iter().enumerate().map(|(i, x)| { let answer = a.answer.clone(); text_button(("answer", i), x.clone(), i == 0, &u).on_click(cx.listener(move |w, _, _, cx| { cx.stop_propagation(); answer.give(json!(i)); w.toasts.retain(|t| t.id != id); cx.notify(); })) }))))).on_click(cx.listener(move |w, _, _, cx| { w.toasts.retain(|t| t.id != id); cx.notify(); }))
                .with_animation(("ta", id), Animation::new(Duration::from_millis(220)).with_easing(ease_out_quint()), |d, t| d.opacity(t).mb(px(-12. * (1. - t)))) })))
            .children(self.debug_bar(&u, cx))
            .child(div().absolute().top(px(38.)).left_0().right_0().children(self.palette_view(&u, cx)))
            .children(self.menu_view(&u, cx))
            .children(self.window_edges(window))
    }
}
impl Drop for Workspace { fn drop(&mut self) { self.tasks.clear(); } }

pub fn keys() -> Vec<KeyBinding> {
    // Programs in the terminal use these themselves.
    macro_rules! t { ($($k:literal $a:ident),* $(,)?) => { vec![$(KeyBinding::new($k, $a, Some("Workspace && !Terminal"))),*] } }
    let mut v = t!["f5" DebugGo, "shift-f5" DebugStop, "shift-cmd-f5" DebugRestart, "f6" DebugPause, "f9" ToggleBreak, "f10" StepOver, "f11" StepInto, "shift-f11" StepOut];
    v.extend(plain_keys());
    v
}
fn plain_keys() -> Vec<KeyBinding> {
    macro_rules! k { ($($k:literal $a:ident),* $(,)?) => { vec![$(KeyBinding::new($k, $a, None)),*] } }
    k!["shift-cmd-n" NewWindow, "cmd-o" OpenFolder, "alt-cmd-o" OpenFile, "ctrl-r" OpenRecent, "cmd-n" NewFile, "cmd-s" Save, "shift-cmd-s" SaveAs, "alt-cmd-s" SaveAll, "cmd-w" CloseTab, "shift-cmd-w" CloseWindow, "alt-cmd-t" CloseOthers, "shift-cmd-t" ReopenTab,
        "ctrl-tab" NextTab, "ctrl-shift-tab" PrevTab, "shift-cmd-]" NextTab, "shift-cmd-[" PrevTab, "alt-cmd-right" NextTab, "alt-cmd-left" PrevTab, "cmd-\\" SplitRight, "shift-cmd-e" ShowExplorer, "shift-cmd-f" ShowSearch, "ctrl-shift-g" ShowGit, "shift-cmd-x" ShowExtensions, "shift-cmd-d" ShowRun, "cmd-b" ToggleSide, "cmd-j" TogglePanel,
        "ctrl-`" ToggleTerminal, "ctrl-shift-`" NewTerminal, "shift-cmd-m" ShowProblems, "shift-cmd-u" ShowOutput, "shift-cmd-y" ShowDebug, "alt-cmd-b" ToggleClaude, "cmd-i" FocusClaude, "cmd-escape" FocusClaude, "shift-cmd-escape" ClaudeTab, "cmd-p" QuickOpen, "shift-cmd-p" Commands, "f1" Commands, "ctrl-g" GoToLine, "shift-cmd-o" GoToSymbol, "cmd-t" AllSymbols, "cmd-k m" PickLanguage, "cmd-k cmd-s" OpenKeys, "shift-cmd-b" BuildTask, "cmd-k cmd-t" PickTheme, "cmd-," OpenSettings, "cmd-=" ZoomIn, "cmd--" ZoomOut, "cmd-0" ZoomReset, "alt-cmd-r" RevealInFinder]
}
