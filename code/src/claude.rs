//! Claude Code, built in: a native panel or tab that drives the `claude` program over its JSON stream.
//! The program starts when it is needed and stops when left alone, so a conversation costs no memory at rest.
use crate::{config, editor::{Editor, Event as EdEvent, Mode}, hunks::{self, Lines}, markdown::{self, Block}};
use base64::Engine;
use futures::{StreamExt, channel::mpsc};
use gpui::{prelude::*, *};
use serde_json::{Value, json};
use std::{cell::{Cell, RefCell}, collections::HashMap, io::{BufRead, BufReader, Write}, path::{Path, PathBuf}, process::{Child, Stdio}, rc::Rc, sync::{Arc, Mutex, atomic::{AtomicU64, Ordering}}, time::{Duration, Instant, SystemTime}};

/// How long the program may sit idle before it is let go. The conversation carries on from disk.
const LINGER: Duration = Duration::from_secs(300);
/// What Claude may do without asking: its name to the program, ours, an icon and what it means.
pub const MODES: [(&str, &str, &str, &str); 4] = [
    ("default", "Manual", "hand", "Asks before edits and most commands"),
    ("acceptEdits", "Accept edits", "code", "Edits and deletes project files without asking"),
    ("plan", "Plan", "checklist", "Explores and presents a plan before editing"),
    ("auto", "Auto", "zap", "Decides by itself which steps are safe to take"),
];
/// "2.1.358" as numbers, so that 2.1.40 comes before 2.1.309.
fn version(s: &str) -> Option<[u32; 3]> { let mut n = s.trim().split(['.', '-', ' ']).map(|p| p.parse::<u32>().ok()); Some([n.next()??, n.next()??, n.next()??]) }
/// Claude Code as it is installed: by itself, and inside its extensions for VS Code and its relatives. The newest one, as it knows the newest models.
pub fn program() -> Option<PathBuf> {
    // A program doesn't change its version while it stays the same file.
    static KNOWN: Mutex<Vec<(PathBuf, Option<SystemTime>, [u32; 3])>> = Mutex::new(vec![]);
    let own = config::which("claude").map(|p| {
        let real = std::fs::canonicalize(&p).unwrap_or_else(|_| p.clone());
        let when = std::fs::metadata(&real).and_then(|m| m.modified()).ok();
        let known = KNOWN.lock().unwrap().iter().find(|k| k.0 == real && k.1 == when).map(|k| k.2);
        let v = known.unwrap_or_else(|| {
            let v = real.file_name().and_then(|n| version(&n.to_string_lossy())).or_else(|| version(&String::from_utf8_lossy(&config::command(&real).arg("--version").stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?.stdout))).unwrap_or_default();
            KNOWN.lock().unwrap().push((real, when, v));
            v
        });
        (v, p)
    });
    newest(own, &[".vscode", ".vscode-insiders", ".cursor", ".windsurf"].map(|d| config::home().join(d).join("extensions")))
}
fn newest(own: Option<([u32; 3], PathBuf)>, extensions: &[PathBuf]) -> Option<PathBuf> {
    let arch = if cfg!(target_arch = "aarch64") { "arm64" } else { "x64" };
    let theirs = extensions.iter().filter_map(|d| std::fs::read_dir(d).ok()).flatten().flatten().filter_map(|f| {
        let name = f.file_name().to_string_lossy().into_owned();
        let v = name.strip_prefix("anthropic.claude-code-")?;
        // Without a word on the kind of Mac it is for, it is for any.
        if v.contains("-darwin-") && !v.ends_with(arch) { return None; }
        Some((version(v)?, f.path().join("resources/native-binary/claude")))
    }).filter(|(_, p)| p.is_file());
    // The one of its own wins a tie: it is the one the terminal uses.
    theirs.chain(own).max_by_key(|x| x.0).map(|x| x.1)
}
/// The models and commands the program offers. The same for every conversation.
static OFFERS: Mutex<(Vec<Value>, Vec<Value>)> = Mutex::new((vec![], vec![]));
/// The model that is used when none is chosen, as far as it is known.
static USUAL: Mutex<String> = Mutex::new(String::new());
pub fn offers() -> (Vec<Value>, Vec<Value>) { OFFERS.lock().unwrap().clone() }

#[path = "claude_sync.rs"]
mod sync;
#[path = "claude_figures.rs"]
mod figures;
#[path = "claude_talk.rs"]
mod talk;
#[path = "claude_rewind.rs"]
mod rewind;
pub use rewind::{Back, Fork, Part, Seed, Turn};
pub use figures::{Figures, left_name, short, usage};
pub use talk::Doing;

#[derive(Clone)]
pub enum Msg {
    /// The last is its id in the saved conversation.
    User(String, Vec<Arc<Image>>, Option<String>),
    Text(Vec<Block>, String),
    Thought { text: String, open: bool, since: Instant, took: Option<u64> },
    Tool { id: String, name: String, input: Value, result: Option<String>, error: bool, open: bool },
    Ask(Ask),
    Note(String, bool),
}
/// Something Claude wants a yes for. `parts` are the separate changes of an edit, and `keep` those to make.
#[derive(Clone)]
pub struct Ask { req: String, pub tool: String, pub input: Value, pub suggest: Value, pub answer: Option<&'static str>, pub picks: HashMap<String, Vec<String>>, pub pairs: Vec<(String, String)>, pub parts: Vec<Lines>, pub keep: Vec<bool>, of: String }
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Reply { Yes, Always, AutoEdits, No }

/// The running program. What it says goes to whoever has the `seat`.
struct Proc { child: Child, tx: std::sync::mpsc::Sender<Value>, run: u64, seat: Rc<RefCell<WeakEntity<Claude>>> }
static RUNS: AtomicU64 = AtomicU64::new(0);
impl Drop for Proc { fn drop(&mut self) { let _ = self.child.kill(); let _ = self.child.wait(); } }

#[derive(Clone, Default)]
pub struct Context_ { pub file: Option<PathBuf>, pub lines: Option<(usize, usize)>, pub text: String }
pub enum Out { Open(PathBuf, usize), Busy, Install, SignIn, Terminal(&'static str), Tab(Option<(String, String)>), Diff { path: PathBuf, old: String, new: String, note: &'static str, undo: bool }, Undo(Vec<(PathBuf, Option<String>)>), Say(String), /// A copy of a conversation wants a tab.
    Fork(Seed), /// Files are to be put back, if nothing speaks against it; and they were.
    Rewind(Vec<PathBuf>), Rewound, /// A conversation, open or not, gets another name.
    Name(String, String) }
impl EventEmitter<Out> for Claude {}
pub struct Past { pub id: String, pub title: String, pub when: SystemTime, pub group: Option<String>, pub away: bool }
/// What the name being typed is for: a conversation, a new group for one, or a group that has a name.
#[derive(Clone, PartialEq)]
pub enum Naming { Talk(String), Group(String), Regroup(String) }

/// A file Claude changed in this conversation and what it held before. `later` are patches still to be taken back out to know that.
#[derive(Clone)]
pub struct Touched { pub path: PathBuf, pub was: Was, later: Vec<Value>, pub count: (usize, usize) }
#[derive(Clone, PartialEq, Debug)]
pub enum Was { New, Text(String), Unknown }

/// The list that is open over the panel.
#[derive(Clone, Copy, PartialEq)]
pub enum Pop { Sessions, Name, Modes, Models, Slash, Files, Figures, Rewind }
#[derive(Clone)]
pub enum Do { Mode(usize), Model(String), Effort(String), Command(String), File(String), Session(String, String), Away, Rename, Attach, Mention, Fresh, Compact, Terminal(&'static str), SignIn, Talk(bool), Show(Pop), More, Copy, Back(usize) }
#[derive(Clone)]
pub struct Entry { pub head: Option<String>, /// The head is a group's name.
    pub grouped: bool, pub icon: &'static str, pub label: String, pub detail: String, pub on: bool, pub act: Do }

pub struct Claude {
    pub cwd: PathBuf, extra: Vec<PathBuf>, proc: Option<Proc>, asked: u64, pub session: Option<String>, pub fork: Option<Fork>, pub turn: Option<Turn>, pub msgs: Vec<Msg>, live: Option<usize>, pub busy: bool, pub since: Instant,
    pub mode: usize, mode_was: usize, pub model: String, pub want: String, pub effort: String, stale: bool, pub used: (u64, u64), pub figures: Figures, spoke: bool,
    pub input: Entity<Editor>, pub find: Entity<Editor>, pub instead: Entity<Editor>, pub ask_focus: FocusHandle, pub choice: usize, pub grab: bool,
    pub list: ListState, pub context: Context_, pub share: bool, pub images: Vec<Arc<Image>>,
    pub pop: Option<Pop>, /// The commands are up because of the button, and have a field of their own to filter them.
    pub menu: bool, pub looked: bool, pub talk: Option<talk::Talk>, _cache: Option<Task<()>>, pub at: usize, pub pop_scroll: ScrollHandle, pub history: Option<Vec<Past>>, files: Option<Rc<Vec<String>>>, /// Whether the ones put away are listed.
    pub away: bool, /// The older models are listed too.
    pub more: bool, /// The question that is folded to its title.
    pub folded: Option<usize>, /// Edits that are shown in full.
    pub whole: std::collections::HashSet<String>, pub naming: Option<Naming>, pub name: Entity<Editor>, name_later: Option<String>,
    pub changed: Vec<Touched>, pub reviewing: bool, sent: Vec<String>, recall: usize, pub title: String, pub installed: Option<bool>, /// In a tab of its own rather than the panel.
    pub tab: bool, me: EntityId, /// Whose messages these are, when another window leads.
    follows: Option<EntityId>, /// The first message the others don't have as it is now.
    dirty: Cell<usize>, refiled: bool, due: bool, jump: bool, _idle: Option<Task<()>>, _tick: Option<Task<()>>, _subs: Vec<Subscription>,
}

/// The same picture as PNG, the right way up and in its own colours.
fn tiff_to_png(b: &[u8]) -> anyhow::Result<Vec<u8>> {
    use image::{DynamicImage, ImageDecoder, ImageEncoder, codecs::{png::PngEncoder, tiff::TiffDecoder}};
    let mut d = TiffDecoder::new(std::io::Cursor::new(b))?;
    let (colours, turn) = (d.icc_profile().ok().flatten(), d.orientation()?);
    let mut i = DynamicImage::from_decoder(d)?;
    i.apply_orientation(turn);
    let i = if i.color().has_alpha() { DynamicImage::from(i.into_rgba8()) } else { DynamicImage::from(i.into_rgb8()) };
    let mut out = vec![];
    let mut e = PngEncoder::new(&mut out);
    // A profile for print or grey doesn't fit the RGB it is now.
    if let Some(c) = colours.filter(|c| c.get(16..20) == Some(b"RGB ")) { let _ = e.set_icc_profile(c); }
    i.write_with_encoder(e)?;
    Ok(out)
}
/// What a call is named and about: "Bash", and the command's purpose.
pub fn gist(name: &str, i: &Value, cwd: &Path) -> (String, String) {
    let s = |k: &str| i[k].as_str().unwrap_or("").to_string();
    let file = |k: &str| { let p = s(k); Path::new(&p).strip_prefix(cwd).map(|p| p.display().to_string()).unwrap_or(p) };
    match name {
        "Read" => { let (a, n) = (i["offset"].as_u64(), i["limit"].as_u64()); let l = match (a, n) { (Some(a), Some(n)) => format!(" (lines {a}-{})", a + n.max(1) - 1), (Some(a), None) => format!(" (from line {a})"), (None, Some(n)) => format!(" (lines 1-{n})"), _ => String::new() }; ("Read".into(), file("file_path") + &l) }
        "Edit" | "MultiEdit" => ("Edit".into(), file("file_path")),
        "Write" => ("Write".into(), file("file_path")),
        "NotebookEdit" => ("Edit Notebook".into(), file("notebook_path")),
        "Bash" => ("Bash".into(), if s("description").is_empty() { s("command") } else { s("description") }),
        "Grep" => ("Grep".into(), { let g = s("glob"); let p = file("path"); format!("\"{}\"{}{}", s("pattern"), if p.is_empty() { p } else { format!(" (in {p})") }, if g.is_empty() { g } else { format!(" ({g})") }) }),
        "Glob" => ("Glob".into(), format!("pattern: \"{}\"", s("pattern"))),
        "Task" | "Agent" => ("Agent".into(), s("description")),
        "TodoWrite" => ("Update Todos".into(), String::new()),
        "WebFetch" => ("Web Fetch".into(), s("url")),
        "WebSearch" => ("Web Search".into(), s("query")),
        "ExitPlanMode" => ("Plan".into(), String::new()),
        "AskUserQuestion" => ("Question".into(), String::new()),
        n => (n.strip_prefix("mcp__").unwrap_or(n).replace("__", " · "), i.as_object().and_then(|o| o.values().find_map(Value::as_str)).unwrap_or("").chars().take(120).collect()),
    }
}
/// What an edit does, as removed and added lines.
pub fn edit_lines(name: &str, i: &Value) -> Lines {
    let mut v = vec![];
    for (a, b) in hunks::pairs(name, i, None) { for c in similar::TextDiff::from_lines(&a, &b).iter_all_changes() { v.push((match c.tag() { similar::ChangeTag::Delete => '-', similar::ChangeTag::Insert => '+', _ => ' ' }, c.value().trim_end_matches('\n').to_string())); } }
    v
}
/// Where the lines that an edit really changed are kept, among what it was given.
const PATCH: &str = "_patch";
/// The same with line numbers, once it is made. A gap between two places has no line.
pub fn numbered(name: &str, i: &Value) -> Vec<(char, Option<u64>, String)> {
    let Some(p) = i[PATCH].as_array() else {
        let new = name == "Write";
        return edit_lines(name, i).into_iter().enumerate().map(|(n, (k, t))| (k, new.then_some(n as u64 + 1), t)).collect();
    };
    let mut v = vec![];
    for (n, h) in p.iter().enumerate() {
        if n > 0 { v.push(('…', None, String::new())); }
        let (mut a, mut b) = (h["oldStart"].as_u64().unwrap_or(1), h["newStart"].as_u64().unwrap_or(1));
        for l in h["lines"].as_array().into_iter().flatten().filter_map(Value::as_str) {
            let (k, t) = (l.chars().next().unwrap_or(' '), l.get(1..).unwrap_or("").to_string());
            match k { '-' => { v.push((k, Some(a), t)); a += 1; } '+' => { v.push((k, Some(b), t)); b += 1; } ' ' => { v.push((k, Some(b), t)); a += 1; b += 1; } _ => {} }
        }
    }
    v
}
fn plain(c: &Value) -> String { c.as_str().map(String::from).unwrap_or_else(|| c.as_array().into_iter().flatten().filter_map(|x| x["text"].as_str()).collect::<Vec<_>>().join("\n")) }
fn projects(cwd: &Path) -> PathBuf { let n: String = cwd.to_string_lossy().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect(); config::home().join(".claude/projects").join(n) }
/// What a person typed, without the notes an editor puts around it.
fn typed(m: &Value) -> Option<String> {
    let c = &m["message"]["content"];
    let t = c.as_str().map(String::from).or_else(|| c.as_array()?.iter().filter(|x| x["type"] == "text").filter_map(|x| x["text"].as_str()).filter(|t| !t.starts_with('<')).map(String::from).next_back())?;
    let t = t.trim();
    (!t.is_empty() && !t.starts_with('<') && !t.starts_with("Caveat:") && m["isMeta"] != true && m["isSidechain"] != true).then(|| t.into())
}

/// What a conversation is called, by its person or else by Claude.
fn named(p: &Path) -> Option<String> { let m = crate::talks::marks(); crate::talks::title(p, m.get(&*p.file_stem()?.to_string_lossy())) }
/// The word before the cursor when it starts with @, and where it starts.
fn mention(t: &str, at: usize) -> Option<(usize, String)> {
    let head: Vec<char> = t.chars().take(at).collect();
    let i = head.iter().rposition(|c| *c == '@')?;
    (i == 0 || head[i - 1].is_whitespace()).then(|| (i, head[i + 1..].iter().collect::<String>())).filter(|(_, w)| !w.contains(char::is_whitespace))
}
/// The messages of a saved conversation, without those of agents.
fn rows_of(file: &Path) -> Vec<Value> {
    std::fs::File::open(file).map(|f| BufReader::new(f).lines().map_while(Result::ok).filter(|l| l.contains("\"uuid\"")).filter_map(|l| serde_json::from_str::<Value>(&l).ok()).filter(|v| v["isSidechain"] != true).collect()).unwrap_or_default()
}
/// A new id for a message, in the form the program wants.
fn new_id() -> String {
    let mut b = [0u8; 16];
    let _ = std::fs::File::open("/dev/urandom").and_then(|mut f| std::io::Read::read_exact(&mut f, &mut b));
    (b[6], b[8]) = (b[6] & 0x0f | 0x40, b[8] & 0x3f | 0x80);
    let h: String = b.iter().map(|b| format!("{b:02x}")).collect();
    format!("{}-{}-{}-{}-{}", &h[..8], &h[8..12], &h[12..16], &h[16..20], &h[20..])
}
fn mode_at(name: &str) -> Option<usize> { MODES.iter().position(|m| m.0 == name) }

impl Claude {
    pub fn new(cwd: PathBuf, extra: Vec<PathBuf>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| Editor::field(Mode::Auto, "Ask Claude", window, cx));
        let find = cx.new(|cx| Editor::field(Mode::Line, "Search sessions", window, cx));
        let instead = cx.new(|cx| Editor::field(Mode::Line, "Tell Claude what to do instead", window, cx));
        let name = cx.new(|cx| Editor::field(Mode::Line, "", window, cx));
        let subs = vec![cx.subscribe(&input, |c: &mut Self, _, e, cx| match e {
            EdEvent::Submit => c.send(cx),
            EdEvent::Changed => c.typed_in(cx),
            EdEvent::Moved => c.typed_in(cx),
            EdEvent::Cancel => c.stop(cx),
            EdEvent::Up => c.old(1, cx), EdEvent::Down => c.old(-1, cx),
            _ => {}
        }), cx.subscribe(&find, |c: &mut Self, _, e, cx| if let EdEvent::Changed = e { c.at = 0; cx.notify(); }),
        cx.subscribe(&instead, |c: &mut Self, _, e, cx| match e { EdEvent::Submit => c.say_instead(cx), EdEvent::Cancel => c.reply(Reply::No, cx), EdEvent::Changed => cx.notify(), _ => {} }), Self::enlist(cx)];
        let look = cx.background_spawn(async { program().is_some() });
        cx.spawn(async move |this, cx| { let ok = look.await; let _ = this.update(cx, |c, cx| { c.installed = Some(ok); cx.notify(); }); }).detach();
        let list = ListState::new(0, ListAlignment::Top, px(400.));
        list.set_follow_mode(FollowMode::Tail);
        let (want, effort) = { let s = config::load_state(); let of = |k: &str| s["claude"][k].as_str().unwrap_or("").to_string(); (of("model"), of("effort")) };
        Claude { cwd, extra, proc: None, asked: 0, session: None, fork: None, turn: None, msgs: vec![], live: None, busy: false, since: Instant::now(), mode: 0, mode_was: 0, model: USUAL.lock().unwrap().clone(), want, effort, stale: false, used: (0, 0), figures: figures::base(), spoke: false, menu: false, looked: false, talk: None, _cache: None,
            away: false, more: false, folded: None, whole: Default::default(), naming: None, name, name_later: None, input, find, instead, ask_focus: cx.focus_handle(), choice: 0, grab: false, list, context: Default::default(), share: true, images: vec![], pop: None, at: 0, pop_scroll: ScrollHandle::new(), history: None, files: None,
            changed: vec![], reviewing: false, sent: vec![], recall: 0, title: String::new(), installed: None, tab: false, me: cx.entity_id(), follows: None, dirty: Cell::new(usize::MAX), refiled: false, due: false, jump: false, _idle: None, _tick: None, _subs: subs }
    }
    fn old(&mut self, by: isize, cx: &mut Context<Self>) {
        let n = self.recall as isize + by;
        if n < 0 || n > self.sent.len() as isize || (self.recall == 0 && !self.input.read(cx).text().is_empty()) { return; }
        self.recall = n as usize;
        let t = if n == 0 { String::new() } else { self.sent[self.sent.len() - n as usize].clone() };
        self.input.update(cx, |i, cx| i.set_text(&t, cx));
    }
    fn push(&mut self, m: Msg) {
        // Thinking is over once anything follows it.
        if let Some(Msg::Thought { since, took, .. }) = self.msgs.last_mut() { took.get_or_insert(since.elapsed().as_secs()); }
        let n = self.msgs.len(); self.msgs.push(m); self.list.splice(n..n, 1);
        self.dirty.set(self.dirty.get().min(n));
        if n > 0 { self.edited(n - 1); }
    }
    pub fn touch(&self, i: usize) { self.list.remeasure_items(i..i + 1); }

    // ---- the program ----

    fn start(&mut self, cx: &mut Context<Self>) -> anyhow::Result<()> {
        let bin = program().ok_or_else(|| anyhow::anyhow!("Claude Code isn't installed"))?;
        // The program goes on with the name it finds.
        if let Some(id) = &self.session { crate::talks::mend(&self.file_of(id), id, crate::talks::marks().get(id)); }
        let mut c = config::command(bin);
        c.args(["-p", "--verbose", "--input-format", "stream-json", "--output-format", "stream-json", "--include-partial-messages", "--permission-prompt-tool", "stdio", "--permission-mode", MODES[self.mode].0]);
        if let Some(s) = &self.session { c.args(["--resume", s]); }
        else if let Some(Fork { src, at: Some(at), .. }) = &self.fork { c.args(["--resume", src, "--fork-session", "--resume-session-at", at]); }
        // Files are kept as they were at each message, to go back to.
        c.env("CLAUDE_CODE_ENABLE_SDK_FILE_CHECKPOINTING", "true");
        if !self.want.is_empty() { c.args(["--model", &self.want]); }
        if !self.effort.is_empty() { c.args(["--effort", &self.effort]); }
        for d in &self.extra { c.arg("--add-dir").arg(d); }
        for k in ["CLAUDECODE", "CLAUDE_CODE_ENTRYPOINT", "CLAUDE_CODE_SSE_PORT"] { c.env_remove(k); }
        let mut child = c.current_dir(&self.cwd).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()?;
        let (mut stdin, stdout, stderr) = (child.stdin.take().unwrap(), child.stdout.take().unwrap(), child.stderr.take().unwrap());
        let (tx, rx) = std::sync::mpsc::channel::<Value>();
        std::thread::spawn(move || for v in rx { if writeln!(stdin, "{v}").and_then(|_| stdin.flush()).is_err() { break; } });
        let (otx, mut orx) = mpsc::unbounded::<Value>();
        let errs = std::thread::spawn(move || BufReader::new(stderr).lines().map_while(Result::ok).filter(|l| !l.trim().is_empty()).take(200).collect::<Vec<_>>());
        std::thread::spawn(move || {
            for l in BufReader::new(stdout).lines().map_while(Result::ok) { if let Ok(v) = serde_json::from_str(&l) { let _ = otx.unbounded_send(v); } }
            let e = errs.join().unwrap_or_default();
            let _ = otx.unbounded_send(json!({"type":"_gone","error": e.iter().rev().take(4).rev().cloned().collect::<Vec<_>>().join("\n")}));
        });
        let run = RUNS.fetch_add(1, Ordering::Relaxed);
        let seat = Rc::new(RefCell::new(cx.weak_entity()));
        let to = seat.clone();
        cx.spawn(async move |_, cx| {
            while let Some(v) = orx.next().await {
                let mut batch = vec![v];
                cx.background_executor().timer(Duration::from_millis(24)).await;
                while let Ok(v) = orx.try_recv() { batch.push(v); }
                let this = to.borrow().clone();
                let ok = this.update(cx, |c, cx| { if c.proc.as_ref().is_some_and(|p| p.run == run) { for v in batch { c.hear(v, cx); } c.share(cx); cx.notify(); } });
                if ok.is_err() { return; }
            }
        }).detach();
        let _ = tx.send(json!({"type":"control_request","request_id":"init","request":{"subtype":"initialize","hooks":{"PostToolUse":[{"matcher":"Edit|MultiEdit|Write","hookCallbackIds":["edited"]}]}}}));
        self.stale = false;
        self.follows = None;
        self.proc = Some(Proc { child, tx, run, seat });
        Ok(())
    }
    fn tell(&self, v: Value) { if let Some(p) = &self.proc { let _ = p.tx.send(v); } }
    fn control(&mut self, req: Value) { self.asked += 1; let id = format!("k{}", self.asked); self.tell(json!({"type":"control_request","request_id":id,"request":req})); }

    /// Lets the program go; the next message starts it again where the conversation was.
    fn let_go(&mut self) { self.proc = None; self.stale = false; }
    /// The models and commands come from the program, so it has to run to list them.
    fn know(&mut self, cx: &mut Context<Self>) { if self.proc.is_none() && self.leader(cx).is_none() && OFFERS.lock().unwrap().0.is_empty() { if let Err(e) = self.start(cx) { cx.emit(Out::Say(e.to_string())); } self.rest_in(Duration::from_secs(30), cx); } }
    fn rest(&mut self, cx: &mut Context<Self>) { self.rest_in(LINGER, cx); }
    fn rest_in(&mut self, long: Duration, cx: &mut Context<Self>) {
        self._idle = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(long).await;
            let _ = this.update(cx, |c, _| if !c.busy { c.let_go() });
        }));
    }

    pub fn send(&mut self, cx: &mut Context<Self>) {
        let text = self.input.read(cx).text().trim().to_string();
        if text.is_empty() && self.images.is_empty() { return; }
        self.talk_sent();
        self.input.update(cx, |i, cx| i.set_text("", cx));
        self.say(text, cx);
    }
    /// Sends a message, as if it had been typed.
    pub fn say(&mut self, text: String, cx: &mut Context<Self>) {
        self.pop = None;
        if let Some(t) = text.strip_prefix("/rename ").and_then(crate::talks::tidy) { return self.rename_this(t, cx); }
        // What is taken up again isn't put away any more.
        if let Some(id) = &self.session && crate::talks::marks().get(id).is_some_and(|m| m.away) { let _ = crate::talks::mark([id.as_str()], |m| m.away = false); }
        self.sent.push(text.clone());
        self.recall = 0;
        let (images, about, share) = (std::mem::take(&mut self.images), self.context.clone(), self.share);
        // Where it already runs in another window, it is said there.
        if let Some(p) = self.leader(cx) { self.jump = true; p.update(cx, |p, cx| p.put(text, images, about, share, cx)); return cx.notify(); }
        if self.proc.is_none() && let Err(e) = self.start(cx) {
            self.push(Msg::Note(e.to_string(), true));
            self.dirty.set(usize::MAX);
            self.images = images;
            self.input.update(cx, |i, cx| i.set_text(&text, cx));
            return cx.notify();
        }
        self.list.set_follow_mode(FollowMode::Tail);
        self.put(text, images, about, share, cx);
        self.list.scroll_to_end();
    }
    /// Gives the program a message and what goes with it.
    fn put(&mut self, text: String, images: Vec<Arc<Image>>, about: Context_, share: bool, cx: &mut Context<Self>) {
        (self._idle, self.turn) = (None, None);
        let id = new_id();
        let mut content = vec![];
        if share && let Some(f) = &about.file && !text.starts_with('/') {
            let mut s = format!("<ide_context>The user has {} open in Kalpa Code.", f.display());
            if let Some((a, z)) = about.lines { s += &format!(" They selected lines {a} to {z}:\n{}", about.text.chars().take(8000).collect::<String>()); }
            content.push(json!({"type":"text","text": s + "</ide_context>"}));
        }
        for i in &images { content.push(json!({"type":"image","source":{"type":"base64","media_type":i.format.mime_type(),"data":base64::engine::general_purpose::STANDARD.encode(&i.bytes)}})); }
        if !text.is_empty() { content.push(json!({"type":"text","text":text})); }
        self.tell(json!({"type":"user","uuid":id,"message":{"role":"user","content":content},"parent_tool_use_id":null,"session_id":self.session.clone().unwrap_or_default()}));
        if self.title.is_empty() { self.title = if text.is_empty() { "Picture".into() } else { text.lines().next().unwrap_or("").chars().take(60).collect() }; }
        self.spoke = false;
        self.push(Msg::User(text, images, Some(id)));
        self.set_busy(true, cx);
        self.share(cx);
    }
    fn set_busy(&mut self, on: bool, cx: &mut Context<Self>) {
        if on != self.busy { self.since = Instant::now(); }
        self.busy = on;
        // What Claude is at, or the button to copy his answer, stands below the last message.
        if !self.msgs.is_empty() { self.touch(self.msgs.len() - 1); }
        if self.input.read(cx).placeholder != if on { "Queue another message…" } else { "Ask Claude" } { self.input.update(cx, |e, cx| { e.placeholder = if on { "Queue another message…" } else { "Ask Claude" }.into(); cx.notify(); }); }
        cx.emit(Out::Busy);
        if on {
            // The dots beside what it is doing, and after a while a clock.
            self._tick = Some(cx.spawn(async move |this, cx| loop { cx.background_executor().timer(Duration::from_millis(350)).await; if this.update(cx, |_, cx| cx.notify()).is_err() { return; } }));
        } else {
            self._tick = None;
            if self.stale { self.let_go(); }
            self.rest(cx);
        }
        cx.notify();
    }
    pub fn stop(&mut self, cx: &mut Context<Self>) {
        if self.pop.take().is_some() { return cx.notify(); }
        if self.talk.is_some() { return self.less_talk(cx); }
        if !self.busy { return; }
        if let Some(p) = self.leader(cx) { return p.update(cx, |p, cx| p.halt(cx)); }
        self.halt(cx);
    }
    fn halt(&mut self, cx: &mut Context<Self>) {
        self.drop_asks("Stopped", |_| true);
        self.control(json!({"subtype":"interrupt"}));
        self.share(cx);
        cx.notify();
    }
    /// Questions that don't need an answer any more.
    fn drop_asks(&mut self, why: &'static str, which: impl Fn(&Ask) -> bool) {
        for (k, m) in self.msgs.iter_mut().enumerate() { if let Msg::Ask(a) = m && a.answer.is_none() && which(a) { a.answer = Some(why); self.dirty.set(self.dirty.get().min(k)); } }
    }
    pub fn fresh(&mut self, window: &mut Window, cx: &mut Context<Self>) { self.clear(cx); self.load_history(cx); self.focus(window, cx); }
    fn clear(&mut self, cx: &mut Context<Self>) {
        self.hand_over(cx);
        self.let_go();
        (self.follows, self.name_later, self.fork, self.turn) = (None, None, None, None);
        self.dirty.set(usize::MAX);
        (self.session, self.live, self.pop) = (None, None, None);
        self.title.clear();
        self.msgs.clear();
        self.changed.clear();
        self.images.clear();
        (self.used, self.figures, self._cache, self.talk, self.reviewing) = ((0, 0), figures::base(), None, None, false);
        self.list.reset(0);
        if self.busy { self.set_busy(false, cx); self._idle = None; }
    }
    pub fn focus(&self, window: &mut Window, cx: &mut Context<Self>) { let f = if self.asking().is_some() || self.turn.is_some() { self.ask_focus.clone() } else { self.input.read(cx).focus.clone() }; window.focus(&f, cx); cx.notify(); }
    pub fn has_focus(&self, window: &Window, cx: &App) -> bool { self.ask_focus.is_focused(window) || [&self.input, &self.find, &self.instead].iter().any(|e| e.read(cx).focus.is_focused(window)) }
    pub fn set_mode(&mut self, m: usize, cx: &mut Context<Self>) {
        if let Some(p) = self.leader(cx) { return p.update(cx, |p, cx| p.set_mode(m, cx)); }
        self.mode_was = self.mode;
        self.mode = m;
        self.share(cx);
        self.control(json!({"subtype":"set_permission_mode","mode":MODES[m].0}));
        cx.notify();
    }
    fn set_model(&mut self, m: String, cx: &mut Context<Self>) {
        if let Some(p) = self.leader(cx) { return p.update(cx, |p, cx| p.set_model(m, cx)); }
        // "Default" is a choice too: the settings of Claude Code may name another model.
        self.want = m.clone();
        self.remember();
        if self.busy { self.control(json!({"subtype":"set_model","model":m})); self.stale = true; } else { self.let_go(); }
        self.new_model(cx);
        self.share(cx);
        cx.notify();
    }
    pub fn set_effort(&mut self, l: String, cx: &mut Context<Self>) {
        if let Some(p) = self.leader(cx) { return p.update(cx, |p, cx| p.set_effort(l, cx)); }
        self.effort = l;
        self.remember();
        if self.busy { self.stale = true; } else { self.let_go(); }
        self.share(cx);
        cx.notify();
    }
    /// The model and the effort stay for the conversations to come.
    fn remember(&self) { let mut s = config::load_state(); s["claude"] = json!({"model": self.want, "effort": self.effort}); config::save_state(&s); }
    pub fn cycle_mode(&mut self, cx: &mut Context<Self>) { let n = if self.can_auto() { 4 } else { 3 }; self.set_mode((self.mode + 1) % n, cx); }
    fn row_of(&self) -> Option<Value> { let m = offers().0; m.iter().find(|m| m["value"] == *self.want).or_else(|| m.iter().find(|m| !self.model.is_empty() && self.want.is_empty() && m["resolvedModel"].as_str().is_some_and(|r| self.model.starts_with(r)))).or(m.first()).cloned() }
    /// How hard the model can be asked to think, from the least on.
    pub fn efforts(&self) -> Vec<String> { self.row_of().iter().flat_map(|m| m["supportedEffortLevels"].as_array().cloned().unwrap_or_default()).filter_map(|l| l.as_str().map(String::from)).collect() }
    fn can_auto(&self) -> bool { self.row_of().is_some_and(|m| m["supportsAutoMode"] == true) }
    /// The model's name as people say it.
    pub fn model_name(&self) -> String {
        let m = offers().0;
        let hit = if self.want.is_empty() || self.want == "default" { m.iter().find(|m| m["value"] != "default" && m["resolvedModel"].as_str().is_some_and(|r| !r.is_empty() && self.model.starts_with(r))) } else { m.iter().find(|m| m["value"] == *self.want) };
        hit.and_then(|m| m["displayName"].as_str()).map(String::from).unwrap_or_else(|| plain_model(&self.model))
    }

    fn hear(&mut self, v: Value, cx: &mut Context<Self>) {
        // What an agent of Claude's does shows only as that agent's one line, but the files it changes count.
        let nested = v["parent_tool_use_id"].is_string();
        if v["type"] == "user" { self.note_change(&v["tool_use_result"], true, cx); self.patched(&v["tool_use_result"], &v["message"]["content"]); }
        match v["type"].as_str().unwrap_or("") {
            "system" => {
                if let Some(m) = v["permissionMode"].as_str().and_then(mode_at) { self.mode = m; }
                if v["subtype"] == "init" {
                    if let Some(s) = v["session_id"].as_str() { self.known_as(s, cx); }
                    self.model = v["model"].as_str().unwrap_or("").into();
                    if self.want.is_empty() { *USUAL.lock().unwrap() = self.model.clone(); }
                }
                if v["subtype"] == "compact_boundary" { self.compacted(cx); }
            }
            "control_response" => {
                let r = &v["response"];
                if r["request_id"] == "init" {
                    let of = |k: &str| r["response"][k].as_array().cloned().unwrap_or_default();
                    if !of("models").is_empty() { *OFFERS.lock().unwrap() = (of("models"), of("commands")); }
                    self.count();
                } else if self.back(r, cx) {
                } else if self.figure(r) {
                } else if r["subtype"] == "error" {
                    if r["error"].as_str().is_some_and(|e| e.contains("mode")) { self.mode = self.mode_was; }
                    cx.emit(Out::Say(r["error"].as_str().unwrap_or("Claude couldn't do that").into()));
                }
            }
            "stream_event" if !nested => {
                let e = &v["event"];
                match e["type"].as_str().unwrap_or("") {
                    "content_block_start" => match e["content_block"]["type"].as_str() {
                        Some("text") => { self.push(Msg::Text(vec![], String::new())); self.live = Some(self.msgs.len() - 1); }
                        Some("thinking") => { self.push(Msg::Thought { text: String::new(), open: false, since: Instant::now(), took: None }); self.live = Some(self.msgs.len() - 1); }
                        _ => self.live = None,
                    },
                    "content_block_delta" => if let Some(i) = self.live {
                        match self.msgs.get_mut(i) {
                            Some(Msg::Text(b, s)) => if let Some(t) = e["delta"]["text"].as_str() { s.push_str(t); *b = markdown::parse(s); },
                            Some(Msg::Thought { text, .. }) => if let Some(t) = e["delta"]["thinking"].as_str() { text.push_str(t); },
                            _ => {}
                        }
                        self.edited(i);
                    },
                    _ => {}
                }
            }
            "assistant" if !nested => {
                let u = &v["message"]["usage"];
                let n: u64 = ["input_tokens", "cache_read_input_tokens", "cache_creation_input_tokens", "output_tokens"].iter().filter_map(|k| u[*k].as_u64()).sum();
                if n > 0 { self.used.0 = n; }
                self.cached(u, SystemTime::now(), cx);
                for c in v["message"]["content"].as_array().into_iter().flatten() { self.block(c); }
            }
            "user" if !nested => for c in v["message"]["content"].as_array().into_iter().flatten() { self.result(c); },
            "control_request" if v["request"]["subtype"] == "can_use_tool" => {
                let r = &v["request"];
                let (tool, input) = (r["tool_name"].as_str().unwrap_or("").to_string(), r["input"].clone());
                let disk = input["file_path"].as_str().filter(|_| tool == "Write").and_then(|p| std::fs::read_to_string(p).ok());
                let pairs = hunks::pairs(&tool, &input, disk.as_deref());
                let parts: Vec<Lines> = pairs.iter().flat_map(|(a, b)| hunks::parts(a, b)).collect();
                let keep = vec![true; parts.len()];
                self.push(Msg::Ask(Ask { req: v["request_id"].as_str().unwrap_or("").into(), tool, input, suggest: r["permission_suggestions"].clone(), answer: None, picks: HashMap::new(), pairs, parts, keep, of: r["tool_use_id"].as_str().unwrap_or("").into() }));
                self.pop = None;
                // One that comes while another is up waits its turn.
                if self.msgs.iter().filter(|m| matches!(m, Msg::Ask(a) if a.answer.is_none())).count() == 1 { self.asked_anew(cx); } else { cx.emit(Out::Busy); }
            }
            // After an edit Claude hears which parts of it were left out; otherwise he would think all of it was made.
            "control_request" if v["request"]["subtype"] == "hook_callback" => {
                let of = v["request"]["tool_use_id"].as_str().or(v["request"]["input"]["tool_use_id"].as_str()).unwrap_or("");
                let left = self.msgs.iter().find_map(|m| if let Msg::Ask(a) = m && a.of == of && !of.is_empty() { left_out(a) } else { None });
                let response = left.map_or(json!({}), |t| json!({"hookSpecificOutput":{"hookEventName":"PostToolUse","additionalContext":t}}));
                self.tell(json!({"type":"control_response","response":{"subtype":"success","request_id":v["request_id"],"response":response}}));
            }
            "control_cancel_request" => { let id = v["request_id"].as_str().unwrap_or(""); self.drop_asks("No longer needed", |a| a.req == id); }
            "result" => {
                self.live = None;
                if let Some(s) = v["session_id"].as_str() { self.known_as(s, cx); }
                if let Some(n) = v["modelUsage"].as_object().and_then(|m| m.iter().find(|(k, _)| **k == self.model).map(|x| x.1).or(m.values().next())).and_then(|m| m["contextWindow"].as_u64()) { self.used.1 = n; }
                let said = v["result"].as_str().unwrap_or("").to_string();
                if v["is_error"] == true || v["subtype"] != "success" {
                    let t = Some(said).filter(|s| !s.is_empty()).unwrap_or(match v["subtype"].as_str() { Some("error_during_execution") => "Stopped", Some("error_max_turns") => "Reached the limit of steps", _ => "Claude ran into a problem" }.into());
                    // The same words may already be on screen as Claude's reply.
                    if !matches!(self.msgs.last(), Some(Msg::Text(_, s)) if *s == t) { self.push(Msg::Note(t.clone(), t != "Stopped")); }
                    if t.contains("/login") || t.contains("API key") { cx.emit(Out::SignIn); }
                } else if !self.spoke && !said.trim().is_empty() { self.push(Msg::Text(markdown::parse(&said), said)); }
                self.set_busy(false, cx);
                self.count();
                if let Some(n) = self.name_later.take() { self.rename_this(n, cx); } else { self.catch_title(cx); }
            }
            "_gone" => {
                self.proc = None;
                let e = v["error"].as_str().unwrap_or("");
                if self.busy { self.push(Msg::Note(if e.is_empty() { "Claude Code stopped".into() } else { e.into() }, true)); self.set_busy(false, cx); }
            }
            _ => {}
        }
    }
    fn block(&mut self, c: &Value) {
        match c["type"].as_str().unwrap_or("") {
            "text" => {
                let t = c["text"].as_str().unwrap_or("").to_string();
                if t.trim().is_empty() { return; }
                self.spoke = true;
                let b = markdown::parse(&t);
                // The finished text takes the place of the one that streamed in.
                if let Some(i) = self.live.take() && let Some(Msg::Text(bs, s)) = self.msgs.get_mut(i) { (*bs, *s) = (b, t); return self.edited(i); }
                self.push(Msg::Text(b, t));
            }
            "thinking" => {
                let t = c["thinking"].as_str().unwrap_or("").to_string();
                if let Some(i) = self.live.take() && let Some(Msg::Thought { text, since, took, .. }) = self.msgs.get_mut(i) { if !t.is_empty() { *text = t; } took.get_or_insert(since.elapsed().as_secs()); return self.edited(i); }
                if !t.is_empty() { self.push(Msg::Thought { text: t, open: false, since: Instant::now(), took: Some(0) }); }
            }
            "tool_use" => { self.live = None; self.spoke = true; self.push(Msg::Tool { id: c["id"].as_str().unwrap_or("").into(), name: c["name"].as_str().unwrap_or("").into(), input: c["input"].clone(), result: None, error: false, open: false }); }
            _ => {}
        }
    }
    /// A saved conversation keeps what Claude asked for; what was made can be less.
    fn as_made(&mut self, v: &Value) {
        let (Some(new), Some(of)) = (v["toolUseResult"]["newString"].as_str(), v["message"]["content"][0]["tool_use_id"].as_str()) else { return };
        if let Some(Msg::Tool { input, .. }) = self.msgs.iter_mut().rev().find(|m| matches!(m, Msg::Tool { id, name, .. } if id == of && name == "Edit")) { input["new_string"] = json!(new); }
    }
    /// The lines an edit changed, with their numbers and those around them.
    fn patched(&mut self, r: &Value, content: &Value) {
        let (Some(p), Some(of)) = (r["structuredPatch"].as_array().filter(|p| !p.is_empty()), content[0]["tool_use_id"].as_str()) else { return };
        if let Some(Msg::Tool { input, .. }) = self.msgs.iter_mut().rev().find(|m| matches!(m, Msg::Tool { id, .. } if id == of)) && input.is_object() { input[PATCH] = json!(p); }
    }
    fn result(&mut self, c: &Value) {
        if c["type"] != "tool_result" { return; }
        let of = c["tool_use_id"].as_str().unwrap_or("");
        let i = self.msgs.iter().rposition(|m| matches!(m, Msg::Tool { id, .. } if id == of));
        if let Some(i) = i { if let Msg::Tool { result, error, .. } = &mut self.msgs[i] { let t = plain(&c["content"]); *result = Some(t.chars().take(20_000).collect()); *error = c["is_error"] == true; } self.edited(i); }
    }

    // ---- what it asks ----

    /// The question that is waiting for an answer, the oldest first.
    pub fn asking(&self) -> Option<usize> { self.msgs.iter().position(|m| matches!(m, Msg::Ask(a) if a.answer.is_none())) }
    /// The answers there are to it.
    pub fn replies(a: &Ask) -> Vec<(Reply, String)> {
        if a.tool == "ExitPlanMode" { return vec![(Reply::AutoEdits, "Yes, and edit automatically".into()), (Reply::Yes, "Yes, and ask before each edit".into()), (Reply::No, "No, keep planning".into())]; }
        let (n, kept) = (a.keep.len(), a.keep.iter().filter(|k| **k).count());
        let mut v = vec![(Reply::Yes, if kept < n { format!("Yes, make {kept} of the {n} changes") } else { "Yes".into() })];
        // Allowing everything from now on doesn't go with leaving some of this out.
        if let Some(s) = a.suggest.as_array().filter(|s| !s.is_empty() && kept == n) {
            let rule = s.iter().find_map(|r| r["rules"].as_array()?.iter().find_map(|r| r["ruleContent"].as_str()));
            v.push((Reply::Always, if s.iter().any(|r| r["mode"] == "acceptEdits") { "Yes, allow all edits this session".into() } else if let Some(r) = rule { format!("Yes, allow {r} from now on") } else { "Yes, and don't ask again".into() }));
        }
        v.push((Reply::No, "No".into()));
        v
    }
    pub fn reply(&mut self, r: Reply, cx: &mut Context<Self>) { self.reply_with(r, None, cx); }
    fn reply_with(&mut self, r: Reply, why: Option<String>, cx: &mut Context<Self>) {
        let Some(i) = self.asking() else { return };
        let Some(Msg::Ask(a)) = self.msgs.get(i) else { return };
        if let Some(p) = self.leader(cx) { let (req, picks, keep) = (a.req.clone(), a.picks.clone(), a.keep.clone()); return p.update(cx, |p, cx| p.reply_from(&req, picks, keep, r, why, cx)); }
        let Some(Msg::Ask(a)) = self.msgs.get_mut(i) else { return };
        let none = !a.keep.is_empty() && !a.keep.iter().any(|k| *k);
        let r = if none { Reply::No } else { r };
        a.answer = Some(match r { Reply::No => "Declined", Reply::Always => "Always allowed", _ if a.tool == "AskUserQuestion" => "Answered", _ => "Allowed" });
        let mut changed = None;
        let mut mode = None;
        let response = if r == Reply::No {
            json!({"behavior":"deny","message": match why { Some(w) => format!("The user declined this and said: {w}"), None if a.tool == "ExitPlanMode" => "The user wants to keep planning.".into(), None => "The user declined this. Ask what they would like instead.".into() },"interrupt":false})
        } else {
            let mut updated = a.input.clone();
            if a.tool == "AskUserQuestion" { updated["answers"] = json!(a.picks.iter().map(|(k, v)| (k.clone(), v.join(", "))).collect::<HashMap<_, _>>()); }
            if a.keep.iter().any(|k| !k) { updated = hunks::choose(&a.tool, &a.input, &a.pairs, &a.keep); changed = Some((a.of.clone(), updated.clone())); }
            let mut o = json!({"behavior":"allow","updatedInput":updated});
            if r == Reply::Always { o["updatedPermissions"] = a.suggest.clone(); }
            if a.tool == "ExitPlanMode" { let m = if r == Reply::AutoEdits { 1 } else { 0 }; mode = Some(m); o["updatedPermissions"] = json!([{"type":"setMode","mode":MODES[m].0,"destination":"session"}]); }
            o
        };
        if r == Reply::Always && a.suggest.as_array().into_iter().flatten().any(|s| s["mode"] == "acceptEdits") { mode = Some(1); }
        let m = json!({"type":"control_response","response":{"subtype":"success","request_id":a.req,"response":response}});
        self.tell(m);
        if let Some(m) = mode { self.mode = m; }
        // The timeline shows what is really made.
        if let Some((of, new)) = changed { for (k, m) in self.msgs.iter_mut().enumerate() { if let Msg::Tool { id, input, .. } = m && *id == of { *input = new.clone(); self.list.remeasure_items(k..k + 1); self.dirty.set(self.dirty.get().min(k)); } } }
        self.edited(i);
        self.asked_anew(cx);
        self.share(cx);
        cx.notify();
    }
    /// The line under the answers: other instructions, or an answer that isn't on the list.
    fn say_instead(&mut self, cx: &mut Context<Self>) {
        let t = self.instead.read(cx).text().trim().to_string();
        let Some(Msg::Ask(a)) = self.asking().and_then(|i| self.msgs.get_mut(i)) else { return };
        if a.tool != "AskUserQuestion" { return self.reply_with(Reply::No, Some(t).filter(|t| !t.is_empty()), cx); }
        if !t.is_empty() {
            let qs: Vec<String> = a.input["questions"].as_array().into_iter().flatten().filter_map(|q| q["question"].as_str().map(String::from)).collect();
            if let Some(q) = qs.iter().find(|q| a.picks.get(*q).is_none_or(Vec::is_empty)).or(qs.last()) { a.picks.insert(q.clone(), vec![t]); }
            self.instead.update(cx, |e, cx| e.set_text("", cx));
        }
        if self.ready() { self.reply(Reply::Yes, cx) }
        cx.notify();
    }
    /// Every question of Claude's has an answer.
    pub fn ready(&self) -> bool { matches!(self.asking().map(|i| &self.msgs[i]), Some(Msg::Ask(a)) if a.input["questions"].as_array().is_none_or(|q| q.iter().all(|q| a.picks.get(q["question"].as_str().unwrap_or("")).is_some_and(|p| !p.is_empty())))) }
    /// Keys while a question is open: a number answers at once.
    /// Takes the answer with this number, while there is just one question.
    fn pick(&mut self, n: usize, cx: &mut Context<Self>) {
        let i = self.asking();
        let Some(Msg::Ask(a)) = i.and_then(|i| self.msgs.get_mut(i)) else { return };
        let Some([q]) = a.input["questions"].as_array().map(Vec::as_slice) else { return };
        let (Some(t), Some(o)) = (q["question"].as_str(), n.checked_sub(1).and_then(|n| q["options"][n]["label"].as_str())) else { return };
        let (many, p) = (q["multiSelect"] == true, a.picks.entry(t.into()).or_default());
        if let Some(x) = p.iter().position(|x| x == o) { p.remove(x); } else { if !many { p.clear(); } p.push(o.into()); }
        cx.notify();
    }
    pub fn ask_key(&mut self, k: &Keystroke, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Msg::Ask(a)) = self.asking().map(|i| &self.msgs[i]) else { return };
        if k.modifiers.platform || k.modifiers.control || k.modifiers.alt { return; }
        cx.stop_propagation();
        if a.tool == "AskUserQuestion" { match &*k.key { "enter" if self.ready() => self.reply(Reply::Yes, cx), "escape" => self.reply(Reply::No, cx), n => if let Ok(n) = n.parse::<usize>() { self.pick(n, cx) } } return; }
        let v = Self::replies(a);
        match &*k.key {
            "up" => self.choice = self.choice.saturating_sub(1),
            "down" if self.choice + 1 >= v.len() => { let f = self.instead.read(cx).focus.clone(); window.focus(&f, cx); }
            "down" => self.choice += 1,
            "enter" => { let r = v[self.choice.min(v.len() - 1)].0; self.reply(r, cx) }
            "escape" => self.reply(Reply::No, cx),
            n => if let Some((r, _)) = n.parse::<usize>().ok().and_then(|n| v.get(n.checked_sub(1)?)) { let r = *r; self.reply(r, cx) },
        }
        cx.notify();
    }

    // ---- what it changed ----

    /// Remembers what a file held before Claude's first change to it. `now` is false while an old conversation is read back.
    fn note_change(&mut self, r: &Value, now: bool, cx: &mut Context<Self>) {
        let Some(p) = r["filePath"].as_str().map(PathBuf::from).filter(|_| r["structuredPatch"].is_array()) else { return };
        // Where Claude Code keeps its own plans isn't the user's work.
        if p.starts_with(config::home().join(".claude/plans")) { return; }
        let i = self.changed.iter().position(|t| t.path == p).unwrap_or_else(|| {
            let was = match (r["type"].as_str(), r["originalFile"].as_str()) { (Some("create"), _) => Was::New, (_, Some(t)) => Was::Text(t.into()), _ => Was::Unknown };
            self.changed.push(Touched { path: p.clone(), was, later: vec![], count: (0, 0) });
            self.changed.len() - 1
        });
        let t = &mut self.changed[i];
        if t.was == Was::Unknown { t.later.push(r["structuredPatch"].clone()); }
        if now { t.work_back(); self.refiled = true; self.recount(cx); }
    }
    pub fn recount(&mut self, cx: &mut Context<Self>) {
        let v: Vec<(PathBuf, String)> = self.changed.iter().filter_map(|t| match &t.was { Was::New => Some((t.path.clone(), String::new())), Was::Text(s) => Some((t.path.clone(), s.clone())), Was::Unknown => None }).collect();
        let work = cx.background_spawn(async move { v.into_iter().map(|(p, was)| { let now = std::fs::read(&p).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default(); let n = hunks::count(&was, &now); (p, n) }).collect::<Vec<_>>() });
        cx.spawn(async move |this, cx| { let v = work.await; let _ = this.update(cx, |c, cx| { for p in c.others(cx) { p.update(cx, |p, cx| p.counted(&v, cx)); } c.counted(&v, cx); }); }).detach();
    }
    fn counted(&mut self, v: &[(PathBuf, (usize, usize))], cx: &mut Context<Self>) { for (p, n) in v { if let Some(t) = self.changed.iter_mut().find(|t| t.path == *p) { t.count = *n; } } cx.notify(); }
    /// Files that are different now from when the conversation began.
    pub fn review(&self) -> Vec<&Touched> { self.changed.iter().filter(|t| t.count != (0, 0) || t.was == Was::Unknown || t.was == Was::New && t.path.exists()).collect() }
    pub fn look_at_change(&self, p: &Path, cx: &mut Context<Self>) {
        let Some(t) = self.changed.iter().find(|t| t.path == p) else { return };
        let now = std::fs::read(p).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
        match &t.was { Was::Unknown => { cx.emit(Out::Say("What this file held before isn't known any more, so it opens as it is now".into())); cx.emit(Out::Open(p.into(), 0)); } w => cx.emit(Out::Diff { path: p.into(), old: if let Was::Text(s) = w { s.clone() } else { String::new() }, new: now, note: "Claude's changes", undo: true }) }
    }
    pub fn undo(&self, p: Option<&Path>, cx: &mut Context<Self>) {
        let v: Vec<_> = self.review().into_iter().filter(|t| p.is_none_or(|p| t.path == p)).filter_map(|t| match &t.was { Was::New => Some((t.path.clone(), None)), Was::Text(s) => Some((t.path.clone(), Some(s.clone()))), Was::Unknown => None }).collect();
        if v.is_empty() { cx.emit(Out::Say("What was there before isn't known any more".into())); } else { cx.emit(Out::Undo(v)); }
    }
    /// Shows the edit that is waiting as a whole file, beside what is there now.
    pub fn look_at_ask(&self, cx: &mut Context<Self>) {
        let Some(Msg::Ask(a)) = self.asking().map(|i| &self.msgs[i]) else { return };
        let Some(p) = a.input["file_path"].as_str().map(PathBuf::from) else { return };
        let old = std::fs::read_to_string(&p).unwrap_or_default();
        let i = hunks::choose(&a.tool, &a.input, &a.pairs, &a.keep);
        let mut new = old.clone();
        for (e, (from, _)) in if a.tool == "MultiEdit" { i["edits"].as_array().cloned().unwrap_or_default() } else { vec![i.clone()] }.iter().zip(&a.pairs) {
            if a.tool == "Write" { new = e["content"].as_str().unwrap_or("").into(); continue; }
            let (from, to) = (e["old_string"].as_str().unwrap_or(from), e["new_string"].as_str().unwrap_or(""));
            new = if from.is_empty() { to.into() } else if e["replace_all"] == true { new.replace(from, to) } else { new.replacen(from, to, 1) };
        }
        cx.emit(Out::Diff { path: p, old, new, note: "proposed by Claude", undo: false });
    }

    // ---- past conversations ----

    pub fn load_history(&mut self, cx: &mut Context<Self>) {
        let dir = projects(&self.cwd);
        let job = cx.background_spawn(async move {
            let mut files: Vec<_> = std::fs::read_dir(dir).into_iter().flatten().flatten().filter(|f| f.path().extension().is_some_and(|e| e == "jsonl")).filter_map(|f| Some((f.metadata().ok()?.modified().ok()?, f.path()))).collect();
            files.sort_by(|a, b| b.0.cmp(&a.0));
            let marks = crate::talks::marks();
            files.into_iter().enumerate().filter(|(i, f)| *i < 100 || f.1.file_stem().is_some_and(|s| marks.contains_key(&*s.to_string_lossy()))).filter_map(|(_, (when, p))| {
                let first = BufReader::new(std::fs::File::open(&p).ok()?).lines().map_while(Result::ok).take(60).filter_map(|l| serde_json::from_str::<Value>(&l).ok()).filter(|v| v["type"] == "user").find_map(|v| typed(&v))?;
                let id: String = p.file_stem()?.to_string_lossy().into();
                let title = crate::talks::title(&p, marks.get(&id)).unwrap_or(first);
                crate::talks::mend(&p, &id, marks.get(&id));
                let m = marks.get(&id).cloned().unwrap_or_default();
                Some(Past { id, title: title.lines().next().unwrap_or("").chars().take(90).collect(), when, group: m.group, away: m.away })
            }).collect::<Vec<_>>()
        });
        cx.spawn(async move |this, cx| { let v = job.await; let _ = this.update(cx, |c, cx| {
            // The list and the head of the panel say the same.
            if c.name_later.is_none() && let Some(t) = v.iter().find(|p| c.session.as_deref() == Some(&p.id)).map(|p| p.title.clone()) { c.title = t; }
            c.history = Some(v);
            cx.notify();
        }); }).detach();
    }
    /// Claude Code names a conversation itself, around the end of an answer. Its file is looked at soon after, and once more in case it was slow.
    fn catch_title(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.session.clone() else { return };
        let file = self.file_of(&id);
        cx.spawn(async move |this, cx| for wait in [1, 6] {
            cx.background_executor().timer(Duration::from_secs(wait)).await;
            let Ok(before) = this.read_with(cx, |c, _| c.title.clone()) else { return };
            let f = file.clone();
            let Some(t) = cx.background_spawn(async move { named(&f) }).await else { continue };
            // Not if it was renamed, or another conversation was opened, in the meantime.
            let _ = this.update(cx, |c, cx| if c.session.as_deref() == Some(&id) && c.name_later.is_none() && c.title == before && c.title != t { c.title = t; c.share(cx); cx.notify(); });
        }).detach();
    }
    pub fn resume(&mut self, id: String, title: String, window: &mut Window, cx: &mut Context<Self>) { self.fresh(window, cx); self.reopen(id, title, cx); }
    /// Reads a conversation back from disk. The program isn't needed until something is said.
    pub fn reopen(&mut self, id: String, title: String, cx: &mut Context<Self>) {
        let file = projects(&self.cwd).join(format!("{id}.jsonl"));
        (self.session, self.title) = (Some(id.clone()), title.clone());
        if self.join(cx) { return; }
        let work = cx.background_spawn(async move {
            let title = if title.is_empty() { named(&file).unwrap_or_default() } else { title };
            let v = rows_of(&file);
            (title, v)
        });
        cx.spawn(async move |this, cx| {
            let (title, v) = work.await;
            let _ = this.update(cx, |c, cx| {
                // Something else was opened, or said, meanwhile.
                if c.session.as_deref() != Some(&id) || !c.msgs.is_empty() { return; }
                c.title = title;
                c.read_back(v, cx);
                cx.notify();
            });
        }).detach();
    }

    /// Shows what a saved conversation says.
    fn read_back(&mut self, v: Vec<Value>, cx: &mut Context<Self>) {
        let c = self;
        for v in v {
            match v["type"].as_str() {
                Some("assistant") => { if let Some(m) = v["message"]["model"].as_str().filter(|m| m.starts_with("claude")) { c.model = m.into(); let u = &v["message"]["usage"]; c.was_used(u, v["timestamp"].as_str().and_then(figures::when), cx); } for b in v["message"]["content"].as_array().into_iter().flatten() { c.block(b); } }
                Some("user") => { if v["isCompactSummary"] == true { c.compacted(cx); } else if let Some(t) = typed(&v) { c.push(Msg::User(t, vec![], v["uuid"].as_str().map(String::from))); } c.note_change(&v["toolUseResult"], false, cx); c.as_made(&v); c.patched(&v["toolUseResult"], &v["message"]["content"]); for b in v["message"]["content"].as_array().into_iter().flatten() { c.result(b); } }
                _ => {}
            }
        }
        c.dirty.set(usize::MAX);
        for t in &mut c.changed { t.work_back(); }
        if !c.changed.is_empty() { c.recount(cx); }
        c.list.scroll_to_end();
    }

    // ---- names, groups and the archive ----

    /// The groups the listed conversations are in, by name.
    pub fn groups(&self) -> Vec<String> { let mut v: Vec<String> = self.history.iter().flatten().filter_map(|p| p.group.clone()).collect(); v.sort_by_key(|g| g.to_lowercase()); v.dedup(); v }
    pub fn past(&self, id: &str) -> Option<&Past> { self.history.iter().flatten().find(|p| p.id == id) }
    /// Changes what is kept about conversations, and shows the list as it is now.
    pub fn mark(&mut self, ids: Vec<String>, f: impl Fn(&mut crate::talks::Mark), cx: &mut Context<Self>) {
        if let Err(e) = crate::talks::mark(ids.iter().map(|s| s.as_str()), &f) { cx.emit(Out::Say(e.to_string())); }
        for p in self.history.iter_mut().flatten().filter(|p| ids.contains(&p.id)) { let mut m = crate::talks::Mark { group: p.group.take(), away: p.away, ..Default::default() }; f(&mut m); (p.group, p.away) = (m.group, m.away); }
        self.at = self.at.min(self.entries(cx).len().saturating_sub(1));
        cx.notify();
    }
    /// Opens the box a name is typed in.
    pub fn ask_name(&mut self, n: Naming, now: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.name.update(cx, |e, cx| { e.set_text(now, cx); e.sels = vec![crate::buffer::Sel::new(0, now.chars().count())]; cx.notify(); });
        self.naming = Some(n);
        self.pop = None;
        self.open_pop(Pop::Name, window, cx);
    }
    pub fn named(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let t = self.name.read(cx).text();
        let (Some(t), Some(n)) = (crate::talks::tidy(&t), self.naming.clone()) else { return };
        match n {
            Naming::Talk(id) => { for p in self.history.iter_mut().flatten().filter(|p| p.id == id) { p.title = t.clone(); } cx.emit(Out::Name(id, t)); }
            Naming::Group(id) => self.mark(vec![id], |m| m.group = Some(t.clone()), cx),
            Naming::Regroup(old) => { let ids = self.history.iter().flatten().filter(|p| p.group.as_ref() == Some(&old)).map(|p| p.id.clone()).collect(); self.mark(ids, |m| m.group = Some(t.clone()), cx); }
        }
        self.name_done(window, cx);
    }
    /// Back from naming to the list, or to the message.
    pub fn name_done(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.naming = None;
        self.pop = None;
        if self.history.is_some() { self.to_list(window, cx) } else { self.focus(window, cx); cx.notify(); }
    }
    /// The list again, where it was.
    pub fn to_list(&mut self, window: &mut Window, cx: &mut Context<Self>) { self.pop = Some(Pop::Sessions); let f = self.find.read(cx).focus.clone(); window.focus(&f, cx); cx.notify(); }
    fn rename_this(&mut self, t: String, cx: &mut Context<Self>) {
        self.title = t.clone();
        match &self.session { Some(id) if !self.busy || self.proc.is_none() => cx.emit(Out::Name(id.clone(), t)), _ => self.name_later = Some(t) }
        cx.notify();
    }
    /// Takes a new name for the conversation that is open here. Says whether it has to wait: while the program
    /// runs it writes the name it knows, so it is let go first, and never in the middle of its work.
    pub fn take_name(&mut self, t: &str, cx: &mut Context<Self>) -> bool {
        self.title = t.into();
        if self.busy { if self.proc.is_some() { self.name_later = Some(t.into()); } } else { self.let_go(); }
        cx.notify();
        self.busy
    }
    pub fn file_of(&self, id: &str) -> PathBuf { projects(&self.cwd).join(format!("{id}.jsonl")) }

    // ---- lists over the panel ----

    pub fn open_pop(&mut self, p: Pop, window: &mut Window, cx: &mut Context<Self>) {
        if self.pop == Some(p) { self.pop = None; return cx.notify(); }
        (self.pop, self.at) = (Some(p), 0);
        self.pop_scroll.scroll_to_item(0);
        match p {
            Pop::Sessions => { self.find.update(cx, |e, cx| { e.placeholder = "Search sessions".into(); e.set_text("", cx) }); self.load_history(cx); let f = self.find.read(cx).focus.clone(); window.focus(&f, cx); }
            // From the button. Typing a slash keeps the keyboard where it is.
            Pop::Slash => { self.menu = true; self.know(cx); self.find.update(cx, |e, cx| { e.placeholder = "Filter commands…".into(); e.set_text("", cx) }); let f = self.find.read(cx).focus.clone(); window.focus(&f, cx); }
            Pop::Figures => { self.look_up(cx); let f = self.input.read(cx).focus.clone(); window.focus(&f, cx); }
            Pop::Modes | Pop::Models => { self.more = false;  self.know(cx); let f = self.input.read(cx).focus.clone(); window.focus(&f, cx); if p == Pop::Modes { self.at = self.mode; } }
            Pop::Files => self.load_files(cx),
            Pop::Rewind => { let f = self.input.read(cx).focus.clone(); window.focus(&f, cx); }
            Pop::Name => { let f = self.name.read(cx).focus.clone(); window.focus(&f, cx); }
        }
        cx.notify();
    }
    /// What was typed decides whether commands or files are offered.
    fn typed_in(&mut self, cx: &mut Context<Self>) {
        let (t, at) = self.text_at(cx);
        let was = self.pop;
        if t.starts_with('/') && !t.contains(char::is_whitespace) { if was != Some(Pop::Slash) || self.menu { (self.pop, self.menu) = (Some(Pop::Slash), false); self.know(cx); } }
        else if mention(&t, at).is_some() { if was != Some(Pop::Files) { self.pop = Some(Pop::Files); self.load_files(cx); } }
        else if matches!(was, Some(Pop::Files)) || was == Some(Pop::Slash) && !self.menu { self.pop = None; }
        self.at = 0;
        cx.notify();
    }
    fn text_at(&self, cx: &App) -> (String, usize) { let e = self.input.read(cx); (e.text(), e.sels.last().map_or(0, |s| s.head)) }
    fn load_files(&mut self, cx: &mut Context<Self>) {
        let cwd = self.cwd.clone();
        let work = cx.background_spawn(async move { crate::side::files_in(&cwd, true) });
        cx.spawn(async move |this, cx| { let v = work.await; let _ = this.update(cx, |c, cx| { c.files = Some(Rc::new(v)); cx.notify(); }); }).detach();
    }
    pub fn entries(&self, cx: &App) -> Vec<Entry> {
        let e = |icon, label: &str, detail: &str, on, act| Entry { head: None, grouped: false, icon, label: label.into(), detail: detail.into(), on, act };
        let mut v: Vec<Entry> = match self.pop {
            None | Some(Pop::Name) => vec![],
            Some(Pop::Figures) => vec![e("fold", "Compact the conversation", "", false, Do::Compact)],
            Some(Pop::Rewind) => self.stops_at().into_iter().enumerate().map(|(n, (i, t))| { let mut e = e("", &t, "", false, Do::Back(i)); if n == 0 { e.head = Some("Rewind to before".into()); } e }).collect(),
            Some(Pop::Modes) => MODES.iter().enumerate().filter(|(i, _)| *i < 3 || self.can_auto()).map(|(i, m)| e(m.2, m.1, m.3, i == self.mode, Do::Mode(i))).collect(),
            Some(Pop::Models) => {
                let on = self.row_of().map(|m| m["value"].clone());
                let all = offers().0;
                let row = |m: &Value| { let val = m["value"].as_str().unwrap_or(""); e("", m["displayName"].as_str().unwrap_or(val), m["description"].as_str().unwrap_or(""), on.as_ref().is_some_and(|o| o == val), Do::Model(val.into())) };
                // The older ones come out when asked for, or when one of them is in use.
                let old = |m: &&Value| m["overflow"] == true && on.as_ref() != Some(&m["value"]);
                let mut v: Vec<Entry> = all.iter().filter(|m| !old(m)).map(row).collect();
                if self.more { v.extend(all.iter().filter(old).map(row)); } else if all.iter().any(|m| old(&m)) { v.push(e("chevron-down", "More models", "", false, Do::More)); }
                if let Some(x) = v.first_mut() { x.head = Some("Model".into()); }
                for l in self.efforts() { let name = effort_name(&l); v.push(e("", &name, "", self.effort == l, Do::Effort(l))); }
                v
            }
            Some(Pop::Slash) => {
                let t = if self.menu { self.find.read(cx).text() } else { self.input.read(cx).text() };
                let q = t.trim().trim_start_matches('/').to_lowercase();
                let (used, max) = self.room();
                let full = if max > 0 { format!("{}%", percent(used, max)) } else { String::new() };
                let effort = effort_name(&self.effort);
                // Options are found by typing too, by the names Claude Code gives them.
                let all = [
                    ("Context", "attach file image", e("", "Attach file…", "", false, Do::Attach)),
                    ("Context", "mention file", e("", "Mention file from this project…", "", false, Do::Mention)),
                    ("Session", "resume past conversations sessions history", e("", "Resume session", "Past conversations", false, Do::Show(Pop::Sessions))),
                    ("Session", "rewind back undo checkpoint", e("", "Rewind", "Code and conversation", false, Do::Show(Pop::Rewind))),
                    ("Session", "rename title", e("", "Rename session", "Give it another name", false, Do::Rename)),
                    ("Session", "compact conversation", e("", "Compact session", "Make room in the context", false, Do::Compact)),
                    ("Session", "export copy session text", e("", "Export session", "Copy as text", false, Do::Copy)),
                    ("Session", "clear new conversation", e("", "Clear session", "Start a new session", false, Do::Fresh)),
                    ("Model", "switch model", e("right", "Switch model", &self.model_name(), false, Do::Show(Pop::Models))),
                    ("Model", "effort thinking", e("effort", "Effort", &effort, false, Do::Show(Pop::Models))),
                    ("Model", "context usage limits account cost cache", e("right", "Context and usage", &full, false, Do::Show(Pop::Figures))),
                    ("Customize", "mcp servers", e("", "MCP servers", "Connected tools", false, Do::Terminal("/mcp"))),
                    ("Customize", "plugins", e("", "Plugins", "Skills and more", false, Do::Terminal("/plugin"))),
                    ("Customize", "memory claude.md", e("", "Memory", "What Claude remembers", false, Do::Terminal("/memory"))),
                    ("Customize", "agents", e("", "Agents", "Helpers of Claude's", false, Do::Terminal("/agents"))),
                    ("Customize", "hooks", e("", "Hooks", "Run your own commands", false, Do::Terminal("/hooks"))),
                    ("Settings", "permissions mode plan", e("right", "Mode", MODES[self.mode].1, false, Do::Show(Pop::Modes))),
                    ("Settings", "dictate microphone voice", e("", "Dictate", "Type by speaking", false, Do::Talk(false))),
                    ("Settings", "voice chat talk speak", e("", "Voice chat", "Talk with Claude", false, Do::Talk(true))),
                    ("Settings", "sign login account logout", e("", "Sign in", "Or switch account", false, Do::SignIn)),
                ];
                let mut head = "";
                let mut v: Vec<Entry> = all.into_iter().filter(|(_, n, _)| q.is_empty() || n.split(' ').any(|w| w.starts_with(&q)) || n.contains(&q)).map(|(h, _, mut e)| { if h != std::mem::replace(&mut head, h) { e.head = Some(h.into()); } e }).collect();
                let mut c: Vec<(i32, Entry)> = offers().1.iter().filter_map(|c| { let n = c["name"].as_str()?; if n.starts_with("__") { return None; } let s = if q.is_empty() { 0 } else { crate::editor::fuzzy(&q, &n.to_lowercase())? }; Some((s, e("", &format!("/{n}"), c["description"].as_str().unwrap_or(""), false, Do::Command(n.into())))) }).collect();
                c.sort_by_key(|c| -c.0);
                let n = v.len();
                v.extend(c.into_iter().map(|c| c.1));
                if let Some(x) = v.get_mut(n) { x.head = Some("Slash Commands".into()); }
                v
            }
            Some(Pop::Files) => {
                let (t, at) = self.text_at(cx);
                let q = mention(&t, at).map_or(String::new(), |m| m.1.to_lowercase());
                let mut v: Vec<(i32, &String)> = self.files.iter().flat_map(|f| f.iter()).filter_map(|f| Some((if q.is_empty() { -(f.len() as i32) } else { crate::editor::fuzzy(&q, f)? }, f))).collect();
                let by = |a: &(i32, &String), b: &(i32, &String)| b.0.cmp(&a.0).then(a.1.len().cmp(&b.1.len())).then(a.1.cmp(b.1));
                if v.len() > 40 { v.select_nth_unstable_by(40, by); v.truncate(40); }
                v.sort_by(by);
                v.into_iter().map(|(_, f)| { let p = f.trim_end_matches('/'); let (d, n) = p.rsplit_once('/').unwrap_or(("", p)); e(if f.ends_with('/') { "folder" } else { "file" }, n, d, false, Do::File(f.clone())) }).collect()
            }
            Some(Pop::Sessions) => {
                let q = self.find.read(cx).text().to_lowercase();
                let hit = |p: &&Past| q.is_empty() || p.title.to_lowercase().contains(q.trim()) || p.group.as_ref().is_some_and(|g| g.to_lowercase().contains(q.trim()));
                let row = |p: &Past, head: Option<String>, grouped| Entry { head, grouped, icon: "comment-discussion", label: p.title.clone(), detail: ago_short(p.when), on: self.session.as_deref() == Some(&p.id), act: Do::Session(p.id.clone(), p.title.clone()) };
                let all: Vec<&Past> = self.history.iter().flatten().filter(hit).collect();
                // Groups first, by name, then the rest by age, and what was put away at the end.
                let mut v = vec![];
                for g in self.groups() { for (k, p) in all.iter().filter(|p| !p.away && p.group.as_ref() == Some(&g)).enumerate() { v.push(row(p, (k == 0).then(|| g.clone()), true)); } }
                let mut last = "";
                for p in all.iter().filter(|p| !p.away && p.group.is_none()) {
                    let days = p.when.elapsed().map_or(0, |d| d.as_secs() / 86400);
                    let h = match days { 0 => "Last 24 hours", 1..7 => "Last 7 days", 7..30 => "Last 30 days", _ => "Older" };
                    v.push(row(p, (h != std::mem::replace(&mut last, h)).then(|| h.into()), false));
                }
                let away: Vec<_> = all.iter().filter(|p| p.away).collect();
                if !away.is_empty() {
                    let open = self.away || !q.is_empty();
                    if q.is_empty() { v.push(e("archive", if open { "Hide archived" } else { "Show archived" }, &away.len().to_string(), false, Do::Away)); }
                    if open { v.extend(away.iter().enumerate().map(|(k, p)| row(p, (k == 0).then(|| "Archived".into()), false))); }
                }
                v
            }
        };
        v.truncate(if self.pop == Some(Pop::Sessions) { 400 } else { 140 });
        v
    }
    pub fn pop_step(&mut self, by: isize, cx: &mut Context<Self>) { let n = self.entries(cx).len(); if n > 0 { self.at = (self.at as isize + by).rem_euclid(n as isize) as usize; self.pop_scroll.scroll_to_item(self.at); } cx.notify(); }
    pub fn pop_pick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.pop == Some(Pop::Name) { return self.named(window, cx); }
        match self.entries(cx).get(self.at).cloned() { Some(e) => self.act(e.act, window, cx), None => { let t = self.input.read(cx).text(); if self.pop == Some(Pop::Slash) && t.len() > 1 { self.send(cx) } } }
    }
    fn as_text(&self) -> String {
        self.msgs.iter().filter_map(|m| match m { Msg::User(t, ..) => Some(format!("You: {t}")), Msg::Text(_, t) => Some(format!("Claude: {t}")), Msg::Tool { name, input, .. } => { let (a, b) = gist(name, input, &self.cwd); Some(format!("[{a} {b}]")) } _ => None }).collect::<Vec<_>>().join("\n\n")
    }
    pub fn act(&mut self, d: Do, window: &mut Window, cx: &mut Context<Self>) {
        // What was typed to find this isn't part of a message.
        let slash = self.pop.take() == Some(Pop::Slash) && !self.menu;
        if slash && !matches!(d, Do::Command(_)) { self.input.update(cx, |e, cx| e.set_text("", cx)); }
        match d {
            Do::Mode(m) => self.set_mode(m, cx),
            Do::Model(m) => self.set_model(m, cx),
            Do::Effort(l) => self.set_effort(l, cx),
            Do::Command(c) => self.put_text(format!("/{c} "), usize::MAX, cx),
            Do::File(f) => { let (t, at) = self.text_at(cx); let i = mention(&t, at).map_or(at, |m| m.0); let c: Vec<char> = t.chars().collect(); let word = format!("@{f} "); let to = i + word.chars().count(); self.put_text(c[..i].iter().collect::<String>() + &word + &c[at..].iter().collect::<String>(), to, cx); }
            Do::Session(id, title) => return self.resume(id, title, window, cx),
            Do::Back(i) => { self.turn_to(i, Back::Session, cx); }
            Do::More => { self.more = true; self.pop = Some(Pop::Models); return cx.notify(); }
            Do::Copy => { let t = self.as_text(); cx.emit(Out::Say(if t.is_empty() { "There is nothing to copy yet" } else { "Copied the session as text" }.into())); if !t.is_empty() { cx.write_to_clipboard(ClipboardItem::new_string(t)); } }
            Do::Away => { self.away = !self.away; self.pop = Some(Pop::Sessions); return cx.notify(); }
            Do::Rename => { if let Some(id) = self.session.clone() { let t = self.title.clone(); return self.ask_name(Naming::Talk(id), &t, window, cx); } cx.emit(Out::Say("Say something first, then the conversation can have a name".into())); }
            Do::Attach => self.pick_files(cx),
            Do::Mention => { let (t, at) = self.text_at(cx); let c: Vec<char> = t.chars().collect(); let gap = at > 0 && !c[at - 1].is_whitespace(); let word = if gap { " @" } else { "@" }; self.put_text(c[..at].iter().collect::<String>() + word + &c[at..].iter().collect::<String>(), at + word.len(), cx); self.typed_in(cx); }
            Do::Fresh => return self.fresh(window, cx),
            Do::Compact => { if self.msgs.is_empty() { cx.emit(Out::Say("There is nothing to compact yet".into())); } else { self.say("/compact".into(), cx); } }
            Do::Terminal(c) => return cx.emit(Out::Terminal(c)),
            Do::SignIn => return cx.emit(Out::SignIn),
            Do::Talk(chat) => { self.focus(window, cx); return self.start_talk(chat, cx); }
            Do::Show(p) => return self.open_pop(p, window, cx),
        }
        self.focus(window, cx);
    }
    fn put_text(&mut self, t: String, at: usize, cx: &mut Context<Self>) { let n = t.chars().count().min(at); self.input.update(cx, |e, cx| { e.set_text(&t, cx); e.sels = vec![crate::buffer::Sel::new(n, n)]; cx.notify(); }); }
    /// Adds a mention to what is being written.
    pub fn mention_file(&mut self, m: String, cx: &mut Context<Self>) { let t = self.input.read(cx).text(); let t = if t.is_empty() || t.ends_with(char::is_whitespace) { t } else { t + " " }; self.put_text(format!("{t}@{m} "), usize::MAX, cx); }

    // ---- files and pictures ----

    fn pick_files(&mut self, cx: &mut Context<Self>) {
        let ask = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: true, prompt: Some("Attach".into()) });
        cx.spawn(async move |this, cx| if let Ok(Ok(Some(v))) = ask.await { let _ = this.update(cx, |c, cx| c.attach(v, cx)); }).detach();
    }
    /// Pictures go along with the message; other files are mentioned, and Claude reads them itself.
    pub fn attach(&mut self, v: Vec<PathBuf>, cx: &mut Context<Self>) {
        for p in v {
            let f = match p.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase().as_str() { "png" => Some(ImageFormat::Png), "jpg" | "jpeg" => Some(ImageFormat::Jpeg), "gif" => Some(ImageFormat::Gif), "webp" => Some(ImageFormat::Webp), "tif" | "tiff" => Some(ImageFormat::Tiff), _ => None };
            match f { Some(f) => match std::fs::read(&p) { Ok(b) => self.add_image(Image::from_bytes(f, b), cx), Err(e) => cx.emit(Out::Say(e.to_string())) }, None => { let m = p.strip_prefix(&self.cwd).unwrap_or(&p).display().to_string(); self.mention_file(m, cx) } }
        }
        cx.notify();
    }
    fn add_image(&mut self, mut i: Image, cx: &mut Context<Self>) {
        // Many Mac apps copy pictures as TIFF, which Claude doesn't take.
        if i.format == ImageFormat::Tiff { match tiff_to_png(&i.bytes) { Ok(b) => i = Image::from_bytes(ImageFormat::Png, b), Err(_) => return cx.emit(Out::Say("That TIFF picture couldn't be read. Save it as PNG and try again".into())) } }
        if !matches!(i.format, ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::Gif | ImageFormat::Webp) { return cx.emit(Out::Say("Claude can look at PNG, JPEG, GIF, WebP and TIFF pictures".into())); }
        if i.bytes.len() > 5 << 20 { return cx.emit(Out::Say("That picture is over 5 MB, more than Claude takes".into())); }
        self.images.push(Arc::new(i));
        cx.notify();
    }
    /// Takes a picture or files from the clipboard. False if it holds neither, so that text is pasted as usual.
    pub fn paste(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(c) = cx.read_from_clipboard() else { return false };
        let mut took = false;
        for e in c.into_entries() { match e { ClipboardEntry::Image(i) => { self.add_image(i, cx); took = true; } ClipboardEntry::ExternalPaths(p) => { self.attach(p.paths().to_vec(), cx); took = true; } _ => {} } }
        took
    }
}
impl Touched {
    /// Takes Claude's patches back out of the file as it is now, the newest first.
    fn work_back(&mut self) {
        if self.was != Was::Unknown || self.later.is_empty() { return; }
        let Ok(now) = std::fs::read_to_string(&self.path) else { return };
        if let Some(t) = self.later.iter().rev().try_fold(now, |t, p| hunks::unpatch(&t, p)) { self.was = Was::Text(t); self.later.clear(); }
    }
}
impl Drop for Claude { fn drop(&mut self) { self.proc = None; } }

/// The same in as few letters as there are: "3m", "1h", "1d".
pub fn ago_short(t: SystemTime) -> String { let s = t.elapsed().map_or(0, |d| d.as_secs()); match s { 0..60 => "now".into(), 60..3600 => format!("{}m", s / 60), 3600..86400 => format!("{}h", s / 3600), _ => format!("{}d", s / 86400) } }
/// "claude-haiku-5-5-20260101" as people say it.
/// Never 100 while something is left, and never 0 once something is used.
pub fn percent(n: u64, of: u64) -> u64 { if of == 0 || n == 0 { return 0; } if n >= of { return 100; } (n * 100 / of).clamp(1, 99) }
pub fn effort_name(l: &str) -> String { match l { "xhigh" => "Extra high".into(), l => { let mut c = l.chars(); c.next().map_or(String::new(), |f| f.to_uppercase().collect::<String>() + c.as_str()) } } }
fn plain_model(m: &str) -> String {
    let m = m.trim_start_matches("claude-").split('[').next().unwrap_or("");
    let (name, n) = m.split_once('-').unwrap_or((m, ""));
    let mut c = name.chars();
    let name = c.next().map_or(String::new(), |f| f.to_uppercase().collect::<String>() + c.as_str());
    let n: Vec<&str> = n.split('-').filter(|p| !p.is_empty() && p.len() < 4).collect();
    format!("{name} {}", n.join(".")).trim().into()
}

/// What Claude is told when only some of an edit was accepted.
fn left_out(a: &Ask) -> Option<String> {
    let v: Vec<String> = a.parts.iter().zip(&a.keep).filter(|(_, k)| !**k).map(|(p, _)| p.iter().map(|(k, t)| format!("{k}{t}")).collect::<Vec<_>>().join("\n")).collect();
    (!v.is_empty()).then(|| format!("The user accepted only part of this edit. {} of its {} changes were left out, so the file does NOT contain them and those lines are as they were. Don't make them again unless asked. Left out:\n{}", v.len(), a.parts.len(), v.join("\n…\n")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;
    #[test]
    fn model_names_read_well() { assert_eq!((&*plain_model("claude-haiku-5-5"), &*plain_model("claude-sonnet-5-20260101"), &*plain_model("")), ("Haiku 5.5", "Sonnet 5", "")); }
    #[test]
    fn the_newest_program_is_used() {
        let d = std::env::temp_dir().join(format!("kalpa-claude-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let arch = if cfg!(target_arch = "aarch64") { ("arm64", "x64") } else { ("x64", "arm64") };
        let make = |n: String, whole: bool| { let p = d.join(n).join("resources/native-binary/claude"); std::fs::create_dir_all(p.parent().unwrap()).unwrap(); if whole { std::fs::write(&p, "").unwrap(); } p };
        let own = |v| Some((v, PathBuf::from("/own")));
        make(format!("anthropic.claude-code-2.1.40-darwin-{}", arch.0), true);
        let want = make(format!("anthropic.claude-code-2.1.358-darwin-{}", arch.0), true);
        make(format!("anthropic.claude-code-2.1.400-darwin-{}", arch.1), true);
        make(format!("anthropic.claude-code-2.1.500-darwin-{}", arch.0), false);
        make("someone.claude-code-9.9.9".into(), true);
        let at = [d.clone(), d.join("missing")];
        assert_eq!(newest(own([2, 1, 309]), &at), Some(want.clone()));
        assert_eq!(newest(None, &at), Some(want));
        assert_eq!(newest(own([2, 1, 358]), &at), Some("/own".into()));
        assert_eq!(newest(own([3, 0, 0]), &at), Some("/own".into()));
        assert_eq!((newest(None, &[]), version("2.1.309 (Claude Code)"), version("claude")), (None, Some([2, 1, 309]), None));
        std::fs::remove_dir_all(&d).unwrap();
    }
    #[test]
    fn edits_have_line_numbers() {
        let i = json!({"_patch": [{"oldStart": 11, "newStart": 11, "lines": [" a", "-b", "+c", "+d", " e"]}, {"oldStart": 30, "newStart": 31, "lines": ["-x", "\\ No newline at end of file"]}]});
        let v: Vec<(char, Option<u64>)> = numbered("Edit", &i).into_iter().map(|l| (l.0, l.1)).collect();
        assert_eq!(v, [(' ', Some(11)), ('-', Some(12)), ('+', Some(12)), ('+', Some(13)), (' ', Some(14)), ('…', None), ('-', Some(30))]);
        assert_eq!(numbered("Edit", &json!({"old_string": "a", "new_string": "b"})), [('-', None, "a".into()), ('+', None, "b".into())]);
    }
    #[test]
    fn tiff_becomes_png() {
        let mut i = image::RgbaImage::from_pixel(3, 2, image::Rgba([10, 200, 30, 255]));
        i.put_pixel(2, 1, image::Rgba([0, 0, 0, 0]));
        let mut t = std::io::Cursor::new(vec![]);
        i.write_to(&mut t, image::ImageFormat::Tiff).unwrap();
        let png = tiff_to_png(t.get_ref()).unwrap();
        assert_eq!(image::load_from_memory_with_format(&png, image::ImageFormat::Png).unwrap().into_rgba8(), i);
        assert!(tiff_to_png(b"II*\0 not a picture").is_err());
    }
    #[test]
    fn finds_what_was_typed() {
        assert_eq!(typed(&json!({"message":{"content":[{"type":"text","text":"<ide_context>x</ide_context>"},{"type":"text","text":" fix it "}]}})).unwrap(), "fix it");
        assert!(typed(&json!({"message":{"content":"<command-name>x"}})).is_none());
        assert!(typed(&json!({"isMeta":true,"message":{"content":"x"}})).is_none());
    }
    #[test]
    fn diffs() { assert_eq!(edit_lines("Edit", &json!({"old_string":"a\nb","new_string":"a\nc"})), vec![(' ', "a".into()), ('-', "b".into()), ('+', "c".into())]); }
    #[test]
    fn finds_mentions() {
        assert_eq!(mention("see @src/ma", 11), Some((4, "src/ma".into())));
        assert_eq!(mention("see @src/ma now", 15), None);
        assert_eq!(mention("me@home", 7), None);
    }
    fn ask(tool: &str, suggest: Value, keep: Vec<bool>) -> Ask { Ask { req: "r".into(), tool: tool.into(), input: json!({}), suggest, answer: None, picks: HashMap::new(), pairs: vec![], parts: vec![], keep, of: String::new() } }
    #[test]
    fn answers_say_what_they_do() {
        let t = |a: &Ask| Claude::replies(a).into_iter().map(|r| r.1).collect::<Vec<_>>();
        assert_eq!(t(&ask("Edit", json!([{"type":"setMode","mode":"acceptEdits"}]), vec![true, true])), ["Yes", "Yes, allow all edits this session", "No"]);
        assert_eq!(t(&ask("Edit", json!([{"type":"setMode","mode":"acceptEdits"}]), vec![true, false])), ["Yes, make 1 of the 2 changes", "No"]);
        assert_eq!(t(&ask("Bash", json!([{"type":"addRules","rules":[{"toolName":"Bash","ruleContent":"git *"}]}]), vec![]))[1], "Yes, allow git * from now on");
        assert_eq!(Claude::replies(&ask("ExitPlanMode", json!([]), vec![]))[0].0, Reply::AutoEdits);
    }
}
