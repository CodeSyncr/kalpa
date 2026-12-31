//! Git, through the git program.
use crate::config;
use crate::editor::{Blame, Sheet};
use std::{collections::HashMap, io::Write, ops::Range, path::{Path, PathBuf}};

#[derive(Clone, Default, Debug, PartialEq)]
pub struct Status { pub repo: PathBuf, pub branch: String, /// The commit the branch is at.
    pub oid: String, /// A merge or the like that was left half done.
    pub doing: Option<Doing>, /// Where renamed files were before.
    pub from: HashMap<PathBuf, PathBuf>, pub ahead: u32, pub behind: u32, pub upstream: bool, pub staged: Vec<(PathBuf, char)>, pub changes: Vec<(PathBuf, char)> }

pub fn run(dir: &Path, args: &[&str]) -> anyhow::Result<String> {
    // To git a name such as [id].ts is a pattern that also fits i.ts, unless it is told otherwise.
    let named = args.iter().position(|a| *a == "--");
    let ask = || config::command("git").current_dir(dir).env("GIT_TERMINAL_PROMPT", "0").env("LANGUAGE", "en").env("GIT_EDITOR", "true").env("GIT_OPTIONAL_LOCKS", "0").envs(named.map(|_| ("GIT_LITERAL_PATHSPECS", "1"))).args(args).stdin(std::process::Stdio::null()).output();
    let mut o = ask()?;
    // A terminal or another program may be at work in the same repository for a moment.
    for n in 1..=8 {
        if o.status.success() || !String::from_utf8_lossy(&o.stderr).contains("index.lock': File exists") { break; }
        std::thread::sleep(std::time::Duration::from_millis(50 * n * n));
        o = ask()?;
    }
    // Questions the app asks all the time would drown out the rest.
    if matches!(args.first(), Some(&("add" | "commit" | "push" | "pull" | "reset" | "restore" | "switch" | "checkout" | "init" | "fetch" | "clone" | "stash" | "merge" | "rebase" | "cherry-pick" | "revert" | "branch" | "tag"))) && !matches!(args, ["stash", "list", ..] | ["branch", "--sort=-committerdate", ..]) {
        let show = named.map_or(args.len(), |i| args.len().min(i + 6));
        let more = if show < args.len() { format!(" … and {} more", args.len() - show) } else { String::new() };
        crate::output::say("Git", &format!("> git {}{more}", hide_secret(&args[..show].join(" "))));
        for b in [&o.stdout, &o.stderr] { let t = String::from_utf8_lossy(b); if !t.trim().is_empty() { crate::output::say("Git", &t); } }
        if !o.status.success() { crate::output::say("Git", &format!("git ended with {}", o.status)); }
    }
    if !o.status.success() { let (e, out) = (String::from_utf8_lossy(&o.stderr), String::from_utf8_lossy(&o.stdout)); let e = if e.trim().is_empty() || out.contains("CONFLICT") { out } else { e }; anyhow::bail!("{}", e.trim().chars().take(1500).collect::<String>()); }
    Ok(String::from_utf8_lossy(&o.stdout).into_owned())
}
/// Runs git for these files, some hundreds at a time because a command line is only so long.
pub fn run_on(dir: &Path, args: &[&str], files: &[PathBuf]) -> anyhow::Result<()> {
    for v in files.chunks(500) {
        let v: Vec<_> = v.iter().map(|p| p.to_string_lossy()).collect();
        run(dir, &args.iter().copied().chain(["--"]).chain(v.iter().map(|x| &**x)).collect::<Vec<_>>())?;
    }
    Ok(())
}
/// A password or token inside an address isn't for the log.
fn hide_secret(s: &str) -> String { static R: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new(); R.get_or_init(|| regex::Regex::new(r"://[^@/\s]+@").unwrap()).replace_all(s, "://…@").into_owned() }
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Doing { Merge, Rebase, Pick, Revert }
impl Doing {
    pub fn name(self) -> &'static str { match self { Doing::Merge => "Merging", Doing::Rebase => "Rebasing", Doing::Pick => "Cherry-picking", Doing::Revert => "Reverting" } }
    pub fn verb(self) -> &'static str { match self { Doing::Merge => "merge", Doing::Rebase => "rebase", Doing::Pick => "cherry-pick", Doing::Revert => "revert" } }
    fn at(dir: &Path) -> Option<Self> { if dir.join("rebase-merge").is_dir() || dir.join("rebase-apply").is_dir() { Some(Doing::Rebase) } else if dir.join("MERGE_HEAD").is_file() { Some(Doing::Merge) } else if dir.join("CHERRY_PICK_HEAD").is_file() { Some(Doing::Pick) } else if dir.join("REVERT_HEAD").is_file() { Some(Doing::Revert) } else { None } }
}
#[derive(Debug, PartialEq)]
pub enum Trouble { Apart, Behind, Conflict, InTheWay }
/// The failures that have a next step here.
pub fn trouble(e: &str) -> Option<Trouble> {
    if e.contains("CONFLICT") || e.contains("could not apply") { Some(Trouble::Conflict) }
    else if e.contains("Not possible to fast-forward") { Some(Trouble::Apart) }
    else if e.contains("[rejected]") && (e.contains("fetch first") || e.contains("non-fast-forward")) { Some(Trouble::Behind) }
    else if e.contains("would be overwritten by") || e.contains("already exists, no checkout") { Some(Trouble::InTheWay) }
    else { None }
}
pub fn status(dir: &Path) -> Option<Status> {
    let out = run(dir, &["rev-parse", "--show-toplevel", "--absolute-git-dir"]).ok()?;
    let (repo, own) = out.trim_end().split_once('\n')?;
    let repo = PathBuf::from(repo);
    Some(Status { doing: Doing::at(Path::new(own)), ..parse(&repo, &run(&repo, &["status", "--porcelain=v2", "--branch", "-z", "--untracked-files=all"]).ok()?) })
}
fn parse(repo: &Path, out: &str) -> Status {
    let mut s = Status { repo: repo.into(), ..Default::default() };
    let mut it = out.split('\0');
    while let Some(l) = it.next() {
        if let Some(b) = l.strip_prefix("# branch.head ") { s.branch = b.into(); }
        else if let Some(o) = l.strip_prefix("# branch.oid ") { s.oid = o.into(); }
        else if l.starts_with("# branch.upstream ") { s.upstream = true; }
        else if let Some(ab) = l.strip_prefix("# branch.ab ") { let mut n = ab.split(' ').filter_map(|x| x[1..].parse().ok()); (s.ahead, s.behind) = (n.next().unwrap_or(0), n.next().unwrap_or(0)); }
        else if let Some(p) = l.strip_prefix("? ") { s.changes.push((repo.join(p), 'U')); }
        else {
            let skip = match l.as_bytes().first() { Some(b'1') => 8, Some(b'2') => 9, Some(b'u') => 10, _ => continue };
            let Some(path) = l.splitn(skip + 1, ' ').nth(skip) else { continue };
            let xy: Vec<char> = l[2..4].chars().collect();
            let p = repo.join(path);
            if l.starts_with('2') && let Some(o) = it.next() { s.from.insert(p.clone(), repo.join(o)); }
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
            // Whoever put a folder here did the same for those around it.
            for a in p.ancestors().skip(1).take_while(|a| *a != self.repo) { if m.contains_key(a) { break; } m.insert(a.into(), '·'); }
        }
        m
    }
}
/// The lines of `now` that differ from `base`.
pub fn hunks(base: &str, now: &str) -> Vec<(Range<usize>, char)> {
    let d = similar::TextDiff::configure().timeout(std::time::Duration::from_millis(500)).diff_lines(base, now);
    d.ops().iter().filter_map(|o| match o.tag() { similar::DiffTag::Equal => None, similar::DiffTag::Insert => Some((o.new_range(), '+')), similar::DiffTag::Delete => Some((o.new_range(), '-')), similar::DiffTag::Replace => Some((o.new_range(), '~')) }).collect()
}

// ---- history ----

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Commit { pub id: String, pub short: String, pub parent: String, pub who: String, pub at: i64, pub refs: Vec<String>, pub title: String }
/// A file a commit changed: how, its path in the repository, and where it was before.
#[derive(Clone, Debug, PartialEq)]
pub struct Touched { pub how: char, pub path: String, pub from: String }
#[derive(Clone, Debug, PartialEq)]
pub struct Stash { pub at: usize, pub id: String, pub time: i64, pub title: String }

pub const PAGE: usize = 200;
/// Commits, newest first, either all of them or those that changed one file.
pub fn log(repo: &Path, file: Option<&Path>, all: bool, skip: usize) -> anyhow::Result<Vec<Commit>> {
    let (n, k) = (format!("-n{PAGE}"), format!("--skip={skip}"));
    let mut a = vec!["log", "-z", "--format=%H%x1f%h%x1f%P%x1f%an%x1f%at%x1f%D%x1f%s", &n, &k];
    if all && file.is_none() { a.extend(["HEAD", "--branches", "--remotes"]); }
    let f = file.map(|f| f.to_string_lossy().into_owned());
    if let Some(f) = &f { a.extend(["--follow", "--", f]); }
    Ok(commits(&run(repo, &a)?))
}
fn commits(out: &str) -> Vec<Commit> {
    out.split('\0').filter_map(|l| {
        let mut f = l.trim_start_matches('\n').splitn(7, '\x1f');
        let mut s = || f.next().map(String::from);
        Some(Commit { id: s()?, short: s()?, parent: s()?.split(' ').next().unwrap_or("").into(), who: s()?, at: s()?.parse().unwrap_or(0), refs: s()?.split(", ").filter(|r| !r.is_empty()).map(|r| r.trim_start_matches("HEAD -> ").into()).collect(), title: s()?.trim_end().into() })
    }).collect()
}
pub fn touched(repo: &Path, id: &str, parent: &str) -> anyhow::Result<Vec<Touched>> {
    let mut a = vec!["diff-tree", "-r", "-z", "-M", "--no-commit-id", "--name-status"];
    if parent.is_empty() { a.extend(["--root", id]); } else { a.extend([parent, id]); }
    Ok(names(&run(repo, &a)?))
}
fn names(out: &str) -> Vec<Touched> {
    let (mut v, mut it) = (vec![], out.split('\0').filter(|s| !s.is_empty()));
    while let (Some(h), Some(p)) = (it.next(), it.next()) {
        let how = h.chars().next().unwrap_or('M');
        if matches!(how, 'R' | 'C') { let Some(to) = it.next() else { break }; v.push(Touched { how, path: to.into(), from: p.into() }); } else { v.push(Touched { how, path: p.into(), from: p.into() }); }
    }
    v
}
pub fn message(repo: &Path, id: &str) -> String { run(repo, &["log", "-1", "--format=%B", id]).unwrap_or_default().trim().into() }
pub fn stashes(repo: &Path) -> Vec<Stash> {
    run(repo, &["stash", "list", "-z", "--format=%H%x1f%at%x1f%gs"]).unwrap_or_default().split('\0').enumerate().filter_map(|(at, l)| { let mut f = l.splitn(3, '\x1f'); Some(Stash { at, id: f.next().filter(|s| !s.is_empty())?.into(), time: f.next()?.parse().ok()?, title: f.next()?.trim().into() }) }).collect()
}
/// A file as it was in a commit, or `:` for what is staged. Nothing if it wasn't there.
pub fn shown(repo: &Path, at: &str, path: &str) -> anyhow::Result<String> {
    let spec = if at == ":" { format!(":{path}") } else { format!("{at}:{path}") };
    if run(repo, &["cat-file", "-e", &spec]).is_err() { return Ok(String::new()); }
    let t = run(repo, &["show", &spec])?;
    anyhow::ensure!(!t.contains('\0'), "it isn't a text file");
    anyhow::ensure!(t.len() < 8 << 20, "it is too large to compare");
    Ok(t)
}

pub fn now() -> i64 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64) }
pub fn ago(at: i64, now: i64) -> String {
    let s = (now - at).max(0);
    let (n, w) = match s { 0..=59 => return "just now".into(), 60..=3599 => (s / 60, "minute"), 3600..=86399 => (s / 3600, "hour"), 86400..=604_799 => (s / 86400, "day"), 604_800..=2_591_999 => (s / 604_800, "week"), 2_592_000..=31_535_999 => (s / 2_592_000, "month"), _ => (s / 31_536_000, "year") };
    format!("{n} {w}{} ago", if n == 1 { "" } else { "s" })
}

/// Who last changed each line of a file, with what is typed but not saved counted as nobody's.
pub fn blame(file: &Path, text: Vec<u8>, version: u64) -> anyhow::Result<Blame> {
    let mut c = config::command("git").current_dir(file.parent().unwrap_or(file)).env("GIT_OPTIONAL_LOCKS", "0").args(["blame", "--porcelain", "--contents", "-", "--"]).arg(file.file_name().unwrap_or_default())
        .stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::null()).spawn()?;
    let mut i = c.stdin.take().unwrap();
    let t = std::thread::spawn(move || { let _ = i.write_all(&text); });
    let o = c.wait_with_output()?;
    let _ = t.join();
    anyhow::ensure!(o.status.success(), "git couldn't say");
    Ok(blamed(&String::from_utf8_lossy(&o.stdout), version, now()))
}
fn blamed(out: &str, version: u64, now: i64) -> Blame {
    let mut b = Blame { version, lines: vec![], notes: vec![] };
    let mut seen: HashMap<&str, u32> = HashMap::new();
    let (mut at, mut who, mut when) = (0u32, "", 0i64);
    for l in out.lines() {
        if l.starts_with('\t') { b.lines.push(at); continue; }
        let (k, v) = l.split_once(' ').unwrap_or((l, ""));
        match k {
            "author" => who = v,
            "author-time" => when = v.parse().unwrap_or(0),
            "summary" => { let mine = b.notes[at as usize].0.bytes().all(|c| c == b'0'); b.notes[at as usize].1 = if mine { "Not committed yet".into() } else { format!("{who}, {}  ·  {v}", ago(when, now)).into() }; }
            k if k.len() == 40 && k.bytes().all(|c| c.is_ascii_hexdigit()) => at = *seen.entry(k).or_insert_with(|| { b.notes.push((k.into(), "".into())); b.notes.len() as u32 - 1 }),
            _ => {}
        }
    }
    b
}

// ---- comparing ----

/// Two texts side by side: gaps are added so that lines that belong together are level.
pub struct Pair { pub left: (String, Sheet), pub right: (String, Sheet), /// Both in one, with removed lines above the ones that replaced them.
    pub one: (String, Sheet), /// Where each change starts, side by side and in one.
    pub stops: (Vec<usize>, Vec<usize>) }
#[derive(Default)]
struct Side { text: String, sheet: Sheet }
impl Side {
    fn put(&mut self, line: &str, kind: char, n: Option<usize>, marks: &[Range<usize>]) {
        let l = self.sheet.kinds.len();
        self.text.push_str(line.trim_end_matches(['\n', '\r']));
        self.text.push('\n');
        self.sheet.kinds.push(kind);
        self.sheet.numbers.push(n.map(|n| n + 1));
        self.sheet.marks.extend(marks.iter().map(|r| (l, r.clone())));
    }
    fn done(mut self) -> (String, Sheet) { self.text.pop(); (self.text, self.sheet) }
}
pub fn pair(old: &str, new: &str) -> Pair {
    let d = similar::TextDiff::configure().timeout(std::time::Duration::from_millis(800)).diff_lines(old, new);
    let (a, b): (Vec<&str>, Vec<&str>) = (d.old_slices().to_vec(), d.new_slices().to_vec());
    let (mut l, mut r, mut o, mut stops) = (Side::default(), Side::default(), Side::default(), (vec![], vec![]));
    for op in d.ops() {
        let (x, y) = (op.old_range(), op.new_range());
        if op.tag() == similar::DiffTag::Equal { for (i, j) in x.zip(y) { l.put(a[i], ' ', Some(i), &[]); r.put(b[j], ' ', Some(j), &[]); o.put(b[j], ' ', Some(j), &[]); } continue; }
        stops.0.push(r.sheet.kinds.len());
        stops.1.push(o.sheet.kinds.len());
        // Lines that were rewritten show which words are different.
        let words: Vec<_> = x.clone().zip(y.clone()).map(|(i, j)| apart(a[i], b[j])).collect();
        for k in 0..x.len().max(y.len()) {
            let w = words.get(k);
            match x.clone().nth(k) { Some(i) => l.put(a[i], '-', Some(i), w.map_or(&[], |w| &w.0)), None => l.put("", '/', None, &[]) }
            match y.clone().nth(k) { Some(j) => r.put(b[j], '+', Some(j), w.map_or(&[], |w| &w.1)), None => r.put("", '/', None, &[]) }
        }
        for (k, i) in x.enumerate() { o.put(a[i], '-', Some(i), words.get(k).map_or(&[], |w| &w.0)); }
        for (k, j) in y.enumerate() { o.put(b[j], '+', Some(j), words.get(k).map_or(&[], |w| &w.1)); }
    }
    Pair { left: l.done(), right: r.done(), one: o.done(), stops }
}
/// The letters that differ between two lines; nothing if hardly any are the same.
fn apart(a: &str, b: &str) -> (Vec<Range<usize>>, Vec<Range<usize>>) {
    let (a, b) = (a.trim_end(), b.trim_end());
    if a.len() + b.len() > 2000 { return (vec![], vec![]); }
    let d = similar::TextDiff::from_words(a, b);
    if d.ratio() < 0.35 { return (vec![], vec![]); }
    let (mut x, mut y, mut i, mut j) = (vec![], vec![], 0, 0);
    let add = |v: &mut Vec<Range<usize>>, r: Range<usize>| match v.last_mut() { Some(l) if l.end == r.start => l.end = r.end, _ => v.push(r) };
    for c in d.iter_all_changes() {
        let n = c.value().chars().count();
        match c.tag() { similar::ChangeTag::Equal => { i += n; j += n; } similar::ChangeTag::Delete => { add(&mut x, i..i + n); i += n; } similar::ChangeTag::Insert => { add(&mut y, j..j + n); j += n; } }
    }
    (x, y)
}

/// The folder a clone would make, from its address. `None` if the address can't be one.
pub fn clone_name(url: &str) -> Option<String> {
    let u = url.trim().trim_end_matches('/').trim_end_matches(".git");
    if u.starts_with('-') || u.contains(char::is_whitespace) || !(u.contains("://") || u.contains(':') || u.starts_with(['/', '~', '.'])) || u.contains("::") { return None; }
    let n = u.rsplit(['/', ':']).next()?.trim_start_matches('.');
    (!n.is_empty()).then(|| n.to_string())
}
/// `name/repo` means GitHub, as it does for most tools.
pub fn clone_url(s: &str) -> String { let s = s.trim(); static R: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new(); if R.get_or_init(|| regex::Regex::new(r"^[A-Za-z0-9][\w-]*/[A-Za-z0-9_][\w.-]*$").unwrap()).is_match(s) { format!("https://github.com/{s}.git") } else { s.into() } }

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
    fn takes_names_as_they_are() {
        let d = std::env::temp_dir().join(format!("kalpa-git-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let f = ["[id]", "i", "d"].map(|x| { let x = d.join(x); std::fs::create_dir_all(&x).unwrap(); let f = x.join("a b.ts"); std::fs::write(&f, "one").unwrap(); f });
        for a in [&["init", "-q"][..], &["add", "-A"], &["-c", "user.name=t", "-c", "user.email=t@example.com", "-c", "commit.gpgsign=false", "commit", "-qm", "one"]] { run(&d, a).unwrap(); }
        let changed = || { let mut v: Vec<_> = status(&d).unwrap().changes.into_iter().map(|x| x.0.parent().unwrap().file_name().unwrap().to_string_lossy().into_owned()).collect(); v.sort(); v };
        for f in &f { std::fs::write(f, "two").unwrap(); }
        run_on(&d, &["restore"], &f[..1]).unwrap();
        assert_eq!(changed(), ["d", "i"]);
        run(&d, &["add", "-A", "--", &f[0].to_string_lossy()]).unwrap();
        assert!(status(&d).unwrap().staged.is_empty());
        run_on(&d, &["restore"], &f).unwrap();
        assert!(changed().is_empty());
        assert_eq!(run(&d, &["log", "--format=%s", "--follow", "--", &f[0].to_string_lossy()]).unwrap().trim(), "one");
        // Something else is at work here for a moment.
        let lock = d.join(".git/index.lock");
        std::fs::write(&lock, "").unwrap();
        std::fs::write(&f[1], "two").unwrap();
        let t = std::thread::spawn(move || { std::thread::sleep(std::time::Duration::from_millis(300)); std::fs::remove_file(lock).unwrap(); });
        run(&d, &["add", "-A"]).unwrap();
        t.join().unwrap();
        assert_eq!(status(&d).unwrap().staged.len(), 1);
        let _ = std::fs::remove_dir_all(&d);
    }
    #[test]
    fn reads_history() {
        let c = commits("aa\x1fa\x1fbb cc\x1fAda\x1f100\x1fHEAD -> main, origin/main\x1fAdd: x, y\0bb\x1fb\x1f\x1fBo\x1f50\x1f\x1ffirst\0");
        assert_eq!((c.len(), c[0].parent.as_str(), c[0].refs.len(), c[0].refs[0].as_str(), c[0].title.as_str()), (2, "bb", 2, "main", "Add: x, y"));
        assert!(c[1].parent.is_empty() && c[1].refs.is_empty());
        assert_eq!(names("M\0a b\0R090\0old\0new\0"), vec![Touched { how: 'M', path: "a b".into(), from: "a b".into() }, Touched { how: 'R', path: "new".into(), from: "old".into() }]);
        assert_eq!((ago(0, 30), ago(0, 3600), ago(0, 86400 * 60)), ("just now".into(), "1 hour ago".into(), "2 months ago".into()));
    }
    #[test]
    fn reads_blame() {
        let (a, z) = ("a".repeat(40), "0".repeat(40));
        let b = blamed(&format!("{a} 1 1 1\nauthor Ada\nauthor-time 0\nsummary Start\nfilename f\n\tx\n{z} 2 2 1\nauthor Not Committed Yet\nauthor-time 9\nsummary Version of f\n\tauthor y\n{a} 3 3\n\tz\n"), 4, 7200);
        assert_eq!(b.lines, [0, 1, 0]);
        assert_eq!((b.notes[0].1.as_ref(), b.notes[1].1.as_ref()), ("Ada, 2 hours ago  ·  Start", "Not committed yet"));
    }
    #[test]
    fn lines_up_two_sides() {
        let p = pair("a\nlet x = 1;\nc\nd\n", "a\nlet x = 2;\nnew\nc\n");
        assert_eq!((p.left.0.as_str(), p.right.0.as_str()), ("a\nlet x = 1;\n\nc\nd", "a\nlet x = 2;\nnew\nc\n"));
        assert_eq!((p.left.1.kinds.iter().collect::<String>(), p.right.1.kinds.iter().collect::<String>()), (" -/ -".into(), " ++ /".into()));
        assert_eq!(p.left.1.numbers, [Some(1), Some(2), None, Some(3), Some(4)]);
        assert_eq!((p.left.1.marks.clone(), p.right.1.marks.clone()), (vec![(1, 8..10)], vec![(1, 8..10)]));
        assert_eq!((p.one.1.kinds.iter().collect::<String>(), p.stops), (" -++ -".into(), (vec![1, 4], vec![1, 5])));
    }
    #[test]
    fn clone_addresses() {
        assert_eq!(clone_url("ada/engine"), "https://github.com/ada/engine.git");
        for (u, n) in [("https://x.org/a/b.git", Some("b")), ("git@x.org:a/c.git/", Some("c")), ("/tmp/bare.git", Some("bare")), ("--upload-pack=x", None), ("ext::sh -c x", None), ("word", None)] { assert_eq!(clone_name(u).as_deref(), n, "{u}"); }
        assert_eq!(hide_secret("clone https://me:tok@x.org/a b@c"), "clone https://…@x.org/a b@c");
    }
    #[test]
    fn troubles() {
        assert_eq!(trouble("hint: x\nfatal: Not possible to fast-forward, aborting."), Some(Trouble::Apart));
        assert_eq!(trouble(" ! [rejected]        main -> main (fetch first)"), Some(Trouble::Behind));
        assert_eq!(trouble("CONFLICT (content): Merge conflict in a"), Some(Trouble::Conflict));
        assert_eq!(trouble("error: Your local changes to the following files would be overwritten by merge:"), Some(Trouble::InTheWay));
        assert_eq!(trouble("fatal: no remote"), None);
    }
    #[test]
    fn finds_hunks() { assert_eq!(hunks("a\nb\nc\n", "a\nB\nc\nd\n"), vec![(1..2, '~'), (3..4, '+')]); }
}
