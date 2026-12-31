//! Dictating a message, and talking with Claude: he hears what is said, and what he writes is read out.
use super::*;
use crate::voice::{self, Ear, Heard, Mouth};

/// So long nothing new is heard, then what was said is a message.
const PAUSE: Duration = Duration::from_millis(1700);
pub struct Talk {
    /// Back and forth, rather than one message to send by hand.
    pub chat: bool, ear: Option<Ear>, mouth: Option<Mouth>, /// Whose words count: those of an ear that was closed come late.
    turn: u32, may: bool, before: String, after: String, put: String, heard: String, pub level: f32, opened: Instant, changed: Option<Instant>, fails: u32,
    /// How many messages were read out, and the question that was announced.
    read: usize, told: Option<String>, lang: String, tx: mpsc::UnboundedSender<Said>, _hear: Task<()>,
}
enum Said { May(Result<(), String>), Word(u32, Heard) }
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Doing { Asking, Listening, Thinking, Speaking, Waiting }

/// The words where the cursor was, with a space where one belongs.
fn join(before: &str, said: &str, after: &str) -> (String, usize) {
    let gap = |a: &str, b: &str| if a.is_empty() || b.is_empty() || a.ends_with(char::is_whitespace) || b.starts_with(|c: char| c.is_whitespace() || ".,;:!?".contains(c)) { "" } else { " " };
    let a = format!("{before}{}{said}", gap(before, said));
    let at = a.chars().count();
    (format!("{a}{}{after}", gap(said, after)), at)
}

fn begins_anew(was: &str, now: &str) -> bool {
    let first = |s: &str| s.split_whitespace().next().unwrap_or("").to_lowercase();
    now.split_whitespace().count() * 2 <= was.split_whitespace().count() && first(was) != first(now)
}

impl Claude {
    /// What was dictated is on its way. In a voice chat Claude is next.
    pub(super) fn talk_sent(&mut self) { if self.talk.as_ref().is_some_and(|k| !k.chat) { self.talk = None; } else if let Some(k) = &mut self.talk { (k.ear, k.level, k.changed) = (None, 0., None); } }
    pub fn doing(&self) -> Option<Doing> {
        let t = self.talk.as_ref()?;
        Some(if t.ear.is_some() { Doing::Listening } else if t.mouth.as_ref().is_some_and(|m| m.talking()) { Doing::Speaking } else if t.chat && self.asking().is_some() { Doing::Waiting } else if self.busy { Doing::Thinking } else { Doing::Asking })
    }
    /// Starts to listen, or stops if it does.
    pub fn start_talk(&mut self, chat: bool, cx: &mut Context<Self>) {
        if self.talk.take().is_some_and(|t| t.chat == chat) { return cx.notify(); }
        self.quiet_others(cx);
        let mouth = if chat { match Mouth::new() { Ok(m) => Some(m), Err(e) => return cx.emit(Out::Say(e)) } } else { None };
        let (tx, mut rx) = mpsc::unbounded();
        voice::allow({ let tx = tx.clone(); move |r| { let _ = tx.unbounded_send(Said::May(r)); } });
        let _hear = cx.spawn(async move |this, cx| loop {
            // Dictating, there is nothing to do until a word comes.
            let wait = if chat { 200 } else { 3_600_000 };
            let n = match futures::future::select(rx.next(), cx.background_executor().timer(Duration::from_millis(wait))).await { futures::future::Either::Left((Some(n), _)) => Some(n), futures::future::Either::Left((None, _)) => return, _ => None };
            let mut v: Vec<Said> = n.into_iter().collect();
            while let Ok(n) = rx.try_recv() { v.push(n); }
            if this.update(cx, |c, cx| { for n in v { c.said(n, cx); } c.converse(cx); }).is_err() { return; }
        });
        let lang = crate::config::Settings::get(cx).str("kalpa.voiceLanguage", "").to_string();
        self.talk = Some(Talk { chat, ear: None, mouth, turn: 0, may: false, before: String::new(), after: String::new(), put: String::new(), heard: String::new(), level: 0., opened: Instant::now(), changed: None, fails: 0, read: self.msgs.len(), told: None, lang, tx, _hear });
        cx.notify();
    }
    /// Escape: first Claude is quiet, then it's over.
    pub(super) fn less_talk(&mut self, cx: &mut Context<Self>) {
        match &self.talk { Some(Talk { mouth: Some(m), .. }) if m.talking() => m.hush(), _ => self.talk = None }
        cx.notify();
    }
    fn open_ear(&mut self, cx: &mut Context<Self>) {
        let (t, at) = self.text_at(cx);
        let Some(k) = &mut self.talk else { return };
        let i = t.char_indices().nth(at).map_or(t.len(), |x| x.0);
        // The old one closes first: there is one microphone.
        k.ear = None;
        k.turn += 1;
        k.heard.clear();
        (k.before, k.after, k.put, k.opened, k.changed, k.level) = (t[..i].into(), t[i..].into(), t, Instant::now(), None, 0.);
        let (n, tx) = (k.turn, k.tx.clone());
        match voice::listen(&k.lang, move |h| { let _ = tx.unbounded_send(Said::Word(n, h)); }) {
            Ok(e) => { if !e.here && k.turn == 1 { cx.emit(Out::Say("macOS recognises this language with Apple's servers, so what you say is sent there".into())); } k.ear = Some(e); }
            Err(e) => { self.talk = None; cx.emit(Out::Say(e)); }
        }
        cx.notify();
    }
    fn said(&mut self, n: Said, cx: &mut Context<Self>) {
        let now = self.input.read(cx).text();
        let Some(k) = &mut self.talk else { return };
        match n {
            Said::May(Ok(())) => { k.may = true; if !k.chat { self.open_ear(cx) } }
            Said::May(Err(e)) => { self.talk = None; cx.emit(Out::Say(e)); cx.notify(); }
            Said::Word(n, _) if n != k.turn || k.ear.is_none() => {}
            Said::Word(_, Heard::Level(l)) => { let l = l.max(k.level * 0.7); if (l - k.level).abs() > 0.02 { k.level = l; cx.notify(); } }
            Said::Word(_, Heard::Text(t)) => {
                if t.trim().is_empty() { return; }
                // Typed over meanwhile: that stays, and what comes goes after it.
                if now != k.put { return self.open_ear(cx); }
                // After a pause macOS may begin anew, without what it said before. That stays too.
                if begins_anew(&k.heard, &t) { k.before = join(&k.before, &k.heard, "").0; }
                k.heard = t.trim().into();
                let (s, at) = join(&k.before, &k.heard, &k.after);
                if s == k.put { return; }
                (k.put, k.changed, k.fails) = (s.clone(), Some(Instant::now()), 0);
                self.put_text(s, at, cx);
            }
            Said::Word(_, Heard::End(e)) => {
                // It ends when it is quiet for long, and starts anew. One that ends at once, again and again, doesn't work.
                k.fails = if k.opened.elapsed() < Duration::from_secs(2) { k.fails + 1 } else { 0 };
                if k.fails > 2 { self.talk = None; cx.emit(Out::Say(format!("Listening doesn't work: {}", e.unwrap_or_else(|| "it ends at once".into())))); return cx.notify(); }
                if k.chat && k.changed.is_some() { k.ear = None; k.level = 0.; } else { self.open_ear(cx) }
            }
        }
    }
    /// Whose turn it is in a voice chat.
    fn converse(&mut self, cx: &mut Context<Self>) {
        let (busy, asking) = (self.busy, self.asking());
        let has = !self.input.read(cx).text().trim().is_empty();
        let Some(k) = &mut self.talk else { return };
        let Some(mouth) = k.mouth.as_ref().filter(|_| k.may) else { return };
        let was = (k.ear.is_some(), mouth.talking());
        // What is finished is read out. The last one may still grow.
        k.read = k.read.min(self.msgs.len());
        while k.read < self.msgs.len() && (k.read + 1 < self.msgs.len() || !busy) {
            match &self.msgs[k.read] { Msg::Text(_, s) => mouth.say(&voice::aloud(s), &k.lang), Msg::Note(s, true) => mouth.say(s, &k.lang), _ => {} }
            k.read += 1;
        }
        if let Some(Msg::Ask(a)) = asking.map(|i| &self.msgs[i]) && k.told.as_ref() != Some(&a.req) {
            k.told = Some(a.req.clone());
            mouth.say(if a.tool == "AskUserQuestion" { "Claude has a question for you on the screen." } else { "Claude needs your permission. Look at the screen." }, &k.lang);
        }
        let quiet = !busy && asking.is_none() && !mouth.talking();
        let done = k.changed.is_some_and(|t| t.elapsed() > PAUSE) && has;
        if k.ear.is_some() && !quiet { (k.ear, k.level) = (None, 0.); }
        else if done && quiet { self.send(cx); }
        else if quiet && k.ear.is_none() && k.changed.is_none() { self.open_ear(cx); }
        if self.talk.as_ref().is_some_and(|k| (k.ear.is_some(), k.mouth.as_ref().is_some_and(|m| m.talking())) != was) { cx.notify(); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;
    #[test]
    fn words_go_where_the_cursor_was() {
        assert_eq!(join("", "Fix the test.", ""), ("Fix the test.".into(), 13));
        assert_eq!(join("Fix", "the é test", "now"), ("Fix the é test now".into(), 14));
        assert!(begins_anew("Fix the first test please", "And then"));
        assert!(!begins_anew("Fix the first test", "Fix") && !begins_anew("Hello", "Yes") && !begins_anew("", "Fix it") && !begins_anew("Fix the test", "Fix the best one"));
        assert_eq!(join("Fix ", "it", ", please"), ("Fix it, please".into(), 6));
    }
}
