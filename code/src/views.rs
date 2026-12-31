//! Side panels of extensions: an icon in the activity bar for each, and the trees in it. What the rows stand for is known
//! only to the helper (see `plugins`), which sends them as one flat list. What is clicked goes back by its key.
use crate::{config::{self, Settings}, extensions::{self, Installed}, icons::{file_icon, icon}, menu::Items, plugins::{lasting, running}, theme::{Ui, ui}, when, workspace::*};
use gpui::{prelude::*, *};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use std::{ops::Range, path::{Path, PathBuf}, rc::Rc};

/// A panel that an extension has in the side bar.
pub struct Shelf { pub id: &'static str, pub by: String, title: String, pic: Pic, views: Vec<(&'static str, String, String)> }
/// A command in one of the menus.
struct Entry { place: &'static str, command: String, by: String, name: String, pic: Option<Pic>, when: String, enable: String, group: String, order: i64 }
#[derive(Clone)]
enum Pic { Icon(String), File([PathBuf; 2]) }
/// What the installed extensions add to panels and menus, read once.
#[derive(Default)]
pub struct Offer { pub shelves: Vec<Shelf>, menus: Vec<Entry>, defaults: Map<String, Value> }

/// A tree as it was last sent.
#[derive(Default)]
pub struct View { pub title: Option<String>, desc: String, message: String, badge: u64, badge_tip: String, rows: Rc<Vec<Row>>, on: Option<String>, scroll: UniformListScrollHandle, shut: bool, ready: bool, /// Whether the extension wants a button that closes all rows.
    pub collapse: bool }
#[derive(Deserialize, Default)]
#[serde(default)]
struct Row { key: String, depth: usize, label: String, desc: String, tip: String, fold: u8, icon: Option<Drawn>, res: Option<String>, ctx: Option<String>, act: bool }
#[derive(Deserialize, Default, Clone)]
#[serde(default)]
struct Drawn { id: String, color: Option<String>, file: Option<String> }

const PLACES: [&str; 3] = ["view/title", "view/item/context", "commandPalette"];

fn pic(dir: &Path, v: &Value) -> Option<Pic> {
    let file = |v: &Value| v.as_str().map(|s| dir.join(s.trim_start_matches("./")));
    if let Some(s) = v.as_str() { return Some(match s.strip_prefix("$(").and_then(|s| s.strip_suffix(')')) { Some(n) => Pic::Icon(n.split('~').next().unwrap_or(n).into()), None => Pic::File([file(v)?, file(v)?]) }); }
    Some(Pic::File([file(&v["light"])?, file(&v["dark"])?]))
}
impl Offer {
    pub fn read(set: &Installed, stopped: impl Fn(&str) -> bool) -> Offer {
        let mut o = Offer { defaults: serde_json::from_str(config::DEFAULTS).unwrap(), ..Default::default() };
        for e in running(set) {
            let (id, c) = (e.id(), &e.manifest["contributes"]);
            o.defaults.extend(e.settings());
            let own = |k: &str| c["commands"].as_array().into_iter().flatten().find(|c| c["command"] == k);
            for place in PLACES { for m in c["menus"][place].as_array().into_iter().flatten() {
                let Some(k) = m["command"].as_str() else { continue };
                let (group, order) = m["group"].as_str().unwrap_or("").split_once('@').map_or((m["group"].as_str().unwrap_or(""), 0), |(g, n)| (g, n.parse().unwrap_or(0)));
                let t = own(k).map(|c| c["title"].as_str().or(c["title"]["value"].as_str()).unwrap_or(k)).unwrap_or(k);
                o.menus.push(Entry { place, command: k.into(), by: id.clone(), name: e.nls(t), pic: own(k).and_then(|c| pic(&e.dir, &c["icon"])), when: m["when"].as_str().unwrap_or("").into(), enable: own(k).and_then(|c| c["enablement"].as_str()).unwrap_or("").into(), group: group.into(), order });
            } }
            // One that may not run has nothing to show.
            if stopped(&id) || extensions::needs_leave(&id) && extensions::leave(&id) != Some(true) { continue; }
            for b in c["viewsContainers"]["activitybar"].as_array().into_iter().flatten() {
                let Some(key) = b["id"].as_str() else { continue };
                let views = c["views"][key].as_array().into_iter().flatten().filter(|v| v["type"].as_str().is_none_or(|t| t == "tree")).filter_map(|v| Some((lasting(v["id"].as_str()?), e.nls(v["name"].as_str().unwrap_or("")), v["when"].as_str().unwrap_or("").to_string()))).collect();
                o.shelves.push(Shelf { id: lasting(key), by: id.clone(), title: e.nls(b["title"].as_str().unwrap_or("")), pic: pic(&e.dir, &b["icon"]).unwrap_or(Pic::Icon("extensions".into())), views });
            }
        }
        // `navigation` comes first, and those without a number come after those with one of the same group.
        o.menus.sort_by_key(|m| (m.group != "navigation", m.group.clone(), m.order));
        o
    }
    pub fn owner(&self, view: &str) -> Option<&Shelf> { self.shelves.iter().find(|s| s.id == view || s.views.iter().any(|v| v.0 == view)) }
}

impl Workspace {
    /// What a condition of an extension asks about.
    fn fact(&self, k: &str, view: &str, item: Option<&str>, cx: &App) -> Value {
        match k {
            "view" => json!(view), "viewItem" => json!(item), "isMac" => json!(true), "workspaceFolderCount" => json!(self.roots.len()),
            "sideBarVisible" => json!(self.side_open), "resourceLangId" | "editorLangId" => json!(self.editor().map(|e| crate::theme::lang_id(&e.read(cx).buf.borrow().lang).to_string())),
            _ => match k.strip_prefix("config.") { Some(k) => Settings::get(cx).map.get(k).or(self.plugins.offer.defaults.get(k)).cloned().unwrap_or_default(), None => self.plugins.facts.get(k).cloned().unwrap_or_default() },
        }
    }
    fn holds(&self, s: &str, view: &str, item: Option<&str>, cx: &App) -> bool { s.is_empty() || when::holds(s, &|k| self.fact(k, view, item, cx)) }
    /// Whether an extension keeps a command out of the list of commands just now.
    pub fn palette_hides(&self, id: &str, cx: &App) -> bool { id.starts_with("tailwindCSS.") && !self.wind_here() || id.starts_with("eslint.") && !self.lint_here() || self.plugins.offer.menus.iter().any(|m| m.place == PLACES[2] && m.command == id && !self.holds(&m.when, "", None, cx)) }
    fn views_of<'a>(&'a self, s: &'a Shelf, cx: &'a App) -> impl Iterator<Item = &'a (&'static str, String, String)> + 'a { s.views.iter().filter(|v| self.holds(&v.2, v.0, None, cx)) }
    /// The panels that have something to show.
    fn shelves<'a>(&'a self, cx: &'a App) -> impl Iterator<Item = &'a Shelf> + 'a { self.plugins.offer.shelves.iter().filter(|s| self.views_of(s, cx).next().is_some()) }
    /// Where a side bar's icon is in the activity bar, or nothing if it isn't there any more.
    pub fn rail_at(&self, cx: &App) -> Option<usize> { match self.side { Side::Files => Some(0), Side::Search => Some(1), Side::Git => Some(2), Side::Debug => Some(3), Side::Extensions => Some(4), Side::Plugin(id) => self.shelves(cx).position(|s| s.id == id).map(|i| 5 + i) } }
    /// The trees that are in sight.
    pub fn views_seen(&self, free: bool, cx: &App) -> Vec<&'static str> {
        let Side::Plugin(id) = self.side else { return vec![] };
        if !self.side_open { return vec![]; }
        self.plugins.offer.shelves.iter().filter(|s| s.id == id && extensions::needs_leave(&s.by) == free).flat_map(|s| self.views_of(s, cx)).map(|v| v.0).filter(|v| !self.plugins.views.get(v).is_some_and(|v| v.shut)).collect()
    }
    /// Shows the panel that a view is in.
    pub fn show_view(&mut self, view: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(id) = self.plugins.offer.owner(view).map(|s| s.id) else { return false };
        if !(self.side_open && self.side == Side::Plugin(id)) { self.show_side(Side::Plugin(id), window, cx); }
        if let Some(v) = self.plugins.views.get_mut(view) { v.shut = false; }
        window.focus(&self.tree_focus.clone(), cx);
        cx.notify();
        true
    }
    /// Has the extension of a panel start, if it waited for that.
    pub fn wake_shelf(&mut self, id: &'static str, window: &mut Window, cx: &mut Context<Self>) { if let Some(by) = self.plugins.offer.owner(id).map(|s| s.by.clone()) { self.wake_plugin(&by, window, cx); } }
    pub fn view_news(&mut self, m: &Value, cx: &mut Context<Self>) {
        let s = |k: &str| m[k].as_str().unwrap_or("").to_string();
        match m["t"].as_str() {
            Some("view") => { let v = self.plugins.views.entry(lasting(&s("id"))).or_default(); v.title = m["title"].as_str().map(Into::into); v.desc = s("desc"); v.message = s("message"); v.badge = m["badge"]["value"].as_u64().unwrap_or(0); v.badge_tip = m["badge"]["tip"].as_str().unwrap_or("").into(); }
            Some("tree") => {
                let v = self.plugins.views.entry(lasting(&s("view"))).or_default();
                v.rows = Rc::new(Vec::deserialize(&m["rows"]).unwrap_or_default());
                v.ready = true;
                if m["pick"].is_string() { v.on = Some(s("pick")); }
                if let Some(i) = m["show"].as_str().and_then(|k| v.rows.iter().position(|r| r.key == k)) { v.scroll.scroll_to_item(i, ScrollStrategy::Nearest); }
            }
            _ => { self.plugins.facts.insert(s("key"), m["value"].clone()); }
        }
        cx.notify();
    }

    pub fn shelf_icons(&self, u: &Ui, cx: &mut Context<Self>) -> Vec<Stateful<Div>> {
        let all: Vec<_> = self.shelves(cx).map(|s| { let (n, tips) = s.views.iter().filter_map(|v| self.plugins.views.get(v.0)).fold((0, vec![]), |(n, mut t), v| { if v.badge > 0 && !v.badge_tip.is_empty() { t.push(v.badge_tip.clone()); } (n + v.badge, t) }); (s.id, if tips.is_empty() { s.title.clone() } else { format!("{} ({})", s.title, tips.join(", ")) }, s.pic.clone(), n as usize) }).collect();
        all.into_iter().map(|(id, t, p, n)| {
            let on = self.side_open && self.side == Side::Plugin(id);
            let (c, bright) = (if on { u.act_fg } else { u.act_dim }, u.act_fg);
            div().id(id).group("act").relative().size(px(48.)).flex().items_center().justify_center()
                .child(match p { Pic::Icon(i) => icon(&i, 23., c).group_hover("act", move |s| s.text_color(bright)).into_any_element(), Pic::File(f) => svg().external_path(f[u.dark as usize].to_string_lossy().into_owned()).flex_none().size(px(23.)).text_color(c).group_hover("act", move |s| s.text_color(bright)).into_any_element() })
                .when(n > 0, |d| d.child(badge(n, u).absolute().right(px(6.)).bottom(px(8.)))).tooltip(tip(t)).on_click(cx.listener(move |w, _, window, cx| w.show_side(Side::Plugin(id), window, cx)))
        }).collect()
    }
    /// What a menu has for a tree or a row in it: its group, the name, the picture, whether it can be used, and what it runs.
    fn offered(&self, place: &str, view: &'static str, ctx: Option<&str>, cx: &App) -> Vec<(String, String, Option<Pic>, bool, String, String)> {
        self.plugins.offer.menus.iter().filter(|m| m.place == place && self.holds(&m.when, view, ctx, cx)).map(|m| (m.group.clone(), m.name.clone(), m.pic.clone(), self.holds(&m.enable, view, ctx, cx), m.by.clone(), m.command.clone())).collect()
    }
    pub fn shelf_side(&self, id: &'static str, u: &Rc<Ui>, cx: &mut Context<Self>) -> AnyElement {
        let Some(s) = self.plugins.offer.shelves.iter().find(|s| s.id == id) else { return div().into_any_element() };
        let views: Vec<(&'static str, String)> = self.views_of(s, cx).map(|v| (v.0, v.1.clone())).collect();
        let (title, one) = (s.title.clone(), views.len() == 1);
        let mut d = div().size_full().flex().flex_col();
        if !one { d = d.child(self.head(title.clone(), u)); }
        for (id, name) in views {
            let v = self.plugins.views.get(id);
            let t = v.and_then(|v| v.title.clone()).unwrap_or(name);
            let shut = !one && v.is_some_and(|v| v.shut);
            let t = if one && !t.eq_ignore_ascii_case(&title) { format!("{title}: {t}") } else { t };
            let note = v.map(|v| v.desc.clone()).filter(|d| !d.is_empty());
            let t = match note { Some(n) => format!("{t}  {n}"), None => t };
            let head = self.head(t, u).id(id).group("view").when(!one, |d| d.h(px(26.)).pl(px(8.)).border_t_1().border_color(u.border).child(icon(if shut { "chevron-right" } else { "chevron-down" }, 15., u.dim)).on_click(cx.listener(move |w, _, _, cx| { let v = w.plugins.views.entry(id).or_default(); v.shut = !v.shut; cx.notify(); })))
                .children(self.view_buttons(id, u, cx));
            d = d.child(div().flex().flex_col().min_h_0().when(!shut, |d| d.flex_1()).group("tree").child(head).when(!shut, |d| d.child(self.view_body(id, u, cx))));
        }
        d.into_any_element()
    }
    /// The buttons over a tree, as many as there is room for. The rest is in a menu.
    fn view_buttons(&self, view: &'static str, u: &Ui, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (main, more): (Vec<_>, Vec<_>) = self.offered(PLACES[0], view, None, cx).into_iter().partition(|m| m.0 == "navigation" && m.2.is_some());
        let all = self.plugins.views.get(view).is_some_and(|v| v.collapse);
        if main.is_empty() && more.is_empty() && !all { return None; }
        let room = (((self.side_width() - 110.) / 24.) as usize).max(1);
        let fits = if main.len() <= room && more.is_empty() { main.len() } else { main.len().min(room.saturating_sub(1)) };
        let rest = main.len() > fits || !more.is_empty();
        let hover = u.hover;
        let some = div().flex().flex_none().items_center().gap(px(1.)).opacity(0.).group_hover("tree", |s| s.opacity(1.))
            .children(main.into_iter().take(fits).enumerate().map(|(i, (_, name, p, on, by, run))| div().id(("vb", i)).flex_none().p(px(4.)).rounded(px(5.)).when(!on, |d| d.opacity(0.4)).tooltip(tip(name)).child(small(p.as_ref().unwrap(), 15., u.dim, u))
                .when(on, |d| d.hover(move |s| s.bg(hover)).on_click(cx.listener(move |w, _, window, cx| { cx.stop_propagation(); w.run_plugin(Some(by.clone()), &run, vec![], window, cx) })))))
            .when(all, |d| d.child(button("close", "collapse-all", "Collapse all", u).on_click(cx.listener(move |w, _, _, cx| { cx.stop_propagation(); w.tell_view(view, json!({"t":"collapse","view":view})); }))))
            .when(rest, |d| d.child(button("more", "ellipsis", "More actions", u).on_click(cx.listener(move |w, e: &ClickEvent, window, cx| {
                cx.stop_propagation();
                let all = w.offered(PLACES[0], view, None, cx);
                let m = listed(all.into_iter().enumerate().filter(|(i, m)| *i >= fits || m.0 != "navigation").map(|m| m.1).collect(), move |w, by, run, window, cx| w.run_plugin(Some(by), &run, vec![], window, cx));
                w.open_menu(e.position(), m, window, cx);
            }))));
        Some(some.into_any_element())
    }
    fn view_body(&self, view: &'static str, u: &Rc<Ui>, cx: &mut Context<Self>) -> AnyElement {
        let v = self.plugins.views.get(view);
        let note = |t: String| div().px(px(16.)).py(px(4.)).text_size(px(12.5)).text_color(u.dim).child(t);
        let Some(v) = v.filter(|v| v.ready) else { return note("Loading…".into()).into_any_element() };
        let list = uniform_list(view, v.rows.len(), cx.processor(move |w: &mut Self, r: Range<usize>, _, cx| { let Some(rows) = w.plugins.views.get(view).map(|v| v.rows.clone()) else { return vec![] }; r.filter_map(|i| rows.get(i).map(|r| crate::side::wide(w.view_row(view, i, r, cx)))).collect() })).track_scroll(&v.scroll).size_full();
        div().flex_1().min_h_0().flex().flex_col().track_focus(&self.tree_focus).on_key_down(cx.listener(move |w, e, window, cx| w.view_key(view, e, window, cx)))
            .when(!v.message.is_empty(), |d| d.child(note(v.message.clone()))).when(v.rows.is_empty() && v.message.is_empty(), |d| d.child(note("There is nothing here yet".into()))).child(div().flex_1().min_h_0().child(list)).into_any_element()
    }
    fn view_row(&self, view: &'static str, i: usize, r: &Row, cx: &mut Context<Self>) -> AnyElement {
        let u = ui(cx);
        let on = self.plugins.views.get(view).is_some_and(|v| v.on.as_ref() == Some(&r.key));
        // A file or folder looks as it does in the Explorer.
        let kind = r.icon.as_ref().map(|i| i.id.as_str()).filter(|i| matches!(*i, "file" | "folder"));
        let name = r.res.as_ref().map_or(r.label.as_str(), |p| p.rsplit('/').next().unwrap_or(p));
        let picture = match (&r.icon, kind) {
            (Some(_), Some(k)) if !(k == "folder" && cx.global::<crate::icons::FileIcons>().font) => Some(file_icon(cx, name, (k == "folder").then_some(r.fold == 2))),
            (_, Some(_)) => None,
            (Some(Drawn { file: Some(f), .. }), _) => Some(img(PathBuf::from(f)).flex_none().size(px(16.)).into_any_element()),
            (Some(d), _) => Some(icon(&d.id, 15., d.color.as_ref().and_then(|c| u.color(c)).unwrap_or(if on { u.active_fg } else { u.side_fg })).into_any_element()),
            (None, _) => None,
        };
        let inline: Vec<_> = self.offered(PLACES[1], view, r.ctx.as_deref(), cx).into_iter().filter(|m| m.0 == "inline" && m.2.is_some()).collect();
        let (key, k2) = (r.key.clone(), r.key.clone());
        let hover = u.hover;
        div().id(("row", i)).group("row").relative().flex().items_center().gap(px(5.)).h(px(24.)).mx(px(5.)).pr(px(8.)).pl(px(r.depth as f32 * 12. + 6.)).rounded(px(5.)).text_size(px(13.)).when(on, |d| d.bg(u.active).text_color(u.active_fg)).when(!on, |d| d.hover(move |s| s.bg(hover)))
            .children((1..r.depth + 1).map(|k| div().absolute().top_0().bottom_0().left(px(k as f32 * 12. + 1.)).w(px(1.)).bg(u.border.opacity(0.)).group_hover("tree", |s| s.bg(u.border))))
            .child(div().w(px(16.)).flex_none().when(r.fold > 0, |d| d.child(icon(if r.fold == 2 { "chevron-down" } else { "chevron-right" }, 15., u.dim))))
            .children(picture)
            .child(div().flex_1().min_w_0().flex().items_center().gap(px(6.)).overflow_hidden().when(!r.label.is_empty(), |d| d.child(div().min_w_0().truncate().child(SharedString::from(one_line(&r.label))))).when(!r.desc.is_empty(), |d| d.child(div().flex_none().max_w_full().truncate().text_size(px(11.5)).text_color(u.dim).child(SharedString::from(one_line(&r.desc))))))
            .when(!inline.is_empty(), |d| d.child(div().flex().flex_none().opacity(0.).group_hover("row", |s| s.opacity(1.)).children(inline.into_iter().enumerate().map(|(n, (_, name, p, _, by, run))| { let key = key.clone(); div().id(("in", n)).p(px(3.)).rounded(px(4.)).tooltip(tip(name)).child(small(p.as_ref().unwrap(), 14., u.dim, &u)).on_click(cx.listener(move |w, _, _, cx| { cx.stop_propagation(); w.run_on_row(&by, &run, view, &key); })) }))))
            .when(!r.tip.is_empty() && r.tip != r.label, |d| d.tooltip(tip(r.tip.clone())))
            .on_mouse_down(MouseButton::Right, cx.listener(move |w, e: &MouseDownEvent, window, cx| { cx.stop_propagation(); w.row_menu(view, &k2, e.position, window, cx); }))
            .on_click(cx.listener(move |w, _, window, cx| { window.focus(&w.tree_focus.clone(), cx); w.take_row(view, i, true, cx); })).into_any_element()
    }
    /// Someone chose a row: what can be opened opens or closes, and what does something does it.
    fn take_row(&mut self, view: &'static str, i: usize, act: bool, cx: &mut Context<Self>) {
        let Some(v) = self.plugins.views.get_mut(view) else { return };
        let Some(r) = v.rows.clone().get(i).map(|r| (r.key.clone(), r.fold, r.act)) else { return };
        if v.on.as_ref() != Some(&r.0) { v.on = Some(r.0.clone()); self.tell_view(view, json!({"t":"picked","view":view,"key":r.0})); }
        if act && r.1 > 0 { self.tell_view(view, json!({"t":"fold","view":view,"key":r.0,"on":r.1 == 1})); }
        if act && r.2 { let by = self.plugins.offer.owner(view).map(|s| s.by.clone()); self.tell_view(view, json!({"t":"act","view":view,"key":r.0,"ext":by})); }
        cx.notify();
    }
    fn view_key(&mut self, view: &'static str, e: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let Some(v) = self.plugins.views.get(view) else { return };
        let (rows, m) = (v.rows.clone(), e.keystroke.modifiers);
        // With several trees in one panel the keys go to the one where something is chosen.
        if rows.is_empty() || m.platform || m.control || m.alt { return; }
        let i = v.on.as_ref().and_then(|k| rows.iter().position(|r| r.key == *k));
        let go = |w: &mut Self, i: usize, cx: &mut Context<Self>| { w.take_row(view, i, false, cx); if let Some(v) = w.plugins.views.get(view) { v.scroll.scroll_to_item(i, ScrollStrategy::Nearest); } };
        match (e.keystroke.key.as_str(), i) {
            ("down", _) => go(self, i.map_or(0, |i| (i + 1).min(rows.len() - 1)), cx),
            ("up", _) => go(self, i.map_or(0, |i| i.saturating_sub(1)), cx),
            ("right", Some(i)) if rows[i].fold == 1 => self.tell_view(view, json!({"t":"fold","view":view,"key":rows[i].key,"on":true})),
            ("right", Some(i)) if rows[i].fold == 2 && i + 1 < rows.len() => go(self, i + 1, cx),
            ("left", Some(i)) if rows[i].fold == 2 => self.tell_view(view, json!({"t":"fold","view":view,"key":rows[i].key,"on":false})),
            ("left", Some(i)) => if let Some(k) = rows[..i].iter().rposition(|r| r.depth < rows[i].depth) { go(self, k, cx) },
            ("enter" | "space", Some(i)) => self.take_row(view, i, true, cx),
            _ => return,
        }
        cx.stop_propagation();
    }
    fn row_menu(&mut self, view: &'static str, key: &str, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(v) = self.plugins.views.get_mut(view) else { return };
        let Some(i) = v.rows.iter().position(|r| r.key == key) else { return };
        let (ctx, k) = (v.rows[i].ctx.clone(), key.to_string());
        self.take_row(view, i, false, cx);
        let all = self.offered(PLACES[1], view, ctx.as_deref(), cx).into_iter().filter(|m| m.0 != "inline").collect();
        let m = listed(all, move |w, by, run, _, _| w.run_on_row(&by, &run, view, &k)).when(self.plugins.views.get(view).is_some_and(|v| v.collapse), |m| m.line().add("Collapse All", move |w, _, _| w.tell_view(view, json!({"t":"collapse","view":view}))));
        self.open_menu(at, m, window, cx);
    }
    fn run_on_row(&mut self, by: &str, run: &str, view: &'static str, key: &str) { self.tell_view(view, json!({"t":"run","n":0,"ext":by,"id":run,"view":view,"key":key,"args":[]})); }
    fn tell_view(&self, view: &str, m: Value) { if let Some(s) = self.plugins.offer.owner(view) { self.plugins.say(extensions::needs_leave(&s.by), m); } }
}

fn one_line(s: &str) -> String { s.split(['\n', '\r']).map(str::trim).filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" ") }
fn small(p: &Pic, size: f32, c: Hsla, u: &Ui) -> AnyElement { match p { Pic::Icon(i) => icon(i, size, c).into_any_element(), Pic::File(f) => svg().external_path(f[u.dark as usize].to_string_lossy().into_owned()).flex_none().size(px(size)).text_color(c).into_any_element() } }
/// Commands as a menu, with a line between two groups.
fn listed(all: Vec<(String, String, Option<Pic>, bool, String, String)>, run: impl Fn(&mut Workspace, String, String, &mut Window, &mut Context<Workspace>) + Clone + 'static) -> Items {
    let (mut m, mut last) = (Items::default(), None);
    for (group, name, _, on, by, id) in all {
        if last.as_ref().is_some_and(|l| *l != group) { m = m.line(); }
        last = Some(group);
        let run = run.clone();
        m = m.add_if(on, name, move |w, window, cx| run(w, by.clone(), id.clone(), window, cx));
    }
    m
}
