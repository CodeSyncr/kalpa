//! Going back to an earlier message: a copy of the conversation from there on (a fork), the files as they were then, or both.
//! The program keeps the files' earlier contents itself; this asks it for them.
use super::*;

/// Where the next start of the program copies a conversation from. `at` is the last answer that is kept, if any is.
/// `instead` is for a rewound conversation, which takes the place of the one it came from.
#[derive(Clone, PartialEq, Debug)]
pub struct Fork { pub src: String, pub at: Option<String>, pub instead: bool }
/// Everything needed to open a copy that ends before one message.
#[derive(Clone)]
pub struct Seed { pub src: String, pub before: String, pub text: String, pub images: Vec<Arc<Image>>, pub title: String }

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Back { Code, ForkAndCode, Session }
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Part { Both, Talk, Code }
impl Part { pub fn name(self) -> &'static str { match self { Part::Both => "Code and conversation", Part::Talk => "Conversation only", Part::Code => "Code only" } } }
/// What restoring the files would do, as the program says.
#[derive(Clone, Default, PartialEq, Debug)]
pub struct Found { pub files: Vec<PathBuf>, pub add: u64, pub del: u64, pub lost: u64 }
/// The question whether to go back, while it is open.
pub struct Turn { pub seed: Seed, pub how: Back, pub found: Option<Result<Found, String>>, pub part: Part, pub doing: bool }
impl Turn {
    pub fn code(&self) -> bool { matches!(&self.found, Some(Ok(f)) if !f.files.is_empty()) }
    pub fn parts(&self) -> Vec<Part> { if self.code() { vec![Part::Both, Part::Talk, Part::Code] } else { vec![Part::Talk] } }
    /// Whether there is anything to say yes to.
    pub fn ready(&self) -> bool { !self.doing && match self.how { Back::Session => self.found.is_some(), _ => self.code() } }
}

fn found(r: &Value) -> Result<Found, String> {
    if r["subtype"] == "error" { return Err(r["error"].as_str().unwrap_or("Claude Code couldn't look that up").into()); }
    let r = &r["response"];
    if r["canRewind"] != true { return Err(r["error"].as_str().unwrap_or("The files of that time weren't kept").into()); }
    let n = |k: &str| r[k].as_u64().unwrap_or(0);
    Ok(Found { files: r["filesChanged"].as_array().into_iter().flatten().filter_map(|f| f.as_str().map(PathBuf::from)).collect(), add: n("insertions"), del: n("deletions"), lost: n("skippedForFailedBackup") })
}
/// The last answer before a message. None if the message begins the conversation.
fn answer_before(rows: &[Value], message: &str) -> anyhow::Result<Option<String>> {
    let of: HashMap<&str, &Value> = rows.iter().filter_map(|r| Some((r["uuid"].as_str()?, r))).collect();
    let mut r = *of.get(message).ok_or_else(|| anyhow::anyhow!("That message isn't in the saved conversation yet"))?;
    // A damaged file could lead in a circle.
    for _ in 0..rows.len() {
        let Some(p) = r["parentUuid"].as_str().or_else(|| r["logicalParentUuid"].as_str()).and_then(|p| of.get(p)) else { return Ok(None) };
        if p["type"] == "assistant" { return Ok(p["uuid"].as_str().map(String::from)); }
        r = p;
    }
    Ok(None)
}

impl Claude {
    /// The saved conversation these messages are in.
    fn source(&self) -> Option<String> { self.session.clone().or_else(|| self.fork.as_ref().map(|f| f.src.clone())) }
    pub fn seed(&self, i: usize) -> Option<Seed> {
        let Some(Msg::User(text, images, Some(id))) = self.msgs.get(i) else { return None };
        Some(Seed { src: self.source()?, before: id.clone(), text: text.clone(), images: images.clone(), title: self.title.clone() })
    }
    /// The messages one can go back to, the newest first.
    pub fn stops_at(&self) -> Vec<(usize, String)> { self.msgs.iter().enumerate().rev().filter_map(|(i, m)| match m { Msg::User(t, _, Some(_)) => Some((i, if t.is_empty() { "Picture".into() } else { t.lines().next().unwrap_or("").to_string() })), _ => None }).collect() }
    /// Opens a copy that ends before this message, beside this one.
    pub fn fork_at(&mut self, i: usize, cx: &mut Context<Self>) { if let Some(s) = self.seed(i) { cx.emit(Out::Fork(s)); } }
    /// Asks whether to go back to this message, and finds out what that changes.
    pub fn turn_to(&mut self, i: usize, how: Back, cx: &mut Context<Self>) {
        if self.busy { return cx.emit(Out::Say("Claude is still at work. Stop it first".into())); }
        let Some(seed) = self.seed(i) else { return };
        // The files can only be asked for by the one that runs the program.
        if let Some(p) = self.leader(cx) { p.update(cx, |p, _| p.let_go()); }
        let ask = json!({"type":"control_request","request_id":"back?","request":{"subtype":"rewind_files","user_message_id":seed.before,"dry_run":true}});
        self.pop = None;
        self.turn = Some(Turn { seed, how, found: None, part: Part::Talk, doing: false });
        if self.proc.is_none() && let Err(e) = self.start(cx) { self.heard_back(json!({"subtype":"error","error":e.to_string()}), false, cx); }
        self._idle = None;
        self.tell(ask);
        cx.notify();
    }
    /// What the program says to that. True if the answer was for this.
    pub(super) fn back(&mut self, r: &Value, cx: &mut Context<Self>) -> bool {
        match r["request_id"].as_str() { Some("back?") => self.heard_back(r.clone(), false, cx), Some("back!") => self.heard_back(r.clone(), true, cx), _ => return false }
        true
    }
    fn heard_back(&mut self, r: Value, done: bool, cx: &mut Context<Self>) {
        self.rest(cx);
        let Some(t) = &mut self.turn else { return };
        let f = found(&r);
        cx.notify();
        if !done {
            t.found = Some(f);
            t.part = if t.code() { Part::Both } else { Part::Talk };
            return;
        }
        let t = self.turn.take().unwrap();
        cx.emit(Out::Rewound);
        self.recount(cx);
        match f {
            Err(e) => cx.emit(Out::Say(format!("The files weren't restored: {e}"))),
            Ok(_) if t.how == Back::ForkAndCode => cx.emit(Out::Fork(t.seed)),
            Ok(_) if t.how == Back::Session && t.part == Part::Both => self.turn_into(t.seed, true, cx),
            Ok(_) => cx.emit(Out::Say("The files are as they were before that message".into())),
        }
    }
    /// The answer to the question is yes.
    pub fn go_back(&mut self, cx: &mut Context<Self>) {
        let Some(t) = self.turn.as_ref().filter(|t| t.ready()) else { return };
        if t.how == Back::Session && t.part == Part::Talk { let s = self.turn.take().unwrap().seed; return self.turn_into(s, true, cx); }
        // The files may be open here with changes that aren't saved.
        if let Some(Ok(f)) = &t.found { cx.emit(Out::Rewind(f.files.clone())); }
    }
    /// Nothing stands in the way of the files any more.
    pub fn restore_files(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.turn.as_ref().filter(|t| t.ready()).map(|t| t.seed.before.clone()) else { return };
        if self.proc.is_none() && let Err(e) = self.start(cx) { return cx.emit(Out::Say(e.to_string())); }
        self._idle = None;
        if let Some(t) = &mut self.turn { t.doing = true; }
        self.tell(json!({"type":"control_request","request_id":"back!","request":{"subtype":"rewind_files","user_message_id":id}}));
        cx.notify();
    }
    pub fn turn_key(&mut self, key: &str, cx: &mut Context<Self>) {
        let Some(t) = &mut self.turn else { return };
        let parts = if t.how == Back::Session { t.parts() } else { vec![] };
        let at = parts.iter().position(|p| *p == t.part).unwrap_or(0);
        match key {
            "enter" => return self.go_back(cx),
            "escape" => return self.drop_turn(cx),
            "up" if at > 0 => t.part = parts[at - 1],
            "down" if at + 1 < parts.len() => t.part = parts[at + 1],
            n => if let Some(p) = n.parse::<usize>().ok().and_then(|n| parts.get(n.checked_sub(1)?)) { t.part = *p; },
        }
        cx.notify();
    }
    pub fn drop_turn(&mut self, cx: &mut Context<Self>) { if self.turn.as_ref().is_some_and(|t| !t.doing) { self.turn = None; self.grab = true; cx.notify(); } }

    /// Becomes a copy of a conversation that ends before one message. That message is there to be written anew.
    /// The copy is only made with the first message, so nothing has changed until then.
    pub fn turn_into(&mut self, s: Seed, instead: bool, cx: &mut Context<Self>) {
        let file = self.file_of(&s.src);
        let work = cx.background_spawn(async move { let rows = rows_of(&file); let at = answer_before(&rows, &s.before)?; anyhow::Ok((rows, at, s)) });
        cx.spawn(async move |this, cx| {
            let r = work.await;
            let _ = this.update(cx, |c, cx| {
                let (rows, at, s) = match r { Ok(r) => r, Err(e) => return cx.emit(Out::Say(e.to_string())) };
                c.clear(cx);
                c.title = if at.is_some() { s.title } else { String::new() };
                c.fork = Some(Fork { src: s.src, at, instead });
                let end = rows.iter().position(|r| r["uuid"] == *s.before).unwrap_or(rows.len());
                c.read_back(rows.into_iter().take(end).collect(), cx);
                c.images = s.images;
                c.put_text(s.text, usize::MAX, cx);
                c.grab = true;
                cx.notify();
            });
        }).detach();
    }
    /// The copy has an id of its own now. If it takes the other's place, it takes its name and group too, and the other one goes to the archive.
    pub(super) fn forked(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(f) = self.fork.take_if(|f| f.src != id) else { return };
        if !f.instead { return; }
        let old = crate::talks::marks().remove(&f.src).unwrap_or_default();
        if let Some(g) = old.group { let _ = crate::talks::mark([id], |m| m.group = Some(g.clone())); }
        if let Some(n) = old.name && f.at.is_some() { self.name_later = Some(n); }
        let _ = crate::talks::mark([f.src.as_str()], |m| m.away = true);
        self.load_history(cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;
    #[test]
    fn finds_the_answer_before_a_message() {
        let r = |id: &str, up: Option<&str>, kind: &str| json!({"uuid": id, "parentUuid": up, "type": kind});
        let rows = [json!({"type": "ai-title"}), r("u1", None, "user"), r("x", Some("u1"), "attachment"), r("a1", Some("x"), "assistant"), r("s", Some("a1"), "system"), r("u2", Some("s"), "user"), r("l1", Some("l2"), "user"), r("l2", Some("l1"), "user")];
        assert_eq!(answer_before(&rows, "u2").unwrap().as_deref(), Some("a1"));
        assert_eq!(answer_before(&rows, "u1").unwrap(), None);
        assert_eq!(answer_before(&rows, "l1").unwrap(), None);
        assert!(answer_before(&rows, "gone").is_err());
    }
    #[test]
    fn knows_what_can_be_restored() {
        let ok = |files: Value| json!({"subtype": "success", "response": {"canRewind": true, "filesChanged": files, "insertions": 3, "deletions": 1}});
        assert_eq!(found(&ok(json!(["/a"]))), Ok(Found { files: vec!["/a".into()], add: 3, del: 1, lost: 0 }));
        assert_eq!(found(&json!({"subtype": "success", "response": {"canRewind": false, "error": "No file checkpoint found"}})), Err("No file checkpoint found".into()));
        assert!(found(&json!({"subtype": "error", "error": "no"})).is_err());
        let seed = Seed { src: "s".into(), before: "b".into(), text: String::new(), images: vec![], title: String::new() };
        let mut t = Turn { seed, how: Back::Session, found: None, part: Part::Talk, doing: false };
        assert!(!t.ready());
        t.found = Some(found(&ok(json!([]))));
        assert_eq!((t.ready(), t.parts()), (true, vec![Part::Talk]));
        t.how = Back::Code;
        assert!(!t.ready());
        t.found = Some(found(&ok(json!(["/a"]))));
        assert_eq!((t.ready(), t.parts().len()), (true, 3));
        t.doing = true;
        assert!(!t.ready());
    }
}
