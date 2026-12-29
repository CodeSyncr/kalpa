//! Claude Code, built in: a native panel that drives the `claude` program over its JSON stream.
//! The program starts with the first message and stops when left alone, so it costs no memory at rest.
use crate::{comet::{Comet, Mood}, config, editor::{Editor, Event as EdEvent, Mode}, icons::icon, markdown::{self, Block}, theme::{Ui, ui}, workspace::tip};
use futures::{StreamExt, channel::mpsc};
use gpui::{prelude::*, *};
use serde_json::{Value, json};
use std::{collections::HashMap, io::{BufRead, BufReader, Write}, path::{Path, PathBuf}, process::{Child, Stdio}, time::{Duration, Instant, SystemTime}};

/// How long the program may sit idle before it is let go. The conversation carries on from disk.
const LINGER: Duration = Duration::from_secs(300);
pub const MODES: [(&str, &str, &str); 3] = [("default", "Ask before edits", "shield"), ("acceptEdits", "Edit automatically", "edit"), ("plan", "Plan first", "checklist")];

pub enum Msg {
    User(String),
    Text(Vec<Block>, String),
    Thought(String),
    Tool { id: String, name: String, input: Value, result: Option<String>, error: bool, open: bool },
    Ask { req: String, tool: String, input: Value, suggest: Value, answer: Option<&'static str>, picks: HashMap<String, Vec<String>> },
    Note(String, bool),
}
struct Proc { child: Child, tx: std::sync::mpsc::Sender<Value> }
impl Drop for Proc { fn drop(&mut self) { let _ = self.child.kill(); let _ = self.child.wait(); } }

#[derive(Clone, Default)]
pub struct Context_ { pub file: Option<PathBuf>, pub lines: Option<(usize, usize)>, pub text: String }
pub enum Out { Open(PathBuf, usize), Busy(bool), Install, SignIn }
impl EventEmitter<Out> for Claude {}
struct Past { id: String, title: String, when: SystemTime }

pub struct Claude {
    pub cwd: PathBuf, extra: Vec<PathBuf>, proc: Option<Proc>, runs: u64, asked: u64, session: Option<String>, pub msgs: Vec<Msg>, live: Option<usize>, pub busy: bool, since: Instant, mode: usize, model: String,
    pub input: Entity<Editor>, list: ListState, comet: Entity<Comet>, tiny: Entity<Comet>, pub context: Context_, share: bool, history: Option<Vec<Past>>, sent: Vec<String>, recall: usize, title: String,
    installed: Option<bool>, _idle: Option<Task<()>>, _subs: Vec<Subscription>,
}

/// The one-line gist of a tool call: an icon, a verb and what it is about.
fn gist(name: &str, i: &Value, cwd: &Path) -> (&'static str, String, String) {
    let s = |k: &str| i[k].as_str().unwrap_or("").to_string();
    let file = |k: &str| { let p = s(k); Path::new(&p).strip_prefix(cwd).map(|p| p.display().to_string()).unwrap_or(p) };
    match name {
        "Read" => ("file", "Read".into(), file("file_path")),
        "Edit" | "MultiEdit" => ("edit", "Edit".into(), file("file_path")),
        "Write" => ("new-file", "Write".into(), file("file_path")),
        "NotebookEdit" => ("notebook", "Edit".into(), file("notebook_path")),
        "Bash" => ("terminal", "Run".into(), if s("description").is_empty() { s("command") } else { s("description") }),
        "Grep" | "Glob" => ("search", "Search".into(), s("pattern")),
        "Task" | "Agent" => ("hubot", "Agent".into(), s("description")),
        "TodoWrite" => ("checklist", "Plan".into(), i["todos"].as_array().and_then(|t| t.iter().find(|t| t["status"] == "in_progress")).and_then(|t| t["activeForm"].as_str()).unwrap_or("updated").into()),
        "WebFetch" => ("globe", "Fetch".into(), s("url")),
        "WebSearch" => ("globe", "Search the web".into(), s("query")),
        "ExitPlanMode" => ("checklist", "Plan".into(), "ready".into()),
        n => ("tools", n.strip_prefix("mcp__").unwrap_or(n).replace("__", " · "), i.as_object().and_then(|o| o.values().find_map(Value::as_str)).unwrap_or("").chars().take(120).collect()),
    }
}
/// What an edit does, as removed and added lines.
fn edit_lines(name: &str, i: &Value) -> Vec<(char, String)> {
    let mut v = vec![];
    let mut pair = |a: &str, b: &str| for c in similar::TextDiff::from_lines(a, b).iter_all_changes() { v.push((match c.tag() { similar::ChangeTag::Delete => '-', similar::ChangeTag::Insert => '+', _ => ' ' }, c.value().trim_end_matches('\n').to_string())); };
    match name {
        "Edit" => pair(i["old_string"].as_str().unwrap_or(""), i["new_string"].as_str().unwrap_or("")),
        "MultiEdit" => for e in i["edits"].as_array().into_iter().flatten() { pair(e["old_string"].as_str().unwrap_or(""), e["new_string"].as_str().unwrap_or("")); },
        "Write" => pair("", i["content"].as_str().unwrap_or("")),
        _ => {}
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

impl Claude {
    pub fn new(cwd: PathBuf, extra: Vec<PathBuf>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| Editor::field(Mode::Auto, "Ask Claude to build, fix or explain", window, cx));
        let comet = cx.new(|cx| Comet::new(92., cx));
        let tiny = cx.new(|cx| Comet::new(20., cx));
        let subs = vec![cx.subscribe(&input, |c: &mut Self, _, e, cx| match e {
            EdEvent::Submit => c.send(cx),
            EdEvent::Changed => { c.comet.update(cx, |k, cx| k.feel(Mood::Typing, cx)); cx.notify(); }
            EdEvent::Cancel => c.stop(cx),
            EdEvent::Up => c.old(1, cx), EdEvent::Down => c.old(-1, cx),
            _ => {}
        })];
        let look = cx.background_spawn(async { config::which("claude").is_some() });
        cx.spawn(async move |this, cx| { let ok = look.await; let _ = this.update(cx, |c, cx| { c.installed = Some(ok); cx.notify(); }); }).detach();
        let list = ListState::new(0, ListAlignment::Bottom, px(400.));
        list.set_follow_mode(FollowMode::Tail);
        Claude { cwd, extra, proc: None, runs: 0, asked: 0, session: None, msgs: vec![], live: None, busy: false, since: Instant::now(), mode: 0, model: String::new(), input, list, comet, tiny, context: Default::default(), share: true,
            history: None, sent: vec![], recall: 0, title: String::new(), installed: None, _idle: None, _subs: subs }
    }
    fn old(&mut self, by: isize, cx: &mut Context<Self>) {
        let n = self.recall as isize + by;
        if n < 0 || n > self.sent.len() as isize || (self.recall == 0 && !self.input.read(cx).text().is_empty()) { return; }
        self.recall = n as usize;
        let t = if n == 0 { String::new() } else { self.sent[self.sent.len() - n as usize].clone() };
        self.input.update(cx, |i, cx| i.set_text(&t, cx));
    }
    fn push(&mut self, m: Msg) { let n = self.msgs.len(); self.msgs.push(m); self.list.splice(n..n, 1); }
    fn touch(&self, i: usize) { self.list.remeasure_items(i..i + 1); }

    fn start(&mut self, cx: &mut Context<Self>) -> anyhow::Result<()> {
        let bin = config::which("claude").ok_or_else(|| anyhow::anyhow!("Claude Code isn't installed"))?;
        let mut c = config::command(bin);
        c.args(["-p", "--verbose", "--input-format", "stream-json", "--output-format", "stream-json", "--include-partial-messages", "--permission-prompt-tool", "stdio", "--permission-mode", MODES[self.mode].0]);
        if let Some(s) = &self.session { c.args(["--resume", s]); }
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
        self.runs += 1;
        let run = self.runs;
        cx.spawn(async move |this, cx| {
            while let Some(v) = orx.next().await {
                let mut batch = vec![v];
                cx.background_executor().timer(Duration::from_millis(24)).await;
                while let Ok(v) = orx.try_recv() { batch.push(v); }
                let ok = this.update(cx, |c, cx| { if c.runs == run { for v in batch { c.hear(v, cx); } cx.notify(); } });
                if ok.is_err() { return; }
            }
        }).detach();
        let _ = tx.send(json!({"type":"control_request","request_id":"init","request":{"subtype":"initialize"}}));
        self.proc = Some(Proc { child, tx });
        Ok(())
    }
    fn tell(&self, v: Value) { if let Some(p) = &self.proc { let _ = p.tx.send(v); } }
    fn control(&mut self, req: Value) { self.asked += 1; let id = format!("k{}", self.asked); self.tell(json!({"type":"control_request","request_id":id,"request":req})); }

    fn send(&mut self, cx: &mut Context<Self>) {
        let text = self.input.read(cx).text().trim().to_string();
        if text.is_empty() { return; }
        self.history = None;
        if self.proc.is_none() && let Err(e) = self.start(cx) { self.push(Msg::Note(e.to_string(), true)); cx.notify(); return; }
        self._idle = None;
        let mut content = vec![];
        if self.share && let Some(f) = &self.context.file && !text.starts_with('/') {
            let mut s = format!("<ide_context>The user has {} open in Kalpa Code.", f.display());
            if let Some((a, z)) = self.context.lines { s += &format!(" They selected lines {a} to {z}:\n{}", self.context.text.chars().take(8000).collect::<String>()); }
            content.push(json!({"type":"text","text": s + "</ide_context>"}));
        }
        content.push(json!({"type":"text","text":text}));
        self.tell(json!({"type":"user","message":{"role":"user","content":content},"parent_tool_use_id":null,"session_id":self.session.clone().unwrap_or_default()}));
        if self.title.is_empty() { self.title = text.lines().next().unwrap_or("").chars().take(60).collect(); }
        self.sent.push(text.clone());
        self.recall = 0;
        self.push(Msg::User(text));
        self.list.set_follow_mode(FollowMode::Tail);
        self.list.scroll_to_end();
        self.input.update(cx, |i, cx| i.set_text("", cx));
        self.set_busy(true, cx);
    }
    fn set_busy(&mut self, on: bool, cx: &mut Context<Self>) {
        if on != self.busy { self.since = Instant::now(); }
        self.busy = on;
        for k in [&self.comet, &self.tiny] { k.update(cx, |k, cx| k.feel(if on { Mood::Thinking } else { Mood::Happy }, cx)); }
        cx.emit(Out::Busy(on));
        if !on {
            self._idle = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(LINGER).await;
                let _ = this.update(cx, |c, _| if !c.busy && c.session.is_some() { c.runs += 1; c.proc = None; });
            }));
        }
        cx.notify();
    }
    pub fn stop(&mut self, cx: &mut Context<Self>) {
        if !self.busy { return; }
        for m in &mut self.msgs { if let Msg::Ask { answer, .. } = m { answer.get_or_insert("Stopped"); } }
        self.control(json!({"subtype":"interrupt"}));
        cx.notify();
    }
    pub fn fresh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.runs += 1;
        self.proc = None;
        (self.session, self.live, self.history) = (None, None, None);
        self.title.clear();
        self.msgs.clear();
        self.list.reset(0);
        if self.busy { self.set_busy(false, cx); }
        self.comet.update(cx, |k, cx| k.feel(Mood::Rest, cx));
        self.focus(window, cx);
    }
    pub fn focus(&self, window: &mut Window, cx: &mut Context<Self>) { window.focus(&self.input.read(cx).focus.clone(), cx); cx.notify(); }
    pub fn cycle_mode(&mut self, cx: &mut Context<Self>) { self.mode = (self.mode + 1) % MODES.len(); self.control(json!({"subtype":"set_permission_mode","mode":MODES[self.mode].0})); cx.notify(); }

    fn hear(&mut self, v: Value, cx: &mut Context<Self>) {
        // What an agent of Claude's does shows only as that agent's one line.
        let nested = v["parent_tool_use_id"].is_string();
        match v["type"].as_str().unwrap_or("") {
            "system" if v["subtype"] == "init" => {
                self.session = v["session_id"].as_str().map(String::from);
                self.model = v["model"].as_str().unwrap_or("").into();
            }
            "stream_event" if !nested => {
                let e = &v["event"];
                match e["type"].as_str().unwrap_or("") {
                    "content_block_start" => match e["content_block"]["type"].as_str() {
                        Some("text") => { self.push(Msg::Text(vec![], String::new())); self.live = Some(self.msgs.len() - 1); }
                        Some("thinking") => { self.push(Msg::Thought(String::new())); self.live = Some(self.msgs.len() - 1); }
                        _ => self.live = None,
                    },
                    "content_block_delta" => if let Some(i) = self.live {
                        match self.msgs.get_mut(i) {
                            Some(Msg::Text(b, s)) => if let Some(t) = e["delta"]["text"].as_str() { s.push_str(t); *b = markdown::parse(s); },
                            Some(Msg::Thought(s)) => if let Some(t) = e["delta"]["thinking"].as_str() { s.push_str(t); },
                            _ => {}
                        }
                        self.touch(i);
                    },
                    _ => {}
                }
            }
            "assistant" if !nested => for c in v["message"]["content"].as_array().into_iter().flatten() { self.block(c); },
            "user" if !nested => for c in v["message"]["content"].as_array().into_iter().flatten() { self.result(c); },
            "control_request" if v["request"]["subtype"] == "can_use_tool" => {
                let r = &v["request"];
                self.push(Msg::Ask { req: v["request_id"].as_str().unwrap_or("").into(), tool: r["tool_name"].as_str().unwrap_or("").into(), input: r["input"].clone(), suggest: r["permission_suggestions"].clone(), answer: None, picks: HashMap::new() });
                cx.emit(Out::Busy(true));
            }
            "control_cancel_request" => { let id = v["request_id"].as_str().unwrap_or(""); for m in &mut self.msgs { if let Msg::Ask { req, answer, .. } = m && req == id { answer.get_or_insert("No longer needed"); } } }
            "result" => {
                self.live = None;
                if let Some(s) = v["session_id"].as_str() { self.session = Some(s.into()); }
                if v["is_error"] == true || v["subtype"] != "success" {
                    let t = v["result"].as_str().filter(|s| !s.is_empty()).unwrap_or(match v["subtype"].as_str() { Some("error_during_execution") => "Stopped", Some("error_max_turns") => "Reached the limit of steps", _ => "Claude ran into a problem" }).to_string();
                    // The same words may already be on screen as Claude's reply.
                    if !matches!(self.msgs.last(), Some(Msg::Text(_, s)) if *s == t) { self.push(Msg::Note(t.clone(), t != "Stopped")); }
                    if t.contains("/login") || t.contains("API key") { cx.emit(Out::SignIn); }
                }
                self.set_busy(false, cx);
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
                let b = markdown::parse(&t);
                // The finished text takes the place of the one that streamed in.
                if let Some(i) = self.live.take() && let Some(Msg::Text(bs, s)) = self.msgs.get_mut(i) { (*bs, *s) = (b, t); return self.touch(i); }
                self.push(Msg::Text(b, t));
            }
            "thinking" => { let t = c["thinking"].as_str().unwrap_or("").to_string(); if let Some(i) = self.live.take() && let Some(Msg::Thought(s)) = self.msgs.get_mut(i) { if !t.is_empty() { *s = t; } return self.touch(i); } if !t.is_empty() { self.push(Msg::Thought(t)); } }
            "tool_use" => { self.live = None; self.push(Msg::Tool { id: c["id"].as_str().unwrap_or("").into(), name: c["name"].as_str().unwrap_or("").into(), input: c["input"].clone(), result: None, error: false, open: false }); }
            _ => {}
        }
    }
    fn result(&mut self, c: &Value) {
        if c["type"] != "tool_result" { return; }
        let of = c["tool_use_id"].as_str().unwrap_or("");
        let i = self.msgs.iter().rposition(|m| matches!(m, Msg::Tool { id, .. } if id == of));
        if let Some(i) = i { if let Msg::Tool { result, error, .. } = &mut self.msgs[i] { let t = plain(&c["content"]); *result = Some(t.chars().take(20_000).collect()); *error = c["is_error"] == true; } self.touch(i); }
    }
    fn answer(&mut self, i: usize, yes: bool, always: bool, cx: &mut Context<Self>) {
        let Some(Msg::Ask { req, tool, input, suggest, answer, picks }) = self.msgs.get_mut(i) else { return };
        if answer.is_some() { return; }
        *answer = Some(match (yes, always) { (true, true) => "Always allowed", (true, _) if tool == "AskUserQuestion" => "Answered", (true, _) => "Allowed", _ => "Declined" });
        let response = if yes {
            let mut updated = input.clone();
            if tool == "AskUserQuestion" { updated["answers"] = json!(picks.iter().map(|(k, v)| (k.clone(), v.join(", "))).collect::<HashMap<_, _>>()); }
            let mut r = json!({"behavior":"allow","updatedInput":updated});
            if always { r["updatedPermissions"] = suggest.clone(); }
            r
        } else { json!({"behavior":"deny","message":"The user declined this. Ask what they would like instead.","interrupt":false}) };
        let m = json!({"type":"control_response","response":{"subtype":"success","request_id":req,"response":response}});
        self.tell(m);
        self.touch(i);
        cx.notify();
    }

    fn open_history(&mut self, cx: &mut Context<Self>) {
        if self.history.take().is_some() { return cx.notify(); }
        let dir = projects(&self.cwd);
        let job = cx.background_spawn(async move {
            let mut files: Vec<_> = std::fs::read_dir(dir).into_iter().flatten().flatten().filter(|f| f.path().extension().is_some_and(|e| e == "jsonl")).filter_map(|f| Some((f.metadata().ok()?.modified().ok()?, f.path()))).collect();
            files.sort_by(|a, b| b.0.cmp(&a.0));
            files.into_iter().take(40).filter_map(|(when, p)| {
                let title = BufReader::new(std::fs::File::open(&p).ok()?).lines().map_while(Result::ok).take(60).filter_map(|l| serde_json::from_str::<Value>(&l).ok()).filter(|v| v["type"] == "user").find_map(|v| typed(&v))?;
                Some(Past { id: p.file_stem()?.to_string_lossy().into(), title: title.lines().next().unwrap_or("").chars().take(90).collect(), when })
            }).collect::<Vec<_>>()
        });
        cx.spawn(async move |this, cx| { let v = job.await; let _ = this.update(cx, |c, cx| { c.history = Some(v); cx.notify(); }); }).detach();
    }
    fn resume(&mut self, id: String, title: String, window: &mut Window, cx: &mut Context<Self>) {
        self.fresh(window, cx);
        let file = projects(&self.cwd).join(format!("{id}.jsonl"));
        if let Ok(f) = std::fs::File::open(file) {
            for v in BufReader::new(f).lines().map_while(Result::ok).filter_map(|l| serde_json::from_str::<Value>(&l).ok()) {
                if v["isSidechain"] == true { continue; }
                match v["type"].as_str() {
                    Some("assistant") => for c in v["message"]["content"].as_array().into_iter().flatten() { self.block(c); },
                    Some("user") => { if let Some(t) = typed(&v) { self.push(Msg::User(t)); } for c in v["message"]["content"].as_array().into_iter().flatten() { self.result(c); } }
                    _ => {}
                }
            }
        }
        (self.session, self.title) = (Some(id), title);
        self.list.scroll_to_end();
        cx.notify();
    }

    fn row(&mut self, i: usize, _: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let u = ui(cx);
        let Some(m) = self.msgs.get(i) else { return div().into_any_element() };
        let pad = div().w_full().px(px(14.)).py(px(5.)).on_mouse_down(MouseButton::Right, cx.listener(move |c, e: &MouseDownEvent, window, cx| {
            let text = match c.msgs.get(i) { Some(Msg::User(t) | Msg::Text(_, t) | Msg::Thought(t) | Msg::Note(t, _)) => t.clone(), Some(Msg::Tool { result: Some(r), .. }) => r.clone(), _ => return };
            cx.stop_propagation();
            crate::menu::show(e.position, crate::menu::Items::default().copy("Copy Message", text), window, cx);
        }));
        let body = match m {
            Msg::User(t) => pad.pt(px(12.)).child(div().px(px(11.)).py(px(8.)).rounded(px(10.)).bg(u.active).text_color(u.active_fg).text_size(px(13.)).line_height(px(20.)).child(SharedString::from(t.clone()))),
            Msg::Text(b, _) => pad.child(markdown::view(i, b, cx).text_color(u.text)),
            Msg::Thought(t) => { let last: String = t.trim().lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("Thinking").trim_matches('*').chars().take(140).collect(); pad.child(div().text_size(px(12.)).text_color(u.dim).italic().truncate().child(SharedString::from(last))) }
            Msg::Note(t, bad) => pad.child(div().flex().gap(px(7.)).items_start().text_size(px(12.5)).line_height(px(18.)).text_color(if *bad { u.error } else { u.dim }).child(div().pt(px(2.)).child(icon(if *bad { "error" } else { "circle-slash" }, 14., if *bad { u.error } else { u.dim }))).child(div().flex_1().min_w_0().child(SharedString::from(t.clone())))),
            Msg::Tool { name, input, result, error, open, .. } => {
                let (ic, verb, what) = gist(name, input, &self.cwd);
                let path = input["file_path"].as_str().map(PathBuf::from);
                let diff = edit_lines(name, input);
                let (add, del) = (diff.iter().filter(|d| d.0 == '+').count(), diff.iter().filter(|d| d.0 == '-').count());
                let state = if result.is_none() { if self.busy { icon("loading", 13., u.accent).into_any_element() } else { icon("circle-slash", 13., u.dim).into_any_element() } } else if *error { icon("error", 13., u.error).into_any_element() } else { icon("check", 13., u.added).into_any_element() };
                pad.child(div().rounded(px(8.)).border_1().border_color(u.border).overflow_hidden()
                    .child(div().id(("tool", i)).flex().items_center().gap(px(7.)).px(px(9.)).h(px(29.)).text_size(px(12.5)).hover(|s| s.bg(u.hover)).on_click(cx.listener(move |c, _, _, cx| { if let Some(Msg::Tool { open, .. }) = c.msgs.get_mut(i) { *open = !*open; } c.touch(i); cx.notify(); }))
                        .child(icon(ic, 14., u.dim)).child(div().flex_none().font_weight(FontWeight::MEDIUM).child(SharedString::from(verb)))
                        .child(div().id(("what", i)).flex_1().min_w_0().truncate().text_color(u.dim).child(SharedString::from(what.replace('\n', " "))).when_some(path, |d, p| d.hover(|s| s.text_color(u.link)).on_click(cx.listener(move |_, _, _, cx| { cx.stop_propagation(); cx.emit(Out::Open(p.clone(), 0)); }))))
                        .when(add > 0, |d| d.child(div().text_color(u.added).child(format!("+{add}")))).when(del > 0, |d| d.child(div().text_color(u.deleted).child(format!("−{del}"))))
                        .child(state))
                    .when(!diff.is_empty() && name != "Write" || *open && !diff.is_empty(), |d| d.child(diff_view(&diff, if *open { 400 } else { 14 }, &u)))
                    .when(*open && diff.is_empty(), |d| d.child(div().id(("out", i)).max_h(px(260.)).overflow_y_scroll().border_t_1().border_color(u.border).px(px(10.)).py(px(6.)).font_family("Geist Mono").text_size(px(11.5)).line_height(px(17.)).text_color(u.dim)
                        .when(name == "Bash", |d| d.child(div().text_color(u.fg).child(SharedString::from(format!("$ {}", input["command"].as_str().unwrap_or(""))))))
                        .child(SharedString::from(result.as_deref().unwrap_or("").chars().take(6000).collect::<String>())))))
            }
            Msg::Ask { tool, input, suggest, answer, picks, .. } => {
                let (ic, verb, what) = gist(tool, input, &self.cwd);
                let done = *answer;
                let btn = |id: &'static str, label: &'static str, main: bool| div().id((id, i)).px(px(12.)).h(px(26.)).flex().items_center().rounded(px(6.)).text_size(px(12.5)).font_weight(FontWeight::MEDIUM).cursor_pointer().child(label)
                    .map(|d| if main { d.bg(u.button).text_color(u.button_fg).hover(|s| s.bg(u.button_hover)) } else { d.border_1().border_color(u.input_border).hover(|s| s.bg(u.hover)) });
                let card = div().rounded(px(10.)).border_1().border_color(if done.is_some() { u.border } else { u.accent.opacity(0.65) }).bg(u.widget).p(px(12.)).flex().flex_col().gap(px(9.)).text_size(px(13.));
                if tool == "AskUserQuestion" {
                    let qs = input["questions"].as_array().cloned().unwrap_or_default();
                    let ready = qs.iter().all(|q| picks.get(q["question"].as_str().unwrap_or("")).is_some_and(|p| !p.is_empty()));
                    pad.child(card.children(qs.iter().enumerate().map(|(qi, q)| {
                        let title = q["question"].as_str().unwrap_or("").to_string();
                        let many = q["multiSelect"] == true;
                        div().flex().flex_col().gap(px(5.)).child(div().font_weight(FontWeight::MEDIUM).child(SharedString::from(title.clone()))).children(q["options"].as_array().into_iter().flatten().enumerate().map(|(oi, o)| {
                            let label = o["label"].as_str().unwrap_or("").to_string();
                            let on = picks.get(&title).is_some_and(|p| p.contains(&label));
                            let (t, l) = (title.clone(), label.clone());
                            div().id(("opt", i * 10_000 + qi * 100 + oi)).px(px(10.)).py(px(6.)).rounded(px(7.)).border_1().border_color(if on { u.accent } else { u.input_border }).when(on, |d| d.bg(u.accent.opacity(0.12))).when(done.is_none(), |d| d.cursor_pointer().hover(|s| s.bg(u.hover)))
                                .child(SharedString::from(label)).children(o["description"].as_str().map(|d| div().text_size(px(11.5)).line_height(px(16.)).text_color(u.dim).child(SharedString::from(d.to_string()))))
                                .on_click(cx.listener(move |c, _, _, cx| { if let Some(Msg::Ask { picks, answer: None, .. }) = c.msgs.get_mut(i) { let p = picks.entry(t.clone()).or_default(); if let Some(x) = p.iter().position(|x| *x == l) { p.remove(x); } else { if !many { p.clear(); } p.push(l.clone()); } } cx.notify(); }))
                        }))
                    })).map(|d| match done { Some(a) => d.child(div().text_color(u.dim).child(a)), None => d.child(div().flex().gap(px(7.)).child(btn("send", "Send answer", true).when(!ready, |d| d.opacity(0.45)).on_click(cx.listener(move |c, _, _, cx| if ready { c.answer(i, true, false, cx) }))).child(btn("skip", "Skip", false).on_click(cx.listener(move |c, _, _, cx| c.answer(i, false, false, cx))))) }))
                } else {
                    let plan = (tool == "ExitPlanMode").then(|| markdown::parse(input["plan"].as_str().unwrap_or("")));
                    let diff = edit_lines(tool, input);
                    let can_always = suggest.as_array().is_some_and(|a| !a.is_empty()) && plan.is_none();
                    let command = input["command"].as_str().map(String::from);
                    pad.child(card.child(div().flex().items_center().gap(px(7.)).child(icon(ic, 15., u.accent)).child(div().flex_none().font_weight(FontWeight::MEDIUM).child(SharedString::from(if plan.is_some() { "Claude has a plan".into() } else { format!("{verb}?") }))).when(plan.is_none(), |d| d.child(div().flex_1().min_w_0().truncate().text_color(u.dim).child(SharedString::from(what)))))
                        .when_some(plan, |d, p| d.child(markdown::view(i, &p, cx)))
                        // The whole command: what is allowed must be what is seen.
                        .when_some(command, |d, c| d.child(div().id(("cmd", i)).max_h(px(220.)).overflow_y_scroll().px(px(9.)).py(px(6.)).rounded(px(6.)).bg(u.code_bg).font_family("Geist Mono").text_size(px(12.)).line_height(px(18.)).child(SharedString::from(c))))
                        .when(!diff.is_empty(), |d| d.child(div().rounded(px(6.)).overflow_hidden().border_1().border_color(u.border).child(diff_view(&diff, 400, &u))))
                        .map(|d| match done { Some(a) => d.child(div().text_color(u.dim).text_size(px(12.5)).child(a)), None => d.child(div().flex().flex_wrap().gap(px(7.))
                            .child(btn("yes", "Allow", true).on_click(cx.listener(move |c, _, _, cx| c.answer(i, true, false, cx))))
                            .when(can_always, |d| d.child(btn("always", "Always allow", false).on_click(cx.listener(move |c, _, _, cx| c.answer(i, true, true, cx)))))
                            .child(btn("no", "Decline", false).on_click(cx.listener(move |c, _, _, cx| c.answer(i, false, false, cx))))) }))
                }
            }
        };
        // New messages settle in rather than appear.
        if self.busy && i + 1 == self.msgs.len() && config::Settings::get(cx).motion() { return body.with_animation(("in", i), Animation::new(Duration::from_millis(200)).with_easing(ease_out_quint()), |d, t| d.opacity(0.2 + 0.8 * t)).into_any_element(); }
        body.into_any_element()
    }
}
fn diff_view(d: &[(char, String)], max: usize, u: &Ui) -> Div {
    let more = d.len().saturating_sub(max);
    div().border_t_1().border_color(u.border).py(px(4.)).font_family("Geist Mono").text_size(px(11.5)).line_height(px(17.)).overflow_hidden().children(d.iter().take(max).map(|(k, t)| {
        let (bg, fg) = match k { '+' => (u.added.opacity(0.13), u.fg), '-' => (u.deleted.opacity(0.14), u.fg), _ => (transparent_black(), u.dim) };
        div().flex().bg(bg).text_color(fg).whitespace_nowrap().child(div().w(px(20.)).flex_none().text_center().text_color(match k { '+' => u.added, '-' => u.deleted, _ => u.dim }).child(match k { '+' => "+", '-' => "−", _ => " " })).child(SharedString::from(t.replace('\t', "    ")))
    })).when(more > 0, |x| x.child(div().px(px(20.)).text_color(u.dim).child(format!("{more} more lines"))))
}
pub fn ago(t: SystemTime) -> String { let s = t.elapsed().map_or(0, |d| d.as_secs()); match s { 0..60 => "now".into(), 60..3600 => format!("{} min", s / 60), 3600..86400 => format!("{} h", s / 3600), _ => format!("{} d", s / 86400) } }

impl Render for Claude {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement { crate::drawn("claude");
        let u = ui(cx);
        let head = |id: &'static str, ic: &'static str, t: &'static str| div().id(id).p(px(5.)).rounded(px(5.)).hover(|s| s.bg(u.hover)).child(icon(ic, 15., u.dim)).tooltip(tip(t));
        let empty = self.msgs.is_empty();
        let middle = if let Some(h) = &self.history {
            div().id("past").flex_1().min_h_0().overflow_y_scroll().p(px(8.)).when(h.is_empty(), |d| d.child(div().p(px(12.)).text_color(u.dim).child("No conversations in this folder yet"))).children(h.iter().enumerate().map(|(i, p)| {
                let (id, title) = (p.id.clone(), p.title.clone());
                div().id(("option", i)).flex().gap(px(8.)).items_center().px(px(9.)).h(px(32.)).rounded(px(6.)).hover(|s| s.bg(u.hover)).child(icon("comment-discussion", 14., u.dim)).child(div().flex_1().min_w_0().truncate().child(SharedString::from(p.title.clone()))).child(div().flex_none().text_size(px(11.5)).text_color(u.dim).child(ago(p.when)))
                    .on_click(cx.listener(move |c, _, w, cx| c.resume(id.clone(), title.clone(), w, cx)))
            })).into_any_element()
        } else if empty {
            let missing = self.installed == Some(false);
            div().flex_1().min_h_0().flex().flex_col().items_center().justify_center().gap(px(10.)).px(px(28.)).child(self.comet.clone())
                .child(div().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).child(if missing { "Claude Code isn't installed" } else { "What shall we make?" }))
                .child(div().text_center().text_size(px(12.5)).line_height(px(18.)).text_color(u.dim).child(if missing { "Kalpa Code uses the claude program from Anthropic." } else { "Claude can read this workspace, edit it and run commands. You approve what it changes." }))
                .when(missing, |d| d.child(div().id("install").mt(px(6.)).px(px(14.)).h(px(28.)).flex().items_center().rounded(px(6.)).bg(u.button).text_color(u.button_fg).hover(|s| s.bg(u.button_hover)).child("Install in the terminal").on_click(cx.listener(|_, _, _, cx| cx.emit(Out::Install)))))
                .into_any_element()
        } else { div().flex_1().min_h_0().child(list(self.list.clone(), cx.processor(|c: &mut Self, i, w, cx| c.row(i, w, cx))).size_full()).into_any_element() };
        let mode = MODES[self.mode];
        let chip = self.context.file.as_ref().map(|f| { let n = f.file_name().unwrap_or_default().to_string_lossy().into_owned(); match self.context.lines { Some((a, z)) if a != z => format!("{n} {a}–{z}"), Some((a, _)) => format!("{n} {a}"), None => n } });
        let has = !self.input.read(cx).text().trim().is_empty();
        let busy = self.busy;
        let secs = self.since.elapsed().as_secs();
        let model = self.model.trim_start_matches("claude-").split('[').next().unwrap_or("").to_string();
        div().size_full().flex().flex_col().bg(u.side_bg).text_color(u.side_fg).text_size(px(13.)).font_family("Geist")
            .child(div().flex().flex_none().items_center().gap(px(2.)).h(px(36.)).pl(px(14.)).pr(px(6.)).child(div().flex_1().min_w_0().truncate().font_weight(FontWeight::MEDIUM).child(SharedString::from(if self.title.is_empty() { "Claude Code".into() } else { self.title.clone() })))
                .child(head("hist", "history", "Past conversations").on_click(cx.listener(|c, _, _, cx| c.open_history(cx)))).child(head("new", "add", "New conversation").on_click(cx.listener(|c, _, w, cx| c.fresh(w, cx)))))
            .child(middle)
            .when(busy, |d| d.child(div().flex_none().flex().items_center().gap(px(7.)).px(px(14.)).h(px(24.)).text_size(px(12.)).text_color(u.dim).when(!empty, |d| d.child(div().size(px(20.)).child(self.tiny.clone()))).child(if self.msgs.iter().any(|m| matches!(m, Msg::Ask { answer: None, .. })) { "Waiting for you".into() } else if secs > 4 { format!("Working, {secs} s") } else { "Working".to_string() })))
            .child(div().flex_none().p(px(10.)).pt(px(6.)).child(div().rounded(px(11.)).border_1().border_color(if has { u.accent.opacity(0.6) } else { u.input_border }).bg(u.input_bg)
                .child(div().px(px(11.)).pt(px(9.)).pb(px(5.)).child(self.input.clone()))
                .child(div().flex().items_center().gap(px(4.)).px(px(6.)).pb(px(6.)).text_size(px(11.5)).text_color(u.dim)
                    .child(div().id("mode").flex().flex_none().items_center().gap(px(5.)).px(px(6.)).h(px(22.)).rounded(px(5.)).hover(|s| s.bg(u.hover)).child(icon(mode.2, 13., u.dim)).child(mode.1).tooltip(tip("How Claude may change files. Click to switch")).on_click(cx.listener(|c, _, _, cx| c.cycle_mode(cx))))
                    .when_some(chip, |d, c| d.child(div().id("ctx").flex().min_w_0().items_center().gap(px(5.)).px(px(6.)).h(px(22.)).rounded(px(5.)).hover(|s| s.bg(u.hover)).when(!self.share, |d| d.opacity(0.5)).child(icon(if self.share { "eye" } else { "eye-closed" }, 13., u.dim)).child(div().truncate().child(SharedString::from(c))).tooltip(tip("Tell Claude what you have open")).on_click(cx.listener(|c, _, _, cx| { c.share = !c.share; cx.notify(); }))))
                    .child(div().flex_1().min_w(px(4.)).truncate().text_right().child(SharedString::from(model)))
                    .child(div().id("go").flex_none().size(px(24.)).rounded(px(7.)).flex().items_center().justify_center().map(|d| if busy && !has { d.bg(u.active).hover(|s| s.bg(u.hover)).child(icon("debug-stop", 14., u.text)).tooltip(tip("Stop")).on_click(cx.listener(|c, _, _, cx| c.stop(cx))) }
                        else { d.bg(if has { u.button } else { u.active }).child(icon("arrow-up", 14., if has { u.button_fg } else { u.dim })).tooltip(tip("Send")).on_click(cx.listener(|c, _, _, cx| c.send(cx))) })))))
    }
}
impl Drop for Claude { fn drop(&mut self) { self.proc = None; } }

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;
    #[test]
    fn finds_what_was_typed() {
        assert_eq!(typed(&json!({"message":{"content":[{"type":"text","text":"<ide_context>x</ide_context>"},{"type":"text","text":" fix it "}]}})).unwrap(), "fix it");
        assert!(typed(&json!({"message":{"content":"<command-name>x"}})).is_none());
        assert!(typed(&json!({"isMeta":true,"message":{"content":"x"}})).is_none());
    }
    #[test]
    fn diffs() { assert_eq!(edit_lines("Edit", &json!({"old_string":"a\nb","new_string":"a\nc"})), vec![(' ', "a".into()), ('-', "b".into()), ('+', "c".into())]); }
}
