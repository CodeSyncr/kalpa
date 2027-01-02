//! The text editor, and every other text field in the app: one view with three shapes.
use crate::{find::Want, anim::Spring, buffer::*, config::Settings, icons::icon, lsp, tailwind, theme::{self, LangRules, ui}};
use gpui::{prelude::*, *};
use serde_json::{Value, json};
use std::{cell::RefCell, collections::{BTreeSet, HashMap}, ops::Range, rc::Rc, time::{Duration, Instant}};

actions!(editor, [Left, Right, Up, Down, SelLeft, SelRight, SelUp, SelDown, WordLeft, WordRight, SelWordLeft, SelWordRight,
    Home, End, SelHome, SelEnd, DocStart, DocEnd, SelDocStart, SelDocEnd, PageUp, PageDown, SelPageUp, SelPageDown,
    Backspace, Delete, DeleteWord, DeleteWordRight, DeleteToStart, Newline, NewlineBelow, NewlineAbove, HardNewline, Tab, Outdent, Escape, SelectAll, Copy, Cut, Paste, Undo, Redo,
    ToggleComment, BlockComment, LineUp, LineDown, CopyLineUp, CopyLineDown, DeleteLine, NextMatch, AllMatches, CursorAbove, CursorBelow,
    Find, Replace, FindNext, FindPrev, Fold, Unfold, FoldAll, UnfoldAll, Definition, Complete, Hover, FormatDoc, FormatPart, WordWrap, SelectLine, JumpBracket, NextProblem, Rename, References, QuickFix, Signature, SortClasses, FixLint]);

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Mode { Full, Line, Auto }
#[derive(Clone, Debug)]
pub enum Event { Changed, Moved, Submit, Cancel, Up, Down, GoTo(Value), Focused, Rename, References, QuickFix, /// The margin was clicked beside a line.
    Break(usize), /// The file should be formatted, or only what is selected.
    Format(bool), BreakMenu(usize, Point<Pixels>) }

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Row { pub line: usize, pub start: usize, pub end: usize }

#[derive(Clone)]
pub struct Item { pub label: String, pub detail: String, pub kind: u64, pub insert: String, pub caret: Option<Range<usize>>, pub range: Option<Range<usize>>, pub extra: Vec<(Range<usize>, String)>, sort: String, /// As the server sent it, when it may still have imports to add.
    more: Option<Rc<Value>>, /// For the name of a colour.
    tint: Option<Hsla> }
struct Popup { all: Vec<Item>, shown: Vec<usize>, at: usize, scroll: UniformListScrollHandle, asked: Asked, part: bool }
/// Where suggestions were asked for: the start of the word, and how it read then.
#[derive(Clone)]
struct Asked { at: usize, word: String }
impl Asked {
    /// Whether an answer to it can be narrowed down to `word` at `at`.
    fn covers(&self, at: usize, word: &str) -> bool { self.at == at && word.starts_with(&self.word) }
}
/// The call around the cursor: its text, the argument being typed, and where the cursor was.
struct Sign { label: String, on: Range<usize>, about: String, at: usize }
/// How far back from the cursor to look for what it is in.
const BACK: usize = 5000;
/// The most matches that are marked in one file.
const SHOWN: usize = 20_000;
struct FindBar { query: Entity<Editor>, with: Entity<Editor>, replace: bool, case: bool, word: bool, regex: bool, hits: Vec<Range<usize>>, version: u64, bad: bool, _subs: Vec<Subscription> }

/// How one side of a comparison is drawn: what each line is (`+`, `-`, `/` for a gap, or a space), its number in the file, and the words that differ.
#[derive(Default, Debug, PartialEq)]
pub struct Sheet { pub kinds: Vec<char>, pub numbers: Vec<Option<usize>>, pub marks: Vec<(usize, Range<usize>)> }
/// Who last changed each line, as an index into the commits, for one version of the text.
pub struct Blame { pub version: u64, pub lines: Vec<u32>, pub notes: Vec<(String, SharedString)> }
/// Asks the debugger for a value; nothing comes back if it has none.
pub type Peek = Rc<dyn Fn(String) -> futures::channel::oneshot::Receiver<Option<String>>>;

struct Painted { bounds: Bounds<Pixels>, text_x: f32, first: usize, lines: Vec<(Row, ShapedLine, Vec<usize>)>, char_w: f32, line_h: f32, map: Option<(Bounds<Pixels>, f32)> }
#[derive(Clone, Copy, PartialEq)]
enum Drag { No, Text(u8, usize), Bar, Map }

pub struct Editor {
    pub focus: FocusHandle,
    pub buf: Rc<RefCell<Buffer>>,
    seen: u64,
    pub sels: Vec<Sel>,
    pub mode: Mode,
    pub placeholder: SharedString,
    pub masked_height: usize,
    pub read_only: bool,
    pub preview: bool,
    pub wrap: bool,
    pub scroll: Point<f32>,
    glide: Spring,
    tail: (Spring, Spring),
    follow: Option<bool>,
    rows: Option<Rc<Vec<Row>>>,
    rows_key: (u64, u32, u64),
    folds: BTreeSet<usize>,
    fold_gen: u64,
    pub tab: usize,
    pub spaces: bool,
    pub rules: Rc<LangRules>,
    pub diags: Vec<lsp::Diag>,
    pub hunks: Vec<(Range<usize>, char)>,
    pub sheet: Option<Rc<Sheet>>,
    pub blame: Option<Rc<Blame>>,
    /// The line the program is stopped at, and whether it is the innermost one.
    pub here: Option<(usize, bool)>,
    pub peek: Option<Peek>,
    conflicts: (u64, Rc<Vec<Conflict>>),
    margin: Option<usize>,
    pub server: Option<Rc<lsp::Server>>,
    /// A second server, for formatting and style.
    pub helper: Option<Rc<lsp::Server>>, /// Tailwind's server, and what the suggestions at the cursor are for if they are its own.
    pub wind: Option<Rc<lsp::Server>>, windy: Option<tailwind::Place>, tinting: Task<()>, /// ESLint's.
    pub lint: Option<Rc<lsp::Server>>,
    painted: Option<Painted>,
    drag: Drag,
    marked: Option<Range<usize>>,
    blink: bool,
    _blink: Option<Task<()>>,
    find: Option<FindBar>,
    popup: Option<Popup>,
    popup_seq: usize,
    /// The suggestions still on their way, and the number to call them off by.
    asking: Option<(Asked, i64, Rc<lsp::Server>)>,
    /// The server whose suggestions are taking a while.
    waiting: Option<&'static str>,
    hover: Option<(usize, String)>,
    sign: Option<Sign>,
    _hover: Option<Task<()>>,
    hover_at: Option<usize>,
    coloring: bool,
    snippets: Rc<Vec<(String, String, String)>>,
    /// Typed since the app last looked: what the comet watches.
    pub pulse: Instant,
}
impl EventEmitter<Event> for Editor {}
impl Focusable for Editor { fn focus_handle(&self, _: &App) -> FocusHandle { self.focus.clone() } }

fn class(c: char) -> u8 { if c.is_alphanumeric() || c == '_' { 0 } else if c.is_whitespace() { 1 } else { 2 } }

/// A line as drawn: tabs opened out, and where each character starts in it.
fn display(text: &str, tab: usize) -> (String, Vec<usize>) {
    let mut out = String::with_capacity(text.len());
    let mut map = Vec::with_capacity(text.len() + 1);
    let mut col = 0;
    for c in text.chars() {
        map.push(out.len());
        match c {
            '\t' => { let n = tab - col % tab; for _ in 0..n { out.push(' '); } col += n; }
            c if c.is_control() => { out.push('·'); col += 1; }
            c => { out.push(c); col += 1; }
        }
    }
    map.push(out.len());
    (out, map)
}

/// Indentation the file already uses.
fn guess_indent(buf: &Buffer) -> Option<(usize, bool)> {
    let (mut tabs, mut steps, mut last) = (0, HashMap::<usize, usize>::new(), 0usize);
    for l in 0..buf.lines().min(400) {
        let t: String = buf.rope.line(l).chars().take(400).collect();
        if t.trim().is_empty() { continue; }
        if t.starts_with('\t') { tabs += 1; continue; }
        let n = t.len() - t.trim_start_matches(' ').len();
        let d = n.abs_diff(last);
        if (2..=8).contains(&d) { *steps.entry(d).or_default() += 1; }
        last = n;
    }
    let best = steps.into_iter().max_by_key(|(d, n)| (*n, usize::MAX - d));
    match best { Some((d, n)) if n > tabs => Some((d, true)), _ if tabs > 0 => Some((4, false)), _ => None }
}

impl Editor {
    pub fn new(mode: Mode, buf: Rc<RefCell<Buffer>>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        cx.on_focus(&focus, window, |e: &mut Self, _, cx| { e.start_blink(cx); cx.emit(Event::Focused); }).detach();
        cx.on_blur(&focus, window, |e: &mut Self, _, cx| { e._blink = None; e.hush(); e.hover = None; e.sign = None; cx.notify(); }).detach();
        let set = Settings::get(cx);
        let mut spaces = set.bool("editor.insertSpaces", true);
        let mut tab = set.num("editor.tabSize", 4.).clamp(1., 16.) as usize;
        let wrap = mode == Mode::Auto || set.str("editor.wordWrap", "off") != "off";
        let lang = buf.borrow().lang.clone();
        if mode == Mode::Full && set.bool("editor.detectIndentation", true) {
            if let Some((t, s)) = guess_indent(&buf.borrow()) { tab = t; spaces = s; } else if lang == "go" || lang == "make" { spaces = false; }
        }
        let rules = if mode == Mode::Full { theme::rules(cx, &lang) } else { Default::default() };
        let snippets = if mode == Mode::Full { load_snippets(cx, &lang) } else { Default::default() };
        let version = buf.borrow().version;
        Editor { focus, buf, seen: version, sels: vec![Sel::caret(0)], mode, placeholder: "".into(), masked_height: 10, read_only: false, preview: false, wrap,
            scroll: point(0., 0.), glide: Spring::new(0., 26.), tail: (Spring::new(0., 24.), Spring::new(0., 24.)), follow: None, rows: None, rows_key: (u64::MAX, 0, 0), folds: Default::default(), fold_gen: 0,
            tab, spaces, rules, diags: vec![], hunks: vec![], sheet: None, blame: None, here: None, peek: None, conflicts: (u64::MAX, Default::default()), margin: None, server: None, helper: None, wind: None, windy: None, tinting: Task::ready(()), lint: None, painted: None, drag: Drag::No, marked: None, blink: true, _blink: None, find: None,
            popup: None, popup_seq: 0, asking: None, waiting: None, hover: None, sign: None, _hover: None, hover_at: None, coloring: false, snippets, pulse: Instant::now() }
    }
    pub fn field(mode: Mode, placeholder: &str, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut e = Self::new(mode, Rc::new(RefCell::new(Buffer::new(""))), window, cx);
        e.placeholder = placeholder.to_string().into();
        e
    }
    /// One of several fields that Tab goes through.
    pub fn stop(mut self) -> Self { self.focus = self.focus.tab_stop(true); self }
    pub fn text(&self) -> String { self.buf.borrow().rope.to_string() }
    pub fn set_text(&mut self, s: &str, cx: &mut Context<Self>) {
        let n = self.buf.borrow().len();
        self.change(vec![(0..n, s.into())], Kind::Other, cx);
    }
    pub fn head(&self) -> usize { self.sels.last().map_or(0, |s| s.head) }
    pub fn cursor(&self) -> (usize, usize) { self.buf.borrow().pos(self.head()) }
    pub fn selected(&self) -> String { let b = self.buf.borrow(); self.sels.iter().filter(|s| !s.is_empty()).map(|s| b.slice(s.range())).collect::<Vec<_>>().join("\n") }
    pub fn selected_len(&self) -> usize { self.sels.iter().map(|s| s.end() - s.start()).sum() }

    fn start_blink(&mut self, cx: &mut Context<Self>) {
        self.blink = true;
        self._blink = Some(cx.spawn(async move |this, cx| {
            // Rests lit after a while, so an idle window draws nothing.
            for _ in 0..40 {
                cx.background_executor().timer(Duration::from_millis(530)).await;
                if this.update(cx, |e, cx| { e.blink = !e.blink; cx.notify(); }).is_err() { return; }
            }
            let _ = this.update(cx, |e, cx| { e.blink = true; cx.notify(); });
        }));
        cx.notify();
    }

    // ---- moving ----

    pub fn select(&mut self, sels: Vec<Sel>, cx: &mut Context<Self>) {
        self.sels = sels;
        self.tidy();
        self.follow = Some(false);
        if self._blink.is_some() { self.start_blink(cx); }
        self.hover = None;
        if self.sign.as_ref().is_some_and(|s| self.buf.borrow().pos(s.at).0 != self.cursor().0) { self.sign = None; }
        cx.emit(Event::Moved);
        cx.notify();
    }
    pub fn go_to(&mut self, line: usize, col: usize, cx: &mut Context<Self>) {
        let at = self.buf.borrow().at(line, col);
        self.reveal_line(line);
        self.select(vec![Sel::caret(at)], cx);
        self.follow = Some(true);
    }
    /// Goes to something with a name, where a server says it begins. The cursor ends up on the name, so that it can be renamed or looked up from there.
    pub fn go_to_name(&mut self, from: (usize, usize), name: &str, cx: &mut Context<Self>) {
        let (l, c) = { let b = self.buf.borrow(); let a = b.from_lsp(from.0, from.1); b.pos(a + named_at(&b.slice(a..a + 2000), name)) };
        self.go_to(l, c, cx);
    }
    pub fn go_to_range(&mut self, r: Range<usize>, cx: &mut Context<Self>) {
        let line = self.buf.borrow().pos(r.end).0;
        self.reveal_line(line);
        self.select(vec![Sel::new(r.start, r.end)], cx);
        self.follow = Some(true);
    }
    /// Puts the cursors where an extension wants them. The view stays unless `show_line` follows.
    pub fn select_all_of(&mut self, v: Vec<Sel>, cx: &mut Context<Self>) { self.select(v, cx); }
    pub fn show_line(&mut self, line: usize, cx: &mut Context<Self>) { self.reveal_line(line); if self.cursor().0 == line { self.follow = Some(true); } cx.notify(); }
    fn reveal_line(&mut self, line: usize) {
        let hide: Vec<usize> = self.folds.iter().copied().filter(|f| line > *f && line <= self.fold_end(*f)).collect();
        for f in hide { self.folds.remove(&f); self.fold_gen += 1; }
    }
    /// Sorts, clamps and joins cursors that touch.
    fn tidy(&mut self) {
        let n = self.buf.borrow().len();
        for s in &mut self.sels { s.anchor = s.anchor.min(n); s.head = s.head.min(n); }
        if self.sels.len() < 2 { if self.sels.is_empty() { self.sels.push(Sel::caret(0)); } return; }
        self.sels.sort_by_key(|s| (s.start(), s.end()));
        let mut out: Vec<Sel> = Vec::with_capacity(self.sels.len());
        for s in self.sels.drain(..) {
            match out.last_mut() {
                Some(p) if s.start() < p.end() || s.start() == p.end() && (s.is_empty() || p.is_empty()) => {
                    let (a, b) = (p.start(), p.end().max(s.end()));
                    *p = if p.head < p.anchor && !p.is_empty() { Sel::new(b, a) } else { Sel::new(a, b) };
                }
                _ => out.push(s),
            }
        }
        self.sels = out;
    }
    fn shift(&mut self, extend: bool, cx: &mut Context<Self>, f: impl Fn(&Self, &Buffer, &Sel) -> (usize, Option<usize>)) {
        let v = { let b = self.buf.borrow(); self.sels.iter().map(|s| { let (h, goal) = f(self, &b, s); Sel { anchor: if extend { s.anchor } else { h }, head: h, goal } }).collect() };
        self.hush();
        self.select(v, cx);
    }
    fn left(b: &Buffer, at: usize) -> usize {
        // Steps over whole clusters, so an accent or emoji is one step.
        use unicode_segmentation::UnicodeSegmentation;
        let (l, c) = b.pos(at);
        if c == 0 { return at.saturating_sub(1); }
        let from = c.saturating_sub(32);
        let start = b.rope.line_to_char(l) + from;
        let s = b.slice(start..at);
        at - s.graphemes(true).next_back().map_or(1, |g| g.chars().count())
    }
    fn right(b: &Buffer, at: usize) -> usize {
        use unicode_segmentation::UnicodeSegmentation;
        if at >= b.len() { return b.len(); }
        let s = b.slice(at..at + 32);
        at + s.graphemes(true).next().map_or(1, |g| g.chars().count())
    }
    fn word_left(b: &Buffer, mut at: usize) -> usize {
        while at > 0 && b.char(at - 1).is_some_and(|c| class(c) == 1 && c != '\n') { at -= 1; }
        if at > 0 && b.char(at - 1) == Some('\n') { return at - 1; }
        if at == 0 { return 0; }
        let k = class(b.char(at - 1).unwrap());
        while at > 0 && b.char(at - 1).is_some_and(|c| class(c) == k) { at -= 1; }
        at
    }
    fn word_right(b: &Buffer, mut at: usize) -> usize {
        let n = b.len();
        if b.char(at) == Some('\n') { return at + 1; }
        while at < n && b.char(at).is_some_and(|c| class(c) == 1 && c != '\n') { at += 1; }
        let Some(k) = b.char(at).map(class) else { return at };
        while at < n && b.char(at).is_some_and(|c| class(c) == k && c != '\n') { at += 1; }
        at
    }
    fn word_at(b: &Buffer, at: usize) -> Range<usize> {
        let k = b.char(at).filter(|c| *c != '\n').map(class);
        let k = match k { Some(0) | None => 0, Some(_) if at > 0 && b.char(at - 1).is_some_and(|c| class(c) == 0) => 0, Some(k) => k };
        let (mut a, mut z) = (at, at);
        while a > 0 && b.char(a - 1).is_some_and(|c| class(c) == k && c != '\n') { a -= 1; }
        while b.char(z).is_some_and(|c| class(c) == k && c != '\n') { z += 1; }
        a..z
    }

    pub fn row_count(&self) -> usize { self.rows.as_ref().map_or_else(|| self.buf.borrow().lines(), |r| r.len()) }
    fn row(&self, i: usize) -> Row {
        match &self.rows { Some(r) => r[i.min(r.len() - 1)], None => { let b = self.buf.borrow(); let line = i.min(b.lines() - 1); Row { line, start: 0, end: b.line_len(line) } } }
    }
    fn row_of(&self, line: usize, col: usize) -> usize {
        match &self.rows { Some(r) => r.partition_point(|x| (x.line, x.start) <= (line, col)).saturating_sub(1), None => line }
    }
    fn vertical(&self, b: &Buffer, s: &Sel, by: isize) -> (usize, Option<usize>) {
        let (l, c) = b.pos(s.head);
        let i = self.row_of(l, c);
        let r = self.row(i);
        let goal = s.goal.unwrap_or_else(|| visual(b, r.line, r.start, c, self.tab));
        let to = i as isize + by;
        if to < 0 { return (0, Some(goal)); }
        if to as usize >= self.row_count() { return (b.len(), Some(goal)); }
        let r = self.row(to as usize);
        (b.at(r.line, unvisual(b, &r, goal, self.tab)), Some(goal))
    }
    fn page(&self) -> isize { self.painted.as_ref().map_or(20, |p| (f32::from(p.bounds.size.height) / p.line_h) as isize - 2).max(1) }
    fn home(&self, b: &Buffer, s: &Sel) -> usize {
        let (l, c) = b.pos(s.head);
        let r = self.row(self.row_of(l, c));
        if r.start > 0 { return b.at(l, r.start); }
        let ind = b.indent(l).chars().count();
        b.at(l, if c == ind { 0 } else { ind })
    }
    fn end_of(&self, b: &Buffer, s: &Sel) -> usize {
        let (l, c) = b.pos(s.head);
        let r = self.row(self.row_of(l, c));
        b.at(l, if r.end < b.line_len(l) { r.end - 1 } else { r.end })
    }

    // ---- changing ----

    /// Every change goes through here. Cursors land after each inserted text.
    pub fn change(&mut self, mut edits: Vec<(Range<usize>, String)>, kind: Kind, cx: &mut Context<Self>) {
        if self.read_only { return; }
        edits.sort_by_key(|(r, _)| (r.start, r.end));
        // Overlaps cannot happen with tidy cursors; a server's edits might.
        let mut last = 0;
        edits.retain(|(r, _)| { let ok = r.start >= last; if ok { last = r.end; } ok });
        if self.mode == Mode::Line { for (_, s) in &mut edits { *s = s.replace(['\n', '\r'], " "); } }
        self.shift_folds(&edits);
        let before = self.sels.clone();
        let ends = self.buf.borrow_mut().edit(&edits, &before, kind);
        self.sels = ends.into_iter().map(Sel::caret).collect();
        self.changed(cx);
    }
    fn shift_folds(&mut self, edits: &[(Range<usize>, String)]) {
        if self.folds.is_empty() || edits.is_empty() { return; }
        let b = self.buf.borrow();
        let (a, z) = (b.pos(edits[0].0.start).0, b.pos(edits.last().unwrap().0.end).0);
        let d: isize = edits.iter().map(|(r, s)| s.matches('\n').count() as isize - (b.pos(r.end).0 - b.pos(r.start).0) as isize).sum();
        drop(b);
        self.folds = std::mem::take(&mut self.folds).into_iter().filter_map(|f| if f < a { Some(f) } else if f > z { Some((f as isize + d) as usize) } else { None }).collect();
        self.fold_gen += 1;
    }
    fn changed(&mut self, cx: &mut Context<Self>) {
        self.seen = self.buf.borrow().version;
        self.preview = false;
        self.pulse = Instant::now();
        self.tidy();
        self.tint(Duration::from_millis(600), cx);
        self.follow = Some(false);
        self.hover = None;
        if self._blink.is_some() { self.start_blink(cx); }
        cx.emit(Event::Changed);
        cx.emit(Event::Moved);
        cx.notify();
    }
    fn put(&mut self, s: &str, kind: Kind, cx: &mut Context<Self>) { let e = self.sels.iter().map(|x| (x.range(), s.to_string())).collect(); self.change(e, kind, cx); }

    /// Text typed at the keyboard: closes brackets, and types over the ones it closed.
    pub fn type_text(&mut self, s: &str, cx: &mut Context<Self>) {
        let one = { let mut c = s.chars(); c.next().filter(|_| c.next().is_none()) };
        let auto = self.mode == Mode::Full && Settings::get(cx).str("editor.autoClosingBrackets", "languageDefined") != "never";
        if let Some(c) = one.filter(|_| auto) {
            let pairs = &self.rules.pairs;
            if let Some((_, close)) = pairs.iter().find(|p| p.0 == c).copied() {
                let b = self.buf.borrow();
                // Around a selection.
                if self.sels.iter().all(|s| !s.is_empty()) {
                    let e = self.sels.iter().map(|s| (s.range(), format!("{c}{}{close}", b.slice(s.range())))).collect();
                    drop(b);
                    let lens: Vec<usize> = self.sels.iter().map(|s| s.end() - s.start()).collect();
                    self.change(e, Kind::Other, cx);
                    let sels: Vec<Sel> = self.sels.iter().zip(lens).map(|(s, n)| Sel::new(s.head - 1 - n, s.head - 1)).collect();
                    self.buf.borrow_mut().set_after(&sels);
                    self.sels = sels;
                    return;
                }
                let over = c == close && self.sels.iter().all(|s| b.char(s.head) == Some(c));
                let room = self.sels.iter().all(|s| s.is_empty() && b.char(s.head).is_none_or(|n| n.is_whitespace() || ")]};,>".contains(n))
                    && (c != close || s.head == 0 || b.char(s.head - 1).is_none_or(|p| class(p) != 0 && p != c)));
                drop(b);
                if over { return self.shift(false, cx, |_, _, s| (s.head + 1, None)); }
                if room {
                    let e = self.sels.iter().map(|x| (x.range(), format!("{c}{close}"))).collect();
                    self.change(e, Kind::Other, cx);
                    for s in &mut self.sels { *s = Sel::caret(s.head - 1); }
                    let v = self.sels.clone();
                    self.buf.borrow_mut().set_after(&v);
                    self.suggest(c, cx);
                    return;
                }
            } else if pairs.iter().any(|p| p.1 == c) {
                let b = self.buf.borrow();
                let over = self.sels.iter().all(|s| s.is_empty() && b.char(s.head) == Some(c));
                // A closing bracket on a blank line goes back one level.
                let blank = "}])".contains(c) && self.sels.len() == 1 && { let (l, col) = b.pos(self.sels[0].head); let t = b.line_text(l); col > 0 && t.trim().is_empty() && col == t.chars().count() };
                drop(b);
                if over { return self.shift(false, cx, |_, _, s| (s.head + 1, None)); }
                if blank {
                    let b = self.buf.borrow();
                    let at = self.sels[0].head;
                    let n = if b.char(at - 1) == Some('\t') { 1 } else { self.tab.min(b.pos(at).1) };
                    drop(b);
                    return self.change(vec![(at - n..at, s.into())], Kind::Other, cx);
                }
            }
        }
        self.put(s, Kind::Type, cx);
        if let Some(c) = one { self.suggest(c, cx); }
    }
}

/// How many characters into a text a name stands, after `class` or below a decorator for instance. 0 when it isn't there.
/// Of `(*Server).Close` the last part counts.
fn named_at(text: &str, name: &str) -> usize {
    let short = name.rsplit(|c: char| class(c) != 0).find(|s| !s.is_empty()).unwrap_or(name);
    let alone = |i: usize| !text[..i].chars().next_back().is_some_and(|c| class(c) == 0) && !text[i + short.len()..].starts_with(|c| class(c) == 0);
    text.match_indices(short).find(|(i, _)| !short.is_empty() && alone(*i)).map_or(0, |(i, _)| text[..i].chars().count())
}
/// Column on screen of a character, and the character nearest a column, counting from a row's start.
fn visual(b: &Buffer, line: usize, from: usize, col: usize, tab: usize) -> usize {
    let mut v = 0;
    for c in b.rope.line(line).chars().skip(from).take(col.saturating_sub(from)) { v += if c == '\t' { tab - v % tab } else { 1 }; }
    v
}
fn unvisual(b: &Buffer, r: &Row, goal: usize, tab: usize) -> usize {
    let mut v = 0;
    let last = if r.end < b.line_len(r.line) { r.end - 1 } else { r.end };
    for (i, c) in b.rope.line(r.line).chars().enumerate().skip(r.start) {
        if v >= goal || i >= last { return i.min(last); }
        v += if c == '\t' { tab - v % tab } else { 1 };
    }
    last
}

/// Language snippets: name, prefix, body.
fn load_snippets(cx: &App, lang: &str) -> Rc<Vec<(String, String, String)>> {
    let mut v = vec![];
    for e in &cx.global::<crate::extensions::Installed>().0 {
        for s in e.contrib("snippets").iter().filter(|s| s["language"] == lang || s["language"] == "*") {
            let Some(Value::Object(m)) = s["path"].as_str().and_then(|p| crate::config::read_jsonc(&e.dir.join(p))) else { continue };
            for (name, d) in m {
                let body = match &d["body"] { Value::Array(a) => a.iter().filter_map(Value::as_str).collect::<Vec<_>>().join("\n"), Value::String(s) => s.clone(), _ => continue };
                let prefixes = match &d["prefix"] { Value::Array(a) => a.iter().filter_map(|x| x.as_str().map(String::from)).collect(), Value::String(s) => vec![s.clone()], _ => vec![] };
                for p in prefixes { v.push((name.clone(), p, body.clone())); }
            }
        }
    }
    Rc::new(v)
}
/// A snippet's plain text, and its first stop, with the text it suggests there.
pub fn expand_snippet(body: &str) -> (String, Range<usize>) {
    fn go(it: &mut std::iter::Peekable<std::str::Chars>, out: &mut String, stops: &mut Vec<(u32, usize, usize)>, nested: bool) {
        while let Some(c) = it.next() {
            match c {
                '\\' => if let Some(n) = it.next() { out.push(n); },
                '}' if nested => return,
                '$' => {
                    let brace = it.next_if_eq(&'{').is_some();
                    let mut name = String::new();
                    while let Some(n) = it.next_if(|n| n.is_ascii_alphanumeric() || *n == '_') { name.push(n); }
                    let stop = name.parse::<u32>().ok().map(|n| { stops.push((if n == 0 { u32::MAX } else { n }, out.chars().count(), out.chars().count())); stops.len() - 1 });
                    if !brace { continue; }
                    match it.next() {
                        Some(':') => go(it, out, stops, true),
                        Some('|') => { let mut first = true; for c in it.by_ref() { if c == '|' { break; } if c == ',' { first = false; } if first { out.push(c); } } it.next(); }
                        Some('}') | None => {}
                        Some(_) => { let mut depth = 1; for c in it.by_ref() { if c == '{' { depth += 1; } if c == '}' { depth -= 1; if depth == 0 { break; } } } }
                    }
                    if let Some(i) = stop { stops[i].2 = out.chars().count(); }
                }
                c => out.push(c),
            }
        }
    }
    let (mut out, mut stops) = (String::new(), vec![]);
    go(&mut body.chars().peekable(), &mut out, &mut stops, false);
    let n = out.chars().count();
    (out, stops.into_iter().min().map_or(n..n, |s| s.1..s.2))
}

/// How well `q` fits `s`, as letters in order. Higher is better; none if it doesn't fit.
pub fn fuzzy(q: &str, s: &str) -> Option<i32> {
    if q.is_empty() { return Some(0); }
    // Nearly always. A big project has very many names to go through on each key.
    if q.is_ascii() && s.is_ascii() { return fuzzy_ascii(q.as_bytes(), s.as_bytes()); }
    let (ql, sl): (Vec<char>, Vec<char>) = (q.to_lowercase().chars().collect(), s.chars().collect());
    let low: Vec<char> = s.to_lowercase().chars().collect();
    if low.len() != sl.len() { return s.to_lowercase().contains(&q.to_lowercase()).then_some(1); }
    let (mut i, mut score, mut prev) = (0, 0, usize::MAX - 1);
    for (j, c) in low.iter().enumerate() {
        if i < ql.len() && *c == ql[i] {
            let start = j == 0 || !sl[j - 1].is_alphanumeric() || (sl[j].is_uppercase() && sl[j - 1].is_lowercase());
            score += 1 + if prev + 1 == j { 6 } else { 0 } + if start { 5 } else { 0 } + if j == 0 { 4 } else { 0 };
            prev = j;
            i += 1;
        }
    }
    if i < ql.len() { return None; }
    if low.windows(ql.len()).any(|w| w == ql) { score += 12; }
    Some(score * 4 - (sl.len() as i32).min(80) / 4)
}

fn fuzzy_ascii(q: &[u8], s: &[u8]) -> Option<i32> {
    let (mut i, mut score, mut prev) = (0, 0, usize::MAX - 1);
    for (j, c) in s.iter().enumerate() {
        if i < q.len() && c.eq_ignore_ascii_case(&q[i]) {
            let start = j == 0 || !s[j - 1].is_ascii_alphanumeric() || (c.is_ascii_uppercase() && s[j - 1].is_ascii_lowercase());
            score += 1 + if prev + 1 == j { 6 } else { 0 } + if start { 5 } else { 0 } + if j == 0 { 4 } else { 0 };
            prev = j;
            i += 1;
        }
    }
    if i < q.len() { return None; }
    if s.windows(q.len()).any(|w| w.eq_ignore_ascii_case(q)) { score += 12; }
    Some(score * 4 - (s.len() as i32).min(80) / 4)
}

impl Editor {
    fn indent_unit(&self) -> String { if self.spaces { " ".repeat(self.tab) } else { "\t".into() } }
    /// The lines the cursors touch, each once.
    fn touched(&self) -> Vec<usize> {
        let b = self.buf.borrow();
        let mut v = vec![];
        for s in &self.sels {
            let (a, (mut z, zc)) = (b.pos(s.start()).0, b.pos(s.end()));
            if z > a && zc == 0 { z -= 1; }
            v.extend(a..=z);
        }
        v.dedup();
        v
    }
    /// Edits lines while keeping the cursors on the text they were on.
    fn edit_lines(&mut self, edits: Vec<(Range<usize>, String)>, cx: &mut Context<Self>) {
        if edits.is_empty() || self.read_only { return; }
        let map = |at: usize| {
            let mut d = 0isize;
            for (r, s) in &edits {
                let n = s.chars().count() as isize;
                if r.end <= at { d += n - r.len() as isize; } else if r.start < at { d += n.min((at - r.start) as isize) - (at - r.start) as isize; }
            }
            (at as isize + d) as usize
        };
        let sels: Vec<Sel> = self.sels.iter().map(|s| Sel::new(map(s.anchor), map(s.head))).collect();
        self.change(edits, Kind::Other, cx);
        self.buf.borrow_mut().set_after(&sels);
        self.sels = sels;
        self.tidy();
    }
    fn newline(&mut self, cx: &mut Context<Self>) {
        let unit = self.indent_unit();
        let mut back = vec![];
        let edits = {
            let b = self.buf.borrow();
            self.sels.iter().map(|s| {
                let (l, c) = b.pos(s.start());
                let t: String = b.line_text(l).chars().take(c).collect();
                let ind: String = t.chars().take_while(|c| *c == ' ' || *c == '\t').collect();
                if self.mode != Mode::Full { back.push(0); return (s.range(), "\n".into()); }
                let open = t.trim_end().chars().last();
                let deeper = open.is_some_and(|c| "{[(".contains(c)) || (open == Some(':') && self.buf.borrow().lang == "python");
                let close = b.char(s.end()).is_some_and(|n| matches!((open, n), (Some('{'), '}') | (Some('['), ']') | (Some('('), ')')));
                if deeper && close { let tail = format!("\n{ind}"); back.push(tail.chars().count()); (s.range(), format!("\n{ind}{unit}{tail}")) }
                else { back.push(0); (s.range(), format!("\n{ind}{}", if deeper { &unit } else { "" })) }
            }).collect()
        };
        self.change(edits, Kind::Other, cx);
        if self.sels.len() == back.len() {
            for (s, n) in self.sels.iter_mut().zip(back) { *s = Sel::caret(s.head - n); }
            let v = self.sels.clone();
            self.buf.borrow_mut().set_after(&v);
        }
    }
    fn indent(&mut self, out: bool, cx: &mut Context<Self>) {
        let unit = self.indent_unit();
        let edits = {
            let b = self.buf.borrow();
            self.touched().into_iter().filter_map(|l| {
                let at = b.at(l, 0);
                if !out { return (b.line_len(l) > 0).then(|| (at..at, unit.clone())); }
                let t = b.line_text(l);
                let n = if t.starts_with('\t') { 1 } else { t.chars().take_while(|c| *c == ' ').count().min(self.tab) };
                (n > 0).then(|| (at..at + n, String::new()))
            }).collect()
        };
        self.edit_lines(edits, cx);
    }
    fn on_tab(&mut self, _: &Tab, window: &mut Window, cx: &mut Context<Self>) {
        if self.popup.is_some() { return self.accept(cx); }
        if self.mode != Mode::Full { if self.focus.tab_stop { window.focus_next(cx); } return; }
        let multi = { let b = self.buf.borrow(); self.sels.iter().any(|s| b.pos(s.start()).0 != b.pos(s.end()).0) };
        if multi { return self.indent(false, cx); }
        let edits = {
            let b = self.buf.borrow();
            self.sels.iter().map(|s| { let (l, c) = b.pos(s.start()); (s.range(), if self.spaces { " ".repeat(self.tab - visual(&b, l, 0, c, self.tab) % self.tab) } else { "\t".into() }) }).collect()
        };
        self.change(edits, Kind::Other, cx);
    }
    fn erase(&mut self, cx: &mut Context<Self>, f: impl Fn(&Self, &Buffer, usize) -> Range<usize>) {
        let edits = { let b = self.buf.borrow(); let mut last = 0; self.sels.iter().map(|s| {
            let r = if s.is_empty() { f(self, &b, s.head) } else { s.range() };
            let r = r.start.max(last).min(r.end)..r.end; last = r.end; (r, String::new())
        }).collect() };
        self.change(edits, Kind::Delete, cx);
        if self.sels.len() > 1 || !self.keep_up(cx) { self.hush(); }
        if self.sign.is_some() { self.signature(cx); }
    }
    fn backspace(&mut self, _: &Backspace, _: &mut Window, cx: &mut Context<Self>) {
        self.erase(cx, |e, b, at| {
            if at == 0 { return 0..0; }
            // An empty pair goes together.
            if e.mode == Mode::Full && let (Some(p), Some(n)) = (b.char(at - 1), b.char(at)) && e.rules.pairs.contains(&(p, n)) { return at - 1..at + 1; }
            let (l, c) = b.pos(at);
            if e.mode == Mode::Full && e.spaces && c > 1 && b.rope.line(l).chars().take(c).all(|c| c == ' ') { let n = (c - 1) % e.tab + 1; return at - n..at; }
            Self::left(b, at)..at
        });
    }
    fn line_ranges(&self) -> Vec<(usize, usize)> {
        let mut v: Vec<(usize, usize)> = vec![];
        for l in self.touched() { match v.last_mut() { Some((_, z)) if *z + 1 == l => *z = l, _ => v.push((l, l)) } }
        v
    }
    fn move_lines(&mut self, down: bool, cx: &mut Context<Self>) {
        let groups = self.line_ranges();
        let (edits, sels) = {
            let b = self.buf.borrow();
            if groups.iter().any(|(a, z)| if down { z + 1 >= b.lines() } else { *a == 0 }) { return; }
            let mut edits = vec![];
            let mut moved = HashMap::new();
            for (a, z) in &groups {
                // Swap the block with its neighbour, as one edit.
                let (from, to) = if down { (*a, z + 1) } else { (a - 1, *z) };
                let mut t: Vec<String> = (from..=to).map(|l| b.line_text(l)).collect();
                if down { t.rotate_right(1); } else { t.rotate_left(1); }
                edits.push((b.at(from, 0)..b.at(to, usize::MAX), t.join("\n")));
                let other = if down { b.line_len(z + 1) + 1 } else { b.line_len(a - 1) + 1 } as isize;
                for l in *a..=*z { moved.insert(l, if down { other } else { -other }); }
            }
            let sels: Vec<Sel> = self.sels.iter().map(|s| { let d = moved.get(&b.pos(s.start()).0).copied().unwrap_or(0); Sel::new((s.anchor as isize + d) as usize, (s.head as isize + d) as usize) }).collect();
            (edits, sels)
        };
        self.change(edits, Kind::Other, cx);
        self.buf.borrow_mut().set_after(&sels);
        self.sels = sels;
        self.tidy();
    }
    fn copy_lines(&mut self, down: bool, cx: &mut Context<Self>) {
        let old = self.sels.clone();
        let (edits, shift) = {
            let b = self.buf.borrow();
            let g = self.line_ranges();
            let e: Vec<_> = g.iter().map(|(a, z)| { let t = b.slice(b.at(*a, 0)..b.at(*z, usize::MAX)); let at = b.at(*z, usize::MAX); (at..at, format!("\n{t}")) }).collect();
            let n: Vec<usize> = e.iter().map(|x| x.1.chars().count()).collect();
            (e, old.iter().map(|s| { let i = g.iter().position(|(a, z)| (*a..=*z).contains(&b.pos(s.start()).0)).unwrap_or(0); n[..i + down as usize].iter().sum::<usize>() }).collect::<Vec<_>>())
        };
        self.change(edits, Kind::Other, cx);
        let sels: Vec<Sel> = old.iter().zip(shift).map(|(s, d)| Sel::new(s.anchor + d, s.head + d)).collect();
        self.buf.borrow_mut().set_after(&sels);
        self.sels = sels;
        self.tidy();
    }
    fn delete_lines(&mut self, cx: &mut Context<Self>) {
        let edits = {
            let b = self.buf.borrow();
            self.line_ranges().into_iter().map(|(a, z)| {
                let r = if z + 1 < b.lines() { b.at(a, 0)..b.at(z + 1, 0) } else { b.at(a, 0).saturating_sub(1)..b.len() };
                (r, String::new())
            }).collect()
        };
        self.change(edits, Kind::Other, cx);
    }
    fn toggle_comment(&mut self, _: &ToggleComment, _: &mut Window, cx: &mut Context<Self>) {
        let rules = self.rules.clone();
        let edits = {
            let b = self.buf.borrow();
            let lines: Vec<usize> = { let t = self.touched(); let full: Vec<_> = t.iter().copied().filter(|l| !b.line_text(*l).trim().is_empty()).collect(); if full.is_empty() { t } else { full } };
            let ind = |l: usize| b.line_text(l).chars().take_while(|c| c.is_whitespace()).count();
            let Some(mark) = rules.line.clone() else {
                let Some((o, c)) = rules.block.clone() else { return };
                let e = lines.iter().flat_map(|l| {
                    let t = b.line_text(*l); let (a, z) = (b.at(*l, ind(*l)), b.at(*l, t.trim_end().chars().count()));
                    let body = t.trim();
                    if body.starts_with(&o) && body.ends_with(&c) && body.len() >= o.len() + c.len() {
                        let inner = body[o.len()..body.len() - c.len()].trim().to_string();
                        vec![(a..z, inner)]
                    } else { vec![(a..z, format!("{o} {body} {c}"))] }
                }).collect();
                drop(b);
                return self.edit_lines(e, cx);
            };
            let n = mark.chars().count();
            if lines.iter().all(|l| b.line_text(*l).trim_start().starts_with(&mark)) {
                lines.iter().map(|l| { let a = b.at(*l, ind(*l)); let sp = (b.char(a + n) == Some(' ')) as usize; (a..a + n + sp, String::new()) }).collect()
            } else {
                let at = lines.iter().map(|l| ind(*l)).min().unwrap_or(0);
                lines.iter().map(|l| { let a = b.at(*l, at); (a..a, format!("{mark} ")) }).collect::<Vec<_>>()
            }
        };
        self.edit_lines(edits, cx);
    }
    fn block_comment(&mut self, _: &BlockComment, _: &mut Window, cx: &mut Context<Self>) {
        let Some((o, c)) = self.rules.block.clone() else { return };
        let e = { let b = self.buf.borrow(); self.sels.iter().map(|s| { let t = b.slice(s.range()); let i = t.trim();
            (s.range(), match i.strip_prefix(&o).and_then(|t| t.strip_suffix(&c)) { Some(t) => t.trim().into(), None => format!("{o} {t} {c}") }) }).collect() };
        self.change(e, Kind::Other, cx);
    }

    fn next_match(&mut self, all: bool, cx: &mut Context<Self>) {
        let mut sels = self.sels.clone();
        let add = {
            let b = self.buf.borrow();
            if sels.iter().any(Sel::is_empty) {
                for s in &mut sels { if s.is_empty() { let r = Self::word_at(&b, s.head); *s = Sel::new(r.start, r.end); } }
                all
            } else { true }
        };
        if add {
            let b = self.buf.borrow();
            let last = *sels.last().unwrap();
            let q = b.slice(last.range());
            if q.is_empty() { return; }
            let (text, n) = (b.rope.to_string(), q.chars().count());
            let hits: Vec<usize> = text.match_indices(&q).map(|(i, _)| b.rope.byte_to_char(i)).collect();
            if all { sels = hits.into_iter().map(|h| Sel::new(h, h + n)).collect(); }
            else {
                let taken = |h: &usize| sels.iter().any(|s| *h < s.end() && h + n > s.start());
                let next = hits.iter().find(|h| **h >= last.end() && !taken(h)).or_else(|| hits.iter().find(|h| !taken(h))).copied();
                if let Some(h) = next { sels.push(Sel::new(h, h + n)); }
            }
        }
        // Keep the newest last while it is on screen: `tidy` sorts, so follow it here.
        let head = sels.last().map(|s| s.head);
        self.select(sels, cx);
        if let (Some(h), false) = (head, all) { self.show(h); }
    }
    fn show(&mut self, at: usize) {
        let (l, c) = self.buf.borrow().pos(at);
        self.reveal_line(l);
        let row = self.row_of(l, c);
        let Some(p) = &self.painted else { return };
        let (h, y) = (f32::from(p.bounds.size.height), row as f32 * p.line_h);
        if y < self.scroll.y || y > self.scroll.y + h - p.line_h * 2. { self.follow = None; self.glide.value = self.scroll.y; self.glide.to((y - h / 2.).max(0.)); }
    }
    fn add_caret(&mut self, by: isize, cx: &mut Context<Self>) {
        let mut v = self.sels.clone();
        let more: Vec<Sel> = { let b = self.buf.borrow(); v.iter().map(|s| { let (h, g) = self.vertical(&b, s, by); Sel { anchor: h, head: h, goal: g } }).collect() };
        v.extend(more);
        self.select(v, cx);
    }

    fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) { self.to_clipboard(cx); }
    fn to_clipboard(&mut self, cx: &mut Context<Self>) -> bool {
        // With nothing selected, the whole line, as VS Code does.
        if self.sels.iter().all(Sel::is_empty) {
            if self.mode != Mode::Full { return false; }
            let t: String = { let b = self.buf.borrow(); self.touched().iter().map(|l| b.line_text(*l) + "\n").collect() };
            cx.write_to_clipboard(ClipboardItem::new_string_with_metadata(t, "line".into()));
            return true;
        }
        cx.write_to_clipboard(ClipboardItem::new_string(self.selected()));
        false
    }
    fn cut(&mut self, _: &Cut, _: &mut Window, cx: &mut Context<Self>) {
        if self.to_clipboard(cx) { self.delete_lines(cx); } else if self.sels.iter().any(|s| !s.is_empty()) { self.put("", Kind::Other, cx); }
    }
    fn paste(&mut self, _: &Paste, _: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = cx.read_from_clipboard() else { return };
        let Some(t) = item.text() else { return };
        let whole = item.metadata().is_some_and(|m| m == "line");
        if whole && self.sels.iter().all(Sel::is_empty) {
            let e = { let b = self.buf.borrow(); self.touched().into_iter().map(|l| (b.at(l, 0)..b.at(l, 0), t.clone())).collect() };
            return self.edit_lines(e, cx);
        }
        let lines: Vec<&str> = t.lines().collect();
        if self.sels.len() > 1 && lines.len() == self.sels.len() {
            let e = self.sels.iter().zip(lines).map(|(s, l)| (s.range(), l.to_string())).collect();
            return self.change(e, Kind::Other, cx);
        }
        self.put(&t, Kind::Other, cx);
    }
    fn undo(&mut self, _: &Undo, _: &mut Window, cx: &mut Context<Self>) { self.hush(); self.sign = None; let s = self.buf.borrow_mut().undo(); if let Some(s) = s { self.sels = s; self.folds.clear(); self.fold_gen += 1; self.changed(cx); } }
    fn redo(&mut self, _: &Redo, _: &mut Window, cx: &mut Context<Self>) { self.hush(); self.sign = None; let s = self.buf.borrow_mut().redo(); if let Some(s) = s { self.sels = s; self.folds.clear(); self.fold_gen += 1; self.changed(cx); } }

    /// Puts new text in from the disk, touching only what differs, so cursors and undo survive.
    pub fn reload(&mut self, text: &str, cx: &mut Context<Self>) {
        let ro = std::mem::take(&mut self.read_only);
        let scroll = self.scroll;
        self.become_text(text, cx);
        self.read_only = ro;
        self.scroll = scroll;
        self.follow = None;
        self.buf.borrow_mut().mark_saved();
        cx.emit(Event::Moved);
    }
    /// Makes the text into another one, line by line, so that cursors stay where they belong.
    pub fn become_text(&mut self, text: &str, cx: &mut Context<Self>) {
        let fresh = Buffer::new(text);
        let edits = {
            let b = self.buf.borrow();
            let (a, z) = (b.rope.to_string(), fresh.rope.to_string());
            let d = similar::TextDiff::configure().timeout(Duration::from_millis(200)).diff_lines(&a, &z);
            let old: Vec<&str> = d.old_slices().to_vec();
            let new: Vec<&str> = d.new_slices().to_vec();
            let mut starts = vec![0]; for s in &old { starts.push(starts.last().unwrap() + s.chars().count()); }
            d.ops().iter().filter(|o| o.tag() != similar::DiffTag::Equal).map(|o| (starts[o.old_range().start]..starts[o.old_range().end], new[o.new_range()].concat())).collect::<Vec<_>>()
        };
        self.apply(edits, cx);
    }

    // ---- folding ----

    fn indent_of(b: &Buffer, l: usize, tab: usize) -> Option<usize> { b.indent_width(l, tab) }
    fn fold_end(&self, l: usize) -> usize {
        let b = self.buf.borrow();
        let Some(base) = Self::indent_of(&b, l, self.tab) else { return l };
        let mut end = l;
        for i in l + 1..b.lines() { match Self::indent_of(&b, i, self.tab) { Some(n) if n > base => end = i, Some(_) => break, None => {} } }
        end
    }
    fn foldable(&self, b: &Buffer, l: usize) -> bool {
        let Some(base) = Self::indent_of(b, l, self.tab) else { return false };
        (l + 1..b.lines().min(l + 20)).find_map(|i| Self::indent_of(b, i, self.tab)).is_some_and(|n| n > base)
    }
    fn toggle_fold(&mut self, l: usize, cx: &mut Context<Self>) {
        if !self.folds.remove(&l) {
            let end = self.fold_end(l);
            if end == l { return; }
            self.folds.insert(l);
            let b = self.buf.borrow();
            let at = b.at(l, usize::MAX);
            for s in &mut self.sels { if (l + 1..=end).contains(&b.pos(s.head).0) { *s = Sel::caret(at); } }
        }
        self.fold_gen += 1;
        cx.notify();
    }
    fn fold_all(&mut self, on: bool, cx: &mut Context<Self>) {
        self.folds.clear();
        if on { let b = self.buf.borrow(); let v: Vec<usize> = (0..b.lines()).filter(|l| Self::indent_of(&b, *l, self.tab) == Some(0) && self.foldable(&b, *l)).collect(); drop(b); self.folds.extend(v); }
        self.fold_gen += 1;
        self.tidy();
        cx.notify();
    }
    /// The rows to draw, when they aren't simply the lines.
    fn layout_rows(&mut self, width: f32, char_w: f32, font: &Font, size: Pixels, window: &Window) {
        if !self.wrap && self.folds.is_empty() && !self.buf.borrow().long { self.rows = None; self.rows_key.0 = u64::MAX; return; }
        let b = self.buf.borrow();
        let key = (b.version, if self.wrap || b.long { width as u32 } else { 0 }, self.fold_gen);
        if self.rows.is_some() && self.rows_key == key { return; }
        let ends: HashMap<usize, usize> = self.folds.iter().map(|f| (*f, self.fold_end(*f))).collect();
        let cols = ((width / char_w) as usize).max(8);
        let (mut v, mut l, n) = (vec![], 0, b.lines());
        while l < n {
            let len = b.line_len(l);
            if !self.wrap && len <= LONG { v.push(Row { line: l, start: 0, end: len }); }
            else if len > LONG {
                // Read a row at a time: a copy of the whole line can be tens of megabytes.
                let (line, mut a) = (b.rope.line(l), 0);
                while len - a > cols {
                    let back = line.slice(a..a + cols).chars_at(cols).reversed().position(|c| c.is_whitespace() || c == '-').unwrap_or(0);
                    v.push(Row { line: l, start: a, end: a + cols - back });
                    a += cols - back;
                }
                v.push(Row { line: l, start: a, end: len });
            }
            else {
                let text = b.line_text(l);
                let chars: Vec<char> = text.chars().collect();
                // Prose is measured; code is a grid, so counting is enough.
                let shaped = (self.mode == Mode::Auto && len > 0).then(|| { let (s, m) = display(&text, self.tab); (window.text_system().shape_line(s.clone().into(), size, &[run(s.len(), font, white())], None), m) });
                let x = |i: usize| shaped.as_ref().map_or(0., |(s, m)| f32::from(s.x_for_index(m[i])));
                let mut a = 0;
                loop {
                    let fits = |i: usize| if shaped.is_some() { x(i) - x(a) <= width - 2. } else { i - a <= cols };
                    let mut z = a;
                    while z < len && fits(z + 1) { z += 1; }
                    if z >= len { v.push(Row { line: l, start: a, end: len }); break; }
                    if z == a { z = a + 1; }
                    let cut = (a + 1..=z).rev().find(|i| chars[i - 1].is_whitespace() || chars[i - 1] == '-').unwrap_or(z);
                    v.push(Row { line: l, start: a, end: cut });
                    a = cut;
                }
            }
            l = ends.get(&l).map_or(l, |e| *e) + 1;
        }
        drop(b);
        self.rows = Some(Rc::new(v));
        self.rows_key = key;
    }
}
/// The link at a place in a line: a file, as what a language server would say, or an address on the web.
fn link(t: &str, at: usize) -> Option<Result<Value, String>> {
    let t: Vec<char> = t.chars().collect();
    let solid = |c: &&char| !c.is_whitespace() && !matches!(c, '"' | '<' | '>');
    let at = at.min(t.len());
    let (a, z) = (at - t[..at].iter().rev().take_while(solid).count(), at + t[at..].iter().take_while(solid).count());
    let w: String = t[a..z].iter().collect();
    let w = &w[["file://", "https://", "http://"].iter().find_map(|k| w.find(k))?..];
    let Some(f) = w.strip_prefix("file://") else { return Some(Err(w.trim_end_matches([')', '.', ',', ';', ':']).into())) };
    // A line, and maybe a column, can follow: `#12`, `#L12,5` or `:12:5`.
    let (f, n) = match f.split_once('#') { Some((f, n)) => (f, n.to_string()), None => { let p = f.trim_end_matches(|c: char| c.is_ascii_digit() || c == ':'); (p, f[p.len()..].to_string()) } };
    let mut n = n.split(|c: char| !c.is_ascii_digit()).filter_map(|n| n.parse::<usize>().ok());
    let p = json!({"line": n.next().unwrap_or(1).max(1) - 1, "character": n.next().unwrap_or(1).max(1) - 1});
    Some(Ok(json!({"uri": format!("file://{f}"), "range": {"start": p, "end": p}})))
}
/// Gives parts of a line another look over the one it has. The parts are in order.
fn over<T>(runs: Vec<TextRun>, parts: &[(Range<usize>, T)], look: impl Fn(&mut TextRun, &T)) -> Vec<TextRun> {
    let mut out = Vec::with_capacity(runs.len() + parts.len() * 2);
    let (mut at, mut k) = (0, 0);
    for r in runs {
        let end = at + r.len;
        while at < end {
            while parts.get(k).is_some_and(|p| p.0.end <= at) { k += 1; }
            let (to, part) = match parts.get(k) { Some(p) if p.0.start <= at => (p.0.end.min(end), Some(p)), Some(p) => (p.0.start.min(end), None), None => (end, None) };
            let mut r = TextRun { len: to - at, ..r.clone() };
            if let Some(p) = part { look(&mut r, &p.1); }
            out.push(r);
            at = to;
        }
    }
    out
}
fn run(len: usize, font: &Font, color: Hsla) -> TextRun { TextRun { len, font: font.clone(), color, background_color: None, underline: None, strikethrough: None } }

// ---- find, completion, hover ----

impl Editor {
    fn open_find(&mut self, replace: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.mode != Mode::Full { return; }
        let sel = self.selected();
        let seed = if sel.contains('\n') { String::new() } else { sel };
        if self.find.is_none() {
            let query = cx.new(|cx| Editor::field(Mode::Line, "Find", window, cx).stop());
            let with = cx.new(|cx| Editor::field(Mode::Line, "Replace", window, cx).stop());
            let subs = vec![
                cx.subscribe_in(&query, window, |e, _, ev, w, cx| match ev { Event::Changed => { e.refind(cx); e.step_find(0, cx); } Event::Submit => e.step_find(1, cx), Event::Cancel => e.close_find(w, cx), _ => {} }),
                cx.subscribe_in(&with, window, |e, _, ev, w, cx| match ev { Event::Submit => e.replace_one(cx), Event::Cancel => e.close_find(w, cx), _ => {} }),
            ];
            self.find = Some(FindBar { query, with, replace, case: false, word: false, regex: false, hits: vec![], version: u64::MAX, bad: false, _subs: subs });
        }
        let f = self.find.as_mut().unwrap();
        f.replace |= replace;
        let q = f.query.clone();
        q.update(cx, |q, cx| { if !seed.is_empty() { q.set_text(&seed, cx); } let n = q.buf.borrow().len(); q.sels = vec![Sel::new(0, n)]; });
        window.focus(&q.read(cx).focus.clone(), cx);
        self.refind(cx);
        cx.notify();
    }
    /// Whether the bar for finding text covers the top right corner.
    pub fn finding(&self) -> bool { self.find.is_some() }
    fn close_find(&mut self, window: &mut Window, cx: &mut Context<Self>) { self.find = None; window.focus(&self.focus, cx); cx.notify(); }
    fn refind(&mut self, cx: &mut Context<Self>) {
        let Some(f) = &mut self.find else { return };
        let q = f.query.read(cx).text();
        let b = self.buf.borrow();
        f.version = b.version;
        f.hits.clear();
        f.bad = false;
        if !q.is_empty() {
            match Want::new(&q, f.case, f.word, f.regex) {
                Ok(want) => { let t = b.rope.to_string(); f.hits = want.each(&t).take(SHOWN).map(|m| b.rope.byte_to_char(m.start)..b.rope.byte_to_char(m.end)).collect(); }
                Err(_) => f.bad = true,
            }
        }
        cx.notify();
    }
    fn step_find(&mut self, by: i32, cx: &mut Context<Self>) {
        let Some(f) = &self.find else { return };
        if f.hits.is_empty() { return; }
        let s = self.sels.last().copied().unwrap_or(Sel::caret(0));
        let n = f.hits.len();
        let i = match by {
            0 => f.hits.partition_point(|h| h.start < s.start()) % n,
            1 => f.hits.partition_point(|h| h.start < s.end().max(s.start() + 1)) % n,
            _ => (f.hits.partition_point(|h| h.start < s.start()) + n - 1) % n,
        };
        let h = f.hits[i].clone();
        self.go_to_range(h, cx);
    }
    /// What is looked for, and what is to take its place.
    fn swap(&self, cx: &App) -> Option<(Want, String)> { let f = self.find.as_ref()?; Some((Want::new(&f.query.read(cx).text(), f.case, f.word, f.regex).ok()?, f.with.read(cx).text())) }
    fn replace_one(&mut self, cx: &mut Context<Self>) {
        let cur = self.sels.last().map(|s| s.range()).unwrap_or(0..0);
        if self.find.as_ref().is_some_and(|f| f.hits.contains(&cur)) && let Some((want, with)) = self.swap(cx) {
            let s = { let b = self.buf.borrow(); want.put(&b.rope.to_string(), b.rope.char_to_byte(cur.start), &with) };
            self.change(vec![(cur, s)], Kind::Other, cx);
            self.refind(cx);
        }
        self.step_find(0, cx);
    }
    fn replace_all(&mut self, cx: &mut Context<Self>) {
        let Some((want, with)) = self.swap(cx) else { return };
        // Where there are more than can be shown, the whole text is changed at once.
        let whole = self.find.as_ref().is_some_and(|f| f.hits.len() >= SHOWN);
        let e: Vec<_> = { let b = self.buf.borrow(); let t = b.rope.to_string(); if whole { vec![(0..b.len(), want.swap(&t, &with).0)] } else { want.each(&t).map(|m| (b.rope.byte_to_char(m.start)..b.rope.byte_to_char(m.end), want.put(&t, m.start, &with))).collect() } };
        if e.is_empty() { return; }
        // The cursor and the view stay where they are.
        let was = self.sels.last().copied().unwrap_or(Sel::caret(0));
        let (line, col) = self.buf.borrow().pos(was.head);
        let now = Sel { head: moved(was.head, &e), anchor: moved(was.anchor, &e), ..was };
        self.change(e, Kind::Other, cx);
        self.sels = vec![if whole { Sel::caret(self.buf.borrow().at(line, col)) } else { now }];
        self.follow = None;
        self.refind(cx);
    }

    /// What Tailwind may have something to suggest for at the cursor.
    fn breeze(&self) -> Option<tailwind::Place> {
        self.wind.as_ref()?;
        let (at, zone) = (self.head(), self.zone());
        let b = self.buf.borrow();
        tailwind::place(&b.slice(at.saturating_sub(BACK)..at), &b.lang, zone)
    }
    /// CSS and HTML names have dashes in them.
    fn in_name(&self, c: char) -> bool { class(c) == 0 || c == '-' && matches!(self.buf.borrow().lang.as_str(), "css" | "scss" | "less" | "html") }
    fn prefix(&self) -> (Range<usize>, String) { let b = self.buf.borrow(); let at = self.head(); if let Some(p) = self.windy { let n = tailwind::name(&b.slice(at.saturating_sub(BACK)..at), p); return (at - n..at, b.slice(at - n..at)); } let mut a = at; while a > 0 && b.char(a - 1).is_some_and(|c| self.in_name(c)) { a -= 1; } (a..at, b.slice(a..at)) }
    /// Whether what is just before the cursor calls for suggestions, such as a dot.
    fn opens(&self) -> bool {
        let (b, at) = (self.buf.borrow(), self.head());
        let back = |n: usize| at.checked_sub(n).and_then(|i| b.char(i));
        (self.server.is_some() || crate::css::is(&b.lang)) && back(1).is_some_and(|c| lsp::opens(&b.lang, back(2), c))
    }
    /// What the text just before the cursor is part of.
    fn zone(&self) -> Zone { let (at, mut b) = (self.head(), self.buf.borrow_mut()); let b = &mut *b; b.syntax.as_mut().map_or(Zone::Code, |s| s.zone(&b.rope, at)) }
    fn suggest(&mut self, c: char, cx: &mut Context<Self>) {
        if self.mode != Mode::Full { return; }
        let (one, word) = (self.sels.len() == 1, self.in_name(c));
        // In prose, Enter should end the line and not take a suggestion.
        let on = one && (!matches!(self.buf.borrow().lang.as_str(), "text" | "plaintext" | "markdown" | "diff" | "log") || c != '.' && self.opens());
        let zone = self.zone();
        let quick = on && {
            let s = Settings::get(cx);
            // As in VS Code: not in comments, and in texts only where all of the file is texts.
            let often = zone == Zone::Code || zone == Zone::Text && matches!(self.buf.borrow().lang.as_str(), "json" | "jsonc" | "yaml");
            match s.map.get("editor.quickSuggestions") {
                Some(Value::Object(o)) => o.get(match zone { Zone::Code => "other", Zone::Comment => "comments", Zone::Text => "strings" }).map_or(often, |v| *v == true || v == "on"),
                v => s.bool("editor.quickSuggestions", true) && (often || v.is_some()),
            }
        };
        // What opens suggestions in code is only a full stop or a quote in a comment.
        let on = on && Settings::get(cx).map.get("editor.quickSuggestions") != Some(&Value::Bool(false)) && (zone != Zone::Comment || c == '@');
        if on && (matches!(c, '(' | ',' | ')') || self.sign.is_some()) { self.signature(cx); }
        let more = quick && word || on && self.opens();
        self.windy = if on && self.mode == Mode::Full { self.breeze() } else { None };
        if self.windy.is_some() {
            // The quote that ends a list of names, or what isn't part of one, asks for nothing.
            if !self.keep_up(cx) { self.gust(false, more, cx); }
            return;
        }
        if one && word && self.keep_up(cx) { return; }
        if more { self.complete(false, cx); } else { self.hush(); }
    }
    /// After the word at the cursor changed: narrows the suggestions down to it, and asks for others where these can't do.
    /// Says whether there were any, or some on their way.
    fn keep_up(&mut self, cx: &mut Context<Self>) -> bool {
        let (range, word) = self.prefix();
        let coming = self.asking.as_ref().is_some_and(|(a, ..)| a.covers(range.start, &word));
        let Some(p) = &self.popup else { return coming };
        let fits = p.asked.covers(range.start, &word) && (!p.part || word == p.asked.word);
        if p.asked.at == range.start { self.refilter(cx); }
        if !fits && !coming { if self.windy.is_none() && word.is_empty() && !self.opens() { self.hush(); } else { self.complete(false, cx); } }
        true
    }
    fn complete(&mut self, asked: bool, cx: &mut Context<Self>) {
        self.windy = self.breeze();
        if self.windy.is_some() { self.gust(asked, true, cx); } else { self.complete_plain(asked, cx); }
    }
    /// Asks Tailwind. If it has nothing here, the others are asked, as long as they would be without it.
    fn gust(&mut self, asked: bool, others: bool, cx: &mut Context<Self>) {
        let Some(server) = self.wind.clone() else { return };
        let (range, word) = self.prefix();
        if self.popup.as_ref().is_some_and(|p| p.asked.at != range.start) { self.popup = None; }
        self.call_off();
        let (seq, spot) = (self.popup_seq, Asked { at: range.start, word });
        let Some((id, call)) = self.ask_of(&server, range.end) else { return };
        self.asking = Some((spot.clone(), id, server.clone()));
        cx.spawn(async move |this, cx| {
            let v = match futures::future::select(call, cx.background_executor().timer(Duration::from_millis(700))).await {
                futures::future::Either::Left((v, _)) => v,
                futures::future::Either::Right((_, call)) => {
                    let _ = this.update(cx, |e, cx| if e.popup_seq == seq { e.waiting = Some(server.name); cx.notify(); });
                    call.await
                }
            };
            let _ = this.update(cx, |e, cx| {
                if e.popup_seq != seq { return; }
                (e.waiting, e.asking) = (None, None);
                cx.notify();
                let mut v = v.unwrap_or_default();
                let list = if v.is_array() { v.take() } else { v["items"].take() };
                let none = Vec::new();
                let list = if let Value::Array(a) = list { a } else { none };
                if list.is_empty() {
                    e.windy = None;
                    if others { e.complete_plain(asked, cx); }
                    return;
                }
                let (now, typed) = e.prefix();
                if !spot.covers(now.start, &typed) { return; }
                let b = e.buf.borrow();
                let items = list.into_iter().filter_map(|i| {
                    let label = i["label"].as_str()?;
                    fuzzy(&typed, label)?;
                    // All of them begin at the same place, which is most often the one that was asked about.
                    let r = &i["textEdit"]["range"];
                    let start = lsp_range(&b, r).start;
                    let insert = i["textEdit"]["newText"].as_str().or(i["insertText"].as_str()).unwrap_or(label);
                    let (insert, caret) = if i["insertTextFormat"] == 2 { let (t, c) = expand_snippet(insert); (t, Some(c)) } else { (insert.to_string(), None) };
                    Some(Item { label: label.into(), detail: i["detail"].as_str().unwrap_or("").into(), kind: i["kind"].as_u64().unwrap_or(1), insert, caret, range: r.is_object().then_some(start..spot.at.max(start)), extra: vec![],
                        sort: i["sortText"].as_str().unwrap_or(label).into(), tint: i["documentation"].as_str().filter(|_| i["kind"] == 16).and_then(crate::css::color), more: Some(Rc::new(i)) })
                }).collect::<Vec<_>>();
                drop(b);
                e.offer(items, spot, false, cx);
            });
        }).detach();
    }
    /// Asks what the class that is picked stands for. The list comes without that.
    fn look_up(&mut self, cx: &mut Context<Self>) {
        let Some((s, p)) = self.wind.clone().filter(|_| self.windy.is_some()).zip(self.popup.as_ref()) else { return };
        let Some(i) = p.shown.get(p.at).copied().filter(|i| p.all[*i].detail.is_empty()) else { return };
        let Some(v) = p.all[i].more.clone() else { return };
        let (seq, label) = (self.popup_seq, p.all[i].label.clone());
        let r = s.request("completionItem/resolve", (*v).clone());
        cx.spawn(async move |this, cx| {
            let v = r.await.unwrap_or_default();
            let Some(d) = v["detail"].as_str().filter(|d| !d.is_empty()).map(String::from) else { return };
            let _ = this.update(cx, |e, cx| if e.popup_seq == seq && let Some(x) = e.popup.as_mut().and_then(|p| p.all.get_mut(i)).filter(|x| x.label == label) { x.detail = d; cx.notify(); });
        }).detach();
    }
    /// Puts the classes that are selected in the order Tailwind writes them in.
    fn sort_classes(&mut self, cx: &mut Context<Self>) {
        let Some(s) = self.wind.clone() else { return };
        let (v, sels) = (self.buf.borrow().version, self.sels.iter().map(Sel::range).filter(|r| !r.is_empty()).collect::<Vec<_>>());
        if sels.is_empty() { return; }
        self.sync(&s);
        let q = { let b = self.buf.borrow(); let Some(p) = &b.path else { return }; json!({"uri":lsp::uri(p),"classLists":sels.iter().map(|r| b.slice(r.clone())).collect::<Vec<_>>()}) };
        let r = s.request("@/tailwindCSS/sortSelection", q);
        cx.spawn(async move |this, cx| {
            let a = r.await.unwrap_or_default();
            let _ = this.update(cx, |e, cx| {
                let Some(l) = a["classLists"].as_array().filter(|l| l.len() == sels.len() && e.buf.borrow().version == v) else { return };
                let edits = sels.into_iter().zip(l).filter_map(|(r, t)| Some((r, t.as_str()?.to_string()))).filter(|(r, t)| e.buf.borrow().slice(r.clone()) != *t).collect::<Vec<_>>();
                if !edits.is_empty() { e.apply(edits, cx); }
            });
        }).detach();
    }
    /// Asks which colours the names in the file stand for, once it has been still for a moment.
    pub fn tint(&mut self, after: Duration, cx: &mut Context<Self>) {
        let Some(s) = self.wind.clone() else { return };
        self.tinting = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(after).await;
            let Ok(Some((v, r))) = this.update(cx, |e, _| {
                e.sync(&s);
                let b = e.buf.borrow();
                Some((b.version, s.request("textDocument/documentColor", json!({"textDocument":{"uri":lsp::uri(b.path.as_ref()?)}}))))
            }) else { return };
            let Ok(a) = r.await else { return };
            let _ = this.update(cx, |e, cx| {
                // It is asked again after each change.
                if e.buf.borrow().version != v { return; }
                let l = tailwind::layers(cx.entity_id().as_u64(), { let b = e.buf.borrow(); tailwind::tints(&a, |r| Some(lsp_range(&b, r))) });
                e.untint_of(cx.entity_id().as_u64());
                let mut b = e.buf.borrow_mut();
                b.layers.extend(l);
                b.layers.sort_by_key(|l| (l.style, l.editor));
                drop(b);
                cx.notify();
            });
        });
    }
    fn untint_of(&self, me: u64) { self.buf.borrow_mut().layers.retain(|l| l.style < tailwind::TINT || l.editor != me); }
    pub fn untint(&mut self) { self.tinting = Task::ready(()); self.buf.borrow_mut().layers.retain(|l| l.style < tailwind::TINT); }
    fn complete_plain(&mut self, asked: bool, cx: &mut Context<Self>) {
        let (range, word) = self.prefix();
        // One made for another place would go in the wrong one.
        if self.popup.as_ref().is_some_and(|p| p.asked.at != range.start) { self.popup = None; }
        self.call_off();
        if !asked && word.chars().next().is_some_and(|c| c.is_ascii_digit()) { self.hush(); return; }
        let seq = self.popup_seq;
        let spot = Asked { at: range.start, word: word.clone() };
        let mut items: Vec<Item> = self.snippets.iter().map(|(n, p, b)| { let (t, c) = expand_snippet(b); Item { label: p.clone(), detail: n.clone(), kind: 15, insert: t, caret: Some(c), range: None, extra: vec![], sort: format!("~{p}"), more: None, tint: None } }).collect();
        // Snippets start a statement, so none belong behind a dot.
        if range.start.checked_sub(1).and_then(|i| self.buf.borrow().char(i)).is_some_and(|c| matches!(c, '.' | ':')) || !asked && self.zone() != Zone::Code { items.clear(); }
        let lang = self.buf.borrow().lang.clone();
        if crate::css::is(&lang) {
            let found = {
                let b = self.buf.borrow();
                let near = 200_000;
                crate::css::complete(&b.slice(range.end.saturating_sub(near)..range.end), &b.slice(range.end..range.end + near), &lang)
            };
            if let Some(mut v) = found {
                if self.wind.is_some() && range.start.checked_sub(1).and_then(|i| self.buf.borrow().char(i)) == Some('@') { v.extend(tailwind::directives()); }
                if !word.is_empty() && v.iter().all(|h| h.kind != 10) || word.is_empty() { items.clear(); }
                items.extend(v.into_iter().map(|h| Item { sort: h.label.clone(), label: h.label, detail: h.detail, kind: h.kind, insert: h.insert, caret: Some(h.caret..h.caret), range: None, extra: vec![], more: None, tint: None }));
                if word.is_empty() && !asked && items.iter().any(|i| i.kind == 10) { self.hush(); return; }
                return self.offer(items, spot, false, cx);
            }
        }
        let Some((server, id, first)) = self.ask(range.end) else {
            if word.is_empty() && !asked { self.hush(); return; }
            // Without a language server: words from around here.
            let b = self.buf.borrow();
            let l = b.pos(range.start).0;
            let whole = { let r = Self::word_at(&b, range.start); b.slice(r) };
            let near = b.slice(b.at(l.saturating_sub(2000), 0)..b.at(l + 2000, 0));
            let mut seen = std::collections::HashSet::new();
            // Very long lines were made by a program, and their words are of no use.
            for w in near.lines().filter(|l| l.len() < 2000).flat_map(|l| l.split(|c: char| class(c) != 0)) { if (4..=64).contains(&w.chars().count()) && w != word && w != whole && !w.starts_with(|c: char| c.is_ascii_digit()) && seen.insert(w) { items.push(Item { label: w.into(), detail: String::new(), kind: 1, insert: w.into(), caret: None, range: None, extra: vec![], sort: w.into(), more: None, tint: None }); } if seen.len() > 3000 { break; } }
            drop(b);
            return self.offer(items, spot, false, cx);
        };
        self.asking = Some((spot.clone(), id, server.clone()));
        // Say so when it takes a while, but only where a list is expected, not at every word typed.
        let tell = asked || range.start.checked_sub(1).and_then(|i| self.buf.borrow().char(i)).is_some_and(|c| c == '.' || c == ':');
        cx.spawn(async move |this, cx| {
            let (mut call, mut spot) = (first, spot);
            loop {
                let slow = cx.background_executor().timer(Duration::from_millis(400));
                let v = match futures::future::select(call, slow).await {
                    futures::future::Either::Left((v, _)) => v,
                    futures::future::Either::Right((_, call)) => {
                        let _ = this.update(cx, |e, cx| if tell && e.popup_seq == seq { e.waiting = Some(server.name); cx.notify(); });
                        call.await
                    }
                };
                // No answer at all: the server is gone, or the question was called off.
                let Ok(mut v) = v else { let _ = this.update(cx, |e, cx| if e.popup_seq == seq { e.waiting = None; e.asking = None; cx.notify(); }); return };
                let none = v["items"].as_array().or(v.as_array()).is_none_or(|a| a.is_empty());
                if v == lsp::ASK_AGAIN || none && server.loading() {
                    let Ok(true) = this.update(cx, |e, cx| { let on = e.popup_seq == seq; if on && tell { e.waiting = Some(server.name); cx.notify(); } on }) else { return };
                    cx.background_executor().timer(Duration::from_millis(500)).await;
                    // The word may have grown meanwhile.
                    let next = this.update(cx, |e, cx| {
                        if e.popup_seq != seq { return None; }
                        let (r, word) = e.prefix();
                        let next = e.ask(r.end);
                        e.asking = next.as_ref().map(|n| (Asked { at: r.start, word }, n.1, n.0.clone()));
                        if next.is_none() { e.waiting = None; cx.notify(); }
                        Some((e.asking.clone()?.0, next?.2))
                    });
                    let Ok(Some(next)) = next else { return };
                    (spot, call) = next;
                    continue;
                }
                let _ = this.update(cx, |e, cx| {
                    if e.popup_seq != seq { return; }
                    e.waiting = None;
                    e.asking = None;
                    cx.notify();
                    let (now, typed) = e.prefix();
                    if !spot.covers(now.start, &typed) { return; }
                    let later = server.can("/completionProvider/resolveProvider");
                    let b = e.buf.borrow();
                    let edit = |x: &Value| Some((lsp_range(&b, x.get("range").or(x.get("replace"))?), x["newText"].as_str()?.to_string()));
                    let mut part = v["isIncomplete"] == true;
                    let list = if v.is_array() { v.take() } else { v["items"].take() };
                    let Value::Array(list) = list else { return };
                    // Some servers name everything there is, whatever was typed.
                    let mut list = list.into_iter().filter(|i| i["label"].as_str().is_some_and(|l| fuzzy(&spot.word, l.trim_start()).is_some()));
                    for i in list.by_ref().take(5000) {
                        let label = i["label"].as_str().unwrap_or_default();
                        let te = edit(&i["textEdit"]);
                        let insert = te.as_ref().map(|t| t.1.clone()).or(i["insertText"].as_str().map(String::from)).unwrap_or(label.into());
                        let (insert, caret) = if i["insertTextFormat"] == 2 { let (t, c) = expand_snippet(&insert); (t, Some(c)) } else { (insert, None) };
                        items.push(Item { label: label.into(), detail: i["detail"].as_str().or(i["labelDetails"]["description"].as_str()).or(i["labelDetails"]["detail"].as_str()).unwrap_or("").into(), kind: i["kind"].as_u64().unwrap_or(1), insert, caret, range: te.map(|t| t.0),
                            extra: i["additionalTextEdits"].as_array().into_iter().flatten().filter_map(edit).collect(), sort: i["sortText"].as_str().unwrap_or(label).into(),
                            more: (later && i["additionalTextEdits"].as_array().is_none_or(|a| a.is_empty())).then(|| Rc::new(i)), tint: None });
                    }
                    part |= list.next().is_some();
                    drop(b);
                    // Typing went on while a shortened list was made.
                    let more = part && typed != spot.word;
                    e.offer(items, spot, part, cx);
                    if more { e.complete(false, cx); }
                });
                return;
            }
        }).detach();
    }
    /// Asks the server what could go at `at`.
    fn ask(&self, at: usize) -> Option<(Rc<lsp::Server>, i64, futures::channel::oneshot::Receiver<Value>)> {
        let (s, p) = self.server.clone().zip(self.buf.borrow().path.clone())?;
        // SuperHTML says nothing about a tag that is half typed, so it is asked about a finished one.
        let whole = if s.name == "superhtml" { let b = self.buf.borrow(); html_ask(&b.rope.to_string(), at) } else { None };
        let at = whole.as_ref().map_or(at, |w| w.1);
        match &whole { Some((t, _)) => { s.news(&p, u64::MAX); s.notify("textDocument/didChange", json!({"textDocument":{"uri":lsp::uri(&p),"version":self.buf.borrow().version + 1},"contentChanges":[{"text":t}]})) } None => self.sync(&s) }
        let b = self.buf.borrow();
        let (l, c) = b.to_lsp(at);
        // A server may answer differently, or not at all, depending on the character that asked.
        let typed = at.checked_sub(1).and_then(|i| b.char(i)).filter(|c| !self.in_name(*c) && s.caps_list("/completionProvider/triggerCharacters", *c));
        let context = match typed { Some(c) => json!({"triggerKind":2,"triggerCharacter":c}), None => json!({"triggerKind":1}) };
        let (id, r) = s.call("textDocument/completion", json!({"textDocument":{"uri":lsp::uri(&p)},"position":{"line":l,"character":c},"context":context}));
        drop(b);
        if whole.is_some() { self.sync(&s); }
        Some((s, id, r))
    }
    fn ask_of(&self, s: &lsp::Server, at: usize) -> Option<(i64, futures::channel::oneshot::Receiver<Value>)> {
        self.sync(s);
        let b = self.buf.borrow();
        let (l, c) = b.to_lsp(at);
        Some(s.call("textDocument/completion", json!({"textDocument":{"uri":lsp::uri(b.path.as_ref()?)},"position":{"line":l,"character":c},"context":{"triggerKind":1}})))
    }
    /// Closes the suggestions, and stops waiting for any.
    fn hush(&mut self) -> bool { self.call_off(); self.waiting.take().is_some() | self.popup.take().is_some() }
    /// Takes back the question for suggestions, so that the server need not finish it.
    fn call_off(&mut self) {
        self.popup_seq += 1;
        if let Some((_, id, s)) = self.asking.take() { s.cancel(id); }
    }
    fn offer(&mut self, all: Vec<Item>, asked: Asked, part: bool, cx: &mut Context<Self>) {
        // One picked with the arrow keys stays picked.
        let old = self.popup.take().filter(|p| p.at > 0).and_then(|p| Some((p.all[*p.shown.get(p.at)?].label.clone(), p.all[p.shown[p.at]].detail.clone())));
        self.popup = Some(Popup { all, shown: vec![], at: 0, scroll: UniformListScrollHandle::new(), asked, part });
        self.refilter(cx);
        if let Some((l, d)) = old && let Some(p) = &mut self.popup && let Some(n) = p.shown.iter().position(|i| p.all[*i].label == l && p.all[*i].detail == d) { p.at = n; p.scroll.scroll_to_item(n, ScrollStrategy::Nearest); }
    }
    fn refilter(&mut self, cx: &mut Context<Self>) {
        let (_, q) = self.prefix();
        let Some(p) = &mut self.popup else { return };
        let mut v: Vec<(i32, usize)> = p.all.iter().enumerate().filter(|(_, i)| !(q.is_empty() && i.kind == 15)).filter_map(|(n, i)| Some((fuzzy(&q, i.label.trim_start())?, n))).collect();
        v.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| p.all[a.1].sort.cmp(&p.all[b.1].sort)));
        p.shown = v.into_iter().take(200).map(|x| x.1).collect();
        p.at = 0;
        p.scroll.scroll_to_item(0, ScrollStrategy::Top);
        if p.shown.is_empty() || p.shown.len() == 1 && p.all[p.shown[0]].insert == q { self.popup = None; }
        self.look_up(cx);
        cx.notify();
    }
    fn accept(&mut self, cx: &mut Context<Self>) {
        let Some(p) = self.popup.take() else { return };
        self.hush();
        let Some(item) = p.shown.get(p.at).map(|i| p.all[*i].clone()) else { return };
        let (word, _) = self.prefix();
        let (start, end) = (item.range.as_ref().map_or(word.start, |r| r.start.min(word.end)), word.end);
        let ind: String = { let b = self.buf.borrow(); b.line_text(b.pos(start).0).chars().take_while(|c| *c == ' ' || *c == '\t').collect() };
        let text = item.insert.replace('\t', &self.indent_unit()).replace('\n', &format!("\n{ind}"));
        let shown = |c: usize| { let head: String = item.insert.chars().take(c).collect(); head.replace('\t', &self.indent_unit()).replace('\n', &format!("\n{ind}")).chars().count() };
        let caret = item.caret.as_ref().map(|c| (shown(c.start), shown(c.end)));
        let len = text.chars().count();
        // Asked before the text changes, so the positions in the answer are the ones from before.
        let from = if self.windy.is_some() { &self.wind } else { &self.server };
        // A variant is followed by what it is for.
        let on = self.windy.is_some() && item.insert.ends_with(':');
        let more = item.more.as_ref().zip(from.as_ref()).map(|(i, s)| s.request("completionItem/resolve", (**i).clone()));
        let style = item.kind == 10 && item.caret.is_some() && crate::css::is(&self.buf.borrow().lang) && item.insert.ends_with(": ;");
        let mut edits = item.extra;
        edits.retain(|(r, _)| r.end <= start || r.start >= end);
        let shift: isize = edits.iter().filter(|(r, _)| r.end <= start).map(|(r, s)| s.chars().count() as isize - r.len() as isize).sum();
        let text_calls = text.ends_with("()") && caret.is_some_and(|c| c.0 < len);
        edits.push((start..end, text));
        self.change(edits, Kind::Other, cx);
        let (from, to) = caret.unwrap_or((len, len));
        let base = (start as isize + shift) as usize;
        self.sels = vec![Sel::new(base + from, base + to)];
        self.buf.borrow_mut().set_after(&self.sels);
        self.popup = None;
        if text_calls { self.signature(cx); }
        // The values of a CSS property follow at once.
        if style || on { self.complete(false, cx); }
        if let Some(r) = more { cx.spawn(async move |this, cx| {
            let v = r.await.unwrap_or_default();
            let _ = this.update(cx, |e, cx| {
                // Imports go above what was inserted, where nothing has moved since.
                let edits: Vec<_> = { let b = e.buf.borrow(); v["additionalTextEdits"].as_array().into_iter().flatten().filter_map(|x| Some((lsp_range(&b, &x["range"]), x["newText"].as_str()?.to_string()))).filter(|(r, _)| r.end <= start).collect() };
                if !edits.is_empty() && e.head() >= start { e.edit_lines(edits, cx); }
            });
        }).detach(); }
    }
    /// Shows the parameters of the call around the cursor, or puts them away when there is none.
    fn signature(&mut self, cx: &mut Context<Self>) {
        let at = self.head();
        let Some((s, p)) = self.position(at) else { return };
        if !s.can("/signatureHelpProvider") { return; }
        self.sync(&s);
        let r = s.request("textDocument/signatureHelp", p);
        cx.spawn(async move |this, cx| {
            let v = r.await.unwrap_or_default();
            let _ = this.update(cx, |e, cx| if e.head() == at { e.sign = read_sign(&v, at); cx.notify(); });
        }).detach();
    }

    /// Tells the server what the file says now.
    pub fn sync(&self, s: &lsp::Server) {
        let b = self.buf.borrow();
        // The same text once more would make it go through everything again.
        if let Some(p) = &b.path && s.news(p, b.version) { s.notify("textDocument/didChange", json!({"textDocument":{"uri":lsp::uri(p),"version":b.version + 1},"contentChanges":[{"text":b.rope.to_string()}]})); }
    }
    /// The word at the cursor.
    pub fn word(&self) -> String { let b = self.buf.borrow(); let r = Self::word_at(&b, self.head()); b.slice(r) }
    pub fn servers(&self) -> impl Iterator<Item = Rc<lsp::Server>> + use<> { self.server.clone().into_iter().chain(self.helper.clone()).chain(self.wind.clone()).chain(self.lint.clone()) }
    pub fn sync_all(&self) { for s in self.servers() { self.sync(&s); } }
    pub fn position(&self, at: usize) -> Option<(Rc<lsp::Server>, Value)> {
        let s = self.server.clone()?;
        let b = self.buf.borrow();
        let (l, c) = b.to_lsp(at);
        Some((s, json!({"textDocument":{"uri":lsp::uri(b.path.as_ref()?)},"position":{"line":l,"character":c}})))
    }
    /// Takes edits from a server, keeping the cursors where they were.
    pub fn apply(&mut self, edits: Vec<(Range<usize>, String)>, cx: &mut Context<Self>) { self.hush(); self.edit_lines(edits, cx); }
    /// The window position just under some text.
    pub fn under(&self, at: usize) -> Option<Point<Pixels>> { let (x, y) = self.screen(at)?; Some(point(px(x), px(y + self.painted.as_ref()?.line_h + 2.))) }
    pub fn definition(&mut self, cx: &mut Context<Self>) {
        if self.read_only && let Some(l) = { let b = self.buf.borrow(); let (l, c) = b.pos(self.head()); link(&b.line_text(l), c) } { return match l { Ok(v) => cx.emit(Event::GoTo(v)), Err(u) => cx.open_url(&u) }; }
        let Some((s, p)) = self.position(self.head()) else { return };
        let r = s.request("textDocument/definition", p);
        cx.spawn(async move |this, cx| { let v = r.await.unwrap_or_default(); let one = if v.is_array() { v[0].clone() } else { v }; if one.is_object() { let _ = this.update(cx, |_, cx| cx.emit(Event::GoTo(one))); } }).detach();
    }
    fn show_hover(&mut self, at: usize, cx: &mut Context<Self>) {
        let mut said: Vec<String> = { let b = self.buf.borrow(); self.diags.iter().filter(|d| (b.from_lsp(d.start.0, d.start.1)..b.from_lsp(d.end.0, d.end.1).max(b.from_lsp(d.start.0, d.start.1) + 1)).contains(&at)).map(|d| d.message.clone()).collect() };
        // While the program is stopped, what a name holds matters more than what it is.
        let value = self.peek.clone().and_then(|p| { let n = self.expression(at); (!n.is_empty()).then(|| (n.clone(), p(n))) });
        let calls: Vec<_> = self.wind.iter().chain(self.server.iter()).filter_map(|s| { self.sync(s); let b = self.buf.borrow(); let (l, c) = b.to_lsp(at); Some(s.request("textDocument/hover", json!({"textDocument":{"uri":lsp::uri(b.path.as_ref()?)},"position":{"line":l,"character":c}}))) }).collect();
        cx.spawn(async move |this, cx| {
            if let Some((n, r)) = value && let Ok(Some(v)) = r.await { let t: String = v.chars().take(1500).collect(); let _ = this.update(cx, |e, cx| { e.hover = Some((at, format!("{n} = {t}"))); cx.notify(); }); return; }
            for r in calls {
                let v = r.await.unwrap_or_default();
                let c = &v["contents"];
                let one = |c: &Value| c.as_str().or(c["value"].as_str()).unwrap_or("").to_string();
                let t = if let Some(a) = c.as_array() { a.iter().map(one).collect::<Vec<_>>().join("\n") } else { one(c) };
                let t: String = t.lines().filter(|l| !l.starts_with("```") && *l != "---").collect::<Vec<_>>().join("\n");
                if !t.trim().is_empty() { said.push(t.trim().chars().take(1500).collect()); }
            }
            if !said.is_empty() { let _ = this.update(cx, |e, cx| { e.hover = Some((at, said.join("\n\n"))); cx.notify(); }); }
        }).detach();
    }
    /// The name at a point with what it belongs to, such as `self.items`. Calls are left alone, as asking would run them.
    pub fn expression(&self, at: usize) -> String {
        let b = self.buf.borrow();
        let r = Self::word_at(&b, at);
        let w = b.slice(r.clone());
        if w.is_empty() || !w.chars().all(|c| class(c) == 0) || w.starts_with(|c: char| c.is_ascii_digit()) || b.char(r.end) == Some('(') { return String::new(); }
        let mut a = r.start;
        while a > 1 && b.char(a - 1) == Some('.') && b.char(a - 2).is_some_and(|c| class(c) == 0) { a = Self::word_at(&b, a - 2).start; }
        b.slice(a..r.end)
    }
    /// The lines with the selection, without the end of the last one.
    pub fn chosen_lines(&self) -> Range<usize> {
        let b = self.buf.borrow();
        let s = self.sels.iter().max_by_key(|s| s.end() - s.start()).copied().unwrap_or(Sel::caret(0));
        let (first, last) = (b.pos(s.start()).0, b.pos(s.end()));
        // A selection that ends where a line starts has nothing of that line.
        let last = if last.1 == 0 && last.0 > first { last.0 - 1 } else { last.0 };
        if s.is_empty() { b.at(first, 0)..b.at(last, usize::MAX) } else { s.start()..s.end() }
    }
    /// Asks the language server to tidy the file, or a part of it. Nothing if there is none that can.
    pub fn format(&mut self, part: Option<Range<usize>>, cx: &mut Context<Self>) -> Option<Task<()>> {
        let path = self.buf.borrow().path.clone()?;
        let s = [&self.helper, &self.server].into_iter().flatten().find(|s| s.can(if part.is_some() { "/documentRangeFormattingProvider" } else { "/documentFormattingProvider" }))?.clone();
        self.sync(&s);
        let v = self.buf.borrow().version;
        let mut ask = json!({"textDocument":{"uri":lsp::uri(&path)},"options":{"tabSize":self.tab,"insertSpaces":self.spaces}});
        if let Some(r) = &part { let b = self.buf.borrow(); let p = |at| { let (l, c) = b.to_lsp(at); json!({"line":l,"character":c}) }; ask["range"] = json!({"start":p(r.start),"end":p(r.end)}); }
        let r = s.request(if part.is_some() { "textDocument/rangeFormatting" } else { "textDocument/formatting" }, ask);
        let wait = cx.background_executor().timer(Duration::from_secs(3));
        Some(cx.spawn(async move |this, cx| {
            let v2 = match futures::future::select(r, wait).await { futures::future::Either::Left((v, _)) => v.unwrap_or_default(), _ => return };
            let _ = this.update(cx, |e, cx| {
                if e.buf.borrow().version != v { return; }
                let edits = { let b = e.buf.borrow(); v2.as_array().into_iter().flatten().filter_map(|x| Some((lsp_range(&b, &x["range"]), x["newText"].as_str()?.to_string()))).collect::<Vec<_>>() };
                e.edit_lines(edits, cx);
            });
        }))
    }
    fn next_problem(&mut self, cx: &mut Context<Self>) {
        let mut v: Vec<(usize, usize)> = self.diags.iter().map(|d| d.start).collect();
        v.sort();
        let Some(first) = v.first().copied() else { return };
        let here = self.buf.borrow().to_lsp(self.head());
        let (l, c) = v.into_iter().find(|p| *p > here).unwrap_or(first);
        let at = self.buf.borrow().from_lsp(l, c);
        self.go_to_range(at..at, cx);
        self.show_hover(at, cx);
    }
    /// The bracket under or before a cursor, and its partner.
    fn brackets(b: &Buffer, at: usize) -> Option<(usize, usize)> {
        let kind = |c: char| "([{)]}".find(c);
        let p = [Some(at), at.checked_sub(1)].into_iter().flatten().find(|p| b.char(*p).and_then(kind).is_some())?;
        let k = kind(b.char(p)?)?;
        let (open, close) = (['(', '[', '{'][k % 3], [')', ']', '}'][k % 3]);
        let mut depth = 0i32;
        let fwd = k < 3;
        for n in 0..20_000 {
            let i = if fwd { p + n } else { p.checked_sub(n)? };
            let c = b.char(i)?;
            if c == open { depth += 1; } else if c == close { depth -= 1; }
            if depth == 0 { return Some((p, i)); }
        }
        None
    }
}
/// The text without the word being typed at `at`, and with its tag closed; and where that word began.
fn html_ask(text: &str, at: usize) -> Option<(String, usize)> {
    let c: Vec<char> = text.chars().collect();
    let name = |c: char| c.is_alphanumeric() || matches!(c, '-' | '_');
    let mut a = at.min(c.len());
    while a > 0 && name(c[a - 1]) { a -= 1; }
    let mut z = at;
    while z < c.len() && name(c[z]) { z += 1; }
    let tag = c[..a].iter().rposition(|c| matches!(c, '<' | '>')).filter(|i| c[*i] == '<')?;
    // Inside a quoted value there is nothing to finish.
    if c[tag..a].iter().filter(|c| **c == '"').count() % 2 == 1 { return None; }
    let attribute = c.get(a.checked_sub(1)?).is_some_and(|c| c.is_whitespace());
    let open = c[z..].iter().find(|c| matches!(c, '<' | '>')) != Some(&'>');
    let mut s: String = c[..a].iter().collect();
    if attribute && open { s.push('>'); }
    s.extend(&c[z..]);
    Some((s, a))
}
/// What to show of a server's answer about a call.
fn read_sign(v: &Value, at: usize) -> Option<Sign> {
    let s = &v["signatures"];
    let s = s.get(v["activeSignature"].as_u64().unwrap_or(0) as usize).or(s.get(0))?;
    let label = s["label"].as_str()?.replace('\n', " ");
    let n = s["activeParameter"].as_u64().or(v["activeParameter"].as_u64()).unwrap_or(0) as usize;
    // Given as text, or as a range in UTF-16 units.
    let byte = |u: &Value| { let (mut left, mut b) = (u.as_u64()? as usize, 0); for c in label.chars() { if left == 0 { break; } left = left.saturating_sub(c.len_utf16()); b += c.len_utf8(); } Some(b) };
    let p = &s["parameters"][n]["label"];
    let on = match p.as_str() { Some(t) => label.find(t).map(|i| i..i + t.len()), None => byte(&p[0]).zip(byte(&p[1])).map(|(a, z)| a..z.max(a)) }.unwrap_or(0..0);
    let about = s["documentation"].as_str().or(s["documentation"]["value"].as_str()).unwrap_or("").lines().map(str::trim).take_while(|l| !l.is_empty()).filter(|l| !l.starts_with("```")).collect::<Vec<_>>().join(" ");
    Some(Sign { label, on, about: about.chars().take(300).collect(), at })
}
pub fn lsp_range(b: &Buffer, r: &Value) -> Range<usize> {
    let p = |v: &Value| b.from_lsp(v["line"].as_u64().unwrap_or(0) as usize, v["character"].as_u64().unwrap_or(0) as usize);
    let (a, z) = (p(&r["start"]), p(&r["end"]));
    // An end past the last line means the end of the file.
    let z = if r["end"]["line"].as_u64().unwrap_or(0) as usize >= b.lines() { b.len() } else { z };
    a..z.max(a)
}

// ---- typing through the system, so accents and Indian and East Asian input methods work ----

impl EntityInputHandler for Editor {
    fn text_for_range(&mut self, r: Range<usize>, actual: &mut Option<Range<usize>>, _: &mut Window, _: &mut Context<Self>) -> Option<String> {
        let b = self.buf.borrow();
        let n = b.rope.len_utf16_cu();
        let c = b.rope.utf16_cu_to_char(r.start.min(n))..b.rope.utf16_cu_to_char(r.end.min(n));
        *actual = Some(b.rope.char_to_utf16_cu(c.start)..b.rope.char_to_utf16_cu(c.end));
        Some(b.slice(c))
    }
    fn selected_text_range(&mut self, _: bool, _: &mut Window, _: &mut Context<Self>) -> Option<UTF16Selection> {
        let b = self.buf.borrow();
        let s = self.sels.last()?;
        Some(UTF16Selection { range: b.rope.char_to_utf16_cu(s.start())..b.rope.char_to_utf16_cu(s.end()), reversed: s.head < s.anchor })
    }
    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        let b = self.buf.borrow();
        self.marked.as_ref().map(|m| b.rope.char_to_utf16_cu(m.start.min(b.len()))..b.rope.char_to_utf16_cu(m.end.min(b.len())))
    }
    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) { self.marked = None; cx.notify(); }
    fn replace_text_in_range(&mut self, r: Option<Range<usize>>, text: &str, _: &mut Window, cx: &mut Context<Self>) {
        let at = r.map(|r| self.from16(r)).or(self.marked.take());
        self.marked = None;
        match at { Some(at) => self.change(vec![(at, text.into())], Kind::Other, cx), None => self.type_text(text, cx) }
    }
    fn replace_and_mark_text_in_range(&mut self, r: Option<Range<usize>>, text: &str, sel: Option<Range<usize>>, _: &mut Window, cx: &mut Context<Self>) {
        let at = r.map(|r| self.from16(r)).or(self.marked.clone()).unwrap_or(self.sels.last().map_or(0..0, |s| s.range()));
        self.change(vec![(at.clone(), text.into())], Kind::Other, cx);
        let n = text.chars().count();
        self.marked = (n > 0).then(|| at.start..at.start + n);
        if let Some(s) = sel {
            let to = |u: usize| { let mut k = 0; text.chars().take_while(|c| { k += c.len_utf16(); k <= u }).count() };
            self.sels = vec![Sel::new(at.start + to(s.start), at.start + to(s.end))];
        }
    }
    fn bounds_for_range(&mut self, r: Range<usize>, _: Bounds<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<Bounds<Pixels>> {
        let at = self.from16(r).start;
        let (x, y) = self.screen(at)?;
        Some(Bounds::new(point(px(x), px(y)), size(px(1.), px(self.painted.as_ref()?.line_h))))
    }
    fn character_index_for_point(&mut self, p: Point<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        let at = self.hit(p)?;
        Some(self.buf.borrow().rope.char_to_utf16_cu(at))
    }
}

pub const MAP_W: f32 = 84.;

impl Editor {
    fn from16(&self, r: Range<usize>) -> Range<usize> { let b = self.buf.borrow(); let n = b.rope.len_utf16_cu(); b.rope.utf16_cu_to_char(r.start.min(n))..b.rope.utf16_cu_to_char(r.end.min(n)) }
    /// Where a character is in the window.
    fn screen(&self, at: usize) -> Option<(f32, f32)> {
        let p = self.painted.as_ref()?;
        let (l, c) = self.buf.borrow().pos(at);
        let i = self.row_of(l, c);
        let y = f32::from(p.bounds.top()) + i as f32 * p.line_h - self.scroll.y;
        let (row, shaped, map) = p.lines.get(i.checked_sub(p.first)?)?;
        Some((p.text_x - self.scroll.x + f32::from(shaped.x_for_index(*map.get(c.saturating_sub(row.start)).unwrap_or(&shaped.len()))), y))
    }
    /// The character at a point in the window.
    fn hit(&self, at: Point<Pixels>) -> Option<usize> {
        let p = self.painted.as_ref()?;
        let y = f32::from(at.y - p.bounds.top()) + self.scroll.y;
        let i = ((y / p.line_h).floor().max(0.) as usize).min(self.row_count() - 1);
        let r = self.row(i);
        let x = f32::from(at.x) - p.text_x + self.scroll.x;
        let col = match i.checked_sub(p.first).and_then(|n| p.lines.get(n)) {
            Some((_, s, map)) => { let b = s.closest_index_for_x(px(x)); map.partition_point(|m| *m < b).min(map.len() - 1) }
            None => (x / p.char_w).max(0.) as usize,
        };
        let b = self.buf.borrow();
        Some(b.at(r.line, (r.start + col).min(if r.end < b.line_len(r.line) { r.end - 1 } else { r.end })))
    }
    fn max_scroll(&self) -> f32 {
        let Some(p) = &self.painted else { return 0. };
        let h = f32::from(p.bounds.size.height);
        let all = self.row_count() as f32 * p.line_h;
        // A file can scroll until its last line is at the top.
        if self.mode == Mode::Full { (all - p.line_h).max(0.) } else { (all - h).max(0.) }
    }
    fn on_wheel(&mut self, e: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = &self.painted else { return };
        let d = e.delta.pixel_delta(px(p.line_h * 3.));
        let (mut dx, mut dy) = (f32::from(d.x), f32::from(d.y));
        // One way at a time, so a scroll down doesn't drift sideways.
        if dy.abs() > dx.abs() { dx = 0.; } else { dy = 0.; }
        let old = self.scroll;
        self.scroll.y = (self.scroll.y - dy).clamp(0., self.max_scroll());
        let widest = p.lines.iter().map(|l| f32::from(l.1.width())).fold(0., f32::max);
        let room = f32::from(p.bounds.right()) - p.text_x - if p.map.is_some() { MAP_W } else { 0. };
        self.scroll.x = if self.wrap { 0. } else { (self.scroll.x - dx).clamp(0., (widest - room + 60.).max(self.scroll.x.min(old.x))) };
        self.follow = None;
        self.glide.jump(self.scroll.y);
        if old != self.scroll { self.hover = None; self.hush(); cx.stop_propagation(); cx.notify(); }
    }
    fn mouse_down(&mut self, e: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        self.hush();
        let Some(p) = &self.painted else { return };
        let (x, right) = (f32::from(e.position.x), f32::from(p.bounds.right()));
        if self.mode == Mode::Full && x > right - 12. { self.drag = Drag::Bar; return self.drag_to(e.position, cx); }
        if p.map.is_some() && x > right - MAP_W - 12. { self.drag = Drag::Map; return self.drag_to(e.position, cx); }
        let Some(at) = self.hit(e.position) else { return };
        if self.mode == Mode::Full && x < p.text_x - 4. {
            let (l, _) = self.buf.borrow().pos(at);
            if x < f32::from(p.bounds.left()) + 18. && self.sheet.is_none() { cx.stop_propagation(); return cx.emit(Event::Break(l)); }
            let can = x > p.text_x - 24. && (self.folds.contains(&l) || { let b = self.buf.borrow(); self.foldable(&b, l) });
            if can { return self.toggle_fold(l, cx); }
            let r = { let b = self.buf.borrow(); b.at(l, 0)..if l + 1 < b.lines() { b.at(l + 1, 0) } else { b.len() } };
            self.drag = Drag::Text(3, at);
            return self.select(vec![Sel::new(r.start, r.end)], cx);
        }
        if e.modifiers.secondary(cx) && self.mode == Mode::Full { self.select(vec![Sel::caret(at)], cx); return self.definition(cx); }
        let n = e.click_count.min(3) as u8;
        let mut v = if e.modifiers.alt { self.sels.clone() } else { vec![] };
        if e.modifiers.shift && !e.modifiers.alt { let a = self.sels.last().map_or(0, |s| s.anchor); v.push(Sel::new(a, at)); }
        else { let r = self.unit(n, at); v.push(Sel::new(r.start, r.end)); }
        self.drag = Drag::Text(n, at);
        self.select(v, cx);
    }
    fn right_down(&mut self, e: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        use crate::{menu, workspace as ws};
        cx.stop_propagation();
        window.focus(&self.focus, cx);
        self.hush();
        self.hover = None;
        if let Some(l) = self.margin_line(e.position) { return cx.emit(Event::BreakMenu(l, e.position)); }
        // The caret goes where the menu is about, unless that is inside the selection.
        if let Some(at) = self.hit(e.position) && !self.sels.iter().any(|s| !s.is_empty() && (s.start()..=s.end()).contains(&at)) { self.select(vec![Sel::caret(at)], cx); }
        let (f, some, edit) = (self.focus.clone(), self.selected_len() > 0, !self.read_only);
        let full = self.mode == Mode::Full;
        let m = menu::Items::default()
            .when(full && edit, |m| m.action(self.server.is_some(), "Go to Definition", Definition, &f, cx).action(self.server.is_some(), "Find All References", References, &f, cx).action(self.server.is_some(), "Rename Symbol…", Rename, &f, cx).action(self.server.is_some(), "Quick Fix…", QuickFix, &f, cx).line().action(true, "Change All Occurrences", AllMatches, &f, cx).action(true, "Format Document", FormatDoc, &f, cx).action(some, "Format Selection", FormatPart, &f, cx).action(true, "Toggle Comment", ToggleComment, &f, cx).line())
            .action(edit && (full || some), "Cut", Cut, &f, cx).action(full || some, "Copy", Copy, &f, cx).action(edit, "Paste", Paste, &f, cx).action(true, "Select All", SelectAll, &f, cx)
            .when(full, |m| m.line().action(true, "Find", Find, &f, cx).when(edit, |m| m.action(true, "Toggle Breakpoint", ws::ToggleBreak, &f, cx).action(true, "File History", ws::FileHistory, &f, cx).action(true, "Ask Claude About This", ws::AskSelection, &f, cx)).line().action(true, "Command Palette…", ws::Commands, &f, cx));
        menu::show(e.position, m, window, cx);
    }
    /// The line whose margin is at a point.
    fn margin_line(&self, at: Point<Pixels>) -> Option<usize> {
        let p = self.painted.as_ref().filter(|p| self.mode == Mode::Full && self.sheet.is_none() && f32::from(at.x) < p.text_x - 26. && p.bounds.contains(&at))?;
        let i = ((f32::from(at.y - p.bounds.top()) + self.scroll.y) / p.line_h) as usize;
        (i < self.row_count()).then(|| self.row(i).line)
    }
    /// Keeps the two sides of a comparison together.
    pub fn scroll_with(&mut self, to: Point<f32>, cx: &mut Context<Self>) { if self.scroll != to { self.scroll = to; self.glide.jump(to.y); self.follow = None; cx.notify(); } }
    /// Settles a conflict with one side, or with both.
    fn settle(&mut self, start: usize, mine: bool, theirs: bool, cx: &mut Context<Self>) {
        let edit = {
            let b = self.buf.borrow();
            let Some(c) = b.conflicts().into_iter().find(|c| c.start == start) else { return };
            let mut t = String::new();
            if mine { t += &b.slice(b.whole_lines(c.start + 1..c.base.unwrap_or(c.mid))); }
            if theirs { t += &b.slice(b.whole_lines(c.mid + 1..c.end)); }
            (b.whole_lines(c.start..c.end + 1), t)
        };
        let at = edit.0.start;
        self.change(vec![edit], Kind::Other, cx);
        self.select(vec![Sel::caret(at)], cx);
    }
    pub fn first_conflict(&self) -> Option<usize> { self.buf.borrow().conflicts().first().map(|c| c.start) }
    /// Adds to text nobody edits, such as a console, and drops the oldest lines past `keep`.
    pub fn append(&mut self, s: &str, keep: usize, cx: &mut Context<Self>) {
        let end = self.scroll.y >= self.max_scroll() - self.painted.as_ref().map_or(20., |p| f32::from(p.bounds.size.height));
        { let mut b = self.buf.borrow_mut(); let n = b.len(); b.edit(&[(n..n, s.into())], &[], Kind::Other); let over = b.lines().saturating_sub(keep); if over > 0 { let r = b.whole_lines(0..over); b.edit(&[(r, String::new())], &[], Kind::Other); } b.forget(); }
        self.tidy();
        if end { let l = self.buf.borrow().lines() - 1; self.go_to(l, 0, cx); }
        cx.notify();
    }
    fn unit(&self, n: u8, at: usize) -> Range<usize> {
        let b = self.buf.borrow();
        match n { 2 => Self::word_at(&b, at), 3 => { let l = b.pos(at).0; b.at(l, 0)..if l + 1 < b.lines() { b.at(l + 1, 0) } else { b.len() } } _ => at..at }
    }
    fn drag_to(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(p) = &self.painted else { return };
        let (y, h) = (f32::from(at.y - p.bounds.top()), f32::from(p.bounds.size.height));
        match self.drag {
            Drag::No => {}
            Drag::Bar => { self.scroll.y = ((y / h).clamp(0., 1.) * (self.max_scroll() + h) - h / 2.).clamp(0., self.max_scroll()); self.glide.jump(self.scroll.y); self.follow = None; cx.notify(); }
            Drag::Map => { let off = p.map.map_or(0., |m| m.1); self.scroll.y = ((y + off) / 2. * p.line_h - h / 2.).clamp(0., self.max_scroll()); self.glide.jump(self.scroll.y); self.follow = None; cx.notify(); }
            Drag::Text(n, from) => {
                if y < 0. { self.scroll.y = (self.scroll.y + y / 3.).max(0.); } else if y > h { self.scroll.y = (self.scroll.y + (y - h) / 3.).min(self.max_scroll()); }
                let Some(to) = self.hit(at) else { return };
                let (a, z) = (self.unit(n, from), self.unit(n, to));
                let s = if to >= from { Sel::new(a.start, z.end) } else { Sel::new(a.end, z.start) };
                let mut v = self.sels.clone();
                v.retain(|o| o.end() <= s.start() || o.start() >= s.end());
                if n == 3 || self.sels.len() < 2 { v.clear(); }
                v.push(s);
                self.select(v, cx);
                self.follow = None;
            }
        }
    }
    fn mouse_move(&mut self, e: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.mode != Mode::Full || self.drag != Drag::No { return; }
        let m = self.margin_line(e.position).filter(|_| self.painted.as_ref().is_some_and(|p| e.position.x < p.bounds.left() + px(18.)));
        if m != self.margin { self.margin = m; cx.notify(); }
        let at = self.hit(e.position).filter(|at| self.screen(*at).is_some_and(|(x, _)| (f32::from(e.position.x) - x).abs() < 20.) && self.painted.as_ref().is_some_and(|p| f32::from(e.position.x) > p.text_x));
        if at == self.hover_at { return; }
        self.hover_at = at;
        if let (Some((h, _)), Some(a)) = (&self.hover, at) { let b = self.buf.borrow(); if Self::word_at(&b, *h).contains(&a) { return; } }
        if self.hover.take().is_some() { cx.notify(); }
        self._hover = at.map(|at| cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(450)).await;
            let _ = this.update(cx, |e, cx| if e.hover_at == Some(at) && e.drag == Drag::No { e.show_hover(at, cx) });
        }));
    }

    /// Colours the rest of the file a little at a time, between frames.
    fn color_rest(&mut self, cx: &mut Context<Self>) {
        // Drawing calls this, and finishing draws again, so it must stop once every line has its colours.
        { let b = self.buf.borrow(); if self.coloring || b.lines() > 20_000 || b.syntax.as_ref().is_none_or(|s| s.complete(&b.rope)) { return; } }
        self.coloring = true;
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_millis(12)).await;
            let more = this.update(cx, |e, cx| {
                let mut b = e.buf.borrow_mut();
                let Some(mut s) = b.syntax.take() else { e.coloring = false; return false };
                let done = s.ensure(&b.rope, usize::MAX - 1, Instant::now() + Duration::from_millis(4));
                b.syntax = Some(s);
                if done { e.coloring = false; cx.notify(); }
                !done
            });
            if !matches!(more, Ok(true)) { return; }
        }).detach();
    }

    fn metrics(&self, window: &Window, cx: &App) -> (Font, Pixels, f32, f32) {
        let set = Settings::get(cx);
        let (family, size, lh) = if self.mode == Mode::Full { (set.str("editor.fontFamily", "Geist Mono").split(',').next().unwrap_or("").trim_matches([' ', '\'', '"']).to_string(), set.font_size(), set.line_height()) } else { ("Geist".into(), 13., 20.) };
        let mut f = font(family);
        if self.mode == Mode::Full && !set.bool("editor.fontLigatures", true) { f.features = FontFeatures::disable_ligatures(); }
        let id = window.text_system().resolve_font(&f);
        let w = window.text_system().advance(id, px(size), 'm').map_or(size * 0.6, |s| s.width.into());
        (f, px(size), w, lh)
    }

    fn paint(&mut self, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let u = ui(cx);
        let set = Settings::get(cx);
        let (show_map, motion) = (set.bool("editor.minimap.enabled", true), set.motion());
        let full = self.mode == Mode::Full;
        let (fnt, fsize, char_w, line_h) = self.metrics(window, cx);
        if self.seen != self.buf.borrow().version { self.seen = self.buf.borrow().version; self.tidy(); }
        let focused = self.focus.is_focused(window);
        let (bx, by, bw, bh) = (f32::from(bounds.left()), f32::from(bounds.top()), f32::from(bounds.size.width), f32::from(bounds.size.height));
        let digits = self.buf.borrow().lines().to_string().len().max(3) as f32;
        // A console has no numbers, and a comparison counts each side's own lines.
        let bare = self.sheet.as_ref().is_some_and(|s| s.numbers.is_empty());
        let gutter = if bare { 16. } else if full { (digits * char_w + 44.).round() } else { 0. };
        let map_on = full && show_map && bw > 520. && self.sheet.is_none();
        let map_w = if map_on { MAP_W } else { 0. };
        let text_w = bw - gutter - map_w - if full { 14. } else { 0. };
        self.layout_rows(text_w, char_w, &fnt, fsize, window);
        let rows = self.row_count();
        let head = self.head();
        let (hl, hc) = self.buf.borrow().pos(head);
        let hrow = self.row_of(hl, hc);

        // Keep the cursor in sight after a move.
        let max = if full { (rows as f32 - 1.) * line_h } else { (rows as f32 * line_h - bh).max(0.) };
        if let Some(center) = self.follow.take() {
            let y = hrow as f32 * line_h;
            let pad = if full { line_h * 2. } else { 0. };
            let mut to = self.glide.target.min(max);
            if !self.glide.moving() { to = self.scroll.y; }
            if center && (y < to + pad || y > to + bh - line_h - pad) { to = y - bh * 0.4; }
            else if y < to + pad { to = y - pad; } else if y + line_h + pad > to + bh { to = y + line_h + pad - bh; }
            let to = to.clamp(0., max);
            // A step of a line is taken at once; a jump glides.
            if motion && full && (to - self.scroll.y).abs() > line_h * 1.5 { self.glide.value = self.scroll.y; self.glide.to(to); } else { self.glide.jump(to); self.scroll.y = to; }
            if !self.wrap && !full {
                // The letters of a field aren't all as wide, so it takes the text itself to know where the cursor is.
                let (text, map) = { let b = self.buf.borrow(); let a = b.at(hl, 0); display(&b.slice(a..a + b.line_len(hl).min(LONG)), self.tab) };
                let (n, at) = (text.len(), map[hc.min(map.len() - 1)]);
                let s = window.text_system().shape_line(text.into(), fsize, &[run(n, &fnt, u.text)], None);
                let (x, was) = (f32::from(s.x_for_index(at)), self.scroll.x);
                self.scroll.x = if x < was { x - 24. } else if x > was + text_w - 2. { x + 2. - text_w } else { was }.min(f32::from(s.width()) + 2. - text_w).max(0.);
            } else if !self.wrap && self.buf.borrow().line_len(hl) <= LONG {
                let x = visual(&self.buf.borrow(), hl, 0, hc, self.tab) as f32 * char_w;
                if x < self.scroll.x { self.scroll.x = (x - char_w * 4.).max(0.); } else if x > self.scroll.x + text_w - char_w * 2. { self.scroll.x = x - text_w + char_w * 6.; }
            } else { self.scroll.x = 0.; }
        }
        if self.glide.moving() { if self.glide.step() { window.request_animation_frame(); } self.scroll.y = self.glide.value; }
        self.scroll.y = self.scroll.y.clamp(0., max);

        let first = (self.scroll.y / line_h) as usize;
        let last = (((self.scroll.y + bh) / line_h).ceil() as usize).min(rows);
        // Colours for what shows; if there isn't time, the text shows plain or as a guess, and the next frame carries on.
        // What is open where the line that is drawn first starts, for the colours of the brackets.
        let mut nest = None;
        if full {
            let (from, upto) = (self.row(first.min(last.saturating_sub(1))).line, self.row(last.saturating_sub(1)).line);
            let mut b = self.buf.borrow_mut();
            let b = &mut *b;
            if b.huge() { b.syntax = None; } else if b.lang != "text" && b.syntax.as_ref().is_none_or(|s| !s.wears(&u.code)) { b.syntax = Syntax::new(&theme::lang(cx), &b.lang, self.rules.nest, u.code.clone()); }
            if let Some(s) = &mut b.syntax {
                let end = Instant::now() + Duration::from_millis(8);
                s.guess(&b.rope, from..=upto, end);
                if !s.ensure(&b.rope, upto, end) { window.request_animation_frame(); }
                if self.rules.nest > 0 && !u.brackets.is_empty() && set.bool("editor.bracketPairColorization.enabled", true) { nest = s.open_at(from).map(|open| (from, open, vec![])); }
            }
        }
        if full && map_on { self.color_rest(cx); }

        let text_x = bx + gutter;
        let sy = self.scroll.y;
        let line_y = move |i: usize| (by + i as f32 * line_h - sy).round();
        let buf = self.buf.clone();
        let b = buf.borrow();
        let empty = b.len() == 0;
        let base = if full { u.fg } else { u.text };
        // What extensions marked, as far as it is in view.
        let me = cx.entity_id().as_u64();
        let marked: Vec<(&crate::plugins::Look, Vec<(usize, usize)>)> = if b.layers.is_empty() || last <= first { vec![] } else {
            let (f, l) = (self.row(first), self.row(last - 1));
            let (a, z) = (b.at(f.line, f.start), b.at(l.line, l.end));
            b.layers.iter().filter(|l| l.editor == me).map(|l| (l.look(u.dark), l.within(a, z).collect())).collect()
        };
        let mut lines: Vec<(Row, ShapedLine, Vec<usize>)> = Vec::with_capacity(last - first);
        for i in first..last {
            let r = self.row(i);
            // Straight to the row: counting along an 11 MB line for each row takes seconds.
            let from = b.rope.line_to_char(r.line) + r.start;
            let raw = b.slice(from..from + (r.end - r.start).min(LONG));
            let (text, map) = display(&raw, self.tab);
            let mut runs: Vec<TextRun> = vec![];
            if let Some(spans) = b.syntax.as_ref().and_then(|s| s.line(r.line)) {
                // Spans count the line's own bytes; the drawn text may have more, for tabs.
                let skip: usize = if r.start > 0 { b.rope.char_to_byte(from) - b.rope.line_to_byte(r.line) } else { 0 };
                let (mut at, mut byte, mut out) = (0usize, 0usize, 0usize);
                let ends: Vec<usize> = raw.char_indices().map(|(i, _)| i).chain([raw.len()]).collect();
                for s in spans.iter() {
                    let end = (at + s.len as usize).saturating_sub(skip).min(raw.len());
                    at += s.len as usize;
                    if end <= byte { continue; }
                    let c = ends.partition_point(|x| *x < end);
                    let to = map[c.min(map.len() - 1)];
                    if to > out {
                        let mut f = fnt.clone();
                        if s.italic { f.style = FontStyle::Italic; }
                        if s.bold { f.weight = FontWeight::BOLD; }
                        runs.push(TextRun { len: to - out, font: f, color: s.color, background_color: None, underline: s.underline.then(|| UnderlineStyle { thickness: px(1.), color: Some(s.color), wavy: false }), strikethrough: None });
                    }
                    (byte, out) = (end, to);
                }
                if out < text.len() { runs.push(run(text.len() - out, &fnt, base)); }
                if let (Some((next, open, marks)), Some(s)) = (&mut nest, &b.syntax) {
                    // Lines between that are folded away count too. The rows of one long line share its brackets.
                    while *next <= r.line { marks.clear(); s.depths(*next, open, |at, depth| marks.push((at, depth.map_or(u.stray, |d| u.brackets[d % u.brackets.len()])))); *next += 1; }
                    let parts: Vec<_> = marks[marks.partition_point(|m| m.0 < skip)..].iter().map_while(|(at, c)| { let i = ends.binary_search(&(at - skip)).ok()?; Some((map[i]..*map.get(i + 1)?, *c)) }).collect();
                    if !parts.is_empty() { runs = over(runs, &parts, |r, c| r.color = *c); }
                }
            } else if !text.is_empty() { runs.push(run(text.len(), &fnt, base)); }
            let end = from + map.len() - 1;
            for (k, v) in marked.iter().filter(|m| m.0.letters()) { for (s, e) in v { if *s < end && *e > from { runs = over(runs, &[(map[s.saturating_sub(from)]..map[(*e).min(end) - from], ())], |r, _| k.dress(r)); } } }
            let shaped = window.text_system().shape_line(text.into(), fsize, &runs, None);
            lines.push((r, shaped, map));
        }
        let x_at = |i: usize, col: usize| -> f32 { let (r, s, m) = &lines[i - first]; f32::from(s.x_for_index(m[col.saturating_sub(r.start).min(m.len() - 1)])) };

        window.handle_input(&self.focus, ElementInputHandler::new(bounds, cx.entity()), cx);
        let clip = Bounds::new(point(px(text_x - if full { 2. } else { 0. }), bounds.top()), size(px(bw - gutter - map_w + 2.), bounds.size.height));
        let sx = text_x - self.scroll.x;

        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            // The line the cursor is on.
            if full && focused && !bare && self.sels.len() == 1 && self.sels[0].is_empty() && (first..last).contains(&hrow) {
                window.paint_quad(fill(Bounds::new(point(px(text_x - 6.), px(line_y(hrow))), size(px(bw - gutter - map_w + 6.), px(line_h))), u.line_hl));
            }
            if full {
                if self.conflicts.0 != b.version { self.conflicts = (b.version, Rc::new(if self.read_only { vec![] } else { b.conflicts() })); }
                // Whole lines in a colour: both sides of a conflict, changes in a comparison, and where the program stopped.
                let shade = |i: usize, c: Hsla, window: &mut Window| window.paint_quad(fill(Bounds::new(point(px(text_x - 6.), px(line_y(i))), size(px(bw - gutter - map_w + 6.), px(line_h))), c));
                for i in first..last {
                    let l = self.row(i).line;
                    if let Some(c) = self.conflicts.1.iter().find(|c| (c.start..=c.end).contains(&l)) {
                        let (tone, head) = if l < c.base.unwrap_or(c.mid) { (u.added, l == c.start) } else if l > c.mid { (u.info, l == c.end) } else { (u.dim, false) };
                        shade(i, tone.opacity(if head { 0.30 } else { 0.13 }), window);
                    }
                    match self.sheet.as_ref().and_then(|s| s.kinds.get(l)) { Some('+') => shade(i, u.added.opacity(0.14), window), Some('-') => shade(i, u.deleted.opacity(0.16), window), Some('/') => shade(i, u.dim.opacity(0.08), window), _ => {} }
                    if let Some((h, top)) = self.here && h == l { shade(i, if top { u.warn } else { u.added }.opacity(0.20), window); }
                }
                self.paint_gutter(&b, first, last, &line_y, bx, text_x, line_h, hl, &fnt, fsize, &u, window, cx);
            }
            window.with_content_mask(Some(ContentMask { bounds: clip }), |window| {
                // Indentation guides.
                if full && !lines.is_empty() {
                    let step = self.tab;
                    let depth: Vec<usize> = { let mut near = 0; let mut v: Vec<usize> = lines.iter().map(|(r, ..)| if r.start > 0 { usize::MAX } else { Self::indent_of(&b, r.line, self.tab).unwrap_or(usize::MAX) }).collect(); for d in v.iter_mut().rev() { if *d == usize::MAX { *d = near; } else { near = *d; } } v };
                    let mine = Self::indent_of(&b, hl, self.tab).unwrap_or(0);
                    let mine = if mine == 0 { usize::MAX } else { (mine - 1) / step * step };
                    for (n, d) in depth.iter().enumerate() {
                        let mut c = 0;
                        while c < *d { let on = c == mine && lines[n].0.line.abs_diff(hl) < 200; window.paint_quad(fill(Bounds::new(point(px((sx + c as f32 * char_w).round()), px(line_y(first + n))), size(px(1.), px(line_h))), if on { u.guide_on } else { u.guide })); c += step; }
                    }
                }
                // Where a part of the text is, row by row, and whether it starts and ends there.
                let places = |r: Range<usize>| {
                    let ((l0, c0), (l1, c1)) = (b.pos(r.start), b.pos(r.end));
                    let (a, z) = (self.row_of(l0, c0), self.row_of(l1, c1));
                    let mut v = vec![];
                    for i in a.max(first)..(z + 1).min(last) {
                        // What is folded away has the row of a line above it, which it isn't part of.
                        let l = lines[i - first].0.line;
                        if l < l0 || l > l1 { continue; }
                        let x0 = if i == a { x_at(i, c0) } else { 0. };
                        let x1 = if i == z && l == l1 { x_at(i, c1) } else { f32::from(lines[i - first].1.width()) + if l != l1 { char_w * 0.5 } else { 0. } };
                        if x1 > x0 { v.push((Bounds::new(point(px(sx + x0), px(line_y(i))), size(px(x1 - x0), px(line_h))), i == a, i == z)); }
                    }
                    v
                };
                let band = |r: Range<usize>, color: Hsla, round: f32, window: &mut Window| for (at, ..) in places(r) { window.paint_quad(fill(at, color).corner_radii(px(round))); };
                if let Some(s) = &self.sheet { let (a, z) = (self.row(first).line, self.row(last.saturating_sub(1)).line); let from = s.marks.partition_point(|m| m.0 < a); for (l, r) in s.marks[from..].iter().take_while(|m| m.0 <= z) { let c = if s.kinds.get(*l) == Some(&'-') { u.deleted } else { u.added }; band(b.at(*l, r.start)..b.at(*l, r.end), c.opacity(0.30), 2., window); } }
                for s in self.sels.iter().filter(|s| !s.is_empty()) { band(s.range(), if focused { u.selection } else { u.selection.opacity(0.5) }, 3., window); }
                // As in VS Code, marks show in what is selected, and what was searched for shows on top of them.
                for (k, v) in marked.iter().filter(|m| m.0.back.is_some() || m.0.edge.is_some()) { for (s, e) in v {
                    let whole = || { let (l0, l1) = (b.pos(*s).0, b.pos(*e).0); let (a, z) = (self.row_of(l0, 0), self.row_of(l1, b.line_len(l1))); (a.max(first)..(z + 1).min(last)).filter(|i| (l0..=l1).contains(&lines[i - first].0.line)).map(|i| (Bounds::new(point(px(text_x - 6.), px(line_y(i))), size(px(bw - gutter - map_w + 6.), px(line_h))), i == a, i == z)).collect() };
                    for (at, start, end) in if k.whole { whole() } else { places(*s..*e) } {
                        let [top, right, bottom, left] = k.edge.unwrap_or_default();
                        let edge = Edges { top: px(top), right: px(if end { right } else { 0. }), bottom: px(bottom), left: px(if start { left } else { 0. }) };
                        window.paint_quad(quad(at, px(k.round), k.back.unwrap_or(transparent_black()), edge, k.edge_color.or(k.color).unwrap_or(base), if k.dashed { BorderStyle::Dashed } else { BorderStyle::Solid }));
                    }
                } }
                if let Some(f) = &self.find {
                    let (a, z) = (b.at(self.row(first).line, 0), b.at(self.row(last.saturating_sub(1)).line, usize::MAX));
                    let from = f.hits.partition_point(|h| h.end < a);
                    let cur = self.sels.last().map(|s| s.range());
                    for h in f.hits[from..].iter().take_while(|h| h.start <= z).take(2000) { if h.end <= b.len() { band(h.clone(), if Some(h) == cur.as_ref() { u.find_on } else { u.find }, 2., window); } }
                }
                if full && focused && self.sels.len() == 1 {
                    let s = self.sels[0];
                    if s.is_empty() && let Some((p, q)) = Self::brackets(&b, s.head) { for i in [p, q] { band(i..i + 1, u.guide_on.opacity(0.45), 2., window); } }
                    // Other places the selected word is.
                    if !s.is_empty() && s.end() - s.start() < 80 {
                        let w = b.slice(s.range());
                        if w.chars().all(|c| class(c) == 0) && w.len() > 1 {
                            for i in first..last { let r = self.row(i); let a = b.at(r.line, r.start); let t = b.slice(a..b.at(r.line, r.end + w.chars().count() - 1)); for (k, _) in t.match_indices(&w) { let at = a + t[..k].chars().count(); if at != s.start() { band(at..at + w.chars().count(), u.selection.opacity(0.45), 2., window); } } }
                        }
                    }
                }
                if let Some(m) = &self.marked { band(m.start.min(b.len())..m.end.min(b.len()), u.accent.opacity(0.2), 2., window); }

                for (n, (_, s, _)) in lines.iter().enumerate() { let _ = s.paint(point(px(sx), px(line_y(first + n))), px(line_h), TextAlign::Left, None, window, cx); }
                if empty && !self.placeholder.is_empty() {
                    let s = window.text_system().shape_line(self.placeholder.clone(), fsize, &[run(self.placeholder.len(), &fnt, u.placeholder)], None);
                    let _ = s.paint(point(px(text_x), px(by)), px(line_h), TextAlign::Left, None, window, cx);
                }
                // Who last changed the line the cursor is on.
                if full && let Some(bl) = self.blame.as_ref().filter(|x| x.version == b.version) && (first..last).contains(&hrow) && lines[hrow - first].0.end >= b.line_len(hl)
                    && let Some((_, t)) = bl.lines.get(hl).and_then(|i| bl.notes.get(*i as usize)) {
                    let mut f = fnt.clone(); f.style = FontStyle::Italic;
                    let s = window.text_system().shape_line(t.clone(), fsize, &[run(t.len(), &f, u.dim.opacity(0.75))], None);
                    let _ = s.paint(point(px(sx + f32::from(lines[hrow - first].1.width()) + char_w * 4.), px(line_y(hrow))), px(line_h), TextAlign::Left, None, window, cx);
                }
                // The end of a folded line says so.
                for f in &self.folds { let i = self.row_of(*f, 0); if (first..last).contains(&i) { let x = sx + f32::from(lines[i - first].1.width()) + 6.; let s = window.text_system().shape_line("⋯".into(), fsize, &[run("⋯".len(), &fnt, u.dim)], None); window.paint_quad(fill(Bounds::new(point(px(x), px(line_y(i) + 4.)), size(px(20.), px(line_h - 8.))), u.active).corner_radii(px(4.))); let _ = s.paint(point(px(x + 4.), px(line_y(i))), px(line_h), TextAlign::Left, None, window, cx); } }
                for d in &self.diags {
                    let (a, z) = (b.from_lsp(d.start.0, d.start.1), b.from_lsp(d.end.0, d.end.1));
                    let ((l0, c0), (l1, c1)) = (b.pos(a), b.pos(z));
                    let color = match d.severity { 1 => u.error, 2 => u.warn, _ => u.info };
                    for l in l0..=l1.min(l0 + 50) {
                        let i = self.row_of(l, if l == l0 { c0 } else { 0 });
                        if !(first..last).contains(&i) || lines[i - first].0.line != l { continue; }
                        let x0 = x_at(i, if l == l0 { c0 } else { 0 });
                        let x1 = if l == l1 { x_at(i, c1) } else { f32::from(lines[i - first].1.width()) }.max(x0 + char_w);
                        if d.severity < 3 { window.paint_underline(point(px(sx + x0), px(line_y(i) + line_h - 4.)), px(x1 - x0), &UnderlineStyle { thickness: px(1.), color: Some(color), wavy: true }); }
                        else { window.paint_quad(fill(Bounds::new(point(px(sx + x0), px(line_y(i) + line_h - 2.)), size(px(12.), px(1.))), color)); }
                    }
                }
                // Cursors. The first one leaves a comet's tail when it jumps.
                if focused {
                    for (n, s) in self.sels.iter().enumerate() {
                        let (l, c) = b.pos(s.head);
                        let i = self.row_of(l, c);
                        if n + 1 == self.sels.len() && full && motion {
                            let (tx, ty) = ((if (first..last).contains(&i) { x_at(i, c) } else { 0. }), i as f32 * line_h);
                            let far = (self.tail.1.value - ty).abs() > line_h * 60.;
                            if far { self.tail.0.jump(tx); self.tail.1.jump(ty); }
                            self.tail.0.to(tx); self.tail.1.to(ty);
                            let a = self.tail.0.step(); let b2 = self.tail.1.step();
                            if a || b2 { window.request_animation_frame(); }
                            let (lx, ly) = (sx + self.tail.0.value, by + self.tail.1.value - self.scroll.y + line_h / 2.);
                            let (hx, hy) = (sx + tx + 1., by + ty - self.scroll.y + line_h / 2.);
                            let (dx, dy) = (hx - lx, hy - ly);
                            let d = (dx * dx + dy * dy).sqrt();
                            if d > char_w * 1.6 {
                                let (nx, ny) = (-dy / d, dx / d);
                                for (w, alpha) in [(line_h * 0.42, 0.16), (line_h * 0.22, 0.30)] {
                                    let mut p = PathBuilder::fill();
                                    p.move_to(point(px(lx), px(ly)));
                                    p.line_to(point(px(hx + nx * w), px(hy + ny * w)));
                                    p.line_to(point(px(hx - nx * w), px(hy - ny * w)));
                                    p.close();
                                    if let Ok(p) = p.build() { window.paint_path(p, u.accent.opacity(alpha * (d / 60.).min(1.))); }
                                }
                            }
                        }
                        if (first..last).contains(&i) && (self.blink || self.tail.0.moving()) {
                            window.paint_quad(fill(Bounds::new(point(px((sx + x_at(i, c)).round()), px(line_y(i) + 1.)), size(px(2.), px(line_h - 2.))), u.cursor).corner_radii(px(1.)));
                        }
                    }
                }
            });
            if full {
                // A shadow where text runs under the gutter or past the top.
                if self.scroll.x > 0. { window.paint_quad(fill(Bounds::new(point(px(text_x - 2.), px(by)), size(px(6.), px(bh))), linear_gradient(90., linear_color_stop(black().opacity(0.22), 0.), linear_color_stop(black().opacity(0.), 1.)))); }
                if self.scroll.y > 0. { window.paint_quad(fill(Bounds::new(point(px(bx), px(by)), size(px(bw), px(5.))), linear_gradient(180., linear_color_stop(black().opacity(0.18), 0.), linear_color_stop(black().opacity(0.), 1.)))); }
            }
        });
        let map = map_on.then(|| self.paint_map(&b, bounds, rows, line_h, &u, window));
        // The scrollbar, with marks for problems, changes and matches.
        if full {
            let x = bx + bw - 11.;
            let total = max + bh;
            let mut mark = |line: usize, h: f32, dx: f32, w: f32, c: Hsla| window.paint_quad(fill(Bounds::new(point(px(x + dx), px(by + line as f32 * line_h / total.max(1.) * bh)), size(px(w), px(h))), c));
            for (r, k) in &self.hunks { mark(r.start, ((r.len().max(1)) as f32 * line_h / total * bh).max(2.), 0., 3., match k { '+' => u.added, '-' => u.deleted, _ => u.modified }); }
            if let Some(f) = &self.find { let mut last = usize::MAX; for h in &f.hits { let l = b.pos(h.start).0; if l != last { mark(l, 2., 3., 5., u.accent); last = l; } } }
            for d in &self.diags { if d.severity < 3 { mark(d.start.0, 3., 8., 3., if d.severity == 1 { u.error } else { u.warn }); } }
            for l in b.layers.iter().filter(|l| l.editor == me) {
                let Some((c, lane)) = l.look(u.dark).bar else { continue };
                let (x, w, mut last) = (lane.trailing_zeros().min(2) as f32 * 3.7, lane.count_ones() as f32 * 3.7, usize::MAX);
                for r in &l.at { let n = b.pos(r.0 as usize).0; if n != last { mark(n, 3., x, w, c); last = n; } }
            }
            if max > 0. {
                let h = (bh / total * bh).max(28.);
                let y = by + self.scroll.y / max * (bh - h);
                let over = bounds.contains(&window.mouse_position()) || self.drag == Drag::Bar;
                window.paint_quad(fill(Bounds::new(point(px(x), px(y)), size(px(11.), px(h))), u.dim.opacity(if self.drag == Drag::Bar { 0.45 } else if over { 0.28 } else { 0.12 })));
            }
        }
        drop(b);
        self.painted = Some(Painted { bounds, text_x, first, lines, char_w, line_h, map });

        if self.drag != Drag::No {
            let me = cx.entity();
            window.on_mouse_event(move |e: &MouseMoveEvent, phase, _, cx| if phase.bubble() { let pos = e.position; let held = e.pressed_button == Some(MouseButton::Left); me.update(cx, |ed, cx| if held { ed.drag_to(pos, cx) } else { ed.drag = Drag::No; cx.notify() }); });
            let me = cx.entity();
            window.on_mouse_event(move |_: &MouseUpEvent, _, _, cx| me.update(cx, |ed, cx| { ed.drag = Drag::No; cx.notify(); }));
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn paint_gutter(&self, b: &Buffer, first: usize, last: usize, y: &dyn Fn(usize) -> f32, bx: f32, text_x: f32, line_h: f32, here: usize, fnt: &Font, fsize: Pixels, u: &theme::Ui, window: &mut Window, cx: &mut App) {
        let over = window.mouse_position().x < px(text_x) && self.painted.as_ref().is_some_and(|p| p.bounds.contains(&window.mouse_position()));
        let mut codicon = font("codicon");
        codicon.fallbacks = None;
        for i in first..last {
            let r = self.row(i);
            if r.start > 0 { continue; }
            let mark = |name: &str, x: f32, c: Hsla, window: &mut Window, cx: &mut App| { let g = crate::icons::glyph(name); let l = window.text_system().shape_line(g.clone(), px(14.), &[run(g.len(), &codicon, c)], None); let _ = l.paint(point(px(x), px(y(i))), px(line_h), TextAlign::Left, None, window, cx); };
            if let Some(k) = b.breaks.iter().find(|k| k.line == r.line) {
                let what = if !k.log.is_empty() { "debug-breakpoint-log" } else if !k.cond.is_empty() { "debug-breakpoint-conditional" } else { "debug-breakpoint" };
                mark(&if !k.on { format!("{what}-disabled") } else if !k.known { format!("{what}-unverified") } else { what.into() }, bx + 2., if k.on && k.known { u.error } else { u.dim }, window, cx);
            } else if self.margin == Some(r.line) { mark("debug-hint", bx + 2., u.error.opacity(0.45), window, cx); }
            if let Some((h, top)) = self.here && h == r.line { mark(if top { "debug-stackframe" } else { "debug-stackframe-focused" }, bx + 2., if top { u.warn } else { u.added }, window, cx); }
            let n = match &self.sheet { Some(s) => match s.numbers.get(r.line) { Some(Some(n)) => *n, _ => continue }, None => r.line + 1 };
            let s: SharedString = n.to_string().into();
            let l = window.text_system().shape_line(s.clone(), fsize, &[run(s.len(), fnt, if r.line == here { u.line_no_on } else { u.line_no })], None);
            let _ = l.paint(point(px(text_x - 26.) - l.width(), px(y(i))), px(line_h), TextAlign::Left, None, window, cx);
            let folded = self.folds.contains(&r.line);
            if folded || over && self.foldable(b, r.line) {
                let g = crate::icons::glyph(if folded { "chevron-right" } else { "chevron-down" });
                let l = window.text_system().shape_line(g.clone(), px(12.), &[run(g.len(), &codicon, u.dim)], None);
                let _ = l.paint(point(px(text_x - 20.), px(y(i))), px(line_h), TextAlign::Left, None, window, cx);
            }
        }
        for (h, k) in &self.hunks {
            let (a, z) = (self.row_of(h.start, 0), self.row_of(h.end.saturating_sub(1).max(h.start), 0));
            if z < first || a >= last { continue; }
            let c = match k { '+' => u.added, '-' => u.deleted, _ => u.modified };
            let q = if *k == '-' { Bounds::new(point(px(text_x - 7.), px(y(a) - 2.)), size(px(5.), px(4.))) } else { Bounds::new(point(px(text_x - 7.), px(y(a))), size(px(3.), px((z - a + 1) as f32 * line_h))) };
            window.paint_quad(fill(q, c).corner_radii(px(1.5)));
        }
    }

    fn paint_map(&self, b: &Buffer, bounds: Bounds<Pixels>, rows: usize, line_h: f32, u: &theme::Ui, window: &mut Window) -> (Bounds<Pixels>, f32) {
        let (h, step) = (f32::from(bounds.size.height), 2.);
        let area = Bounds::new(point(bounds.right() - px(MAP_W + 12.), bounds.top()), size(px(MAP_W), bounds.size.height));
        let total = rows as f32 * step;
        let max = ((rows as f32 - 1.) * line_h).max(1.);
        let off = ((total - h).max(0.) * (self.scroll.y / max)).floor();
        let (x0, y0) = (f32::from(area.left()), f32::from(area.top()));
        window.with_content_mask(Some(ContentMask { bounds: area }), |window| {
            let first = (off / step) as usize;
            for i in first..rows.min(first + (h / step) as usize + 1) {
                let r = self.row(i);
                let y = y0 + i as f32 * step - off;
                let mut col = 0usize;
                let mut quad = |from: usize, to: usize, c: Hsla| if from < 80 && to > from { window.paint_quad(fill(Bounds::new(point(px(x0 + 4. + from as f32), px(y)), size(px((to.min(80) - from) as f32), px(1.5))), c.opacity(0.55))); };
                let line = b.rope.line(r.line);
                let spans = b.syntax.as_ref().and_then(|s| s.line(r.line));
                // One bar for each run of letters, in the colour of the span it is in.
                let (mut k, mut left) = (0, spans.as_ref().and_then(|s| s.first()).map_or(usize::MAX, |s| s.len as usize));
                let (mut start, mut color) = (None, u.fg);
                for c in line.chars().take(120) {
                    while left == 0 { k += 1; left = spans.as_ref().and_then(|s| s.get(k)).map_or(usize::MAX, |s| s.len as usize); }
                    let now = spans.as_ref().and_then(|s| s.get(k)).map_or(u.fg, |s| s.color);
                    if c.is_whitespace() || now != color { if let Some(s) = start.take() { quad(s, col, color); } }
                    if !c.is_whitespace() && start.is_none() { start = Some(col); color = now; }
                    col += if c == '\t' { self.tab } else { 1 };
                    if left != usize::MAX { left -= c.len_utf8().min(left); }
                    if col > 80 { break; }
                }
                if let Some(s) = start { quad(s, col, color); }
            }
            let over = area.contains(&window.mouse_position()) || self.drag == Drag::Map;
            window.paint_quad(fill(Bounds::new(point(area.left(), px(y0 + self.scroll.y / line_h * step - off)), size(area.size.width, px(h / line_h * step))), u.dim.opacity(if over { 0.20 } else { 0.10 })));
        });
        (area, off)
    }

    fn popup_view(&self, u: &theme::Ui, cx: &mut Context<Self>) -> Option<AnyElement> {
        let p = self.popup.as_ref()?;
        let pr = self.painted.as_ref()?;
        let (x, y) = self.screen(self.prefix().0.start)?;
        let (x, y) = (x - f32::from(pr.bounds.left()), y - f32::from(pr.bounds.top()));
        let n = p.shown.len().min(12);
        let h = n as f32 * 22. + 8.;
        let below = y + pr.line_h + h < f32::from(pr.bounds.size.height);
        let u = u.clone();
        Some(div().absolute().left(px((x - 28.).clamp(4., (f32::from(pr.bounds.size.width) - 440.).max(4.)))).top(px(if below { y + pr.line_h + 2. } else { (y - h - 2.).max(0.) }))
            .w(px(430.)).h(px(h)).p(px(4.)).bg(u.widget).border_1().border_color(u.widget_border).rounded(px(8.)).shadow_lg().occlude()
            .text_size(px(12.5)).child(uniform_list("completions", p.shown.len(), cx.processor(move |e: &mut Self, r: Range<usize>, _, cx| {
                let Some(p) = &e.popup else { return vec![] };
                r.map(|i| {
                    let it = &p.all[p.shown[i]];
                    let on = i == p.at;
                    let (ic, col) = match it.kind { 2 | 3 | 4 => ("symbol-method", u.ansi[13]), 5 | 10 => ("symbol-field", u.info), 6 => ("symbol-variable", u.info), 7 | 22 | 23 => ("symbol-class", u.warn), 8 => ("symbol-interface", u.info), 9 => ("symbol-namespace", u.dim), 13 | 20 => ("symbol-enum", u.warn), 14 => ("symbol-keyword", u.dim), 15 => ("symbol-snippet", u.dim), 21 => ("symbol-constant", u.info), _ => ("symbol-key", u.dim) };
                    div().id(("item", i)).w_full().h(px(22.)).px(px(6.)).flex().items_center().gap(px(6.)).rounded(px(5.)).when(on, |d| d.bg(u.active)).when(!on, |d| d.hover(|s| s.bg(u.hover)))
                        .map(|d| match it.tint { Some(c) => d.child(div().flex_none().size(px(14.)).p(px(1.)).child(div().size_full().rounded(px(3.)).border_1().border_color(u.widget_border).bg(c))), None => d.child(icon(ic, 14., col)) })
                        .child(div().flex_none().max_w(px(260.)).truncate().font_family("Geist Mono").text_color(if on { u.active_fg } else { u.fg }).child(SharedString::from(it.label.trim().to_string())))
                        .child(div().flex_1().min_w_0().truncate().text_right().text_size(px(11.)).text_color(u.dim).child(SharedString::from(it.detail.replace('\n', " "))))
                        .on_mouse_down(MouseButton::Left, cx.listener(move |e, _, _, cx| { if let Some(p) = &mut e.popup { p.at = i; } e.accept(cx); cx.stop_propagation(); }))
                }).collect()
            })).track_scroll(&p.scroll).size_full()).into_any_element())
    }
    /// Shown in place of the suggestions while the server works them out.
    fn waiting_view(&self, u: &theme::Ui) -> Option<AnyElement> {
        self.waiting_box(u)
    }
    /// Buttons at the top of each conflict in sight.
    fn conflict_view(&self, u: &theme::Ui, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Some(p) = self.painted.as_ref().filter(|_| self.mode == Mode::Full && !self.conflicts.1.is_empty()) else { return vec![] };
        let (h, right) = (f32::from(p.bounds.size.height), if p.map.is_some() { MAP_W + 24. } else { 22. });
        self.conflicts.1.iter().filter_map(|c| {
            let y = self.row_of(c.start, 0) as f32 * p.line_h - self.scroll.y;
            if y < -2. || y > h { return None; }
            let at = c.start;
            let b = |id: &'static str, t: &'static str, m: bool, o: bool, cx: &mut Context<Self>| { let hv = u.hover; div().id((id, at)).px(px(8.)).h(px(p.line_h.min(22.))).flex().items_center().rounded(px(5.)).cursor_pointer().text_color(u.link).hover(move |s| s.bg(hv)).child(t)
                .on_mouse_down(MouseButton::Left, cx.listener(move |e, _, _, cx| { cx.stop_propagation(); e.settle(at, m, o, cx) })) };
            Some(div().absolute().top(px(y)).right(px(right)).flex().gap(px(2.)).rounded(px(5.)).bg(u.widget).text_size(px(11.5)).font_family("Geist").occlude()
                .child(b("cf-mine", "Accept Current", true, false, cx)).child(b("cf-theirs", "Accept Incoming", false, true, cx)).child(b("cf-both", "Accept Both", true, true, cx)).into_any_element())
        }).collect()
    }
    fn waiting_box(&self, u: &theme::Ui) -> Option<AnyElement> {
        let name = self.waiting.filter(|_| self.popup.is_none())?;
        let pr = self.painted.as_ref()?;
        let (x, y) = self.screen(self.prefix().0.start)?;
        let (x, y, h) = (x - f32::from(pr.bounds.left()), y - f32::from(pr.bounds.top()), f32::from(pr.bounds.size.height));
        let text = if self.server.as_ref().is_some_and(|s| s.loading()) { format!("{name} is still loading…") } else { format!("Waiting for {name}…") };
        let top = if y + pr.line_h + 34. < h { y + pr.line_h + 2. } else { (y - 32.).max(0.) };
        Some(div().absolute().left(px((x - 10.).max(4.))).top(px(top)).h(px(30.)).px(px(10.)).flex().items_center().whitespace_nowrap().bg(u.widget).border_1().border_color(u.widget_border).rounded(px(8.)).shadow_lg()
            .text_size(px(12.)).text_color(u.dim).child(SharedString::from(text)).into_any_element())
    }
    fn sign_view(&self, u: &theme::Ui) -> Option<AnyElement> {
        let s = self.sign.as_ref()?;
        let pr = self.painted.as_ref()?;
        let (x, y) = self.screen(self.head())?;
        let (x, y, w, h) = (x - f32::from(pr.bounds.left()), y - f32::from(pr.bounds.top()), f32::from(pr.bounds.size.width), f32::from(pr.bounds.size.height));
        let bold = HighlightStyle { color: Some(u.accent), font_weight: Some(FontWeight::BOLD), ..Default::default() };
        let d = div().absolute().left(px((x - 20.).min(w - 560.).max(8.))).max_w(px(540.)).px(px(10.)).py(px(6.)).bg(u.widget).border_1().border_color(u.widget_border).rounded(px(8.)).shadow_lg().text_size(px(12.)).line_height(px(18.))
            .child(div().font_family("Geist Mono").text_color(u.fg).child(StyledText::new(s.label.clone()).with_highlights((!s.on.is_empty()).then(|| (s.on.clone(), bold)))))
            .when(!s.about.is_empty(), |d| d.child(div().text_color(u.dim).child(SharedString::from(s.about.clone()))));
        Some(if y > 60. { d.bottom(px(h - y + 4.)) } else { d.top(px(y + pr.line_h + 4.)) }.into_any_element())
    }
    fn hover_view(&self, u: &theme::Ui) -> Option<AnyElement> {
        let (at, text) = self.hover.as_ref()?;
        let pr = self.painted.as_ref()?;
        let (x, y) = self.screen(*at)?;
        let (x, y, h) = (x - f32::from(pr.bounds.left()), y - f32::from(pr.bounds.top()), f32::from(pr.bounds.size.height));
        let d = div().id("hover").absolute().left(px(x.min((f32::from(pr.bounds.size.width) - 540.).max(8.)))).max_w(px(520.)).max_h(px(260.)).overflow_y_scroll().px(px(10.)).py(px(7.)).bg(u.widget).border_1().border_color(u.widget_border)
            .rounded(px(8.)).shadow_lg().text_size(px(12.)).line_height(px(18.)).font_family("Geist Mono").text_color(u.fg).children(text.lines().map(|l| div().min_h(px(9.)).child(SharedString::from(l.to_string()))));
        Some(if y > 140. { d.bottom(px(h - y + 4.)) } else { d.top(px(y + pr.line_h + 4.)) }.into_any_element())
    }
    fn find_view(&self, u: &theme::Ui, cx: &mut Context<Self>) -> Option<AnyElement> {
        let f = self.find.as_ref()?;
        let cur = self.sels.last().and_then(|s| f.hits.iter().position(|h| *h == s.range()));
        let empty = f.query.read(cx).buf.borrow().len() == 0;
        let count = if f.bad { "Bad pattern".into() } else if f.hits.is_empty() { if empty { String::new() } else { "No results".into() } } else { format!("{} of {}{}", cur.map_or("?".into(), |c| (c + 1).to_string()), f.hits.len(), if f.hits.len() >= SHOWN { "+" } else { "" }) };
        let toggle = |id: &'static str, ic: &'static str, tip: &'static str, on: bool, set: fn(&mut FindBar)| div().id(id).p(px(2.)).rounded(px(4.)).when(on, |d| d.bg(u.accent.opacity(0.25))).hover(|s| s.bg(u.hover)).child(icon(ic, 15., if on { u.fg } else { u.dim }))
            .tooltip(crate::workspace::tip(tip)).on_click(cx.listener(move |e, _, _, cx| { if let Some(f) = &mut e.find { set(f); } e.refind(cx); }));
        let button = |id: &'static str, ic: &'static str, tip: &'static str, go: fn(&mut Self, &mut Window, &mut Context<Self>)| div().id(id).p(px(3.)).rounded(px(4.)).hover(|s| s.bg(u.hover)).child(icon(ic, 15., u.text)).tooltip(crate::workspace::tip(tip)).on_click(cx.listener(move |e, _, w, cx| go(e, w, cx)));
        // In a narrow pane the box gives way, so it never covers the pane beside it.
        let wide = self.painted.as_ref().map_or(800., |p| f32::from(p.bounds.size.width));
        let (edge, room) = if wide > 640. { (MAP_W + 26., 230.) } else { (14., (wide - 280.).clamp(60., 230.)) };
        let field = |e: &Entity<Editor>| div().w(px(room)).h(px(26.)).px(px(7.)).flex().items_center().bg(u.input_bg).border_1().border_color(u.input_border).rounded(px(5.)).child(e.clone());
        Some(div().absolute().top(px(6.)).right(px(edge)).p(px(6.)).flex().flex_col().gap(px(5.)).bg(u.widget).border_1().border_color(u.widget_border).rounded(px(9.)).shadow_lg().occlude().text_size(px(12.))
            .child(div().flex().items_center().gap(px(4.))
                .child(button("rep", if f.replace { "chevron-down" } else { "chevron-right" }, "Show replace", |e, _, cx| { if let Some(f) = &mut e.find { f.replace = !f.replace; } cx.notify(); }))
                .child(field(&f.query))
                .child(toggle("case", "case-sensitive", "Match case", f.case, |f| f.case = !f.case)).child(toggle("word", "whole-word", "Match whole word", f.word, |f| f.word = !f.word)).child(toggle("re", "regex", "Use regular expression", f.regex, |f| f.regex = !f.regex))
                .child(div().w(px(74.)).text_color(if f.bad || (f.hits.is_empty() && !empty) { u.error } else { u.dim }).child(SharedString::from(count)))
                .child(button("prev", "arrow-up", "Previous match", |e, _, cx| e.step_find(-1, cx))).child(button("next", "arrow-down", "Next match", |e, _, cx| e.step_find(1, cx))).child(button("shut", "close", "Close", |e, w, cx| e.close_find(w, cx))))
            .when(f.replace, |d| d.child(div().flex().items_center().gap(px(4.)).pl(px(25.)).child(field(&f.with))
                .child(button("one", "replace", "Replace", |e, _, cx| e.replace_one(cx))).child(button("all", "replace-all", "Replace all", |e, _, cx| e.replace_all(cx)))))
            .into_any_element())
    }
}

impl Render for Editor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement { crate::drawn("editor");
        let u = ui(cx);
        let full = self.mode == Mode::Full;
        if full && self.find.as_ref().is_some_and(|f| f.version != self.buf.borrow().version) { self.refind(cx); }
        let me = cx.entity();
        let line_h = if full { 0. } else { 20. };
        let mut d = div().key_context(match self.mode { Mode::Full => "Editor full", Mode::Line => "Editor line", Mode::Auto => "Editor auto" }).track_focus(&self.focus).relative().w_full().cursor(CursorStyle::IBeam)
            .on_mouse_down(MouseButton::Left, cx.listener(Self::mouse_down)).on_mouse_down(MouseButton::Right, cx.listener(Self::right_down)).on_mouse_move(cx.listener(Self::mouse_move)).on_scroll(cx.listener(Self::on_wheel));
        d = match self.mode {
            Mode::Full => d.h_full().bg(u.bg),
            Mode::Line => d.h(px(line_h)),
            Mode::Auto => {
                // The rows are known once it has been laid out; the first time, guess by lines.
                if let Some(p) = &self.painted { let w = f32::from(p.bounds.size.width); let (f, s, c, _) = self.metrics(window, cx); self.layout_rows(w, c, &f, s, window); }
                d.h(px(line_h * self.row_count().clamp(1, self.masked_height) as f32))
            }
        };
        macro_rules! on { ($($a:ident => $f:expr;)*) => { $( d = d.on_action(cx.listener(|e: &mut Self, _: &$a, w: &mut Window, cx: &mut Context<Self>| { let f: fn(&mut Self, &mut Window, &mut Context<Self>) = $f; f(e, w, cx) })); )* } }
        on! {
            Left => |e, _, cx| e.shift(false, cx, |_, b, s| (if s.is_empty() { Self::left(b, s.head) } else { s.start() }, None));
            Right => |e, _, cx| e.shift(false, cx, |_, b, s| (if s.is_empty() { Self::right(b, s.head) } else { s.end() }, None));
            SelLeft => |e, _, cx| e.shift(true, cx, |_, b, s| (Self::left(b, s.head), None));
            SelRight => |e, _, cx| e.shift(true, cx, |_, b, s| (Self::right(b, s.head), None));
            Up => |e, _, cx| { if let Some(p) = &mut e.popup { p.at = p.at.checked_sub(1).unwrap_or(p.shown.len() - 1); p.scroll.scroll_to_item(p.at, ScrollStrategy::Nearest); e.look_up(cx); return cx.notify(); } if e.mode == Mode::Line { return cx.emit(Event::Up); } if e.mode == Mode::Auto && e.row_count() == 1 { cx.emit(Event::Up); } e.shift(false, cx, |e, b, s| e.vertical(b, s, -1)) };
            Down => |e, _, cx| { if let Some(p) = &mut e.popup { p.at = (p.at + 1) % p.shown.len(); p.scroll.scroll_to_item(p.at, ScrollStrategy::Nearest); e.look_up(cx); return cx.notify(); } if e.mode == Mode::Line { return cx.emit(Event::Down); } if e.mode == Mode::Auto && e.row_count() == 1 { cx.emit(Event::Down); } e.shift(false, cx, |e, b, s| e.vertical(b, s, 1)) };
            SelUp => |e, _, cx| e.shift(true, cx, |e, b, s| e.vertical(b, s, -1));
            SelDown => |e, _, cx| e.shift(true, cx, |e, b, s| e.vertical(b, s, 1));
            WordLeft => |e, _, cx| e.shift(false, cx, |_, b, s| (Self::word_left(b, s.head), None));
            WordRight => |e, _, cx| e.shift(false, cx, |_, b, s| (Self::word_right(b, s.head), None));
            SelWordLeft => |e, _, cx| e.shift(true, cx, |_, b, s| (Self::word_left(b, s.head), None));
            SelWordRight => |e, _, cx| e.shift(true, cx, |_, b, s| (Self::word_right(b, s.head), None));
            Home => |e, _, cx| e.shift(false, cx, |e, b, s| (e.home(b, s), None));
            End => |e, _, cx| e.shift(false, cx, |e, b, s| (e.end_of(b, s), None));
            SelHome => |e, _, cx| e.shift(true, cx, |e, b, s| (e.home(b, s), None));
            SelEnd => |e, _, cx| e.shift(true, cx, |e, b, s| (e.end_of(b, s), None));
            DocStart => |e, _, cx| e.shift(false, cx, |_, _, _| (0, None));
            DocEnd => |e, _, cx| e.shift(false, cx, |_, b, _| (b.len(), None));
            SelDocStart => |e, _, cx| e.shift(true, cx, |_, _, _| (0, None));
            SelDocEnd => |e, _, cx| e.shift(true, cx, |_, b, _| (b.len(), None));
            PageUp => |e, _, cx| e.shift(false, cx, |e, b, s| e.vertical(b, s, -e.page()));
            PageDown => |e, _, cx| e.shift(false, cx, |e, b, s| e.vertical(b, s, e.page()));
            SelPageUp => |e, _, cx| e.shift(true, cx, |e, b, s| e.vertical(b, s, -e.page()));
            SelPageDown => |e, _, cx| e.shift(true, cx, |e, b, s| e.vertical(b, s, e.page()));
            Delete => |e, _, cx| e.erase(cx, |_, b, at| at..Self::right(b, at));
            DeleteWord => |e, _, cx| e.erase(cx, |_, b, at| Self::word_left(b, at)..at);
            DeleteWordRight => |e, _, cx| e.erase(cx, |_, b, at| at..Self::word_right(b, at));
            DeleteToStart => |e, _, cx| e.erase(cx, |_, b, at| { let (l, c) = b.pos(at); if c == 0 { at.saturating_sub(1)..at } else { b.at(l, 0)..at } });
            Newline => |e, _, cx| { if e.popup.is_some() { return e.accept(cx); } if e.mode == Mode::Full { e.newline(cx) } else { cx.emit(Event::Submit) } };
            HardNewline => |e, _, cx| if e.mode == Mode::Line { cx.emit(Event::Submit) } else { e.newline(cx) };
            Outdent => |e, w, cx| if e.mode == Mode::Full { e.indent(true, cx) } else if e.focus.tab_stop { w.focus_prev(cx) };
            Escape => |e, w, cx| { if e.hush() | e.sign.take().is_some() || e.hover.take().is_some() { return cx.notify(); } if e.mode == Mode::Full && e.find.is_some() { return e.close_find(w, cx); } if e.sels.len() > 1 || e.mode == Mode::Full && !e.sels[0].is_empty() { let s = e.sels[0]; return e.select(vec![if e.sels.len() > 1 { s } else { Sel::caret(s.head) }], cx); } cx.emit(Event::Cancel); };
            SelectAll => |e, _, cx| { let n = e.buf.borrow().len(); e.sels = vec![Sel::new(0, n)]; cx.emit(Event::Moved); cx.notify(); };
        }
        d = d.on_action(cx.listener(Self::backspace)).on_action(cx.listener(Self::copy)).on_action(cx.listener(Self::cut)).on_action(cx.listener(Self::paste)).on_action(cx.listener(Self::undo)).on_action(cx.listener(Self::redo)).on_action(cx.listener(Self::on_tab));
        if full {
            on! {
                NewlineBelow => |e, _, cx| { e.shift(false, cx, |_, b, s| (b.at(b.pos(s.head).0, usize::MAX), None)); e.newline(cx) };
                NewlineAbove => |e, _, cx| { let v = { let b = e.buf.borrow(); e.touched().into_iter().map(|l| { let i: String = b.line_text(l).chars().take_while(|c| c.is_whitespace()).collect(); (b.at(l, 0)..b.at(l, 0), format!("{i}\n")) }).collect() }; e.change(v, Kind::Other, cx); e.shift(false, cx, |_, _, s| (s.head - 1, None)) };
                LineUp => |e, _, cx| e.move_lines(false, cx);
                LineDown => |e, _, cx| e.move_lines(true, cx);
                CopyLineUp => |e, _, cx| e.copy_lines(false, cx);
                CopyLineDown => |e, _, cx| e.copy_lines(true, cx);
                DeleteLine => |e, _, cx| e.delete_lines(cx);
                NextMatch => |e, _, cx| e.next_match(false, cx);
                AllMatches => |e, _, cx| e.next_match(true, cx);
                CursorAbove => |e, _, cx| e.add_caret(-1, cx);
                CursorBelow => |e, _, cx| e.add_caret(1, cx);
                SelectLine => |e, _, cx| { let v = { let b = e.buf.borrow(); e.sels.iter().map(|s| { let (a, z) = (b.pos(s.start()).0, b.pos(s.end()).0); Sel::new(b.at(a, 0), if z + 1 < b.lines() { b.at(z + 1, 0) } else { b.len() }) }).collect() }; e.select(v, cx) };
                JumpBracket => |e, _, cx| e.shift(false, cx, |_, b, s| (Self::brackets(b, s.head).map_or(s.head, |p| p.1), None));
                Find => |e, w, cx| e.open_find(false, w, cx);
                Replace => |e, w, cx| e.open_find(true, w, cx);
                FindNext => |e, _, cx| e.step_find(1, cx);
                FindPrev => |e, _, cx| e.step_find(-1, cx);
                Fold => |e, _, cx| { let l = e.cursor().0; if !e.folds.contains(&l) { e.toggle_fold(l, cx) } };
                Unfold => |e, _, cx| { let l = e.cursor().0; if e.folds.contains(&l) { e.toggle_fold(l, cx) } };
                FoldAll => |e, _, cx| e.fold_all(true, cx);
                UnfoldAll => |e, _, cx| e.fold_all(false, cx);
                Definition => |e, _, cx| e.definition(cx);
                Complete => |e, _, cx| e.complete(true, cx); SortClasses => |e, _, cx| e.sort_classes(cx); FixLint => |e, _, cx| e.fix_all(cx).detach();
                Hover => |e, _, cx| { let at = e.head(); e.show_hover(at, cx) };
                FormatDoc => |_, _, cx| cx.emit(Event::Format(false)); FormatPart => |_, _, cx| cx.emit(Event::Format(true));
                WordWrap => |e, _, cx| { e.wrap = !e.wrap; e.rows_key.0 = u64::MAX; cx.notify() };
                NextProblem => |e, _, cx| e.next_problem(cx);
                Rename => |_, _, cx| cx.emit(Event::Rename);
                References => |_, _, cx| cx.emit(Event::References);
                QuickFix => |_, _, cx| cx.emit(Event::QuickFix);
                Signature => |e, _, cx| e.signature(cx);
            }
            d = d.on_action(cx.listener(Self::toggle_comment)).on_action(cx.listener(Self::block_comment));
        }
        d.child(canvas(|_, _, _| (), move |b, _, w, cx| me.update(cx, |e, cx| {
                let old = e.row_count();
                let was = e.scroll;
                e.paint(b, w, cx);
                // The other side of a comparison follows.
                if e.sheet.is_some() && e.scroll != was { let me = cx.entity(); w.defer(cx, move |_, cx| me.update(cx, |_, cx| cx.notify())); }
                // The height was a guess until now.
                if e.mode == Mode::Auto && e.row_count() != old { let me = cx.entity(); w.on_next_frame(move |_, cx| me.update(cx, |_, cx| cx.notify())); }
            })).size_full())
            .children(self.conflict_view(&u, cx)).children(self.hover_view(&u)).children(self.sign_view(&u)).children(self.popup_view(&u, cx)).children(self.waiting_view(&u)).children(self.find_view(&u, cx))
    }
}

pub fn keys() -> Vec<KeyBinding> {
    let e = Some("Editor");
    let f = Some("Editor && full");
    use crate::workspace::AskSelection;
    macro_rules! k { ($($c:expr => { $($k:literal $a:ident),* $(,)? })*) => { vec![$($(KeyBinding::new($k, $a, $c),)*)*] } }
    k! {
        e => { "left" Left, "right" Right, "up" Up, "down" Down, "shift-left" SelLeft, "shift-right" SelRight, "shift-up" SelUp, "shift-down" SelDown,
            "ctrl-b" Left, "ctrl-f" Right, "ctrl-p" Up, "ctrl-n" Down, "ctrl-a" Home, "ctrl-e" End, "ctrl-d" Delete, "ctrl-h" Backspace,
            "alt-left" WordLeft, "alt-right" WordRight, "shift-alt-left" SelWordLeft, "shift-alt-right" SelWordRight, "cmd-left" Home, "cmd-right" End, "home" Home, "end" End,
            "shift-cmd-left" SelHome, "shift-cmd-right" SelEnd, "shift-home" SelHome, "shift-end" SelEnd, "cmd-up" DocStart, "cmd-down" DocEnd, "shift-cmd-up" SelDocStart, "shift-cmd-down" SelDocEnd,
            "pageup" PageUp, "pagedown" PageDown, "shift-pageup" SelPageUp, "shift-pagedown" SelPageDown, "backspace" Backspace, "shift-backspace" Backspace, "delete" Delete, "alt-backspace" DeleteWord, "alt-delete" DeleteWordRight, "cmd-backspace" DeleteToStart,
            "enter" Newline, "shift-enter" HardNewline, "tab" Tab, "shift-tab" Outdent, "escape" Escape, "cmd-a" SelectAll, "cmd-c" Copy, "cmd-x" Cut, "cmd-v" Paste, "cmd-z" Undo, "shift-cmd-z" Redo }
        f => { "alt-k" AskSelection, "cmd-enter" NewlineBelow, "shift-cmd-enter" NewlineAbove, "cmd-/" ToggleComment, "shift-alt-a" BlockComment, "alt-up" LineUp, "alt-down" LineDown, "shift-alt-up" CopyLineUp, "shift-alt-down" CopyLineDown,
            "shift-cmd-k" DeleteLine, "cmd-d" NextMatch, "shift-cmd-l" AllMatches, "alt-cmd-up" CursorAbove, "alt-cmd-down" CursorBelow, "cmd-l" SelectLine, "shift-cmd-\\" JumpBracket,
            "cmd-]" Tab, "cmd-[" Outdent, "cmd-f" Find, "alt-cmd-f" Replace, "cmd-g" FindNext, "shift-cmd-g" FindPrev, "f3" FindNext, "shift-f3" FindPrev, "alt-cmd-[" Fold, "alt-cmd-]" Unfold, "cmd-k cmd-0" FoldAll, "cmd-k cmd-j" UnfoldAll,
            "f12" Definition, "ctrl-space" Complete, "cmd-k cmd-i" Hover, "shift-alt-f" FormatDoc, "cmd-k cmd-f" FormatPart, "alt-z" WordWrap, "f8" NextProblem, "f2" Rename, "shift-f12" References, "cmd-." QuickFix, "shift-cmd-space" Signature }
    }
}

/// Where a place in the text is once these edits, which are in order, are made.
fn moved(at: usize, edits: &[(Range<usize>, String)]) -> usize {
    let mut to = at;
    for (r, s) in edits.iter().take_while(|e| e.0.start < at) {
        let (n, old) = (s.chars().count(), r.end.min(at) - r.start);
        to = to - old + if r.end <= at { n } else { n.min(old) };
    }
    to
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;
    #[test]
    fn links_in_output() {
        let go = |t: &str, at| link(t, at).map(|r| r.map(|v| (v["uri"].as_str().unwrap().to_string(), v["range"]["start"]["line"].as_u64().unwrap(), v["range"]["start"]["character"].as_u64().unwrap())));
        assert_eq!(go("#1\tfile:///a/b%20c.js#12", 9), Some(Ok(("file:///a/b%20c.js".into(), 11, 0))));
        assert_eq!(go("at file:///a/b.js:3:7", 21), Some(Ok(("file:///a/b.js".into(), 2, 6))));
        assert_eq!(go("file:///a/b.js", 0), Some(Ok(("file:///a/b.js".into(), 0, 0))));
        assert_eq!(go("see (https://x.y/z?a=1).", 8), Some(Err("https://x.y/z?a=1".into())));
        assert!(go("#1 file:///a", 1).is_none() && go("", 0).is_none() && go("plain words", 4).is_none());
    }
    #[test]
    fn looks_go_over_runs() {
        let f = font("x");
        let show = |lens: &[usize], parts: &[(Range<usize>, Hsla)]| over(lens.iter().map(|n| run(*n, &f, black())).collect(), parts, |r, c| r.color = *c).iter().map(|r| format!("{}{}", r.len, if r.color == black() { "" } else { "!" })).collect::<Vec<_>>().join(" ");
        let part = |r: Range<usize>| (r, white());
        assert_eq!(show(&[3, 4], &[part(1..2), part(2..5)]), "1 1! 1! 2! 2");
        assert_eq!(show(&[3, 4], &[part(0..7)]), "3! 4!");
        assert_eq!(show(&[5], &[part(4..9), part(9..12)]), "4 1!");
        assert_eq!(show(&[5], &[]), "5");
    }
    #[test]
    fn keeps_its_place() {
        let e = [(2..4, "é".to_string()), (6..9, "longer".into()), (12..12, "x".into())];
        assert_eq!([0, 2, 3, 4, 5, 6, 8, 9, 12, 13].map(|p| moved(p, &e)), [0, 2, 3, 3, 4, 5, 7, 11, 14, 16]);
    }
    /// The quick way for plain letters has to rank as the other one does.
    #[test]
    fn finds_where_a_name_stands() {
        assert_eq!(named_at("class ThreadPool(Base):", "ThreadPool"), 6);
        assert_eq!(named_at("@née\ndef go(go2):", "go"), 9);
        assert_eq!(named_at("func (s *Server) Close() error {", "(*Server).Close"), 17);
        assert_eq!(named_at("step3(p)", "step3()"), 0);
        assert_eq!((named_at("let logs = log;", "log"), named_at("x", "y"), named_at("x", "")), (11, 0, 0));
    }
    #[test]
    fn ranks_names_alike() {
        let names = ["src/vs/editor/editorService.ts", "README.md", "a-b_c.TS", "lib/HTTPServer.java", "x", "IEditorService", "node.test-Edge.js"];
        for q in ["e", "es", "EdS", "service", "a_c", "htt", "x", "tsx", "readme.md", "e.j"] { for n in names { assert_eq!(fuzzy(q, n).map(|s| s + (n.len() as i32) / 4), fuzzy(q, &format!("{n}\u{e9}")).map(|s| s + (n.len() as i32 + 1) / 4), "{q} in {n}"); } }
    }
    #[test]
    fn html_is_finished() {
        let ask = |t: &str| { let at = t.find('|').unwrap(); html_ask(&t.replace('|', ""), at) };
        assert_eq!(ask("<p>\n<se|\n</p>"), Some(("<p>\n<\n</p>".into(), 5)));
        assert_eq!(ask("<a cl|\n</p>"), Some(("<a >\n</p>".into(), 3)));
        assert_eq!(ask("<a cl|>x"), Some(("<a >x".into(), 3)));
        assert!(ask("<a class=\"b|\">").is_none() && ask("<p>wor|d").is_none());
    }
    #[test]
    fn reads_signatures() {
        let v = json!({"signatures":[{"label":"f(é: a, b: c)","parameters":[{"label":"é: a"},{"label":[8, 12]}]}],"activeParameter":1});
        let s = read_sign(&v, 0).unwrap();
        assert_eq!(&s.label[s.on], "b: c");
        assert!(read_sign(&Value::Null, 0).is_none());
    }
    #[test]
    fn snippets_expand() {
        assert_eq!(expand_snippet("for ${1:i} in ${2|a,b|} {\n\t$0\n}"), ("for i in a {\n\t\n}".into(), 4..5));
        assert_eq!(expand_snippet("a\\$b ${TM_FILENAME/(.*)/x/}!$0").0, "a$b !");
        assert_eq!(expand_snippet("accelerate($0)"), ("accelerate()".into(), 11..11));
        assert_eq!(expand_snippet("dirty()$0"), ("dirty()".into(), 7..7));
        assert_eq!(expand_snippet("copy(${1:int a}, ${2:int b})$0"), ("copy(int a, int b)".into(), 5..10));
    }
    #[test]
    fn fuzzy_prefers_starts() {
        assert!(fuzzy("gcs", "get_cursor_style").unwrap() > fuzzy("gcs", "magics").unwrap_or(-99));
        assert!(fuzzy("xyz", "abc").is_none());
        assert!(fuzzy("main", "main.rs").unwrap() > fuzzy("main", "domain.rs").unwrap());
    }
    #[test]
    fn tabs_open_out() { assert_eq!(display("a\tb", 4), ("a   b".into(), vec![0, 1, 4, 5])); }
    #[test]
    fn brackets_match() {
        let b = Buffer::new("f(a[1], {b})");
        assert_eq!(Editor::brackets(&b, 1), Some((1, 11)));
        assert_eq!(Editor::brackets(&b, 12), Some((11, 1)));
    }
}
