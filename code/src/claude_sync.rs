//! One conversation open in several windows or tabs. One of them runs the program and leads; the others
//! show the same and pass on what is said, answered or stopped there, so the conversation never splits.
use super::*;

/// Every conversation in the app, in any window.
#[derive(Default)]
struct Open(Vec<WeakEntity<Claude>>);
impl Global for Open {}

/// What a window needs to show the same. Without `from`, the messages stay as they are.
pub(super) struct State { from: Option<usize>, msgs: Vec<Msg>, changed: Option<Vec<Touched>>, busy: bool, since: Instant, title: String, mode: usize, model: String, want: String, effort: String, used: (u64, u64), figures: Figures }

/// New messages in the place of old ones. What was opened or picked here stays so.
fn merge(old: Vec<Msg>, mut new: Vec<Msg>) -> Vec<Msg> {
    for (o, n) in old.into_iter().zip(&mut new) {
        match (o, n) {
            (Msg::Thought { open: o, .. }, Msg::Thought { open, .. }) => *open = o,
            (Msg::Tool { id: a, open: o, .. }, Msg::Tool { id, open, .. }) if a == *id => *open = o,
            (Msg::Ask(o), Msg::Ask(n)) if o.req == n.req && n.answer.is_none() => (n.picks, n.keep) = (o.picks, o.keep),
            _ => {}
        }
    }
    new
}

impl Claude {
    pub(super) fn enlist(cx: &mut Context<Self>) -> Subscription {
        let me = cx.weak_entity();
        let open = &mut cx.default_global::<Open>().0;
        open.retain(|c| c.upgrade().is_some());
        open.push(me);
        cx.on_release(|c, cx| c.hand_over(cx))
    }
    /// Where else this conversation is open.
    pub(super) fn others(&self, cx: &App) -> Vec<Entity<Claude>> {
        let (Some(id), Some(open)) = (&self.session, cx.try_global::<Open>()) else { return vec![] };
        open.0.iter().filter(|c| c.entity_id() != self.me).filter_map(|c| c.upgrade()).filter(|c| c.read(cx).session.as_ref() == Some(id)).collect()
    }
    /// Only one conversation has the microphone.
    pub(super) fn quiet_others(&self, cx: &mut App) {
        let all: Vec<_> = cx.try_global::<Open>().into_iter().flat_map(|o| &o.0).filter(|c| c.entity_id() != self.me).filter_map(|c| c.upgrade()).collect();
        for c in all { c.update(cx, |c, cx| if c.talk.take().is_some() { cx.notify(); }); }
    }
    /// The one that runs the program, if that isn't this one.
    pub(super) fn leader(&self, cx: &App) -> Option<Entity<Claude>> { if self.proc.is_some() { return None; } self.others(cx).into_iter().find(|c| c.read(cx).proc.is_some()) }
    /// Closing this one would stop Claude: he is at work, and nobody else shows it.
    pub fn stops(&self, cx: &App) -> bool { self.busy && self.proc.is_some() && self.others(cx).is_empty() }

    /// A message changed, so the others need it again from there.
    pub(super) fn edited(&self, i: usize) { self.dirty.set(self.dirty.get().min(i)); self.touch(i); }
    /// Shows what changed in the other windows, once this update is over.
    pub(super) fn share(&mut self, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.due, true) { return; }
        let me = cx.weak_entity();
        cx.defer(move |cx| { let _ = me.update(cx, |c, cx| { c.due = false; c.give(cx); }); });
    }
    fn give(&mut self, cx: &mut Context<Self>) {
        let (from, files) = (self.dirty.replace(usize::MAX), std::mem::take(&mut self.refiled));
        let lead = self.proc.is_some() || from < usize::MAX;
        for p in self.others(cx) {
            let (follows, n) = { let p = p.read(cx); (p.follows == Some(self.me), p.msgs.len()) };
            let from = if !lead { None } else if !follows || from < usize::MAX && from > n { Some(0) } else { Some(from).filter(|f| *f < usize::MAX) };
            let s = self.state(from, files || from == Some(0));
            let me = lead.then_some(self.me);
            p.update(cx, |p, cx| p.take(s, me, cx));
        }
    }
    fn state(&self, from: Option<usize>, files: bool) -> State {
        State { from, msgs: from.map(|f| self.msgs[f.min(self.msgs.len())..].to_vec()).unwrap_or_default(), changed: files.then(|| self.changed.clone()), busy: self.busy, since: self.since, title: self.title.clone(), mode: self.mode, model: self.model.clone(), want: self.want.clone(), effort: self.effort.clone(), used: self.used, figures: self.figures.clone() }
    }
    fn waiting(&self) -> Option<String> { self.asking().and_then(|i| if let Msg::Ask(a) = &self.msgs[i] { Some(a.req.clone()) } else { None }) }
    fn take(&mut self, s: State, lead: Option<EntityId>, cx: &mut Context<Self>) {
        if lead.is_some() { self.follows = lead; }
        if let Some(from) = s.from {
            let was = self.waiting();
            let from = from.min(self.msgs.len());
            let old = self.msgs.split_off(from);
            let (o, n) = (old.len(), s.msgs.len());
            self.msgs.extend(merge(old, s.msgs));
            // Those that are still there are only measured again, so the page doesn't jump while they grow.
            let both = o.min(n);
            if both > 0 { self.list.remeasure_items(from..from + both); }
            if o != n { self.list.splice(from + both..from + o, n - both); }
            if std::mem::take(&mut self.jump) { self.list.set_follow_mode(FollowMode::Tail); self.list.scroll_to_end(); }
            let now = self.waiting();
            if now != was {
                if now.is_some() { self.pop = None; }
                self.asked_anew(cx);
            }
        }
        if let Some(v) = s.changed { self.changed = v; }
        (self.title, self.mode, self.model, self.want, self.effort, self.used) = (s.title, s.mode, s.model, s.want, s.effort, s.used);
        if self.busy != s.busy { self.set_busy(s.busy, cx); }
        self.since = s.since;
        self.take_figures(s.figures, cx);
        cx.notify();
    }
    /// Another question is up, or none any more.
    pub(super) fn asked_anew(&mut self, cx: &mut Context<Self>) {
        let hint = match self.asking().map(|i| &self.msgs[i]) { Some(Msg::Ask(a)) if a.tool == "AskUserQuestion" => "Something else…", _ => "Tell Claude what to do instead" };
        self.instead.update(cx, |e, cx| { e.placeholder = hint.into(); e.set_text("", cx); });
        (self.choice, self.grab) = (0, true);
        cx.emit(Out::Busy);
    }
    /// Shows a conversation as another window has it, even in the middle of an answer. Says whether one had it.
    pub(super) fn join(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(p) = self.others(cx).into_iter().find(|c| { let c = c.read(cx); c.busy || c.proc.is_some() }) else { return false };
        let s = p.read(cx).state(Some(0), true);
        self.jump = true;
        self.take(s, Some(p.entity_id()), cx);
        true
    }
    /// The program gave the conversation another id, as after /clear. The others go along.
    pub(super) fn known_as(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.session.as_deref() == Some(id) { return; }
        for p in self.others(cx) { p.update(cx, |p, _| p.session = Some(id.into())); }
        self.session = Some(id.into());
        self.forked(id, cx);
    }
    /// This one goes away. If Claude is at work and another window shows it, he goes on there.
    pub(super) fn hand_over(&mut self, cx: &mut App) {
        if !self.busy || self.proc.is_none() { return; }
        let Some(p) = self.others(cx).into_iter().next() else { return };
        let s = self.state(Some(0), true);
        let proc = self.proc.take();
        p.update(cx, |p, cx| {
            p.take(s, None, cx);
            if let Some(x) = &proc { *x.seat.borrow_mut() = cx.weak_entity(); }
            p.proc = proc;
            (p.follows, p._idle) = (None, None);
            (p.live, p.spoke, p.stale, p.asked, p.mode_was, p.name_later) = (self.live, self.spoke, self.stale, self.asked, self.mode_was, self.name_later.take());
            p.share(cx);
        });
    }
    /// An answer picked in another window.
    pub(super) fn reply_from(&mut self, req: &str, picks: HashMap<String, Vec<String>>, keep: Vec<bool>, r: Reply, why: Option<String>, cx: &mut Context<Self>) {
        // It may have been answered here just before.
        if self.waiting().as_deref() != Some(req) { return; }
        if let Some(Msg::Ask(a)) = self.asking().and_then(|i| self.msgs.get_mut(i)) { (a.picks, a.keep) = (picks, keep); }
        self.reply_with(r, why, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;
    fn tool(id: &str, open: bool, result: Option<&str>) -> Msg { Msg::Tool { id: id.into(), name: "Bash".into(), input: json!({}), result: result.map(String::from), error: false, open } }
    fn ask(req: &str, keep: Vec<bool>, answer: Option<&'static str>) -> Msg { Msg::Ask(Ask { req: req.into(), tool: "Edit".into(), input: json!({}), suggest: json!(null), answer, picks: HashMap::new(), pairs: vec![], parts: vec![], keep, of: String::new() }) }
    #[test]
    fn keeps_what_was_opened_here() {
        let v = merge(vec![tool("a", true, None), tool("b", true, None)], vec![tool("a", false, Some("done")), tool("c", false, None), tool("d", false, None)]);
        assert_eq!(v.len(), 3);
        assert!(matches!(&v[0], Msg::Tool { open: true, result: Some(r), .. } if r == "done"));
        assert!(matches!(&v[1], Msg::Tool { open: false, .. }));
    }
    #[test]
    fn keeps_picks_until_there_is_an_answer() {
        let keep = |v: &[Msg]| if let Msg::Ask(a) = &v[0] { a.keep.clone() } else { vec![] };
        assert_eq!(keep(&merge(vec![ask("r", vec![true, false], None)], vec![ask("r", vec![true, true], None)])), [true, false]);
        assert_eq!(keep(&merge(vec![ask("r", vec![true, false], None)], vec![ask("r", vec![false, true], Some("Allowed"))])), [false, true]);
        assert_eq!(keep(&merge(vec![ask("q", vec![true, false], None)], vec![ask("r", vec![true, true], None)])), [true, true]);
    }
    #[test]
    fn takes_away_what_is_gone() { assert_eq!(merge(vec![tool("a", true, None), tool("b", true, None)], vec![tool("a", false, None)]).len(), 1); }
}
