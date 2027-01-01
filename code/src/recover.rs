//! Unsaved work, kept on disk while it is unsaved, so that a crash, a power cut or a logout doesn't take it.
//!
//! `backups/<process>/<window>/` holds one file for each unsaved tab, and `window.json` says which folders were open.
//! The process holds a lock on its directory. A directory nobody holds belongs to an app that didn't close as it should.
use crate::{buffer::Buffer, config, editor::Editor, theme, workspace::*};
use gpui::*;
use serde_json::{Value, json};
use std::{cell::RefCell, collections::HashSet, fs, path::{Path, PathBuf}, rc::{Rc, Weak}, sync::{OnceLock, atomic::{AtomicU64, Ordering}}, time::{Duration, Instant, SystemTime, UNIX_EPOCH}};

fn top() -> PathBuf { config::data_dir().join("backups") }
fn millis() -> u128 { SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis()) }

/// This process's directory. The lock goes when the process does, however it ends.
fn mine() -> Option<&'static Path> {
    static DIR: OnceLock<Option<(PathBuf, fs::File)>> = OnceLock::new();
    DIR.get_or_init(|| {
        let d = top().join(format!("{}-{}", millis(), std::process::id()));
        fs::create_dir_all(&d).ok()?;
        // What is in here may be private, and the original may have been too.
        #[cfg(unix)]
        let _ = fs::set_permissions(top(), std::os::unix::fs::PermissionsExt::from_mode(0o700));
        let f = fs::File::create(d.join("lock")).ok()?;
        f.try_lock().ok()?;
        Some((d, f))
    }).as_ref().map(|d| d.0.as_path())
}

/// One window's copies.
pub struct Keeper { dir: Option<PathBuf>, kept: Vec<(Weak<RefCell<Buffer>>, u64, PathBuf)>, next: u64, about: String, tabs: String, waiting: bool, again: bool, shut: bool }
impl Keeper {
    pub fn new() -> Self {
        static N: AtomicU64 = AtomicU64::new(0);
        Keeper { dir: mine().map(|d| d.join(format!("w{}", N.fetch_add(1, Ordering::Relaxed)))), kept: vec![], next: 0, about: String::new(), tabs: String::new(), waiting: false, again: false, shut: false }
    }
    /// The window is closing and nothing in it is wanted any more.
    pub fn done(&mut self) {
        self.shut = true;
        self.kept.clear();
        if let Some(d) = &self.dir { let _ = fs::remove_dir_all(d); }
    }
}

struct Write { to: PathBuf, head: String, text: ropey::Rope, crlf: bool, bom: bool }
impl Write {
    fn run(self) -> std::io::Result<()> {
        let mut b = self.head.into_bytes();
        b.push(b'\n');
        b.extend(crate::buffer::to_bytes(&self.text, self.crlf, self.bom));
        config::write_atomic(&self.to, &b)
    }
}

/// An unsaved file as it was.
#[derive(Debug, PartialEq)]
pub struct Kept { path: Option<PathBuf>, lang: String, seen: Option<SystemTime>, text: String }
/// A window that was open, and where its copies are.
pub struct Lost { pub roots: Vec<PathBuf>, pub files: Vec<Kept>, pub dir: PathBuf }

fn head(b: &Buffer) -> String {
    let seen = b.mtime.and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map(|d| json!([d.as_secs(), d.subsec_nanos()]));
    json!({"path": b.path, "lang": b.lang, "seen": seen}).to_string()
}
fn read(p: &Path) -> Option<Kept> {
    let s = String::from_utf8(fs::read(p).ok()?).ok()?;
    let (h, text) = s.split_once('\n')?;
    let h: Value = serde_json::from_str(h).ok()?;
    let seen = h["seen"].as_array().and_then(|a| Some(UNIX_EPOCH + Duration::new(a.first()?.as_u64()?, a.get(1)?.as_u64()? as u32)));
    Some(Kept { path: h["path"].as_str().map(PathBuf::from), lang: h["lang"].as_str().unwrap_or("text").into(), seen, text: text.into() })
}

/// Windows of an app that ended without closing them, and where files went that couldn't be opened again.
pub fn lost() -> (Vec<Lost>, Option<PathBuf>) { lost_in(&top(), &config::data_dir().join("Recovered Files")) }
fn lost_in(top: &Path, aside: &Path) -> (Vec<Lost>, Option<PathBuf>) {
    let (mut v, mut saved) = (vec![], None);
    let mut dirs: Vec<PathBuf> = fs::read_dir(top).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
    dirs.sort();
    for d in dirs {
        // Held for as long as this process runs, so that a second app started now leaves these alone.
        let Ok(lock) = fs::File::create(d.join("lock")) else { continue };
        if lock.try_lock().is_err() { continue; }
        std::mem::forget(lock);
        let tries = fs::read_to_string(d.join("tries")).ok().and_then(|s| s.trim().parse::<u32>().ok()).unwrap_or(0);
        let _ = fs::write(d.join("tries"), (tries + 1).to_string());
        let mut wins: Vec<PathBuf> = fs::read_dir(&d).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
        wins.sort();
        let (mut some, mut safe) = (false, true);
        for w in wins {
            let about = config::read_jsonc(&w.join("window.json")).unwrap_or_default();
            let mut names: Vec<PathBuf> = fs::read_dir(&w).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "bak")).collect();
            names.sort_by_key(|p| p.file_stem().and_then(|s| s.to_str()?.parse::<u64>().ok()));
            let files: Vec<Kept> = names.iter().filter_map(|p| read(p)).collect();
            if tries >= 2 {
                // Opening them has failed twice, and may be what makes the app fail. They become plain files.
                for (i, f) in files.into_iter().enumerate() {
                    let to = aside.join(format!("{} {}-{}", f.path.as_deref().map_or("Untitled".into(), name_of), millis(), i));
                    if config::write_atomic(&to, f.text.as_bytes()).is_ok() { saved = Some(aside.to_path_buf()); } else { safe = false; }
                }
                continue;
            }
            let roots: Vec<PathBuf> = about["roots"].as_array().into_iter().flatten().filter_map(Value::as_str).map(PathBuf::from).filter(|p| p.exists()).collect();
            if roots.is_empty() && files.is_empty() { continue; }
            some = true;
            v.push(Lost { roots, files, dir: w });
        }
        if !some && safe { let _ = fs::remove_dir_all(&d); }
    }
    (v, saved)
}

/// Removes a lost window's copies, and its process's directory with the last of them.
pub fn forget(dir: &Path) {
    let _ = fs::remove_dir_all(dir);
    if let Some(d) = dir.parent() && !fs::read_dir(d).into_iter().flatten().flatten().any(|e| e.path().is_dir()) { let _ = fs::remove_dir_all(d); }
}

impl Workspace {
    /// Copies what is unsaved a second from now, however much more is typed until then.
    pub fn keep_safe(&mut self, cx: &mut Context<Self>) {
        if self.keeper.shut { return; }
        if self.keeper.waiting { self.keeper.again = true; return; }
        self.keeper.waiting = true;
        cx.spawn(async move |this, cx| {
            let mut wait = Duration::from_secs(1);
            loop {
                cx.background_executor().timer(wait).await;
                let Ok(jobs) = this.update(cx, |w, cx| { w.keeper.again = false; w.to_keep(cx) }) else { return };
                let start = Instant::now();
                let bad = cx.background_spawn(async move { jobs.into_iter().filter_map(|j| { let to = j.to.clone(); j.run().err().map(|e| (to, e.to_string())) }).collect::<Vec<_>>() }).await;
                // A huge file takes a while to write, so it is written less often.
                wait = Duration::from_secs(1).max(start.elapsed() * 15);
                let go = this.update(cx, |w, _| {
                    if let Some((_, e)) = bad.first() { crate::output::say("Kalpa Code", &format!("Unsaved work couldn't be copied for safety: {e}")); }
                    // Copied again with the next change.
                    w.keeper.kept.retain(|k| !bad.iter().any(|b| b.0 == k.2));
                    let more = w.keeper.again;
                    w.keeper.waiting = more;
                    more
                });
                if !go.unwrap_or(false) { return; }
            }
        }).detach();
    }
    /// The copies that are out of date. Removes those no longer needed.
    fn to_keep(&mut self, cx: &App) -> Vec<Write> {
        if self.keeper.shut { return vec![]; }
        let Some(dir) = self.keeper.dir.clone() else { return vec![] };
        let tabs = format!("{} {:?}", self.groups[0].at, self.groups[0].tabs.iter().map(|t| self.tab_path(t, cx)).collect::<Vec<_>>());
        if tabs != self.keeper.tabs { self.keeper.tabs = tabs; self.save_session(cx); }
        let mut open: Vec<Rc<RefCell<Buffer>>> = vec![];
        for e in self.editors() { let b = e.read(cx).buf.clone(); if b.borrow().dirty() && !(b.borrow().path.is_none() && b.borrow().len() == 0) && !open.iter().any(|o| Rc::ptr_eq(o, &b)) { open.push(b); } }
        self.keeper.kept.retain(|(w, _, p)| { let on = w.upgrade().is_some_and(|b| open.iter().any(|o| Rc::ptr_eq(o, &b))); if !on { let _ = fs::remove_file(p); } on });
        let roots = match &self.file { Some(f) => vec![f.clone()], None => self.roots.clone() };
        let about = json!({"roots": roots}).to_string();
        if about != self.keeper.about && (!roots.is_empty() || !open.is_empty()) && fs::create_dir_all(&dir).is_ok() && config::write_atomic(&dir.join("window.json"), about.as_bytes()).is_ok() { self.keeper.about = about; }
        let mut v = vec![];
        for b in open {
            let r = b.borrow();
            let k = &mut self.keeper;
            let i = k.kept.iter().position(|x| x.0.upgrade().is_some_and(|o| Rc::ptr_eq(&o, &b))).unwrap_or_else(|| { k.next += 1; k.kept.push((Rc::downgrade(&b), u64::MAX, dir.join(format!("{}.bak", k.next)))); k.kept.len() - 1 });
            if k.kept[i].1 == r.version { continue; }
            k.kept[i].1 = r.version;
            let (crlf, bom) = r.marks();
            v.push(Write { to: k.kept[i].2.clone(), head: head(&r), text: r.rope.clone(), crlf, bom });
        }
        v
    }
    /// Copies everything now. False if some of it couldn't be.
    pub fn keep_now(&mut self, cx: &App) -> bool { self.to_keep(cx).into_iter().map(|j| j.run().is_ok()).fold(true, |a, b| a && b) }
    /// The app is going. Nobody was asked about files that are still unsaved, so their copies stay for the next start.
    pub fn keep_or_forget(&mut self, cx: &App) {
        if self.editors().iter().any(|e| e.read(cx).buf.borrow().dirty()) { self.keep_now(cx); self.save_session(cx); self.keeper.shut = true; } else if !self.keeper.shut { self.save_session(cx); self.keeper.done(); }
    }
    /// Puts back what a lost window held.
    pub fn bring_back(&mut self, lost: Lost, window: &mut Window, cx: &mut Context<Self>) {
        let (mut n, mut moved) = (0, HashSet::new());
        for f in lost.files {
            let there = f.path.as_ref().filter(|p| p.is_file()).cloned();
            if let Some(e) = there.and_then(|p| self.open(&p, None, false, window, cx)) {
                if e.read(cx).buf.borrow().bytes() == f.text.as_bytes() { continue; }
                e.update(cx, |e, cx| e.reload(&f.text, cx));
                let buf = e.read(cx).buf.clone();
                // Saving asks first if the file has changed since these edits were made.
                if buf.borrow().mtime != f.seen { moved.extend(f.path.as_deref().map(name_of)); }
                let mut b = buf.borrow_mut();
                b.mtime = f.seen;
                if !b.dirty() { b.mark_unsaved(); }
            } else {
                let mut b = Buffer::new(&f.text);
                (b.path, b.lang) = (f.path, f.lang);
                b.mark_unsaved();
                let e: Entity<Editor> = self.make_editor(Rc::new(RefCell::new(b)), window, cx);
                let lang = e.read(cx).buf.borrow().lang.clone();
                let rules = theme::rules(cx, &lang);
                e.update(cx, |e, _| e.rules = rules);
                self.show(Tab::Editor(e), window, cx);
            }
            n += 1;
        }
        // The old copies go only once there are new ones.
        if self.keep_now(cx) { forget(&lost.dir); }
        let mut t = match n { 0 => "Kalpa Code closed unexpectedly. Your folder and tabs are back.".into(), 1 => "Your unsaved changes to 1 file are back.".to_string(), n => format!("Your unsaved changes to {n} files are back.") };
        for m in moved { t += &format!(" {m} has changed on disk since."); }
        self.toast(t, false, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::{Kept, head, lost_in, read};
    use crate::buffer::Buffer;
    use std::fs;
    #[test]
    fn copies_come_back() {
        let d = std::env::temp_dir().join(format!("kalpa-keep-{}", std::process::id()));
        let (top, aside) = (d.join("backups"), d.join("aside"));
        let w = top.join("1-1/w0");
        fs::create_dir_all(&w).unwrap();
        let mut b = Buffer::new("a\r\nb\r\n");
        b.path = Some("/x/é.txt".into());
        fs::write(w.join("window.json"), format!("{{\"roots\":[{:?}, \"/not/there\"]}}", d)).unwrap();
        fs::write(w.join("1.bak"), [head(&b).as_bytes(), b"\n", &b.bytes()].concat()).unwrap();
        assert_eq!(read(&w.join("1.bak")), Some(Kept { path: b.path.clone(), lang: "text".into(), seen: None, text: "a\r\nb\r\n".into() }));
        // One that is still in use is left alone.
        let held = top.join("2-2");
        fs::create_dir_all(held.join("w0")).unwrap();
        let lock = fs::File::create(held.join("lock")).unwrap();
        lock.try_lock().unwrap();
        let (v, aside_was) = lost_in(&top, &aside);
        assert!(v.len() == 1 && v[0].roots == [d.clone()] && v[0].files.len() == 1 && aside_was.is_none());
        // After failing twice the text is set aside as an ordinary file.
        let again = top.join("3-3/w0");
        fs::create_dir_all(&again).unwrap();
        fs::rename(w.join("1.bak"), again.join("1.bak")).unwrap();
        fs::write(top.join("3-3/tries"), "2").unwrap();
        let (v, to) = lost_in(&top, &aside);
        assert!(v.is_empty() && to == Some(aside.clone()) && !top.join("3-3").exists() && held.exists());
        assert_eq!(fs::read(fs::read_dir(&aside).unwrap().next().unwrap().unwrap().path()).unwrap(), b"a\r\nb\r\n");
        fs::remove_dir_all(d).unwrap();
    }
}
