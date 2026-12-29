//! Right-click menus: one at a time, drawn by the window.
use crate::{theme::Ui, workspace::{Act, Workspace}};
use gpui::{prelude::*, *};
use std::rc::Rc;

pub struct Pick { name: SharedString, keys: SharedString, off: bool, act: Act }
#[derive(Default)]
pub struct Items(Vec<Option<Pick>>);

impl Items {
    pub fn add(self, name: impl Into<SharedString>, act: impl Fn(&mut Workspace, &mut Window, &mut Context<Workspace>) + 'static) -> Self { self.add_if(true, name, act) }
    /// Listed either way, but greyed out when it can't be used.
    pub fn add_if(mut self, on: bool, name: impl Into<SharedString>, act: impl Fn(&mut Workspace, &mut Window, &mut Context<Workspace>) + 'static) -> Self {
        self.0.push(Some(Pick { name: name.into(), keys: "".into(), off: !on, act: Rc::new(act) }));
        self
    }
    /// An action for whatever holds `focus`, with its shortcut.
    pub fn action(mut self, on: bool, name: &'static str, a: impl Action, focus: &FocusHandle, cx: &App) -> Self {
        let (keys, focus) = (crate::palette::shortcut(&a, cx).into(), focus.clone());
        let act: Act = Rc::new(move |_, window, cx| { window.focus(&focus, cx); window.dispatch_action(a.boxed_clone(), cx); });
        self.0.push(Some(Pick { name: name.into(), keys, off: !on, act }));
        self
    }
    pub fn copy(self, name: &'static str, text: String) -> Self { self.add(name, move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(text.clone()))) }
    pub fn line(mut self) -> Self { if matches!(self.0.last(), Some(Some(_))) { self.0.push(None); } self }
    pub fn when(self, on: bool, f: impl FnOnce(Self) -> Self) -> Self { if on { f(self) } else { self } }
}

pub struct Menu { at: Point<Pixels>, items: Vec<Option<Pick>>, on: Option<usize>, focus: FocusHandle, back: Option<FocusHandle> }

/// Opens a menu from any view of the window, once that view is done with its own event.
pub fn show(at: Point<Pixels>, items: Items, window: &mut Window, cx: &mut App) {
    window.defer(cx, move |window, cx| if let Some(Some(w)) = window.root::<Workspace>() { w.update(cx, |w, cx| w.open_menu(at, items, window, cx)); });
}

/// The next item that can be used, going around at the ends.
fn step(items: &[Option<Pick>], from: Option<usize>, by: isize) -> Option<usize> {
    let n = items.len() as isize;
    let start = from.map_or(if by > 0 { -1 } else { n }, |i| i as isize);
    (1..=n).map(|k| (start + by * k).rem_euclid(n) as usize).find(|i| items[*i].as_ref().is_some_and(|p| !p.off))
}

impl Workspace {
    pub fn open_menu(&mut self, at: Point<Pixels>, mut items: Items, window: &mut Window, cx: &mut Context<Self>) {
        self.close_menu(window, cx);
        if matches!(items.0.last(), Some(None)) { items.0.pop(); }
        if items.0.is_empty() { return; }
        let (focus, back) = (cx.focus_handle(), window.focused(cx));
        window.focus(&focus, cx);
        // Otherwise the panel that was clicked takes the focus straight back.
        window.prevent_default();
        self.menu = Some(Menu { at, items: items.0, on: None, focus, back });
        cx.notify();
    }
    pub fn close_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(m) = self.menu.take() else { return };
        if m.focus.is_focused(window) && let Some(b) = m.back { window.focus(&b, cx); }
        cx.notify();
    }
    fn pick_item(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(act) = self.menu.as_ref().and_then(|m| m.items.get(i)?.as_ref()).filter(|p| !p.off).map(|p| p.act.clone()) else { return };
        self.close_menu(window, cx);
        act(self, window, cx);
        cx.notify();
    }
    fn menu_key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(m) = &mut self.menu else { return };
        match e.keystroke.key.as_str() {
            "down" => m.on = step(&m.items, m.on, 1),
            "up" => m.on = step(&m.items, m.on, -1),
            "enter" | "space" => if let Some(i) = m.on { self.pick_item(i, window, cx) },
            "escape" => self.close_menu(window, cx),
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }
    pub fn menu_view(&self, u: &Ui, cx: &mut Context<Self>) -> Option<AnyElement> {
        let m = self.menu.as_ref()?;
        let rows: Vec<AnyElement> = m.items.iter().enumerate().map(|(i, it)| {
            let Some(p) = it else { return div().h(px(1.)).my(px(4.)).mx(px(6.)).bg(u.border).into_any_element() };
            let on = m.on == Some(i);
            div().id(i).flex().items_center().gap(px(26.)).px(px(10.)).h(px(26.)).rounded(px(5.)).whitespace_nowrap().when(p.off, |d| d.opacity(0.4)).when(on, |d| d.bg(u.active).text_color(u.active_fg))
                .child(div().flex_1().child(p.name.clone())).child(div().text_size(px(11.5)).text_color(u.dim).child(p.keys.clone()))
                .when(!p.off, |d| d.on_hover(cx.listener(move |w, h: &bool, _, cx| if let Some(m) = &mut w.menu { m.on = h.then_some(i).or(m.on.filter(|o| *o != i)); cx.notify(); })).on_click(cx.listener(move |w, _, window, cx| w.pick_item(i, window, cx)))).into_any_element()
        }).collect();
        Some(deferred(anchored().position(m.at).snap_to_window_with_margin(px(6.)).child(div().id("menu").key_context("Menu").track_focus(&m.focus).on_key_down(cx.listener(Self::menu_key)).occlude().min_w(px(210.)).p(px(5.)).rounded(px(9.)).bg(u.widget).border_1().border_color(u.widget_border).shadow_lg().text_size(px(13.)).text_color(u.text)
            .on_mouse_down_out(cx.listener(|w, _, window, cx| w.close_menu(window, cx))).children(rows))).with_priority(2).into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;
    #[test]
    fn steps_skip_lines_and_greyed_items() {
        let v = Items::default().line().add_if(false, "a", |_, _, _| {}).add("b", |_, _, _| {}).line().line().add("c", |_, _, _| {}).0;
        assert_eq!(v.len(), 4);
        assert_eq!((step(&v, None, 1), step(&v, Some(1), 1), step(&v, Some(3), 1), step(&v, None, -1)), (Some(1), Some(3), Some(1), Some(3)));
        assert_eq!(step(&[], None, 1), None);
    }
}
