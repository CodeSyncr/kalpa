//! Git, through the git program.
use crate::config;
use std::{collections::HashMap, ops::Range, path::{Path, PathBuf}};

#[derive(Clone, Default, Debug, PartialEq)]
pub struct Status { pub repo: PathBuf, pub branch: String, pub ahead: u32, pub behind: u32, pub upstream: bool, pub staged: Vec<(PathBuf, char)>, pub changes: Vec<(PathBuf, char)> }

pub fn run(dir: &Path, args: &[&str]) -> anyhow::Result<String> {
    let o = config::command("git").current_dir(dir).env("GIT_TERMINAL_PROMPT", "0").env("LANGUAGE", "en").env("GIT_EDITOR", "true").env("GIT_OPTIONAL_LOCKS", "0").args(args).stdin(std::process::Stdio::null()).output()?;
    // Questions the app asks all the time would drown out the rest.
    if matches!(args.first(), Some(&("add" | "commit" | "push" | "pull" | "reset" | "restore" | "switch" | "checkout" | "init" | "fetch"))) {
        crate::output::say("Git", &format!("> git {}", args.join(" ")));
        for b in [&o.stdout, &o.stderr] { let t = String::from_utf8_lossy(b); if !t.trim().is_empty() { crate::output::say("Git", &t); } }
        if !o.status.success() { crate::output::say("Git", &format!("git ended with {}", o.status)); }
    }
    if !o.status.success() { let (e, out) = (String::from_utf8_lossy(&o.stderr), String::from_utf8_lossy(&o.stdout)); let e = if e.trim().is_empty() || out.contains("CONFLICT") { out } else { e }; anyhow::bail!("{}", e.trim().chars().take(1500).collect::<String>()); }
    Ok(String::from_utf8_lossy(&o.stdout).into_owned())
}
#[derive(Debug, PartialEq)]
pub enum Trouble { Apart, Behind, Conflict }
/// The failures that have a next step here.
pub fn trouble(e: &str) -> Option<Trouble> {
    if e.contains("CONFLICT") || e.contains("could not apply") { Some(Trouble::Conflict) }
    else if e.contains("Not possible to fast-forward") { Some(Trouble::Apart) }
    else if e.contains("[rejected]") && (e.contains("fetch first") || e.contains("non-fast-forward")) { Some(Trouble::Behind) }
    else { None }
}
pub fn status(dir: &Path) -> Option<Status> {
    let repo = PathBuf::from(run(dir, &["rev-parse", "--show-toplevel"]).ok()?.trim_end());
    Some(parse(&repo, &run(&repo, &["status", "--porcelain=v2", "--branch", "-z", "--untracked-files=all"]).ok()?))
}
fn parse(repo: &Path, out: &str) -> Status {
    let mut s = Status { repo: repo.into(), ..Default::default() };
    let mut it = out.split('\0');
    while let Some(l) = it.next() {
        if let Some(b) = l.strip_prefix("# branch.head ") { s.branch = b.into(); }
        else if l.starts_with("# branch.upstream ") { s.upstream = true; }
        else if let Some(ab) = l.strip_prefix("# branch.ab ") { let mut n = ab.split(' ').filter_map(|x| x[1..].parse().ok()); (s.ahead, s.behind) = (n.next().unwrap_or(0), n.next().unwrap_or(0)); }
        else if let Some(p) = l.strip_prefix("? ") { s.changes.push((repo.join(p), 'U')); }
        else {
            let skip = match l.as_bytes().first() { Some(b'1') => 8, Some(b'2') => 9, Some(b'u') => 10, _ => continue };
            let Some(path) = l.splitn(skip + 1, ' ').nth(skip) else { continue };
            let xy: Vec<char> = l[2..4].chars().collect();
            if l.starts_with('2') { it.next(); }
            let p = repo.join(path);
            if l.starts_with('u') { s.changes.push((p, '!')); continue; }
            if xy[0] != '.' { s.staged.push((p.clone(), xy[0])); }
            if xy[1] != '.' { s.changes.push((p, xy[1])); }
        }
    }
    s
}
impl Status {
    pub fn colors(&self) -> HashMap<PathBuf, char> {
        let mut m = HashMap::new();
        for (p, c) in self.staged.iter().chain(&self.changes) {
            m.insert(p.clone(), *c);
            for a in p.ancestors().skip(1).take_while(|a| *a != self.repo) { m.entry(a.into()).or_insert('·'); }
        }
        m
    }
}
/// The lines of `now` that differ from `base`.
pub fn hunks(base: &str, now: &str) -> Vec<(Range<usize>, char)> {
    let d = similar::TextDiff::configure().timeout(std::time::Duration::from_millis(500)).diff_lines(base, now);
    d.ops().iter().filter_map(|o| match o.tag() { similar::DiffTag::Equal => None, similar::DiffTag::Insert => Some((o.new_range(), '+')), similar::DiffTag::Delete => Some((o.new_range(), '-')), similar::DiffTag::Replace => Some((o.new_range(), '~')) }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reads_status() {
        let s = parse(Path::new("/r"), "# branch.oid x\0# branch.head main\0# branch.upstream o/main\0# branch.ab +2 -1\x001 .M N... 100644 100644 100644 a b src/a b.rs\x001 A. N... 0 1 1 a b new.rs\x002 R. N... 1 1 1 a b R100 to.rs\0from.rs\0? x y.txt\0");
        assert_eq!((s.branch.as_str(), s.ahead, s.behind, s.upstream), ("main", 2, 1, true));
        assert_eq!(s.changes, vec![("/r/src/a b.rs".into(), 'M'), ("/r/x y.txt".into(), 'U')]);
        assert_eq!(s.staged, vec![("/r/new.rs".into(), 'A'), ("/r/to.rs".into(), 'R')]);
        assert_eq!(s.colors()[Path::new("/r/src")], '·');
    }
    #[test]
    fn troubles() {
        assert_eq!(trouble("hint: x\nfatal: Not possible to fast-forward, aborting."), Some(Trouble::Apart));
        assert_eq!(trouble(" ! [rejected]        main -> main (fetch first)"), Some(Trouble::Behind));
        assert_eq!(trouble("CONFLICT (content): Merge conflict in a"), Some(Trouble::Conflict));
        assert_eq!(trouble("fatal: no remote"), None);
    }
    #[test]
    fn finds_hunks() { assert_eq!(hunks("a\nb\nc\n", "a\nB\nc\nd\n"), vec![(1..2, '~'), (3..4, '+')]); }
}
