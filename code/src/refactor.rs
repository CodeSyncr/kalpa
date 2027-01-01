//! Rename, references and quick fixes: what a language server can do across a whole project.
use crate::{buffer::Buffer, config::{self, Settings}, editor::{Editor, Event as EdEvent, lsp_range}, lsp::{self, Diag, Server}, menu::Items, palette::{Item, Palette, Pic}, tools::{self, Tool}, watch::Fate, workspace::*};
use gpui::*;
use serde_json::{Value, json};
use std::{collections::{BTreeMap, HashMap}, ops::Range, path::PathBuf, rc::Rc, sync::{Arc, atomic::AtomicUsize}, time::Duration};

/// How far each open file had changed when a server was asked, since its answer counts from there.
type Seen = HashMap<PathBuf, u64>;
pub struct Offer { pub tools: Vec<&'static Tool>, pub busy: bool, pub got: Arc<AtomicUsize> }

/// The text edits of a workspace edit, by file. Nothing when it wants to create, move or delete files.
fn by_file(v: &Value) -> Option<BTreeMap<PathBuf, Vec<Value>>> {
    let mut m: BTreeMap<PathBuf, Vec<Value>> = Default::default();
    if let Some(a) = v["documentChanges"].as_array() {
        for d in a { m.entry(lsp::from_uri(d["textDocument"]["uri"].as_str()?)?).or_default().extend(d["edits"].as_array()?.iter().cloned()); }
    } else {
        for (u, e) in v["changes"].as_object().into_iter().flatten() { m.entry(lsp::from_uri(u)?).or_default().extend(e.as_array()?.iter().cloned()); }
    }
    m.retain(|_, e| !e.is_empty());
    Some(m)
}
fn edits(b: &Buffer, v: &[Value]) -> Vec<(Range<usize>, String)> { v.iter().filter_map(|x| Some((lsp_range(b, x.get("range")?), x["newText"].as_str()?.to_string()))).collect() }
/// The same file with edits made, in the line endings it had.
fn edited(text: &str, v: &[Value]) -> Vec<u8> {
    let mut b = Buffer::new(text);
    let mut e = edits(&b, v);
    e.sort_by_key(|(r, _)| (r.start, r.end));
    let mut last = 0;
    e.retain(|(r, _)| { let ok = r.start >= last; if ok { last = r.end; } ok });
    b.edit(&e, &[], crate::buffer::Kind::Other);
    b.bytes()
}

impl Workspace {
    fn seen(&self, cx: &App) -> Seen { self.editors().iter().filter_map(|e| { let b = e.read(cx).buf.borrow(); Some((b.path.clone()?, b.version)) }).collect() }

    /// Whether someone typed on while a server was thinking. A box that opens then would take the keys.
    fn changed(&self, seen: &Seen, cx: &App) -> bool { self.seen(cx) != *seen }

    /// Makes a server's edits. Open files change in their tabs, still to be saved; the others change on disk.
    /// Returns how many of each, and changes nothing at all when any of them can't be done.
    fn apply_edit(&mut self, v: &Value, seen: Option<&Seen>, cx: &mut Context<Self>) -> Result<(usize, usize), String> {
        let files = by_file(v).ok_or("it also needs to create or move files, which Kalpa Code can't do yet")?;
        let open: HashMap<PathBuf, Entity<Editor>> = self.editors().into_iter().filter_map(|e| { let p = e.read(cx).buf.borrow().path.clone()?; Some((p, e)) }).collect();
        let mut write = vec![];
        for (p, e) in &files {
            if let Some(o) = open.get(p) {
                if seen.is_some_and(|s| s.get(p).is_some_and(|v| *v != o.read(cx).buf.borrow().version)) { return Err(format!("{} changed in the meantime", name_of(p))); }
                continue;
            }
            let real = std::fs::canonicalize(p).unwrap_or(p.clone());
            if !self.roots.iter().any(|r| real.starts_with(r)) { return Err(format!("{} is outside this folder", name_of(p))); }
            let t = std::fs::read_to_string(p).map_err(|e| format!("{} can't be read: {e}", name_of(p)))?;
            write.push((p, edited(&t, e)));
        }
        let mut disk = 0;
        for (p, bytes) in &write { config::write_atomic(p, bytes).map_err(|e| format!("{} wasn't changed: {e}. {disk} files were", name_of(p)))?; disk += 1; }
        let mut tabs = 0;
        for (p, e) in &files { if let Some(o) = open.get(p) { tabs += 1; o.update(cx, |o, cx| { let v = edits(&o.buf.borrow(), e); o.apply(v, cx); }); } }
        if disk > 0 {
            let c: Vec<_> = write.iter().map(|(p, _)| ((*p).clone(), Fate::Changed)).collect();
            self.tell_servers(&c, cx);
            self.refresh_git(cx);
        }
        Ok((tabs, disk))
    }
    /// Tells the language servers what became of files that other programs changed.
    pub fn tell_servers(&mut self, v: &[(PathBuf, Fate)], cx: &mut Context<Self>) {
        self.wind_files(v, cx);
        self.lint_files(v, cx);
        self.plugins.files(v);
        let mut ask = false;
        for s in self.running() {
            // One that may be new may also have been there before, and hold something else now. Said in this order, it is taken as both.
            let c: Vec<Value> = v.iter().filter(|(p, _)| lsp::minds(s.name, p)).flat_map(|(p, f)| { let one = |f: Fate| json!({"uri":lsp::uri(p),"type":f as u8}); [(*f == Fate::New).then(|| one(Fate::Changed)), Some(one(*f))] }).flatten().collect();
            if c.is_empty() { continue; }
            s.notify("workspace/didChangeWatchedFiles", json!({"changes":c}));
            ask |= lsp::asks_for_errors(s.name);
        }
        if ask { self.pull_errors(cx); }
    }
    /// An edit that a server makes by itself, while it runs a command.
    pub fn server_edit(&mut self, v: Value, cx: &mut Context<Self>) { if let Err(e) = self.apply_edit(&v, None, cx) { self.toast(format!("The change wasn't made: {e}"), true, cx); } }

    pub fn rename(&mut self, e: &Entity<Editor>, window: &mut Window, cx: &mut Context<Self>) {
        let r = e.read(cx);
        let Some((s, p)) = r.position(r.head()) else { return self.toast("Renaming needs a language server", false, cx) };
        r.sync(&s);
        if !s.can("/renameProvider") { return self.toast(if s.loading() { format!("{} is still loading", s.name) } else { format!("{} can't rename", s.name) }, false, cx); }
        let ready = s.can("/renameProvider/prepareProvider").then(|| s.request("textDocument/prepareRename", p.clone()));
        let (name, seen) = (r.word(), self.seen(cx));
        if !name.chars().any(|c| c.is_alphanumeric() || c == '_') { return self.toast("Put the cursor on a name to rename it", false, cx); }
        // The box opens at once: what is typed while the server thinks must not end up in the code.
        let old = name.clone();
        Palette::ask(self, &format!("New name for {name}"), &name, ("Rename to", "everywhere it is used", false), Rc::new(move |new: String| {
            let (s, p, seen, old) = (s.clone(), p.clone(), seen.clone(), old.clone());
            let act: Act = Rc::new(move |w, window, cx| if new != old { w.rename_to(&s, p.clone(), new.clone(), seen.clone(), window, cx) });
            act
        }), window, cx);
        let Some(q) = ready else { return };
        let mine = self.palette.as_ref().map(|p| p.id());
        cx.spawn_in(window, async move |this, cx| {
            if !q.await.is_ok_and(|v| v.is_null()) { return; }
            let _ = this.update_in(cx, |w, window, cx| if w.palette.is_some() && w.palette.as_ref().map(|p| p.id()) == mine { w.leave_palette(window, cx); w.toast(format!("{name} can't be renamed"), false, cx); });
        }).detach();
    }
    fn rename_to(&mut self, s: &Rc<Server>, mut p: Value, new: String, seen: Seen, window: &mut Window, cx: &mut Context<Self>) {
        p["newName"] = json!(new);
        let r = s.request("textDocument/rename", p);
        cx.spawn_in(window, async move |this, cx| {
            let v = r.await.unwrap_or_default();
            let _ = this.update(cx, |w, cx| {
                if !v.is_object() { return w.toast(format!("It wasn't renamed. \"{new}\" may not be a name that can be used here; the Output panel says more"), true, cx); }
                match w.apply_edit(&v, Some(&seen), cx) {
                    Ok((0, 0)) => w.toast("Nothing to rename", false, cx),
                    Ok((t, d)) => w.toast(format!("Renamed in {}{}", files(t + d), if d > 0 { format!(". {} not open, so already saved", if d == 1 { "One was".into() } else { format!("{d} were") }) } else { String::new() }), false, cx),
                    Err(e) => w.toast(format!("It wasn't renamed: {e}"), true, cx),
                }
            });
        }).detach();
    }

    pub fn references(&mut self, e: &Entity<Editor>, window: &mut Window, cx: &mut Context<Self>) {
        let r = e.read(cx);
        let Some((s, mut p)) = r.position(r.head()) else { return self.toast("Finding references needs a language server", false, cx) };
        r.sync(&s);
        let (name, seen) = (r.word(), self.seen(cx));
        p["context"] = json!({"includeDeclaration":true});
        let q = s.request("textDocument/references", p);
        let open: HashMap<PathBuf, String> = self.editors().iter().filter_map(|e| { let b = e.read(cx).buf.borrow(); b.dirty().then(|| Some((b.path.clone()?, b.rope.to_string()))).flatten() }).collect();
        cx.spawn_in(window, async move |this, cx| {
            let v = q.await.unwrap_or_default();
            // Each place with the line of text it is on, read once per file.
            let work = cx.background_spawn(async move {
                let mut m: BTreeMap<PathBuf, Vec<Value>> = Default::default();
                for l in v.as_array().into_iter().flatten().take(2000) { if let Some(p) = l["uri"].as_str().and_then(lsp::from_uri) { m.entry(p).or_default().push(l["range"].clone()); } }
                let mut out: Vec<(PathBuf, Value, String)> = vec![];
                for (p, mut rs) in m {
                    let t = open.get(&p).cloned().or_else(|| std::fs::read_to_string(&p).ok()).unwrap_or_default();
                    let lines: Vec<&str> = t.lines().collect();
                    rs.sort_by_key(|r| (r["start"]["line"].as_u64(), r["start"]["character"].as_u64()));
                    for r in rs { let s = lines.get(r["start"]["line"].as_u64().unwrap_or(0) as usize).map_or("", |s| s.trim()).chars().take(160).collect(); out.push((p.clone(), r, s)); }
                }
                out
            });
            let v = work.await;
            let _ = this.update_in(cx, |w, window, cx| {
                if w.changed(&seen, cx) { return; }
                if v.is_empty() { return w.toast(if s.loading() { format!("{} is still loading, so it can't find references yet", s.name) } else { "No references found".into() }, false, cx); }
                let n = v.len();
                let items = v.into_iter().map(|(p, r, text)| {
                    let at = format!("{}:{}", w.relative(&p), r["start"]["line"].as_u64().unwrap_or(0) + 1);
                    Item::new(text, at, Pic::File(name_of(&p)), Rc::new(move |w, window, cx| { if let Some(e) = w.open(&p, None, true, window, cx) { e.update(cx, |e, cx| { let at = lsp_range(&e.buf.borrow(), &r); e.go_to_range(at, cx); }); } }))
                }).collect();
                Palette::choose(w, &format!("{n} reference{} to {name}. Type to filter", if n == 1 { "" } else { "s" }), items, window, cx);
            });
        }).detach();
    }

    /// Lists what the servers can do about the code at the cursor, in a menu.
    pub fn quick_fix(&mut self, e: &Entity<Editor>, window: &mut Window, cx: &mut Context<Self>) {
        let r = e.read(cx);
        let Some(u) = r.buf.borrow().path.as_ref().map(|p| lsp::uri(p)) else { return };
        let (from, to, near): (_, _, Vec<Diag>) = {
            let b = r.buf.borrow();
            let s = r.sels.last().map_or(0..0, |s| s.range());
            let line = b.pos(s.start).0;
            // Those under the cursor, or else those on its line.
            let at = |d: &&Diag| { let (a, z) = (b.from_lsp(d.start.0, d.start.1), b.from_lsp(d.end.0, d.end.1)); a <= s.end && z >= s.start };
            let mut v: Vec<Diag> = r.diags.iter().filter(at).cloned().collect();
            if v.is_empty() { v = r.diags.iter().filter(|d| d.start.0 == line).cloned().collect(); }
            (b.to_lsp(s.start), b.to_lsp(s.end), v)
        };
        let pos = |p: (usize, usize)| json!({"line":p.0,"character":p.1});
        let asks: Vec<_> = r.servers().filter(|s| s.can("/codeActionProvider")).map(|s| {
            r.sync(&s);
            let mine: Vec<&Diag> = near.iter().filter(|d| d.by == s.name).collect();
            // On a clean spot it is about the selection; on a problem it is about all of that problem.
            let range = match mine.first() { Some(d) if from == to => d.raw["range"].clone(), _ => json!({"start":pos(from),"end":pos(to)}) };
            let q = s.request("textDocument/codeAction", json!({"textDocument":{"uri":u},"range":range,"context":{"diagnostics":mine.iter().map(|d| (*d.raw).clone()).collect::<Vec<_>>(),"triggerKind":1}}));
            async move { (s, q.await.unwrap_or_default()) }
        }).collect();
        let (at, seen) = (r.under(r.head()), self.seen(cx));
        if asks.is_empty() { return self.toast("Quick fixes need a language server", false, cx); }
        cx.spawn_in(window, async move |this, cx| {
            let all = futures::future::join_all(asks).await;
            let mut v: Vec<(Rc<Server>, Value)> = all.into_iter().flat_map(|(s, v)| v.as_array().cloned().unwrap_or_default().into_iter().map(move |a| (s.clone(), a))).filter(|(_, a)| a["title"].is_string() && a.get("disabled").is_none_or(Value::is_null)).collect();
            // An edit that changes nothing isn't worth a line.
            v.retain(|(_, a)| a.get("edit").is_none_or(|e| by_file(e).is_none_or(|m| !m.is_empty())) || a["command"].is_object());
            v.sort_by_key(|(_, a)| (a["isPreferred"] != true, !a["kind"].as_str().unwrap_or("").starts_with("quickfix")));
            let _ = this.update_in(cx, |w, window, cx| {
                if w.changed(&seen, cx) { return; }
                if v.is_empty() { return w.toast("No quick fixes here", false, cx); }
                let quick = |a: &Value| a["kind"].as_str().unwrap_or("").starts_with("quickfix");
                let (mut m, mut was) = (Items::default(), v.first().is_some_and(|x| quick(&x.1)));
                for (s, a) in v.into_iter().take(16) {
                    if quick(&a) != was { was = quick(&a); m = m.line(); }
                    let title: String = a["title"].as_str().unwrap_or("").split_whitespace().collect::<Vec<_>>().join(" ").chars().take(80).collect();
                    let seen = seen.clone();
                    m = m.add(title, move |w, window, cx| w.act(&s, a.clone(), seen.clone(), window, cx));
                }
                w.open_menu(at.unwrap_or(point(px(300.), px(200.))), m, window, cx);
            });
        }).detach();
    }
    fn act(&mut self, s: &Rc<Server>, a: Value, seen: Seen, window: &mut Window, cx: &mut Context<Self>) {
        let whole = (a.get("edit").is_none() && !a["command"].is_string() && s.can("/codeActionProvider/resolveProvider")).then(|| s.request("codeAction/resolve", a.clone()));
        let s = s.clone();
        cx.spawn_in(window, async move |this, cx| {
            let a = match whole { Some(r) => { let v = r.await.unwrap_or_default(); if v.is_object() { v } else { a } } None => a };
            let _ = this.update(cx, |w, cx| {
                let edit = a.get("edit").filter(|e| e.is_object());
                if let Some(e) = edit && let Err(e) = w.apply_edit(e, Some(&seen), cx) { return w.toast(format!("The fix wasn't made: {e}"), true, cx); }
                // Either a command by itself, or one inside an action.
                let c = if a["command"].is_string() { &a } else { &a["command"] };
                match c["command"].as_str() {
                    Some(n) if s.runs(n) => { for e in w.editors() { e.read(cx).sync_all(); } let _ = s.request("workspace/executeCommand", json!({"command":n,"arguments":c["arguments"]})); }
                    None if edit.is_none() => w.toast("That fix has nothing to change", false, cx),
                    Some(_) if edit.is_none() => w.toast("That fix needs a part of VS Code that Kalpa Code doesn't have", false, cx),
                    _ => {}
                }
            });
        }).detach();
    }

    /// Asks for the errors of a file from a server that waits to be asked. Other files' errors can change with
    /// it, so every tab that shows is asked about.
    pub fn pull_errors(&mut self, cx: &mut Context<Self>) {
        let mut shown: Vec<(Rc<Server>, PathBuf)> = vec![];
        // ESLint can be told to wait until a file is saved.
        let late = Settings::get(cx).str(crate::eslint::WHEN, "onType") == "onSave";
        for g in &self.groups { if let Some(Tab::Editor(e)) = g.tabs.get(g.at) { let r = e.read(cx); let b = r.buf.borrow(); let Some(p) = b.path.clone() else { continue }; for s in r.servers().filter(|s| lsp::asks_for_errors(s.name)) { if s.name == crate::eslint::NAME && late && b.dirty() || shown.iter().any(|x| x.1 == p && Rc::ptr_eq(&x.0, &s)) { continue; } shown.push((s, p.clone())); } } }
        for (s, p) in shown {
            cx.spawn(async move |this, cx| {
                for _ in 0..3 {
                    if let Some(v) = s.errors(&p).await { let _ = this.update(cx, |w, cx| { w.note(lsp::Note::Diagnostics(s.name, p, v), cx); cx.notify(); }); return; }
                    cx.background_executor().timer(Duration::from_millis(600)).await;
                }
            }).detach();
        }
    }

    // ---- tools the app can fetch ----

    pub fn offer_tools(&mut self, lang: &str, cx: &mut Context<Self>) {
        if self.offer.is_some() || !Settings::get(cx).bool("kalpa.offerLanguageTools", true) { return; }
        let v: Vec<_> = tools::missing(lang).into_iter().filter(|t| !self.refused.contains(t.name)).collect();
        if !v.is_empty() { self.offer = Some(Offer { tools: v, busy: false, got: Default::default() }); cx.notify(); }
    }
    pub fn refuse_tools(&mut self, cx: &mut Context<Self>) { if let Some(o) = self.offer.take() { self.refused.extend(o.tools.iter().map(|t| t.name)); } cx.notify(); }
    pub fn install_tools(&mut self, v: Vec<&'static Tool>, cx: &mut Context<Self>) {
        if self.offer.as_ref().is_some_and(|o| o.busy) { return; }
        let got = Arc::new(AtomicUsize::new(0));
        self.offer = Some(Offer { tools: v.clone(), busy: true, got: got.clone() });
        cx.notify();
        let work: Vec<_> = v.into_iter().map(|t| { let got = got.clone(); cx.background_spawn(async move { (t, tools::install(t, &got).map_err(|e| e.to_string())) }) }).collect();
        // Redraws the count while it runs.
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_millis(400)).await;
            if !matches!(this.update(cx, |w, cx| { cx.notify(); w.offer.as_ref().is_some_and(|o| o.busy) }), Ok(true)) { return; }
        }).detach();
        cx.spawn(async move |this, cx| {
            let done = futures::future::join_all(work).await;
            let _ = this.update(cx, |w, cx| {
                w.offer = None;
                for (t, r) in done { match r {
                    Ok(()) => { w.dead_no_more(t.name); w.toast(format!("Installed {}", t.about.split(':').next().unwrap_or(t.name).to_string() + " (" + t.name + ")"), false, cx); }
                    Err(e) => { w.refused.insert(t.name); w.toast(format!("{} wasn't installed: {e}", t.name), true, cx); }
                } }
                for e in w.editors() { w.serve(&e, cx); }
            });
        }).detach();
    }
    pub fn pick_tools(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let items = tools::TOOLS.iter().map(|t| {
            let has = tools::find(t.name).is_some();
            Item::new(t.about.into(), if has { format!("{}, installed", t.name) } else { format!("{}, {} MB to download", t.name, t.mb) }, Pic::Icon(if has { "check" } else { "cloud-download" }), Rc::new(move |w, _, cx| if has { w.toast(format!("{} is already here", t.name), false, cx) } else { w.install_tools(vec![t], cx) }))
        }).collect();
        Palette::choose(self, "Install a language tool. They are native programs, not Node", items, window, cx);
    }
    pub fn on_refactor(&mut self, e: &Entity<Editor>, ev: &EdEvent, window: &mut Window, cx: &mut Context<Self>) {
        match ev { EdEvent::Rename => self.rename(e, window, cx), EdEvent::References => self.references(e, window, cx), EdEvent::QuickFix => self.quick_fix(e, window, cx), _ => {} }
    }
}
fn files(n: usize) -> String { if n == 1 { "1 file".into() } else { format!("{n} files") } }

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;
    fn e(l: u64, a: u64, z: u64, t: &str) -> Value { json!({"range":{"start":{"line":l,"character":a},"end":{"line":l,"character":z}},"newText":t}) }
    #[core::prelude::v1::test]
    fn edits_files() {
        assert_eq!(edited("let a = 1\r\nuse(a)\r\n", &[e(1, 4, 5, "bee"), e(0, 4, 5, "bee")]), b"let bee = 1\r\nuse(bee)\r\n");
        // Columns are UTF-16, and an edit on top of another is dropped.
        assert_eq!(edited("😀 a", &[e(0, 3, 4, "b"), e(0, 3, 4, "c")]), "😀 b".as_bytes());
    }
    #[core::prelude::v1::test]
    fn reads_both_shapes() {
        let u = lsp::uri(Path::new("/p/a.rs"));
        assert_eq!(by_file(&json!({"changes":{&u:[e(0, 0, 1, "x")]}})).unwrap().len(), 1);
        assert_eq!(by_file(&json!({"documentChanges":[{"textDocument":{"uri":u,"version":1},"edits":[e(0, 0, 1, "x")]}]})).unwrap()[Path::new("/p/a.rs")].len(), 1);
        assert!(by_file(&json!({"documentChanges":[{"kind":"rename","oldUri":u,"newUri":u}]})).is_none());
    }
}
