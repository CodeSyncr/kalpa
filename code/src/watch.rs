//! What other programs do to the files of a workspace: Git, a build, Claude, or another editor.
use notify::{EventKind, event::ModifyKind};
use std::{collections::BTreeMap, path::{Path, PathBuf}};

/// A path where something happened, and whether it may have come, gone or moved there, and not only been written to.
pub type Stir = (PathBuf, bool);
/// What became of a file, numbered as the language server protocol does.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Fate { New = 1, Changed = 2, Gone = 3 }

/// Files that change all the time without it meaning anything here.
fn skip(p: &Path) -> bool {
    let part = |n: &str| p.components().any(|c| c.as_os_str() == n);
    part("node_modules") || part("target") || part(".DS_Store") || part(".git") && !matches!(p.file_name().and_then(|n| n.to_str()), Some("HEAD" | "index" | "ORIG_HEAD" | "FETCH_HEAD"))
}
/// Whether it is about the repository itself, and not a file in it.
pub fn of_git(p: &Path) -> bool { p.components().any(|c| c.as_os_str() == ".git") }

/// Whether it is the app's own settings or shortcuts, and not a file of a project.
pub fn is_own(p: &Path) -> bool { matches!(p.file_name().and_then(|n| n.to_str()), Some("settings.json" | "keybindings.json")) && p.parent() == Some(own()) }
/// The app's own folder. Whatever else is written there means nothing here.
fn own() -> &'static Path {
    static DIR: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    DIR.get_or_init(|| { let d = crate::config::data_dir(); std::fs::canonicalize(&d).unwrap_or(d) })
}

/// What is worth knowing of one event.
pub fn stirs(e: notify::Event) -> impl Iterator<Item = Stir> {
    let moved = !matches!(e.kind, EventKind::Modify(ModifyKind::Data(_) | ModifyKind::Metadata(_)));
    let read = matches!(e.kind, EventKind::Access(_));
    e.paths.into_iter().filter(move |p| !read && !skip(p) && (!p.starts_with(own()) || is_own(p))).map(move |p| (p, moved))
}

/// What became of the files, each named once. A folder that was moved here is one event, so its files are looked up.
/// The same goes for one where so much happened that the system stopped counting.
pub fn fates(stirs: Vec<Stir>) -> Vec<(PathBuf, Fate)> {
    const MOST: usize = 100_000;
    fn inside(d: &Path, m: &mut BTreeMap<PathBuf, bool>) {
        for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
            let p = e.path();
            if m.len() > MOST || skip(&p) || of_git(&p) { continue; }
            if e.file_type().is_ok_and(|t| t.is_dir()) { inside(&p, m); } else { m.insert(p, true); }
        }
    }
    let mut m = BTreeMap::new();
    for (p, moved) in stirs { if !of_git(&p) { *m.entry(p).or_insert(false) |= moved; } }
    let folders: Vec<PathBuf> = m.iter().filter(|(p, moved)| **moved && std::fs::symlink_metadata(p).is_ok_and(|k| k.is_dir())).map(|(p, _)| p.clone()).collect();
    // In order, so one inside another comes after it, and was looked through with it.
    let mut last: Option<&PathBuf> = None;
    for d in &folders { if last.is_none_or(|l| !d.starts_with(l)) { inside(d, &mut m); last = Some(d); } }
    m.into_iter().filter_map(|(p, moved)| match std::fs::symlink_metadata(&p) {
        Ok(k) if k.is_dir() => None,
        Ok(_) => Some((p, if moved { Fate::New } else { Fate::Changed })),
        Err(_) => Some((p, Fate::Gone)),
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;
    #[test]
    fn tells_what_became_of_files() {
        let d = std::env::temp_dir().join(format!("kalpa-watch-{}", std::process::id()));
        std::fs::create_dir_all(d.join("in/deep/node_modules")).unwrap();
        std::fs::create_dir_all(d.join("old")).unwrap();
        for f in ["a.ts", "b.ts", "in/c.ts", "in/deep/d.ts", "in/deep/node_modules/e.ts", "old/f.ts"] { std::fs::write(d.join(f), "").unwrap(); }
        let (moved, wrote) = (|p: &str| (d.join(p), true), |p: &str| (d.join(p), false));
        let v = fates(vec![wrote("a.ts"), wrote("a.ts"), moved("b.ts"), wrote("b.ts"), moved("in/deep"), moved("in"), wrote("old"), moved("gone.ts"), moved(".git/HEAD")]);
        let v: Vec<_> = v.iter().map(|(p, f)| (p.strip_prefix(&d).unwrap().to_str().unwrap(), *f)).collect();
        assert_eq!(v, [("a.ts", Fate::Changed), ("b.ts", Fate::New), ("gone.ts", Fate::Gone), ("in/c.ts", Fate::New), ("in/deep/d.ts", Fate::New)]);
        std::fs::remove_dir_all(&d).unwrap();
    }
    #[test]
    fn leaves_out_what_means_nothing() {
        use notify::{Event, event::*};
        let v = |k: EventKind, p: &str| stirs(Event::new(k).add_path(p.into())).map(|s| s.1).collect::<Vec<_>>();
        assert_eq!(v(EventKind::Modify(ModifyKind::Data(DataChange::Content)), "/w/a.go"), [false]);
        assert_eq!(v(EventKind::Modify(ModifyKind::Name(RenameMode::Any)), "/w/a.go"), [true]);
        assert_eq!(v(EventKind::Create(CreateKind::File), "/w/.git/HEAD"), [true]);
        for p in ["/w/node_modules/a/i.js", "/w/target/debug/a", "/w/.git/objects/ab/cd", "/w/.DS_Store"] { assert!(v(EventKind::Create(CreateKind::File), p).is_empty(), "{p}"); }
        assert!(v(EventKind::Access(AccessKind::Read), "/w/a.go").is_empty());
        // Of the app's own files only what a person may change.
        let ours = |f: &str| { let p = own().join(f); (stirs(Event::new(EventKind::Create(CreateKind::File)).add_path(p.clone())).count(), is_own(&p)) };
        assert_eq!([ours("settings.json"), ours("keybindings.json"), ours("state.json"), ours("backups/settings.json")], [(1, true), (1, true), (0, false), (0, false)]);
        assert!(!is_own(Path::new("/w/.vscode/settings.json")) && v(EventKind::Create(CreateKind::File), "/w/.vscode/settings.json") == [true]);
    }
}
