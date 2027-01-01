//! The keyboard shortcuts page: every command with its keys, and recording new ones.
use crate::{editor::Editor, icons::icon, keys::{self, Keys, Press, Shortcuts}, menu::Items, side::text_button, theme::{Ui, ui}, workspace::*};
use gpui::{prelude::*, *};
use std::{ops::Range, rc::Rc};

pub struct Page { field: Entity<Editor>, scroll: UniformListScrollHandle, taking: Option<Taking>, _sub: Subscription }
/// Keys being pressed for a command. `old` is the shortcut they replace.
struct Taking { id: &'static str, title: &'static str, old: Option<(Keys, bool)>, keys: Keys, hint: bool, _sub: Subscription }
#[derive(Clone)]
struct Row { id: &'static str, title: &'static str, keys: Option<(Keys, bool)> }

impl Workspace {
    pub fn open_shortcuts(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.keys_page.is_none() {
            let field = cx.new(|cx| Editor::field(crate::editor::Mode::Line, "Search by name or keys, such as save or cmd+s", window, cx));
            let sub = cx.observe(&field, |_, _, cx| cx.notify());
            self.keys_page = Some(Page { field, scroll: UniformListScrollHandle::new(), taking: None, _sub: sub });
        }
        self.show(Tab::Keys, window, cx);
        if let Some(p) = &self.keys_page { let f = p.field.read(cx).focus.clone(); window.focus(&f, cx); }
    }
    fn shortcut_rows(&self, cx: &App) -> Vec<Row> {
        let on = &cx.global::<Shortcuts>().on;
        let q = self.keys_page.as_ref().map_or(String::new(), |p| p.field.read(cx).text().trim().to_lowercase());
        let want = keys::read_keys(&q).filter(|_| q.contains('+') || q.starts_with('f') && q.len() < 4);
        let mut v = vec![];
        for c in keys::commands() {
            let mut some = false;
            let mut seen: Vec<&Keys> = vec![];
            for (_, k, mine) in on.iter().filter(|x| x.0 == c.id) { if seen.contains(&k) { continue; } seen.push(k); some = true; v.push(Row { id: c.id, title: c.title, keys: Some((k.clone(), *mine)) }); }
            if !some { v.push(Row { id: c.id, title: c.title, keys: None }); }
        }
        v.retain(|r| q.is_empty() || match &want {
            Some(w) => r.keys.as_ref().is_some_and(|k| k.0.starts_with(w)),
            None => { let t = format!("{} {} {}", r.title, r.id, r.keys.as_ref().map_or(String::new(), |k| keys::show(&k.0))).to_lowercase(); q.split_whitespace().all(|w| t.contains(w)) }
        });
        v
    }
    fn take_keys(&mut self, id: &'static str, title: &'static str, old: Option<(Keys, bool)>, window: &mut Window, cx: &mut Context<Self>) {
        // Away from the search field, so what is pressed isn't typed there.
        window.focus(&self.focus, cx);
        let (me, here) = (cx.weak_entity(), window.window_handle());
        // Before any shortcut gets to see them.
        let sub = cx.intercept_keystrokes(move |e, window, cx| {
            if window.window_handle() != here { return; }
            cx.stop_propagation();
            let k = Press::of(&e.keystroke);
            let me = me.clone();
            window.defer(cx, move |window, cx| { let _ = me.update(cx, |w, cx| w.took(k, window, cx)); });
        });
        if let Some(p) = &mut self.keys_page { p.taking = Some(Taking { id, title, old, keys: vec![], hint: false, _sub: sub }); }
        cx.notify();
    }
    fn took(&mut self, k: Press, window: &mut Window, cx: &mut Context<Self>) {
        let Some(t) = self.keys_page.as_mut().and_then(|p| p.taking.as_mut()) else { return };
        let bare = !(k.ctrl || k.alt || k.cmd);
        match &*k.key {
            "escape" if bare => return self.drop_keys(window, cx),
            "enter" if bare && !t.keys.is_empty() => return self.keep_keys(window, cx),
            "backspace" if bare => { t.keys.clear(); t.hint = false; }
            // On its own a letter is for typing. After another shortcut it is fine.
            n if bare && t.keys.len() != 1 && !(n.len() > 1 && n.starts_with('f') && n[1..].parse::<u8>().is_ok()) => t.hint = true,
            _ => { t.hint = false; if t.keys.len() > 1 { t.keys.clear(); } t.keys.push(k); }
        }
        cx.notify();
    }
    fn drop_keys(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(p) = &mut self.keys_page { p.taking = None; let f = p.field.read(cx).focus.clone(); window.focus(&f, cx); }
        cx.notify();
    }
    fn keep_keys(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(t) = self.keys_page.as_mut().and_then(|p| p.taking.take()) else { return };
        let same = t.old.as_ref().is_some_and(|o| o.0 == t.keys);
        if !same { let r = keys::change(t.id, t.old.as_ref().map(|o| (&o.0, o.1)), Some(&t.keys), cx); self.keys_changed(r, cx); }
        self.drop_keys(window, cx);
    }
    fn keys_changed(&mut self, r: Result<(), String>, cx: &mut Context<Self>) {
        if let Err(e) = r { self.toast(e, true, cx); }
        self.check_disk(cx);
        cx.refresh_windows();
    }
    pub fn shortcuts_page(&self, u: &Rc<Ui>, cx: &mut Context<Self>) -> AnyElement {
        let Some(p) = &self.keys_page else { return div().into_any_element() };
        let rows = Rc::new(self.shortcut_rows(cx));
        let (n, bad) = (rows.len(), cx.global::<Shortcuts>().bad.clone());
        let list = uniform_list("shortcuts", n, cx.processor(move |_: &mut Self, r: Range<usize>, _, cx| { let u = ui(cx); r.filter_map(|i| {
            let r = rows.get(i)?.clone();
            let (a, b) = (r.clone(), r.clone());
            let mine = r.keys.as_ref().is_some_and(|k| k.1);
            Some(div().id(("sc", i)).group("sc").w_full().flex().items_center().gap(px(12.)).h(px(32.)).px(px(10.)).rounded(px(6.)).hover(|s| s.bg(u.hover))
                .child(div().flex_1().min_w_0().truncate().child(r.title))
                .child(div().w(px(170.)).flex_none().flex().gap(px(5.)).children(r.keys.iter().flat_map(|k| &k.0).map(|p| div().px(px(7.)).h(px(21.)).flex().items_center().rounded(px(5.)).bg(u.input_bg).border_1().border_color(u.input_border).text_size(px(12.)).child(p.show()))))
                .child(div().w(px(60.)).flex_none().text_size(px(12.)).text_color(if mine { u.accent } else { u.dim }).child(match &r.keys { None => "", Some((_, true)) => "Yours", _ => "Built-in" }))
                .child(div().id("edit").flex_none().p(px(4.)).rounded(px(5.)).opacity(0.).group_hover("sc", |s| s.opacity(1.)).child(icon("edit", 14., u.dim)).tooltip(tip(if r.keys.is_some() { "Change these keys" } else { "Choose keys" })).on_click(cx.listener(move |w, _, window, cx| w.take_keys(a.id, a.title, a.keys.clone(), window, cx))))
                .on_click(cx.listener({ let r = r.clone(); move |w, e: &ClickEvent, window, cx| if e.click_count() == 2 { w.take_keys(r.id, r.title, r.keys.clone(), window, cx) } }))
                .on_mouse_down(MouseButton::Right, cx.listener(move |w, e: &MouseDownEvent, window, cx| {
                    let (c, a, d, id, title) = (b.clone(), b.clone(), b.clone(), b.id, b.title);
                    let has = b.keys.is_some();
                    let own = cx.global::<Shortcuts>().changed(id);
                    let m = Items::default().add(if has { "Change Keys…" } else { "Choose Keys…" }, move |w, window, cx| w.take_keys(id, title, c.keys.clone(), window, cx))
                        .when(has, |m| m.add("Add Another Shortcut…", move |w, window, cx| w.take_keys(a.id, a.title, None, window, cx)))
                        .add_if(has, "Remove Shortcut", move |w, _, cx| if let Some(k) = &d.keys { let r = keys::change(id, Some((&k.0, k.1)), None, cx); w.keys_changed(r, cx) })
                        .add_if(own, "Go Back to Built-in", move |w, _, cx| { let r = keys::reset(id, cx); w.keys_changed(r, cx) })
                        .line().copy("Copy Command ID", id.into());
                    w.open_menu(e.position, m, window, cx);
                })).into_any_element())
        }).collect::<Vec<_>>() })).track_scroll(&p.scroll).flex_1().min_h_0().w_full();
        let taking = p.taking.as_ref().map(|t| {
            let clash = keys::clash(t.id, &t.keys, cx);
            let say: SharedString = if t.hint { if cfg!(target_os = "macos") { "Hold ⌘, ⌃ or ⌥ as well, or use a function key." } else { "Hold Ctrl or Alt as well, or use a function key." }.into() } else if t.keys.is_empty() { "Press two in a row to use both together.".into() } else if clash.is_empty() { "Nothing else uses these.".into() } else { format!("Used by {} now. These keys will do this instead.", clash.join(", ")).into() };
            div().id("taking").absolute().inset_0().occlude().flex().items_center().justify_center().bg(black().opacity(0.35)).child(div().w(px(430.)).p(px(22.)).flex().flex_col().gap(px(12.)).items_center().bg(u.widget).border_1().border_color(u.widget_border).rounded(px(12.)).shadow_lg()
                .child(div().text_size(px(13.)).text_color(u.dim).child(format!("Press the keys for {}", t.title)))
                .child(div().h(px(38.)).flex().items_center().gap(px(8.)).children(t.keys.iter().map(|k| div().px(px(12.)).h(px(34.)).flex().items_center().rounded(px(7.)).bg(u.input_bg).border_1().border_color(u.accent).text_size(px(17.)).child(k.show()))).when(t.keys.is_empty(), |d| d.child(div().text_color(u.dim).text_size(px(17.)).child("…"))))
                .child(div().text_size(px(12.5)).text_center().text_color(if t.hint || !clash.is_empty() { u.warn } else { u.dim }).child(say))
                .child(div().flex().gap(px(8.)).child(text_button("tk-no", "Cancel (esc)", false, u).on_click(cx.listener(|w, _, window, cx| w.drop_keys(window, cx))))
                    .when(!t.keys.is_empty(), |d| d.child(text_button("tk-ok", "Use These (↩)", true, u).on_click(cx.listener(|w, _, window, cx| w.keep_keys(window, cx)))))))
        });
        div().relative().size_full().child(div().size_full().max_w(px(860.)).mx_auto().px(px(24.)).pt(px(24.)).flex().flex_col()
            .child(div().flex().items_center().mb(px(12.)).child(div().flex_1().text_size(px(24.)).line_height(px(30.)).font_weight(FontWeight::SEMIBOLD).child("Keyboard Shortcuts")).child(text_button("kj", "Open keybindings.json", false, u).on_click(|_, w, cx| w.dispatch_action(Box::new(OpenKeysFile), cx))))
            .child(div().mb(px(10.)).px(px(10.)).py(px(6.)).bg(u.input_bg).border_1().border_color(u.input_border).rounded(px(7.)).child(p.field.clone()))
            .when(!bad.is_empty(), |d| d.child(div().mb(px(10.)).px(px(12.)).py(px(8.)).rounded(px(7.)).border_1().border_color(u.warn.opacity(0.5)).text_size(px(12.5)).child(div().font_weight(FontWeight::SEMIBOLD).child(if bad.len() == 1 { "One line of keybindings.json isn't used".to_string() } else { format!("{} lines of keybindings.json aren't used", bad.len()) })).children(bad.iter().take(4).map(|b| div().text_color(u.dim).child(b.clone()))).when(bad.len() > 4, |d| d.child(div().text_color(u.dim).child("The rest are in Output, under Kalpa Code.")))))
            .child(list).when(n == 0, |d| d.child(div().absolute().top(px(150.)).text_color(u.dim).child("No command matches."))))
            .children(taking).into_any_element()
    }
}
