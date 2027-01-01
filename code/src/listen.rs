//! Listens to what a task's program says, as it says it, and finds the problems in it. The terminal keeps the newest
//! lines only, and a big build says far more than that.
use crate::tasks::{Finding, Matcher};
use alacritty_terminal::{event::{OnResize, WindowSize}, tty::{ChildEvent, EventedPty, EventedReadWrite, Pty}, vte::{Params, Parser, Perform}};
use futures::channel::{mpsc, oneshot};
use polling::{Event, PollMode, Poller};
use std::{collections::{HashMap, HashSet, hash_map::DefaultHasher}, hash::{Hash, Hasher}, io::{self, Read}, mem::take, path::PathBuf, sync::{Arc, Mutex, atomic::{AtomicBool, Ordering}, mpsc::{SyncSender, sync_channel}}};

/// The most problems that are kept of one task, and the longest line that is read in full.
pub const MOST: usize = 20_000;
const LONGEST: usize = 20_000;

/// A program in a terminal, with a copy of what it says for whoever listens.
pub struct Tap { pub pty: Pty, pub to: Option<SyncSender<Vec<u8>>> }
impl Read for Tap {
    fn read(&mut self, b: &mut [u8]) -> io::Result<usize> {
        let n = self.pty.reader().read(b)?;
        // The program waits if the listener can't keep up.
        if n > 0 && let Some(to) = &self.to { let _ = to.send(b[..n].to_vec()); }
        Ok(n)
    }
}
impl EventedReadWrite for Tap {
    type Reader = Self;
    type Writer = <Pty as EventedReadWrite>::Writer;
    unsafe fn register(&mut self, p: &Arc<Poller>, e: Event, m: PollMode) -> io::Result<()> { unsafe { self.pty.register(p, e, m) } }
    fn reregister(&mut self, p: &Arc<Poller>, e: Event, m: PollMode) -> io::Result<()> { self.pty.reregister(p, e, m) }
    fn deregister(&mut self, p: &Arc<Poller>) -> io::Result<()> { self.pty.deregister(p) }
    fn reader(&mut self) -> &mut Self { self }
    fn writer(&mut self) -> &mut Self::Writer { self.pty.writer() }
}
impl EventedPty for Tap { fn next_child_event(&mut self) -> Option<ChildEvent> { self.pty.next_child_event() } }
impl OnResize for Tap { fn on_resize(&mut self, s: WindowSize) { self.pty.on_resize(s) } }

/// Puts output back into lines as they look once written: without colours, and with what was written over left out.
#[derive(Default)]
struct Rows { row: Vec<char>, at: usize, out: Vec<String> }
impl Rows {
    fn end(&mut self) { self.at = 0; self.out.push(self.row.drain(..).collect::<String>().trim_end().into()); }
}
impl Perform for Rows {
    fn print(&mut self, c: char) {
        if self.at < LONGEST { if self.row.len() <= self.at { self.row.resize(self.at + 1, ' '); } self.row[self.at] = c; self.at += 1; }
    }
    fn execute(&mut self, b: u8) { match b { b'\n' => self.end(), b'\r' => self.at = 0, 8 => self.at = self.at.saturating_sub(1), b'\t' => self.print('\t'), _ => {} } }
    fn csi_dispatch(&mut self, p: &Params, _: &[u8], _: bool, c: char) {
        let n = p.iter().next().map_or(0, |p| p[0]) as usize;
        match c {
            'K' => match n { 0 => self.row.truncate(self.at), 1 => { let z = self.at.min(self.row.len()); self.row[..z].fill(' ') } _ => self.row.clear() },
            'G' => self.at = n.max(1) - 1,
            'C' => self.at += n.max(1),
            'D' => self.at = self.at.saturating_sub(n.max(1)),
            // Off to another line, or everything is wiped.
            'A' | 'B' | 'E' | 'F' | 'H' | 'J' | 'd' | 'f' if !self.row.is_empty() => self.end(),
            _ => {}
        }
    }
}

/// One matcher at work. `held` are the lines that matched so far when it takes several, and `got` is what they said.
struct Work { m: Matcher, at: usize, any: bool, held: Vec<String>, got: HashMap<&'static str, String>, found: Vec<Finding>, seen: HashSet<u64>, real: HashMap<PathBuf, PathBuf>, /// What the round before had, shown until this one has ended.
    last: Vec<Finding>, busy: bool, rounds: usize, full: bool, news: bool }
impl Work {
    fn new(m: Matcher) -> Self { Work { m, at: 0, any: false, held: vec![], got: HashMap::new(), found: vec![], seen: HashSet::new(), real: HashMap::new(), last: vec![], busy: false, rounds: 0, full: false, news: false } }
    fn line(&mut self, l: &str) {
        let is = |r: &Option<regex::Regex>| r.as_ref().is_some_and(|r| r.is_match(l));
        let (begins, ends) = (is(&self.m.begins), is(&self.m.ends));
        // A task that watches starts over with each round.
        if begins {
            let had = take(&mut self.found);
            if !self.busy { self.last = had; }
            (self.busy, self.full, self.news) = (true, false, true);
            self.seen.clear();
            self.rest();
        }
        self.step(l);
        if ends { self.busy = false; self.rounds += 1; self.news = true; }
    }
    fn step(&mut self, l: &str) {
        while let Some(p) = self.m.pats.get(self.at) {
            if let Some(c) = p.re.as_ref().and_then(|r| r.captures(l)) {
                for (k, n) in [("file", p.file), ("line", p.line), ("col", p.col), ("place", p.place), ("endLine", p.end_line), ("endCol", p.end_col), ("level", p.level), ("message", p.message)] { if n > 0 && let Some(m) = c.get(n) { self.got.insert(k, m.as_str().trim().into()); } }
                if self.at + 1 < self.m.pats.len() { self.held.push(l.into()); self.at += 1; return; }
                self.any = p.again;
                self.tell();
                if !self.any { self.rest(); }
                return;
            }
            // The last pattern repeats, and this line is the first it doesn't fit: something new may begin here.
            if self.any { self.rest(); continue; }
            if self.at == 0 { return; }
            // What began was nothing after all, but the lines after the first may begin something.
            let again = take(&mut self.held);
            self.rest();
            for l in &again[1..] { self.step(l); }
        }
    }
    fn rest(&mut self) { (self.at, self.any) = (0, false); self.held.clear(); self.got.clear(); }
    fn tell(&mut self) {
        let Some(mut f) = self.m.finding(&self.got) else { return };
        if let Some(p) = self.real.get(&f.path) { f.path = p.clone(); } else if let Ok(p) = std::fs::canonicalize(&f.path) { self.real.insert(std::mem::replace(&mut f.path, p.clone()), p); }
        let mut h = DefaultHasher::new();
        f.hash(&mut h);
        if self.found.len() >= MOST { self.full = true; } else if self.seen.insert(h.finish()) { self.found.push(f); self.news = true; }
    }
    fn shown(&self) -> &[Finding] { if self.busy && self.rounds > 0 && self.m.ends.is_some() { &self.last } else { &self.found } }
}

/// What the matchers have made of the output so far.
pub struct Ear { works: Arc<Mutex<Vec<Work>>>, told: Arc<AtomicBool> }
impl Ear {
    /// Where the output goes, what was made of it, word that there is more of that, and when it is all over.
    pub fn new(find: Vec<Matcher>) -> (SyncSender<Vec<u8>>, Ear, mpsc::UnboundedReceiver<()>, oneshot::Receiver<()>) {
        let ((to, from), (say, news), (done, over)) = (sync_channel::<Vec<u8>>(1024), mpsc::unbounded(), oneshot::channel());
        let works = Arc::new(Mutex::new(find.into_iter().map(Work::new).collect::<Vec<_>>()));
        let ear = Ear { works: works.clone(), told: Default::default() };
        let told = ear.told.clone();
        std::thread::spawn(move || {
            let (mut p, mut rows): (Parser, Rows) = (Parser::new(), Rows::default());
            let hear = |rows: &mut Rows, over: bool| {
                let mut all = works.lock().unwrap();
                for l in rows.out.drain(..) { for w in all.iter_mut() { w.line(&l); } }
                if over { for w in all.iter_mut() { w.busy = false; } }
                let mut any = false;
                for w in all.iter_mut() { any |= take(&mut w.news); }
                if any && !told.swap(true, Ordering::Relaxed) { let _ = say.unbounded_send(()); }
            };
            while let Ok(b) = from.recv() { p.advance(&mut rows, &b); if !rows.out.is_empty() { hear(&mut rows, false); } }
            rows.end();
            hear(&mut rows, true);
            let _ = done.send(());
        });
        (to, ear, news, over)
    }
    pub fn found(&self) -> Vec<Finding> { self.told.store(false, Ordering::Relaxed); self.works.lock().unwrap().iter().flat_map(|w| w.shown()).cloned().collect() }
    /// Whether a round of a task that watches has ended.
    pub fn ended(&self) -> bool { self.works.lock().unwrap().iter().any(|w| w.rounds > 0) }
    /// Whether there was more than is kept.
    pub fn full(&self) -> bool { self.works.lock().unwrap().iter().any(|w| w.full) }
}

#[cfg(test)]
pub fn all(find: Vec<Matcher>, text: &str) -> Vec<Finding> {
    let mut seen: Option<Vec<Finding>> = None;
    // It must not matter in which pieces the output comes.
    for n in [1, 7, 1 << 20] {
        let (to, ear, _news, over) = Ear::new(find.clone());
        for b in text.as_bytes().chunks(n) { to.send(b.to_vec()).unwrap(); }
        drop(to);
        futures::executor::block_on(over).unwrap();
        let now = ear.found();
        if let Some(s) = &seen { assert_eq!(*s, now); }
        seen = Some(now);
    }
    seen.unwrap()
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn puts_lines_together() {
        let (mut p, mut r): (Parser, Rows) = (Parser::new(), Rows::default());
        p.advance(&mut r, "\x1b[96ma.ts\x1b[0m:\x1b[93m1\x1b[0m é\r\n 10%\r 100%\x1b[K\r\nlong one\rnew\x1b[K\r\nabc\x08X\x1b[2Dz\x1b[3Ge\r\n\x1b]0;title\x07\ttab  \r\nnot over".as_bytes());
        assert_eq!(r.out, ["a.ts:1 é", " 100%", "new", "aze", "\ttab"]);
        assert_eq!(r.row.iter().collect::<String>(), "not over");
        p.advance(&mut r, "\x1b[2J\x1b[3J\x1b[H[03:13 AM] Starting\r\n".as_bytes());
        assert_eq!(r.out[5..], ["not over", "[03:13 AM] Starting"]);
    }
    #[test]
    fn hears_all_of_a_long_output() {
        let m = |name: &str| crate::tasks::matcher(name);
        let text = |n: usize| (0..n).map(|i| format!("src/a{i}.ts(1,2): error TS1: No\r\n")).collect::<String>() + &"fine\r\n".repeat(30_000);
        let v = all(vec![m("$tsc")], &text(3000));
        assert_eq!((v.len(), v[0].path.ends_with("a0.ts"), v[2999].path.ends_with("a2999.ts")), (3000, true, true));
        // While a task that watches is busy again, what it found before stays.
        let mut w = Work::new(m("$tsc-watch"));
        let mut say = |t: &str| { for l in t.lines() { w.line(l); } w.shown().len() };
        let end = "Found 1 error. Watching for file changes.";
        assert_eq!([say("Starting compilation in watch mode"), say("a.ts(1,1): error TS1: No"), say(end), say("Starting incremental compilation"), say("a.ts(1,1): error TS1: No\nb.ts(1,1): error TS1: No"), say(end)], [0, 1, 1, 1, 1, 2]);
        let mut w = Work::new(m("$tsc"));
        for i in 0..MOST + 5 { w.line(&format!("a.ts({i},1): error TS1: No")); }
        assert!(w.full && w.found.len() == MOST);
        // Something that looked like the beginning of a problem doesn't hide the one after it.
        assert_eq!(all(vec![m("$rustc")], "error: one\nerror: two\n --> a.rs:1:1\nerror: three").len(), 1);
    }
}
