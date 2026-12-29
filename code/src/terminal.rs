//! A terminal, on Alacritty's emulator.
use crate::{config, theme::ui};
use alacritty_terminal::{event::{Event as AEvent, EventListener, WindowSize}, event_loop::{EventLoop, EventLoopSender, Msg}, grid::{Dimensions, Scroll}, index::{Column, Line, Point as APoint, Side}, selection::{Selection, SelectionType}, sync::FairMutex, term::{Config, Term, TermMode, cell::Flags}, tty, vte::ansi::{self, Color as AColor, CursorShape, NamedColor}};
use futures::{StreamExt, channel::mpsc};
use gpui::{prelude::*, *};
use std::{path::Path, sync::Arc, time::Duration};

actions!(terminal, [TermCopy, TermPaste, TermClear, TermKeyTab, TermKeyBackTab]);

#[derive(Clone)]
struct Proxy(mpsc::UnboundedSender<AEvent>);
impl EventListener for Proxy { fn send_event(&self, e: AEvent) { let _ = self.0.unbounded_send(e); } }
#[derive(Clone, Copy, PartialEq)]
struct Size { cols: usize, rows: usize }
impl Dimensions for Size { fn total_lines(&self) -> usize { self.rows } fn screen_lines(&self) -> usize { self.rows } fn columns(&self) -> usize { self.cols } }

pub struct Terminal { pub focus: FocusHandle, term: Arc<FairMutex<Term<Proxy>>>, tx: EventLoopSender, size: Size, cell: (f32, f32), bounds: Bounds<Pixels>, pub title: String, pub done: bool, code: Option<i32>, /// The task it runs and whether to keep it once finished; it stays open then, with the task's name.
    pub task: Option<(String, bool)>, pub shut: bool, /// Tells whoever waits for the task how it ended.
    pub ending: Option<std::rc::Rc<std::cell::RefCell<Option<futures::channel::oneshot::Sender<Option<i32>>>>>>, selecting: bool, wheel: f32, _pump: Task<()> }
/// The exit code, unless it was stopped by a signal.
pub struct Exited(pub Option<i32>);
impl EventEmitter<Exited> for Terminal {}
impl Drop for Terminal { fn drop(&mut self) { let _ = self.tx.send(Msg::Shutdown); } }

impl Terminal {
    pub fn open(cwd: &Path, run: Option<(String, Vec<String>)>, cx: &mut App) -> anyhow::Result<Entity<Self>> {
        let env = config::shell_env();
        let (program, args) = run.unwrap_or_else(|| (env.get("SHELL").cloned().unwrap_or("/bin/zsh".into()), vec!["-l".into()]));
        let title = program.rsplit('/').next().unwrap_or("shell").to_string();
        let mut vars = env.clone();
        for k in ["CLAUDECODE", "CLAUDE_CODE_ENTRYPOINT", "TERM_SESSION_ID"] { vars.remove(k); }
        vars.insert("TERM".into(), "xterm-256color".into());
        vars.insert("COLORTERM".into(), "truecolor".into());
        vars.insert("TERM_PROGRAM".into(), "Kalpa Code".into());
        vars.entry("LANG".into()).or_insert("en_US.UTF-8".into());
        let size = Size { cols: 80, rows: 24 };
        let ws = WindowSize { num_lines: 24, num_cols: 80, cell_width: 8, cell_height: 18 };
        let pty = tty::new(&tty::Options { shell: Some(tty::Shell::new(program, args)), working_directory: Some(cwd.into()), drain_on_exit: true, env: vars }, ws, 0)?;
        let (tx, mut rx) = mpsc::unbounded();
        let proxy = Proxy(tx);
        let term = Arc::new(FairMutex::new(Term::new(Config { scrolling_history: 5000, ..Default::default() }, &size, proxy.clone())));
        let ev = EventLoop::new(term.clone(), proxy, pty, true, false)?;
        let tx = ev.channel();
        ev.spawn();
        Ok(cx.new(|cx| { let pump = cx.spawn(async move |this, cx| {
            while let Some(e) = rx.next().await {
                let mut batch = vec![e];
                // Output comes in floods; draw once for each.
                cx.background_executor().timer(Duration::from_millis(6)).await;
                while let Ok(e) = rx.try_recv() { batch.push(e); if batch.len() > 5000 { break; } }
                let ok = this.update(cx, |t: &mut Self, cx| {
                    for e in batch { match e {
                        AEvent::PtyWrite(s) => t.write(s.into_bytes()),
                        AEvent::Title(s) => if t.task.is_none() { t.title = s },
                        AEvent::ClipboardStore(_, s) => cx.write_to_clipboard(ClipboardItem::new_string(s)),
                        AEvent::ColorRequest(i, f) => { let u = ui(cx); let c: Rgba = match i { 0..16 => u.ansi[i], 257 => u.panel_bg, _ => u.fg }.into(); t.write(f(alacritty_terminal::vte::ansi::Rgb { r: (c.r * 255.) as u8, g: (c.g * 255.) as u8, b: (c.b * 255.) as u8 }).into_bytes()); }
                        AEvent::TextAreaSizeRequest(f) => { let s = t.window_size(); t.write(f(s).into_bytes()); }
                        // What it still had to say is read after this, and then comes Exit.
                        AEvent::ChildExit(s) => t.code = s.code(),
                        AEvent::Exit => if !t.done { t.done = true; cx.emit(Exited(t.code)); },
                        _ => {}
                    } }
                    cx.notify();
                });
                if ok.is_err() { return; }
            }
        });
        Terminal { focus: cx.focus_handle(), term, tx, size, cell: (8., 18.), bounds: Default::default(), title, done: false, code: None, task: None, shut: false, ending: None, selecting: false, wheel: 0., _pump: pump } }))
    }
    fn window_size(&self) -> WindowSize { WindowSize { num_lines: self.size.rows as u16, num_cols: self.size.cols as u16, cell_width: self.cell.0 as u16, cell_height: self.cell.1 as u16 } }
    pub fn write(&self, b: Vec<u8>) { if !b.is_empty() { let _ = self.tx.send(Msg::Input(b.into())); } }
    /// Shows something of the app's own among what the program says.
    pub fn tell(&self, s: &str) { let mut p: ansi::Processor<ansi::StdSyncHandler> = ansi::Processor::new(); p.advance(&mut *self.term.lock(), s.as_bytes()); }
    /// Everything said so far, with lines that were wrapped to fit put together again.
    pub fn lines(&self) -> Vec<String> {
        let t = self.term.lock();
        let g = t.grid();
        let (mut v, mut on) = (vec![String::new()], false);
        for l in g.topmost_line().0..=g.bottommost_line().0 {
            let row = &g[Line(l)];
            if !on && !(v.len() == 1 && v[0].is_empty()) { v.push(String::new()); }
            let s = v.last_mut().unwrap();
            for c in 0..g.columns() { let c = &row[Column(c)]; if !c.flags.intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER) { s.push(c.c); } }
            on = g.columns() > 0 && row[Column(g.columns() - 1)].flags.contains(Flags::WRAPLINE);
            if !on { s.truncate(s.trim_end().len()); }
        }
        v
    }
    pub fn send_text(&self, s: &str) { self.write(s.as_bytes().to_vec()); }

    fn key(&mut self, e: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let k = &e.keystroke;
        let m = k.modifiers;
        if m.platform { return; }
        let app = self.term.lock().mode().contains(TermMode::APP_CURSOR);
        let n = 1 + m.shift as u8 + m.alt as u8 * 2 + m.control as u8 * 4;
        let arrow = |c: char| if n > 1 { format!("\x1b[1;{n}{c}") } else if app { format!("\x1bO{c}") } else { format!("\x1b[{c}") };
        let tilde = |c: u8| if n > 1 { format!("\x1b[{c};{n}~") } else { format!("\x1b[{c}~") };
        let s = match k.key.as_str() {
            "enter" => if m.shift || m.alt { "\x1b\r".into() } else { "\r".into() },
            "backspace" => if m.alt { "\x1b\x7f".into() } else if m.control { "\x08".into() } else { "\x7f".into() },
            "escape" => "\x1b".into(),
            "up" => arrow('A'), "down" => arrow('B'),
            "right" => if m.alt && !m.shift && !m.control { "\x1bf".into() } else { arrow('C') }, "left" => if m.alt && !m.shift && !m.control { "\x1bb".into() } else { arrow('D') },
            "home" => arrow('H'), "end" => arrow('F'), "pageup" => tilde(5), "pagedown" => tilde(6), "delete" => tilde(3), "insert" => tilde(2),
            "f1" => "\x1bOP".into(), "f2" => "\x1bOQ".into(), "f3" => "\x1bOR".into(), "f4" => "\x1bOS".into(),
            "f5" => tilde(15), "f6" => tilde(17), "f7" => tilde(18), "f8" => tilde(19), "f9" => tilde(20), "f10" => tilde(21), "f11" => tilde(23), "f12" => tilde(24),
            "space" if m.control => "\0".into(),
            key if m.control && key.len() == 1 => {
                let c = key.as_bytes()[0].to_ascii_lowercase();
                match c { b'a'..=b'z' => ((c - b'a' + 1) as char).to_string(), b'[' => "\x1b".into(), b'\\' => "\x1c".into(), b']' => "\x1d".into(), b'-' | b'/' => "\x1f".into(), _ => return }
            }
            _ => return, // Plain text arrives through the input handler, as it may be composed.
        };
        self.term.lock().scroll_display(Scroll::Bottom);
        self.write(s.into_bytes());
        cx.stop_propagation();
    }
    fn grid_point(&self, p: Point<Pixels>) -> (APoint, Side) {
        let (x, y) = (f32::from(p.x - self.bounds.left()).max(0.), f32::from(p.y - self.bounds.top()).max(0.));
        let col = ((x / self.cell.0) as usize).min(self.size.cols - 1);
        let row = ((y / self.cell.1) as usize).min(self.size.rows - 1);
        let off = self.term.lock().grid().display_offset();
        (APoint::new(Line(row as i32 - off as i32), Column(col)), if x / self.cell.0 - col as f32 > 0.5 { Side::Right } else { Side::Left })
    }
    fn paste(&mut self, _: &TermPaste, _: &mut Window, cx: &mut Context<Self>) {
        let Some(t) = cx.read_from_clipboard().and_then(|c| c.text()) else { return };
        // An escape inside pasted text could end the bracket early and run what follows.
        let t = t.replace("\r\n", "\r").replace('\n', "\r").replace('\x1b', "");
        if self.term.lock().mode().contains(TermMode::BRACKETED_PASTE) { self.send_text(&format!("\x1b[200~{t}\x1b[201~")); } else { self.send_text(&t); }
    }
    fn wheel(&mut self, e: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.wheel += f32::from(e.delta.pixel_delta(px(self.cell.1)).y);
        let n = (self.wheel / self.cell.1).trunc();
        if n == 0. { return; }
        self.wheel -= n * self.cell.1;
        let mode = *self.term.lock().mode();
        let count = n.abs() as usize;
        if mode.intersects(TermMode::MOUSE_MODE) && mode.contains(TermMode::SGR_MOUSE) {
            let (p, _) = self.grid_point(e.position);
            self.send_text(&format!("\x1b[<{};{};{}M", if n > 0. { 64 } else { 65 }, p.column.0 + 1, p.line.0.max(0) + 1).repeat(count));
        } else if mode.contains(TermMode::ALT_SCREEN) { self.send_text(&(if n > 0. { "\x1bOA" } else { "\x1bOB" }).repeat(count)); }
        else { self.term.lock().scroll_display(Scroll::Delta(n as i32)); }
        cx.stop_propagation();
        cx.notify();
    }
    fn paint(&mut self, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let u = ui(cx);
        let fsize = config::Settings::get(cx).num("terminal.integrated.fontSize", 12.).clamp(6., 40.) as f32;
        let fnt = font("Geist Mono");
        let id = window.text_system().resolve_font(&fnt);
        let cw: f32 = window.text_system().advance(id, px(fsize), 'm').map_or(fsize * 0.6, |s| s.width.into());
        let ch = (fsize * 1.45).round();
        self.bounds = bounds;
        let size_now = Size { cols: ((f32::from(bounds.size.width) / cw) as usize).max(4), rows: ((f32::from(bounds.size.height) / ch) as usize).max(2) };
        self.cell = (cw, ch);
        if size_now != self.size { self.size = size_now; self.term.lock().resize(size_now); let _ = self.tx.send(Msg::Resize(self.window_size())); }
        window.handle_input(&self.focus, ElementInputHandler::new(bounds, cx.entity()), cx);
        let focused = self.focus.is_focused(window);
        let color = |c: AColor| -> Hsla { match c {
            AColor::Named(n) => match n { NamedColor::Background => u.panel_bg, NamedColor::Foreground | NamedColor::BrightForeground | NamedColor::Cursor => u.fg, NamedColor::DimForeground => u.dim, n => { let i = n as usize; if i < 16 { u.ansi[i] } else { u.ansi[(i.wrapping_sub(NamedColor::DimBlack as usize)) % 8].opacity(0.7) } } },
            AColor::Spec(c) => Rgba { r: c.r as f32 / 255., g: c.g as f32 / 255., b: c.b as f32 / 255., a: 1. }.into(),
            AColor::Indexed(i) => match i { 0..16 => u.ansi[i as usize], 16..232 => { let i = i - 16; let f = |v: u8| if v == 0 { 0. } else { (55. + v as f32 * 40.) / 255. }; Rgba { r: f(i / 36), g: f(i / 6 % 6), b: f(i % 6), a: 1. }.into() } _ => { let v = (8. + (i - 232) as f32 * 10.) / 255.; Rgba { r: v, g: v, b: v, a: 1. }.into() } },
        } };
        let term = self.term.lock();
        let content = term.renderable_content();
        let off = content.display_offset as i32;
        let sel = content.selection;
        let cursor = content.cursor;
        let mut rows: Vec<(String, Vec<TextRun>)> = vec![(String::new(), vec![]); size_now.rows];
        let mut backs: Vec<(usize, usize, Hsla)> = vec![];
        let mut signs: Vec<(usize, usize, char, Hsla)> = vec![];
        for c in content.display_iter {
            let row = (c.point.line.0 + off) as usize;
            if row >= rows.len() || c.flags.intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER) { continue; }
            let (mut fg, mut bg) = (color(c.fg), color(c.bg));
            if c.flags.contains(Flags::INVERSE) { std::mem::swap(&mut fg, &mut bg); }
            if c.flags.contains(Flags::DIM) { fg = fg.opacity(0.65); }
            if sel.is_some_and(|s| s.contains(c.point)) { bg = u.selection; }
            if bg != u.panel_bg { let w = if c.flags.contains(Flags::WIDE_CHAR) { 2 } else { 1 }; for i in 0..w { backs.push((row, c.point.column.0 + i, bg)); } }
            let (text, runs) = &mut rows[row];
            let n = text.len();
            // Prompt symbols no ordinary font has are drawn below.
            let sign = matches!(c.c, '\u{e0a0}' | '\u{e0b0}'..='\u{e0b3}');
            if sign { signs.push((row, c.point.column.0, c.c, fg)); }
            text.push(if sign || c.flags.contains(Flags::HIDDEN) || c.c.is_control() { ' ' } else { c.c });
            for z in c.zerowidth().into_iter().flatten() { text.push(*z); }
            if c.flags.contains(Flags::WIDE_CHAR) { text.push('\u{200b}'); }
            let mut f = fnt.clone();
            if c.flags.contains(Flags::BOLD) { f.weight = FontWeight::BOLD; }
            if c.flags.contains(Flags::ITALIC) { f.style = FontStyle::Italic; }
            let under = c.flags.intersects(Flags::ALL_UNDERLINES).then(|| UnderlineStyle { thickness: px(1.), color: Some(fg), wavy: c.flags.contains(Flags::UNDERCURL) });
            let strike = c.flags.contains(Flags::STRIKEOUT).then(|| StrikethroughStyle { thickness: px(1.), color: Some(fg) });
            let len = text.len() - n;
            match runs.last_mut() { Some(r) if r.font == f && r.color == fg && r.underline == under && r.strikethrough == strike => r.len += len, _ => runs.push(TextRun { len, font: f, color: fg, background_color: None, underline: under, strikethrough: strike }) }
        }
        drop(term);
        let at = |row: usize, col: usize| point(bounds.left() + px(col as f32 * cw), bounds.top() + px(row as f32 * ch));
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            let mut i = 0;
            while i < backs.len() { let (r, c, h) = backs[i]; let mut j = i + 1; while j < backs.len() && backs[j] == (r, c + j - i, h) { j += 1; } window.paint_quad(fill(Bounds::new(at(r, c), size(px((j - i) as f32 * cw), px(ch))), h)); i = j; }
            let cr = cursor.point.line.0 + off;
            let show = cr >= 0 && (cr as usize) < size_now.rows && cursor.shape != CursorShape::Hidden && !self.done;
            if show {
                let q = Bounds::new(at(cr as usize, cursor.point.column.0), size(px(if cursor.shape == CursorShape::Beam { 2. } else { cw }), px(ch)));
                if focused { window.paint_quad(fill(q, u.cursor.opacity(if cursor.shape == CursorShape::Beam { 1. } else { 0.55 })).corner_radii(px(2.))); } else { window.paint_quad(outline(q, u.dim, BorderStyle::Solid)); }
            }
            for (r, (text, runs)) in rows.into_iter().enumerate() {
                if text.trim_end().is_empty() { continue; }
                let l = window.text_system().shape_line(text.into(), px(fsize), &runs, Some(px(cw)));
                let _ = l.paint(at(r, 0), px(ch), TextAlign::Left, None, window, cx);
            }
            for (r, c, s, fg) in signs {
                if s == '\u{e0a0}' {
                    let g = crate::icons::glyph("git-branch");
                    let run = TextRun { len: g.len(), font: font("codicon"), color: fg, background_color: None, underline: None, strikethrough: None };
                    let _ = window.text_system().shape_line(g, px(fsize), &[run], None).paint(at(r, c), px(ch), TextAlign::Left, None, window, cx);
                    continue;
                }
                let (a, z) = (at(r, c), at(r + 1, c + 1));
                let (flat, tip) = if s <= '\u{e0b1}' { (a.x, z.x) } else { (z.x, a.x) };
                let mut p = if matches!(s, '\u{e0b0}' | '\u{e0b2}') { PathBuilder::fill() } else { PathBuilder::stroke(px(1.)) };
                p.move_to(point(flat, a.y)); p.line_to(point(tip, (a.y + z.y) / 2.)); p.line_to(point(flat, z.y));
                if let Ok(p) = p.build() { window.paint_path(p, fg); }
            }
        });
    }
}
impl EntityInputHandler for Terminal {
    fn text_for_range(&mut self, _: std::ops::Range<usize>, _: &mut Option<std::ops::Range<usize>>, _: &mut Window, _: &mut Context<Self>) -> Option<String> { None }
    fn selected_text_range(&mut self, _: bool, _: &mut Window, _: &mut Context<Self>) -> Option<UTF16Selection> { Some(UTF16Selection { range: 0..0, reversed: false }) }
    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<std::ops::Range<usize>> { None }
    fn unmark_text(&mut self, _: &mut Window, _: &mut Context<Self>) {}
    fn replace_text_in_range(&mut self, _: Option<std::ops::Range<usize>>, t: &str, _: &mut Window, _: &mut Context<Self>) { { let mut g = self.term.lock(); g.selection = None; g.scroll_display(Scroll::Bottom); } self.send_text(t); }
    fn replace_and_mark_text_in_range(&mut self, _: Option<std::ops::Range<usize>>, _: &str, _: Option<std::ops::Range<usize>>, _: &mut Window, _: &mut Context<Self>) {}
    fn bounds_for_range(&mut self, _: std::ops::Range<usize>, b: Bounds<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<Bounds<Pixels>> { let p = self.term.lock().grid().cursor.point; Some(Bounds::new(point(b.left() + px(p.column.0 as f32 * self.cell.0), b.top() + px(p.line.0 as f32 * self.cell.1)), size(px(self.cell.0), px(self.cell.1)))) }
    fn character_index_for_point(&mut self, _: Point<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<usize> { None }
}
impl Render for Terminal {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement { crate::drawn("terminal");
        let me = cx.entity();
        div().key_context("Terminal").track_focus(&self.focus).size_full().cursor(CursorStyle::IBeam)
            .on_key_down(cx.listener(Self::key)).on_scroll(cx.listener(Self::wheel)).on_action(cx.listener(Self::paste))
            .on_action(cx.listener(|t, _: &TermKeyTab, _, _| t.send_text("\t"))).on_action(cx.listener(|t, _: &TermKeyBackTab, _, _| t.send_text("\x1b[Z")))
            .on_action(cx.listener(|t, _: &TermCopy, _, cx| { if let Some(s) = t.term.lock().selection_to_string() { cx.write_to_clipboard(ClipboardItem::new_string(s)); } }))
            .on_action(cx.listener(|t, _: &TermClear, _, cx| { t.term.lock().grid_mut().clear_history(); t.send_text("\x0c"); cx.notify(); }))
            .on_mouse_down(MouseButton::Left, cx.listener(|t, e: &MouseDownEvent, w, cx| {
                w.focus(&t.focus, cx);
                let (p, s) = t.grid_point(e.position);
                let kind = match e.click_count { 1 => SelectionType::Simple, 2 => SelectionType::Semantic, _ => SelectionType::Lines };
                t.term.lock().selection = Some(Selection::new(kind, p, s));
                t.selecting = true;
                cx.notify();
            }))
            .on_mouse_down(MouseButton::Right, cx.listener(|t, e: &MouseDownEvent, w, cx| {
                cx.stop_propagation();
                w.focus(&t.focus, cx);
                let some = t.term.lock().selection_to_string().is_some_and(|s| !s.is_empty());
                let f = &t.focus;
                let m = crate::menu::Items::default().action(some, "Copy", TermCopy, f, cx).action(true, "Paste", TermPaste, f, cx).line().action(true, "Clear", TermClear, f, cx).line()
                    .action(true, "New Terminal", crate::workspace::NewTerminal, f, cx).add("End Terminal", |w, window, cx| w.end_terminal(window, cx));
                crate::menu::show(e.position, m, w, cx);
            }))
            .on_mouse_move(cx.listener(|t, e: &MouseMoveEvent, _, cx| if t.selecting { if e.pressed_button != Some(MouseButton::Left) { t.selecting = false; return; } let (p, s) = t.grid_point(e.position); if let Some(sel) = &mut t.term.lock().selection { sel.update(p, s); } cx.notify(); }))
            .on_mouse_up(MouseButton::Left, cx.listener(|t, _, _, _| t.selecting = false))
            .child(canvas(|_, _, _| (), move |b, _, w, cx| me.update(cx, |t, cx| t.paint(b, w, cx))).size_full())
    }
}
pub fn keys() -> Vec<KeyBinding> {
    let c = Some("Terminal");
    vec![KeyBinding::new("cmd-c", TermCopy, c), KeyBinding::new("cmd-v", TermPaste, c), KeyBinding::new("cmd-k", TermClear, c), KeyBinding::new("tab", TermKeyTab, c), KeyBinding::new("shift-tab", TermKeyBackTab, c)]
}
