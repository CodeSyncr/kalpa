//! The text of one file: a rope, its undo history, and its colours.
use crate::plugins::Layer;
use gpui::Hsla;
use irosashi::{Highlighter, ScopeListId, Session, StateStack, Theme, TokenizeOptions};
use ropey::Rope;
use std::{collections::{BTreeSet, HashMap, VecDeque}, ops::Range, path::PathBuf, rc::Rc, sync::Arc, time::{Duration, Instant, SystemTime}};

/// A cursor, or a selection when its two ends differ. Offsets are in characters.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sel { pub anchor: usize, pub head: usize, pub goal: Option<usize> }
impl Sel {
    pub fn caret(at: usize) -> Self { Sel { anchor: at, head: at, goal: None } }
    pub fn new(anchor: usize, head: usize) -> Self { Sel { anchor, head, goal: None } }
    pub fn start(&self) -> usize { self.anchor.min(self.head) }
    pub fn end(&self) -> usize { self.anchor.max(self.head) }
    pub fn range(&self) -> Range<usize> { self.start()..self.end() }
    pub fn is_empty(&self) -> bool { self.anchor == self.head }
}

#[derive(Clone)]
struct Change { at: usize, del: String, ins: String }
#[derive(Clone, Copy, PartialEq)]
pub enum Kind { Type, Delete, Other }
struct Step { changes: Vec<Change>, before: Vec<Sel>, after: Vec<Sel>, kind: Kind, time: Instant, from: u64, to: u64 }

/// A breakpoint. `known` is false while the debugger can't stop there.
#[derive(Clone, Debug, PartialEq)]
pub struct Break { pub line: usize, pub on: bool, pub cond: String, pub log: String, pub known: bool }
impl Break { pub fn new(line: usize) -> Self { Break { line, on: true, cond: String::new(), log: String::new(), known: true } } }
/// A merge conflict, by line: where each marker is, and the older version's marker if git wrote one.
#[derive(Clone, Debug, PartialEq)]
pub struct Conflict { pub start: usize, pub base: Option<usize>, pub mid: usize, pub end: usize }

/// A change: where it was, how much went away there and how much came. It counts the way JavaScript does, in UTF-16.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Cut { pub at: usize, pub del: usize, pub ins: usize }
impl Cut {
    /// This change and the next one, as a single change.
    fn then(self, n: Cut) -> Cut {
        let (at, end) = (self.at.min(n.at), (self.at + self.ins).max(n.at + n.del));
        Cut { at, del: end - self.ins + self.del - at, ins: end - n.del + n.ins - at }
    }
}

pub struct Buffer {
    pub rope: Rope,
    pub path: Option<PathBuf>,
    /// What it is called while it isn't a file.
    pub name: Option<String>,
    /// Goes up with every change; a state that undo returns to gets its old number back in `state`.
    pub version: u64,
    state: u64,
    saved: u64,
    next_state: u64,
    pub mtime: Option<SystemTime>,
    crlf: bool,
    bom: bool,
    undo: Vec<Step>,
    redo: Vec<Step>,
    pub syntax: Option<Syntax>,
    pub lang: String,
    /// Some line is, or was, longer than `LONG`.
    pub long: bool,
    /// Kept in order. They move with the text.
    pub breaks: Vec<Break>,
    /// What extensions marked. It moves with the text too.
    pub layers: Vec<Layer>,
    /// The latest changes, with the version that each led to. Those up to `forgot` are no longer there.
    log: VecDeque<(u64, Cut)>, forgot: u64,
}

/// A line longer than this is drawn plain and always wraps: laying one out whole can take hundreds of megabytes.
pub const LONG: usize = 10_000;
/// Colouring a line of up to this length is always quick.
const SHORT: usize = 1_000;
/// How many changes are remembered.
const LOG: usize = 500;
/// How much of a very long word is looked at, at each end.
const WORD: usize = 100;

pub fn to_bytes(rope: &Rope, crlf: bool, bom: bool) -> Vec<u8> {
    let mut s = rope.to_string();
    if crlf { s = s.replace('\n', "\r\n"); }
    if bom { s.insert(0, '\u{feff}'); }
    s.into_bytes()
}

impl Buffer {
    pub fn new(text: &str) -> Self {
        let bom = text.starts_with('\u{feff}');
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        let crlf = text.contains("\r\n");
        let rope = if crlf { Rope::from_str(&text.replace("\r\n", "\n")) } else { Rope::from_str(text) };
        let long = text.split('\n').any(|l| l.len() > LONG);
        Buffer { long, breaks: vec![], layers: vec![], log: Default::default(), forgot: 0, rope, path: None, name: None, version: 0, state: 0, saved: 0, next_state: 1, mtime: None, crlf, bom, undo: vec![], redo: vec![], syntax: None, lang: "text".into() }
    }
    pub fn dirty(&self) -> bool { self.state != self.saved }
    pub fn mark_saved(&mut self) {
        self.saved = self.state;
        self.mtime = self.path.as_ref().and_then(|p| std::fs::metadata(p).ok()?.modified().ok());
        if let Some(s) = self.undo.last_mut() { s.kind = Kind::Other; }
    }
    pub fn mark_unsaved(&mut self) { self.saved = u64::MAX; }
    pub fn bytes(&self) -> Vec<u8> {
        to_bytes(&self.rope, self.crlf, self.bom)
    }
    /// Whether lines end in CRLF, and whether a byte order mark comes first.
    pub fn marks(&self) -> (bool, bool) { (self.crlf, self.bom) }
    pub fn eol(&self) -> &'static str { if self.crlf { "CRLF" } else { "LF" } }

    pub fn len(&self) -> usize { self.rope.len_chars() }
    /// Too big to colour, by the same limits as VS Code: the colours can take more memory than the text.
    pub fn huge(&self) -> bool { self.rope.len_bytes() > 20 << 20 || self.lines() > 300_000 }
    pub fn lines(&self) -> usize { self.rope.len_lines() }
    pub fn line_len(&self, l: usize) -> usize {
        let line = self.rope.line(l);
        let n = line.len_chars();
        if n > 0 && line.char(n - 1) == '\n' { n - 1 } else { n }
    }
    /// The blanks a line starts with, read without copying the line.
    pub fn indent(&self, l: usize) -> String { self.rope.line(l).chars().take_while(|c| c.is_whitespace() && *c != '\n').collect() }
    /// How far a line is indented, or nothing for a blank one. Runs for every row drawn, so it must not copy the line.
    pub fn indent_width(&self, l: usize, tab: usize) -> Option<usize> {
        let (mut v, mut open) = (0, true);
        for c in self.rope.line(l).chars() {
            match c {
                ' ' if open => v += 1,
                '\t' if open => v += tab - v % tab,
                c if c.is_whitespace() => open = false,
                _ => return Some(v),
            }
        }
        None
    }
    pub fn line_text(&self, l: usize) -> String {
        let line = self.rope.line(l);
        let mut s = String::with_capacity(line.len_bytes());
        line.chunks().for_each(|c| s.push_str(c));
        if s.ends_with('\n') { s.pop(); }
        s
    }
    /// The lines a selection covers, counted from 1. One that ends before a line's first letter doesn't cover it.
    pub fn lines_of(&self, a: usize, z: usize) -> (usize, usize) { let (a, z) = (self.pos(a).0 + 1, self.pos(z)); (a, if z.1 == 0 { z.0.max(a) } else { z.0 + 1 }) }
    pub fn pos(&self, at: usize) -> (usize, usize) {
        let at = at.min(self.len());
        let l = self.rope.char_to_line(at);
        (l, at - self.rope.line_to_char(l))
    }
    pub fn at(&self, line: usize, col: usize) -> usize {
        let line = line.min(self.lines() - 1);
        self.rope.line_to_char(line) + col.min(self.line_len(line))
    }
    pub fn char(&self, at: usize) -> Option<char> { self.rope.get_char(at) }
    pub fn slice(&self, r: Range<usize>) -> String { self.rope.slice(r.start.min(self.len())..r.end.min(self.len())).to_string() }
    /// Offset for a language server's position, whose columns count UTF-16 units.
    pub fn from_lsp(&self, line: usize, col16: usize) -> usize {
        let line = line.min(self.lines() - 1);
        let base = self.rope.line_to_char(line);
        let u = self.rope.char_to_utf16_cu(base) + col16;
        self.rope.utf16_cu_to_char(u.min(self.rope.len_utf16_cu())).min(base + self.line_len(line))
    }
    pub fn to_lsp(&self, at: usize) -> (usize, usize) {
        let (l, _) = self.pos(at);
        (l, self.rope.char_to_utf16_cu(at) - self.rope.char_to_utf16_cu(self.rope.line_to_char(l)))
    }

    fn apply(&mut self, at: usize, del: usize, ins: &str) {
        let line = self.rope.char_to_line(at);
        let gone = self.rope.char_to_line(at + del) - line;
        let came = ins.chars().count();
        for l in &mut self.layers { l.moved(at, del, came); }
        let a = self.rope.char_to_utf16_cu(at);
        // Changes make a new version once they are all in.
        self.log.push_back((self.version + 1, Cut { at: a, del: self.rope.char_to_utf16_cu(at + del) - a, ins: ins.encode_utf16().count() }));
        if self.log.len() > LOG && let Some((v, _)) = self.log.pop_front() { self.forgot = v; }
        self.rope.remove(at..at + del);
        self.rope.insert(at, ins);
        self.long = self.long || self.line_len(line) > LONG || ins.len() > LONG && ins.split('\n').any(|l| l.len() > LONG);
        let came = ins.matches('\n').count();
        if let Some(s) = &mut self.syntax { s.edited(line, gone, came); }
        if !self.breaks.is_empty() && (gone > 0 || came > 0) {
            // Enter at the very start of a line pushes the line, and what is on it, down.
            let whole = self.rope.line_to_char(line) == at;
            for b in &mut self.breaks {
                if b.line > line + gone || whole && b.line >= line + gone { b.line = b.line + came - gone; } else if b.line > line { b.line = line; }
            }
            self.breaks.dedup_by_key(|b| b.line);
        }
    }
    /// The changes since a version, one after the other. Nothing if some are no longer known.
    pub fn cuts(&self, version: u64) -> Option<impl Iterator<Item = Cut> + '_> { (version >= self.forgot).then(|| self.log.iter().filter(move |(v, _)| *v > version).map(|(_, c)| *c)) }
    /// The same as a single change, from the first place that changed to the last.
    pub fn cut(&self, version: u64) -> Option<Cut> { Some(self.cuts(version)?.reduce(Cut::then).unwrap_or_default()) }
    /// Conflict markers, in the way git writes them.
    pub fn conflicts(&self) -> Vec<Conflict> {
        let (mut out, mut open) = (vec![], None::<(usize, Option<usize>, Option<usize>)>);
        if self.huge() { return out; }
        for (i, l) in self.rope.lines().enumerate() {
            let c = l.get_char(0);
            if !matches!(c, Some('<' | '|' | '=' | '>')) || l.len_chars() < 7 { continue; }
            let c = c.unwrap();
            if !l.chars().take(7).all(|x| x == c) || l.get_char(7).is_some_and(|x| !x.is_whitespace()) { continue; }
            match (c, &mut open) {
                ('<', _) => open = Some((i, None, None)),
                ('|', Some((_, b @ None, None))) => *b = Some(i),
                ('=', Some((_, _, m @ None))) => *m = Some(i),
                ('>', Some((start, base, Some(mid)))) => { out.push(Conflict { start: *start, base: *base, mid: *mid, end: i }); open = None; }
                _ => {}
            }
        }
        out
    }
    /// The lines `a..z`, each with its line end.
    pub fn whole_lines(&self, r: Range<usize>) -> Range<usize> { let at = |l: usize| if l < self.lines() { self.rope.line_to_char(l) } else { self.len() }; at(r.start)..at(r.end) }

    /// Replaces ranges that are sorted and do not overlap. Gives back the end of each inserted text.
    pub fn edit(&mut self, edits: &[(Range<usize>, String)], before: &[Sel], kind: Kind) -> Vec<usize> {
        if edits.iter().all(|(r, s)| r.is_empty() && s.is_empty()) { return edits.iter().map(|(r, _)| r.end).collect(); }
        let mut changes = Vec::with_capacity(edits.len());
        // Moving a great many marks for each of a great many changes would take too long. Extensions make them anew.
        if edits.len() * self.layers.iter().map(|l| l.at.len()).sum::<usize>() > 20_000_000 { self.layers.clear(); }
        for (r, ins) in edits.iter().rev() {
            let ins = if ins.contains('\r') { ins.replace("\r\n", "\n").replace('\r', "\n") } else { ins.clone() };
            let del = self.slice(r.clone());
            self.apply(r.start, r.len(), &ins);
            changes.push(Change { at: r.start, del, ins });
        }
        let mut shift = 0isize;
        let ends: Vec<usize> = changes.iter().rev().map(|c| {
            let n = c.ins.chars().count();
            let e = (c.at as isize + shift) as usize + n;
            shift += n as isize - c.del.chars().count() as isize;
            e
        }).collect();
        let from = self.state;
        self.state = self.next_state;
        self.next_state += 1;
        self.version += 1;
        self.redo.clear();
        let after: Vec<Sel> = ends.iter().map(|e| Sel::caret(*e)).collect();
        let now = Instant::now();
        // Typing in one go is undone in one go.
        let newline = changes.iter().any(|c| c.ins.contains('\n'));
        if let Some(last) = self.undo.last_mut()
            && kind != Kind::Other && last.kind == kind && !newline && last.after == before
            && now.duration_since(last.time).as_millis() < 900 && from != self.saved {
            last.changes.extend(changes);
            last.after = after;
            last.time = now;
            last.to = self.state;
        } else {
            self.undo.push(Step { changes, before: before.to_vec(), after, kind, time: now, from, to: self.state });
            if self.undo.len() > 2000 { self.undo.remove(0); }
        }
        ends
    }
    /// Makes the last change part of the one before, so that both are undone at once.
    pub fn join_last(&mut self) {
        if self.undo.len() < 2 || self.undo[self.undo.len() - 2].to != self.undo[self.undo.len() - 1].from { return; }
        let s = self.undo.pop().unwrap();
        let last = self.undo.last_mut().unwrap();
        last.changes.extend(s.changes);
        (last.after, last.to, last.time) = (s.after, s.to, s.time);
    }
    /// Records where the cursors ended up, when that isn't the end of the inserted text.
    pub fn set_after(&mut self, sels: &[Sel]) { if let Some(s) = self.undo.last_mut() { s.after = sels.to_vec(); } }

    /// Drops the undo history, for text nobody edits.
    pub fn forget(&mut self) { self.undo.clear(); self.redo.clear(); }
    pub fn undo(&mut self) -> Option<Vec<Sel>> {
        let mut s = self.undo.pop()?;
        for c in s.changes.iter().rev() { self.apply(c.at, c.ins.chars().count(), &c.del); }
        self.version += 1;
        self.state = s.from;
        s.kind = Kind::Other;
        let sels = s.before.clone();
        self.redo.push(s);
        Some(sels)
    }
    pub fn redo(&mut self) -> Option<Vec<Sel>> {
        let s = self.redo.pop()?;
        for c in &s.changes { self.apply(c.at, c.del.chars().count(), &c.ins); }
        self.version += 1;
        self.state = s.to;
        let sels = s.after.clone();
        self.undo.push(s);
        Some(sels)
    }
}

/// A run of one style. Colours are the theme's own.
#[derive(Clone, Copy, PartialEq)]
pub struct Span { pub len: u32, pub color: Hsla, pub italic: bool, pub bold: bool, pub underline: bool }

/// The state at the end of a line, and its colours. A line without any stays plain.
type Colored = (StateStack, Option<Rc<[Span]>>);

/// The brackets that nest. Where one is among them says what it is: a pair for every two, the closing one second.
const BRACKETS: &[u8; 8] = b"()[]{}<>";
/// What a part of a file is. Code inside a text, as in a template, is code.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Zone { Code, Comment, Text }
fn zone(scopes: &[&str]) -> Zone {
    for s in scopes.iter().rev() {
        if s.starts_with("meta.template.expression") || s.starts_with("meta.embedded") { return Zone::Code; }
        for w in s.split(['.', '-']) { match w { "comment" => return Zone::Comment, "string" | "regex" => return Zone::Text, _ => {} } }
    }
    Zone::Code
}
/// Whether brackets under these scopes nest: in a comment or a text they don't.
fn nests(scopes: &[&str]) -> bool {
    // An arrow, a shift, a tag, and the `x)` of a shell's `case` have no partner.
    if scopes.iter().any(|s| ["keyword.operator", "storage.type.function.arrow", "punctuation.definition.tag", "meta.brace.angle", "meta.scope.case-pattern"].iter().any(|p| s.starts_with(p))) { return false; }
    zone(scopes) == Zone::Code
}
/// Colours worked out line by line, and again only from an edit to where the state settles.
pub struct Syntax {
    session: Session,
    theme: Arc<Theme>,
    colors: Vec<Option<Hsla>>,
    states: Vec<StateStack>,
    spans: Vec<Option<Rc<[Span]>>>,
    /// Lines far below those, coloured by a guess until the reading gets there.
    guessed: HashMap<usize, Colored>,
    /// Lines whose colours are out of date. Lines past `states` have never been read.
    stale: BTreeSet<usize>,
    /// Lines longer than this stay plain. It drops in a file whose long lines are slow to colour.
    limit: usize,
    /// Processor time that slow lines have taken so far.
    slow: Duration,
    /// The kinds of brackets the language nests, a bit for each pair, and whether they do under each list of scopes.
    nest: u8,
    zones: HashMap<ScopeListId, bool>,
    /// The brackets of each line that was read: the byte it is at, times 8, and which it is.
    brackets: Vec<Box<[u32]>>,
    found: Vec<u32>,
    /// What is open where some of the lines start, so that it needn't be counted from the top.
    marks: Vec<(usize, Vec<u8>)>,
}

/// Leaves out the middle of words longer than any real one, and notes where and how much. Source maps and pictures
/// in base64 are such words, and a few KB of them can keep the patterns busy for seconds.
fn shorten(text: &mut String, cuts: &mut Vec<(usize, usize)>) {
    let (mut out, mut at, mut kept) = (String::new(), 0, 0);
    while at < text.len() {
        let n = text.as_bytes()[at..].iter().take_while(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'$')).count();
        if n > WORD * 2 {
            out.push_str(&text[kept..at + WORD]);
            cuts.push((out.len(), n - WORD * 2));
            kept = at + n - WORD;
        }
        at += n.max(1);
    }
    if kept > 0 { out.push_str(&text[kept..]); *text = out; }
}

/// Processor time this thread has used, so that a busy Mac doesn't make a line look slow.
#[cfg(windows)]
pub fn cpu() -> Duration {
    #[repr(C)]
    #[derive(Default)]
    struct Time { low: u32, high: u32 }
    #[link(name = "kernel32")]
    unsafe extern "system" { fn GetCurrentThread() -> isize; fn GetThreadTimes(t: isize, born: *mut Time, ended: *mut Time, kernel: *mut Time, user: *mut Time) -> i32; }
    let mut t: [Time; 4] = Default::default();
    let [a, b, k, u] = &mut t;
    // Safety: it only fills in the four times.
    unsafe { GetThreadTimes(GetCurrentThread(), a, b, k, u); }
    // They count in tenths of a microsecond.
    let n = |t: &Time| (t.high as u64) << 32 | t.low as u64;
    Duration::from_nanos((n(k) + n(u)) * 100)
}
/// Processor time this thread has used, so that a busy Mac doesn't make a line look slow.
#[cfg(unix)]
pub fn cpu() -> Duration {
    let mut t = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    // Safety: it only fills in `t`.
    unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut t); }
    Duration::new(t.tv_sec as u64, t.tv_nsec as u32)
}

impl Syntax {
    pub fn new(hl: &Highlighter, lang: &str, nest: u8, theme: Arc<Theme>) -> Option<Self> {
        Some(Syntax { session: hl.session(lang).ok()?, theme, colors: vec![], states: vec![], spans: vec![], guessed: HashMap::new(), stale: BTreeSet::new(), limit: LONG, slow: Duration::ZERO, nest, zones: HashMap::new(), brackets: vec![], found: vec![], marks: vec![] })
    }
    fn edited(&mut self, line: usize, gone: usize, came: usize) {
        self.guessed.clear();
        let n = self.states.len();
        if line >= n { return; }
        let cut = (line + 1 + gone).min(n);
        let fill = self.states[line].clone();
        self.states.splice(line + 1..cut, std::iter::repeat_n(fill, came));
        self.spans.splice(line + 1..cut, std::iter::repeat_n(None, came));
        self.brackets.splice(line + 1..cut, std::iter::repeat_n(Box::default(), came));
        self.marks.truncate(self.marks.partition_point(|m| m.0 <= line));
        let old = std::mem::take(&mut self.stale);
        self.stale = old.into_iter().filter_map(|l| if l <= line { Some(l) } else if l <= line + gone { None } else { Some(l - gone + came) }).collect();
        // The line after the edit had its state from a line that may be gone.
        self.stale.extend((line..=line + came + 1).filter(|l| *l < self.states.len()));
    }
    /// Colours everything up to `upto`, or stops at the deadline and gives false.
    pub fn ensure(&mut self, rope: &Rope, upto: usize, deadline: Instant) -> bool {
        let last = upto.min(rope.len_lines().saturating_sub(1));
        let mut any = false;
        loop {
            let i = self.stale.first().copied().unwrap_or(self.states.len());
            if i > last { return true; }
            if any && Instant::now() > deadline { return false; }
            any = true;
            let state = if i == 0 { self.session.initial_state() } else { self.states[i - 1].clone() };
            let (state, spans) = self.color(rope, i, state, i >= self.states.len());
            self.stale.remove(&i);
            if i < self.states.len() {
                let same = self.states[i] == state;
                (self.states[i], self.spans[i]) = (state, spans);
                if !same && i + 1 < self.states.len() { self.stale.insert(i + 1); }
                if *self.brackets[i] != *self.found { self.brackets[i] = self.found.as_slice().into(); self.marks.truncate(self.marks.partition_point(|m| m.0 <= i)); }
            } else { self.states.push(state); self.spans.push(spans); self.brackets.push(self.found.as_slice().into()); }
        }
    }
    /// Colours one line that begins in some state. `new` if this is the first time the reading comes by.
    fn color(&mut self, rope: &Rope, i: usize, state: StateStack, new: bool) -> Colored {
        let len = rope.line(i).len_bytes();
        self.found.clear();
        if len > self.limit { return (state, None); }
        let mut text = rope.line(i).to_string();
        if text.ends_with('\n') { text.pop(); }
        let from = (len > SHORT).then(cpu);
        let mut cuts = vec![];
        if len > WORD * 2 { shorten(&mut text, &mut cuts); }
        // Where something in the shortened line is in the real one.
        let real = |x: usize| { let x = x.min(text.len()); x + cuts.iter().filter(|c| c.0 <= x).map(|c| c.1).sum::<usize>() };
        let r = self.session.tokenize_line(&text, &state, i == 0, TokenizeOptions { max_line_length: Some(LONG) });
        let mut spans: Vec<Span> = Vec::with_capacity(r.tokens.len());
        for t in &r.tokens {
            if t.end <= t.start { continue; }
            for (k, c) in text.as_bytes()[t.start..t.end.min(text.len())].iter().enumerate() {
                let Some(b) = BRACKETS.iter().position(|b| b == c).filter(|b| self.nest >> (b / 2) & 1 == 1) else { continue };
                if *self.zones.entry(t.scopes).or_insert_with(|| nests(&self.session.scope_names(t.scopes))) { self.found.push((real(t.start + k) as u32) << 3 | b as u32); }
            }
            let st = self.session.style(&self.theme, t.scopes);
            let id = st.color.unwrap_or(self.theme.default_foreground_id());
            let ix = id.as_u32() as usize;
            if self.colors.len() <= ix { self.colors.resize(ix + 1, None); }
            let theme = &self.theme;
            let color = *self.colors[ix].get_or_insert_with(|| crate::theme::parse_color(theme.color(id)).unwrap_or(gpui::white()));
            let s = Span { len: (real(t.end) - real(t.start)) as u32, color, italic: st.font_style.is_italic(), bold: st.font_style.is_bold(), underline: st.font_style.is_underline() };
            match spans.last_mut() {
                Some(p) if (Span { len: s.len, ..*p }) == s => p.len += s.len,
                _ => spans.push(s),
            }
        }
        // A few slow lines are worth the wait. Thousands of them would take minutes, and so would one that is
        // slow again at every key pressed in it.
        if let Some(from) = from {
            let took = cpu() - from;
            let most = Duration::from_millis(if new { 10 } else { 50 });
            if took > most {
                if new { self.slow += took; }
                if !new || self.slow > Duration::from_secs(2) {
                    // The time can grow with the square of the length.
                    let fits = len as f64 * (most.as_secs_f64() / took.as_secs_f64()).sqrt();
                    self.limit = self.limit.min(fits as usize).max(SHORT);
                }
            }
        }
        (r.state, Some(spans.into()))
    }
    /// Whether it colours by this theme.
    pub fn wears(&self, t: &Arc<Theme>) -> bool { Arc::ptr_eq(&self.theme, t) }
    /// What the character before a place is part of. It counts as code where the reading hasn't got to yet, and in a very long line.
    pub fn zone(&mut self, rope: &Rope, at: usize) -> Zone {
        let line = rope.char_to_line(at);
        let to = rope.char_to_byte(at) - rope.line_to_byte(line);
        let l = rope.line(line);
        if to == 0 || l.len_bytes() > SHORT.min(self.limit) || line > self.states.len() || self.stale.range(..line).next().is_some() { return Zone::Code; }
        let state = match line { 0 => self.session.initial_state(), _ => self.states[line - 1].clone() };
        let text = l.to_string();
        let r = self.session.tokenize_line(text.trim_end_matches('\n'), &state, line == 0, TokenizeOptions { max_line_length: Some(LONG) });
        r.tokens.iter().find(|t| t.start < to && to <= t.end).map_or(Zone::Code, |t| zone(&self.session.scope_names(t.scopes)))
    }
    /// Gives lines colours before the reading gets there, so that the end of a big file isn't plain at first.
    /// They can be wrong inside a long comment or text, until it does. If it is nearly there, it is better to wait.
    pub fn guess(&mut self, rope: &Rope, lines: std::ops::RangeInclusive<usize>, deadline: Instant) {
        let from = *lines.start();
        let left = self.stale.range(..from).take(2000).count() + from.saturating_sub(self.states.len());
        if left < 2000 { return; }
        if self.guessed.len() > 5000 { self.guessed.clear(); }
        for i in *lines.start()..=(*lines.end()).min(rope.len_lines().saturating_sub(1)) {
            if self.guessed.contains_key(&i) || self.spans.get(i).is_some_and(Option::is_some) { continue; }
            let state = match self.guessed.get(&i.wrapping_sub(1)) { Some(g) => g.0.clone(), None => self.state_near(rope, i) };
            let c = self.color(rope, i, state, false);
            self.guessed.insert(i, c);
            if Instant::now() > deadline { return; }
        }
    }
    /// The likely state before a line, from the lines it is indented under: `class`, `fn` and `if`, and nothing in between.
    fn state_near(&mut self, rope: &Rope, line: usize) -> StateStack {
        let depth = |l: usize| { let mut n = 0; for c in rope.line(l).chars() { match c { ' ' | '\t' => n += 1, '\n' | '\r' => return None, _ => return Some(n) } } None };
        let mut now = (line..rope.len_lines()).take(100).find_map(depth).unwrap_or(0);
        let (mut state, mut above) = (self.session.initial_state(), vec![]);
        for l in (0..line).rev().take(20_000) {
            if now == 0 { break; }
            let Some(d) = depth(l).filter(|d| *d < now) else { continue };
            now = d;
            if let Some(s) = self.states.get(l).filter(|_| !self.stale.contains(&l)) { state = s.clone(); break; }
            above.push(l);
        }
        for l in above.into_iter().rev() { state = self.color(rope, l, state, false).0; }
        state
    }
    /// The brackets that are open where a line starts, outermost first. Nothing if the reading hasn't got there.
    pub fn open_at(&mut self, line: usize) -> Option<Vec<u8>> {
        if line > self.brackets.len() { return None; }
        let i = self.marks.partition_point(|m| m.0 <= line);
        let (mut l, mut open) = i.checked_sub(1).map_or_else(|| (0, vec![]), |i| self.marks[i].clone());
        while l < line {
            self.depths(l, &mut open, |_, _| {});
            l += 1;
            if l.is_multiple_of(1000) && self.marks.last().is_none_or(|m| m.0 < l) { self.marks.push((l, open.clone())); }
        }
        Some(open)
    }
    /// Goes through the brackets of a line that starts with `open`: the byte each is at, and how deep it is.
    /// One that closes nothing has no depth.
    pub fn depths(&self, line: usize, open: &mut Vec<u8>, mut each: impl FnMut(usize, Option<usize>)) {
        for b in self.brackets.get(line).into_iter().flatten() {
            let (at, pair) = ((b >> 3) as usize, (b >> 1 & 3) as u8);
            if b & 1 == 0 { each(at, Some(open.len())); open.push(pair); continue; }
            // It closes the nearest one of its kind, and with it any inside that were left open.
            match open.iter().rposition(|p| *p == pair) { Some(i) => { open.truncate(i); each(at, Some(i)); } None => each(at, None) }
        }
    }
    /// Whether every line has its colours.
    pub fn complete(&self, rope: &Rope) -> bool { self.stale.is_empty() && self.states.len() >= rope.len_lines() }
    pub fn line(&self, l: usize) -> Option<Rc<[Span]>> { match self.spans.get(l) { Some(Some(s)) => Some(s.clone()), _ => self.guessed.get(&l)?.1.clone() } }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn e(r: Range<usize>, s: &str) -> (Range<usize>, String) { (r, s.into()) }

    #[test]
    fn multi_edit_undo_redo() {
        let mut b = Buffer::new("one two three");
        let ends = b.edit(&[e(0..3, "1"), e(4..7, "22"), e(8..13, "")], &[Sel::caret(0)], Kind::Other);
        assert_eq!(b.rope.to_string(), "1 22 ");
        assert_eq!(ends, [1, 4, 5]);
        assert!(b.dirty());
        b.undo().unwrap();
        assert_eq!(b.rope.to_string(), "one two three");
        assert!(!b.dirty());
        b.redo().unwrap();
        assert_eq!(b.rope.to_string(), "1 22 ");
    }

    #[test]
    fn typing_joins_and_saving_splits() {
        let mut b = Buffer::new("");
        let mut sel = vec![Sel::caret(0)];
        for c in ["a", "b"] { let at = sel[0].head; sel = vec![Sel::caret(b.edit(&[e(at..at, c)], &sel, Kind::Type)[0])]; }
        b.mark_saved();
        sel = vec![Sel::caret(b.edit(&[e(2..2, "c")], &sel, Kind::Type)[0])];
        assert_eq!(sel[0].head, 3);
        b.undo();
        assert_eq!(b.rope.to_string(), "ab");
        assert!(!b.dirty());
        b.undo();
        assert_eq!(b.rope.to_string(), "");
        assert!(b.dirty());
    }

    #[test]
    fn line_ends_and_bom_survive() {
        let src = "\u{feff}a\r\nb\r\n";
        assert_eq!(Buffer::new(src).bytes(), src.as_bytes());
    }

    #[test]
    fn breaks_move_with_the_text() {
        let mut b = Buffer::new("a\nb\nc\nd\n");
        b.breaks = vec![Break::new(1), Break::new(3)];
        let at = |b: &Buffer| b.breaks.iter().map(|x| x.line).collect::<Vec<_>>();
        b.edit(&[e(0..0, "x\ny\n")], &[], Kind::Other);
        assert_eq!(at(&b), [3, 5]);
        b.undo();
        assert_eq!(at(&b), [1, 3]);
        // Enter at the end of a line leaves its breakpoint; at the start, takes it along.
        b.edit(&[e(3..3, "\n")], &[], Kind::Other);
        assert_eq!(at(&b), [1, 4]);
        b.undo();
        b.edit(&[e(2..2, "\n")], &[], Kind::Other);
        assert_eq!(at(&b), [2, 4]);
        b.undo();
        // Deleting the lines around it leaves one.
        b.edit(&[e(1..7, "")], &[], Kind::Other);
        assert_eq!(at(&b), [0]);
    }
    #[test]
    fn finds_conflicts() {
        let b = Buffer::new("x\n<<<<<<< HEAD\nmine\n=======\ntheirs\n>>>>>>> other\n=======\n<<<<<<< a\n1\n||||||| base\n0\n=======\n2\n>>>>>>> b\n<<<<<<<x\n");
        assert_eq!(b.conflicts(), vec![Conflict { start: 1, base: None, mid: 3, end: 5 }, Conflict { start: 7, base: Some(9), mid: 11, end: 13 }]);
        assert_eq!(b.slice(b.whole_lines(2..3)), "mine\n");
    }
    #[test]
    fn utf16_positions() {
        let b = Buffer::new("x\n😀é z");
        assert_eq!(b.to_lsp(b.at(1, 2)), (1, 3));
        assert_eq!(b.from_lsp(1, 3), b.at(1, 2));
        assert_eq!(b.from_lsp(0, 99), 1);
    }

    /// Colours after edits must be those of a fresh read, whatever the edits.
    #[test]
    fn colours_far_below_the_reading() {
        let hl = Highlighter::new().unwrap();
        let theme = hl.registry().theme("dark-plus").unwrap();
        let one = "class A {\n\tasync go(n: number) {\n\t\tif (n > 1) {\n\n\t\t\tconst s = `a ${n}`; // more\n\t\t\treturn { a: 1, b: 'two' };\n\t\t}\n\t}\n}\n";
        let mut b = Buffer::new(&one.repeat(400));
        let mut all = Syntax::new(&hl, "typescript", 15, theme.clone()).unwrap();
        assert!(all.ensure(&b.rope, usize::MAX - 1, Instant::now() + Duration::from_secs(60)));
        b.syntax = Syntax::new(&hl, "typescript", 15, theme);
        let s = b.syntax.as_mut().unwrap();
        s.ensure(&b.rope, 20, Instant::now() + Duration::from_secs(60));
        assert!(s.line(3000).is_none());
        // One starts in the middle of a function, and the next goes on from there.
        for r in [3001..=3040, 3041..=3060, 2990..=3010] { s.guess(&b.rope, r, Instant::now() + Duration::from_secs(60)); }
        for l in 2990..=3060 { assert!(s.line(l).is_some() && s.line(l) == all.line(l), "line {l}: {:?}", b.rope.line(l).to_string()); }
        assert!(s.line(2989).is_none() && s.states.len() < 100);
        s.guess(&b.rope, 1900..=1940, Instant::now() + Duration::from_secs(60));
        assert!(s.line(1900).is_none());
        // The text changed, so what was guessed may no longer be so.
        let at = b.at(3005, 0);
        b.edit(&[(at..at, "x".into())], &[], Kind::Type);
        assert!(b.syntax.as_ref().unwrap().line(3010).is_none());
        // Everything has been read, and then the whole text changes at once.
        let late = || Instant::now() + Duration::from_secs(60);
        b.syntax.as_mut().unwrap().ensure(&b.rope, usize::MAX - 1, late());
        b.edit(&[(0..b.len(), one.repeat(400))], &[], Kind::Other);
        let mut s = b.syntax.take().unwrap();
        assert!(s.line(3001).is_none());
        s.guess(&b.rope, 3001..=3040, late());
        for l in 3001..=3040 { assert!(s.line(l).is_some() && s.line(l) == all.line(l), "line {l}: {:?}", b.rope.line(l).to_string()); }
        assert!(s.ensure(&b.rope, usize::MAX - 1, late()));
        for l in 0..b.lines() { assert!(s.line(l) == all.line(l), "line {l}"); }
    }
    #[test]
    fn huge_files() {
        assert!(!Buffer::new(&"a\n".repeat(299_999)).huge());
        assert!(Buffer::new(&"a\n".repeat(300_000)).huge());
        assert!(Buffer::new(&"a".repeat((20 << 20) + 1)).huge());
    }
    #[test]
    fn indents() {
        let b = Buffer::new("  a\n\tb\n \tc d\n\n   \n  \u{a0} x\nz");
        let w: Vec<_> = (0..b.lines()).map(|l| b.indent_width(l, 4)).collect();
        assert_eq!(w, [Some(2), Some(4), Some(4), None, None, Some(2), Some(0)]);
        assert_eq!((b.indent(2).as_str(), b.indent(3).as_str(), b.indent(4).as_str()), (" \t", "", "   "));
    }
    /// webpack's `eval` modules: thousands of long lines, each with a source map in it.
    #[test]
    fn colours_around_very_long_words() {
        let hl = Highlighter::new().unwrap();
        let color = |text: &str| { let b = Buffer::new(text); let mut s = Syntax::new(&hl, "javascript", 15, hl.registry().theme("dark-plus").unwrap()).unwrap(); s.ensure(&b.rope, usize::MAX - 1, Instant::now() + Duration::from_secs(60)); s };
        let map = "eyJ2ZXJzaW9uIjozLCJmaWxlIjoi".repeat(100);
        let from = cpu();
        let s = color(&format!("eval(\"let é = 1;\\n//# {map}\\n\"); // {map} é\nlet b = 2;"));
        assert!(cpu() - from < Duration::from_secs(1), "{:?}", cpu() - from);
        let len = |l: usize, s: &Syntax| s.line(l).unwrap().iter().map(|x| x.len as usize).sum::<usize>();
        assert_eq!(len(0, &s), format!("eval(\"let é = 1;\\n//# {map}\\n\"); // {map} é").len(), "nothing is lost");
        // The same runs as with short words, only longer.
        let t = color("eval(\"let é = 1;\\n//# eyJ2\\n\"); // eyJ2 é\nlet b = 2;");
        let grew: Vec<u32> = s.line(0).unwrap().iter().zip(t.line(0).unwrap().iter()).map(|(a, b)| { assert!(a.color == b.color); a.len - b.len }).filter(|d| *d > 0).collect();
        assert_eq!((s.line(0).unwrap().len(), grew), (t.line(0).unwrap().len(), vec![map.len() as u32 - 4; 2]));
        assert!(s.line(1).unwrap().len() > 1);
    }
    #[test]
    fn brackets_know_how_deep_they_are() {
        let hl = Highlighter::new().unwrap();
        let theme = hl.registry().theme("dark-plus").unwrap();
        // Each bracket of the text with its depth, or `!` if it closes nothing.
        let show = |b: &Buffer, s: &mut Syntax, from: usize| {
            let mut open = s.open_at(from).unwrap();
            (from..b.lines()).map(|l| { let (t, mut o) = (b.line_text(l), String::new()); s.depths(l, &mut open, |at, d| { o.push(t.as_bytes()[at] as char); o += &d.map_or("!".into(), |d| d.to_string()); }); o }).collect::<Vec<_>>().join(" ")
        };
        let read = |lang: &str, nest: u8, t: &str| { let b = Buffer::new(t); let mut s = Syntax::new(&hl, lang, nest, theme.clone()).unwrap(); s.ensure(&b.rope, usize::MAX - 1, Instant::now() + Duration::from_secs(9)); show(&b, &mut s, 0) };
        assert_eq!(read("typescript", 15, "f(a[1], { b: (2) })"), "(0[1]1{1(2)2}1)0");
        // Not in a text or a comment, but in the code inside a text. An arrow and a comparison close nothing.
        assert_eq!(read("typescript", 15, "g(\")\", `(${h(1)}`) // )"), "(0{1(2)2}1)0");
        assert_eq!(read("typescript", 15, "const m: Map<string, X[]> = a < b ? c : () => d >> 1"), "<0[1]1>0(0)0");
        assert_eq!(read("typescript", 15, "f(]) }"), "(0]!)0}!");
        // One left open doesn't take the brackets around it along.
        assert_eq!(read("rust", 7, "f({ ( }) g()"), "(0{1(2}1)0(0)0");
        assert_eq!(read("json", 6, "{\"a(\": [1, {}]}"), "{0[1{2}2]1}0");
        // From any line, and again after an edit far above it.
        let text = format!("fn a() {{\n{}}}\n", "    b(c[0]);\n".repeat(2500));
        let mut b = Buffer::new(&text);
        b.syntax = Syntax::new(&hl, "rust", 7, theme.clone());
        let all = |b: &mut Buffer| { let mut s = b.syntax.take().unwrap(); s.ensure(&b.rope, usize::MAX - 1, Instant::now() + Duration::from_secs(9)); let r = (show(b, &mut s, 2499), show(b, &mut s, 2400).len(), s.marks.len()); b.syntax = Some(s); r };
        let (end, len, marks) = all(&mut b);
        assert_eq!((end.as_str(), marks), ("(1[2]2)1 (1[2]2)1 }0 ", 2));
        assert_eq!(b.syntax.as_mut().unwrap().open_at(2504), None);
        b.edit(&[(0..0, "{\n".into())], &[], Kind::Other);
        let (after, len2, _) = all(&mut b);
        assert_eq!((after.as_str(), len2), ("(2[3]3)2 (2[3]3)2 (2[3]3)2 }1 ", len + 9));
        b.undo();
        assert_eq!(all(&mut b).0, end);
    }
    #[test]
    fn knows_comments_and_texts() {
        let hl = Highlighter::new().unwrap();
        let theme = hl.registry().theme("dark-plus").unwrap();
        // What the character before each `¦` is part of: a comment, a text, or code.
        let at = |lang: &str, t: &str| {
            let b = Buffer::new(&t.replace('¦', ""));
            let mut s = Syntax::new(&hl, lang, 15, theme.clone()).unwrap();
            s.ensure(&b.rope, usize::MAX - 1, Instant::now() + Duration::from_secs(9));
            t.match_indices('¦').enumerate().map(|(n, (i, _))| match s.zone(&b.rope, t[..i].chars().count() - n) { Zone::Code => '.', Zone::Comment => '/', Zone::Text => '"' }).collect::<String>()
        };
        assert_eq!(at("typescript", "¦// on¦e\nlet é¦ = \"a¦b\"; // tw¦o\n/* x\n y¦ */ z¦"), "./.\"//.");
        assert_eq!(at("typescript", "`a¦ ${b¦} c¦`;¦ x = /a¦b/"), "\".\".\"");
        assert_eq!(at("json", "{\"a¦\": tr¦ue}"), "\".");
        assert_eq!(at("python", "\"\"\"a¦\n b¦\"\"\"\nc¦ # d¦"), "\"\"./");
        // A line whose start isn't known yet counts as code.
        let mut b = Buffer::new("a\nb // c\n");
        b.syntax = Syntax::new(&hl, "typescript", 15, theme.clone());
        let zone = |b: &mut Buffer, at| { let mut s = b.syntax.take().unwrap(); let z = s.zone(&b.rope, at); b.syntax = Some(s); z };
        assert_eq!(zone(&mut b, 8), Zone::Code);
        let mut s = b.syntax.take().unwrap(); s.ensure(&b.rope, 9, Instant::now() + Duration::from_secs(9)); b.syntax = Some(s);
        assert_eq!(zone(&mut b, 8), Zone::Comment);
        // The letter just typed.
        b.edit(&[(8..8, "d".into())], &[], Kind::Other);
        assert_eq!(zone(&mut b, 9), Zone::Comment);
        b.edit(&[(0..0, "/*".into())], &[], Kind::Other);
        assert_eq!((zone(&mut b, 3), zone(&mut b, 11)), (Zone::Comment, Zone::Code));
    }
    #[test]
    fn slow_lines_lose_their_colours() {
        let hl = Highlighter::new().unwrap();
        let mut b = Buffer::new(&"let b = 2;\n".repeat(3));
        let mut s = Syntax::new(&hl, "javascript", 15, hl.registry().theme("dark-plus").unwrap()).unwrap();
        // As if this file had used up its time already.
        s.slow = Duration::from_secs(3);
        // Words just short enough to be read whole.
        let line = format!("x = \"{}\";", (0..45).map(|i| format!("{i}{}", "eyJ2ZXJzaW9u".repeat(16))).collect::<Vec<_>>().join(" "));
        b.edit(&[e(0..0, &format!("{line}\n{line}\n"))], &[], Kind::Other);
        let far = Instant::now() + Duration::from_secs(60);
        while s.limit == LONG { let l = s.states.len(); s.ensure(&b.rope, l, far); if l > 3 { break; } }
        assert!(s.limit < LONG, "{} bytes", line.len());
        s.ensure(&b.rope, usize::MAX - 1, far);
        assert!(s.line(0).is_some() && s.line(1).is_none() && s.line(2).is_some_and(|x| x.len() > 1));
    }
    #[test]
    fn a_joined_change_is_undone_with_the_one_before() {
        let mut b = Buffer::new("<b>x</b>");
        b.join_last();
        b.edit(&[(2..2, "i".into())], &[], Kind::Other);
        b.edit(&[(7..8, "bi".into())], &[], Kind::Other);
        b.join_last();
        assert_eq!(b.rope.to_string(), "<bi>x</bi>");
        b.undo();
        assert_eq!(b.rope.to_string(), "<b>x</b>");
        assert!(!b.dirty());
        b.redo();
        assert_eq!(b.rope.to_string(), "<bi>x</bi>");
        // The first change has none before it to join.
        b.undo();
        b.edit(&[(0..0, "a".into())], &[], Kind::Other);
        b.join_last();
        b.undo();
        assert_eq!(b.rope.to_string(), "<b>x</b>");
    }
    #[test]
    fn long_lines_stay_plain() {
        let hl = Highlighter::new().unwrap();
        let mut b = Buffer::new(&format!("let a = 1;\n{}\nlet b = 2;\n", "x".repeat(LONG + 1)));
        assert!(b.long);
        let mut s = Syntax::new(&hl, "rust", 7, hl.registry().theme("dark-plus").unwrap()).unwrap();
        assert!(s.ensure(&b.rope, usize::MAX - 1, Instant::now() + std::time::Duration::from_secs(60)) && s.complete(&b.rope));
        assert!(s.line(0).is_some() && s.line(1).is_none() && s.line(2).is_some());
        b = Buffer::new("short\n");
        assert!(!b.long);
        b.edit(&[e(0..0, &"y".repeat(LONG))], &[], Kind::Other);
        assert!(b.long);
    }
    #[test]
    fn incremental_matches_fresh() {
        let hl = Highlighter::new().unwrap();
        let theme = hl.registry().theme("dark-plus").unwrap();
        let src = "fn main() {\n    let s = \"a\";\n    /* c\n    d */\n    println!(\"{s}\");\n}\nstruct A;\n";
        let mut b = Buffer::new(src);
        b.syntax = Syntax::new(&hl, "rust", 7, theme.clone());
        let far = Instant::now() + std::time::Duration::from_secs(60);
        let edits = [(12, 0, "/*"), (12, 2, ""), (3, 4, "x\ny\nz"), (0, 0, "\"\n\n"), (0, 3, ""), (20, 30, "\n"), (5, 1, "/*\n*/")];
        for (at, del, ins) in edits {
            let mut s = b.syntax.take().unwrap();
            assert!(s.ensure(&b.rope, usize::MAX - 1, far));
            b.syntax = Some(s);
            // An app that can't tell it has finished draws forever.
            assert!(b.syntax.as_ref().unwrap().complete(&b.rope));
            let del = del.min(b.len() - at);
            b.edit(&[e(at..at + del, ins)], &[], Kind::Other);
            let mut s = b.syntax.take().unwrap();
            assert!(!s.complete(&b.rope));
            s.ensure(&b.rope, usize::MAX - 1, far);
            let mut fresh = Syntax::new(&hl, "rust", 7, theme.clone()).unwrap();
            fresh.ensure(&b.rope, usize::MAX - 1, far);
            assert_eq!(s.states.len(), b.lines());
            for l in 0..b.lines() { assert!(s.line(l) == fresh.line(l), "line {l} after {ins:?}: {:?}", b.line_text(l)); }
            b.syntax = Some(s);
        }
    }
}
