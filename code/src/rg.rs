//! The `rg` that extensions look for in VS Code's folder. It is this same program under another name, searching with the
//! libraries that ripgrep is made of. What it can't do it says, so that nobody takes half an answer for a whole one.
use crate::config;
use grep_printer::{StandardBuilder, SummaryBuilder, SummaryKind};
use grep_regex::RegexMatcherBuilder;
use grep_searcher::{BinaryDetection, SearcherBuilder};
use ignore::{WalkBuilder, WalkState, overrides::OverrideBuilder};
use std::{io::Write, path::{Path, PathBuf}, sync::{Mutex, atomic::{AtomicBool, Ordering::Relaxed}}};

/// Whether the program was started as `rg`.
pub fn wanted() -> bool { std::env::args_os().next().is_some_and(|a| Path::new(&a).file_name() == Some("rg".as_ref())) }

/// The folder that extensions take for VS Code's own, with `rg` where they look for it.
pub fn root() -> std::io::Result<PathBuf> {
    let (root, exe) = (config::data_dir().join("app"), std::env::current_exe()?);
    let dir = root.join("node_modules/@vscode/ripgrep/bin");
    let at = dir.join("rg");
    if std::fs::read_link(&at).is_ok_and(|p| p == exe) { return Ok(root); }
    std::fs::create_dir_all(&dir)?;
    // Another window may do the same just now, so the new one takes the place of the old one at once.
    let new = dir.join(format!("rg-{}", std::process::id()));
    let _ = std::fs::remove_file(&new);
    #[cfg(unix)]
    std::os::unix::fs::symlink(exe, &new)?;
    #[cfg(not(unix))]
    std::fs::copy(exe, &new)?;
    std::fs::rename(new, at)?;
    Ok(root)
}

#[derive(Default, Debug, PartialEq)]
struct Want { patterns: Vec<String>, globs: Vec<(String, bool)>, paths: Vec<PathBuf>, hidden: bool, all: bool, follow: bool, any_case: bool, smart: bool, fixed: bool, word: bool, line: bool, multi: bool, dot_all: bool, invert: bool, quiet: bool,
    each: bool, number: Option<bool>, column: bool, name: Option<bool>, heading: bool, list: bool, files: bool, count: bool, only: bool, columns: Option<u64>, most: Option<u64>, depth: Option<usize>, before: usize, after: usize, given: bool }

fn read(args: &[String]) -> Result<Want, String> {
    let (mut w, mut i, mut rest) = (Want::default(), 0, vec![]);
    let num = |s: String| s.parse::<u64>().map_err(|_| format!("{s} isn't a number"));
    let mut plain = false;
    while i < args.len() {
        let a = &args[i];
        i += 1;
        if plain || !a.starts_with('-') || a == "-" { rest.push(a.clone()); continue; }
        if a == "--" { plain = true; continue; }
        // `-in` is `-i -n`, and what a letter needs may stand right behind it.
        let mut todo: Vec<(String, Option<String>)> = match a.strip_prefix("--") {
            Some(l) => vec![match l.split_once('=') { Some((k, v)) => (k.into(), Some(v.into())), None => (l.into(), None) }],
            None => { let mut v = vec![]; let mut c = a[1..].char_indices(); while let Some((at, k)) = c.next() { let behind = &a[1 + at + k.len_utf8()..]; if "efgtTmABCMdjr".contains(k) && !behind.is_empty() { v.push((k.into(), Some(behind.trim_start_matches('=').into()))); break; } v.push((k.into(), None)); } v }
        };
        for (k, v) in todo.drain(..) {
            let mut value = || v.clone().or_else(|| { let v = args.get(i).cloned(); i += 1; v }).ok_or(format!("{k} needs a value"));
            match k.as_str() {
                "e" | "regexp" => { w.given = true; w.patterns.push(value()?); }
                "f" | "file" => { w.given = true; let p = value()?; let t = std::fs::read_to_string(&p).map_err(|e| format!("{p}: {e}"))?; w.patterns.extend(t.lines().map(String::from)); }
                "g" | "glob" => w.globs.push((value()?, false)),
                "iglob" => w.globs.push((value()?, true)),
                "hidden" | "." => w.hidden = true,
                "no-hidden" => w.hidden = false,
                "no-ignore" | "no-ignore-vcs" | "no-ignore-parent" | "no-ignore-global" => w.all |= k == "no-ignore",
                "u" | "unrestricted" => if w.all { w.hidden = true } else { w.all = true },
                "L" | "follow" => w.follow = true,
                "i" | "ignore-case" => (w.any_case, w.smart) = (true, false),
                "s" | "case-sensitive" => (w.any_case, w.smart) = (false, false),
                "S" | "smart-case" => (w.any_case, w.smart) = (false, true),
                "F" | "fixed-strings" => w.fixed = true,
                "w" | "word-regexp" => w.word = true,
                "x" | "line-regexp" => w.line = true,
                "U" | "multiline" => w.multi = true,
                "multiline-dotall" => w.dot_all = true,
                "v" | "invert-match" => w.invert = true,
                "q" | "quiet" => w.quiet = true,
                "vimgrep" => { w.each = true; w.number = Some(true); w.column = true; w.name = Some(true); }
                "n" | "line-number" => w.number = Some(true),
                "N" | "no-line-number" => w.number = Some(false),
                "column" => w.column = true,
                "no-column" => w.column = false,
                "H" | "with-filename" => w.name = Some(true),
                "I" | "no-filename" => w.name = Some(false),
                "heading" => w.heading = true,
                "no-heading" => w.heading = false,
                "l" | "files-with-matches" => w.list = true,
                "files" => w.files = true,
                "c" | "count" => w.count = true,
                "o" | "only-matching" => w.only = true,
                "M" | "max-columns" => w.columns = Some(num(value()?)?).filter(|n| *n > 0),
                "m" | "max-count" => w.most = Some(num(value()?)?),
                "d" | "max-depth" | "maxdepth" => w.depth = Some(num(value()?)? as usize),
                "A" | "after-context" => w.after = num(value()?)? as usize,
                "B" | "before-context" => w.before = num(value()?)? as usize,
                "C" | "context" => { let n = num(value()?)? as usize; (w.before, w.after) = (n, n); }
                // Colours are for terminals, and the rest changes nothing about what is found here.
                "color" | "colors" | "j" | "threads" | "sort" | "path-separator" | "encoding" | "engine" | "regex-size-limit" | "dfa-size-limit" | "max-filesize" => { let v = value()?; if k == "color" && !matches!(v.as_str(), "never" | "auto") || matches!(k.as_str(), "encoding" | "engine" | "max-filesize") && !matches!(v.as_str(), "auto" | "default") { return Err(format!("--{k} {v} isn't possible here")); } }
                "no-messages" | "no-config" | "no-ignore-messages" | "no-require-git" | "crlf" | "no-crlf" | "line-buffered" | "no-binary" | "no-mmap" | "mmap" | "no-pcre2" | "no-stats" => {}
                _ => return Err(format!("{} isn't possible in the search that comes with Kalpa Code", if k.chars().count() == 1 { format!("-{k}") } else { format!("--{k}") })),
            }
        }
    }
    let mut rest = rest.into_iter();
    if !w.given && !w.files { w.patterns.push(rest.next().ok_or("There is nothing to look for")?); }
    w.paths = rest.map(PathBuf::from).collect();
    Ok(w)
}

/// Searches, and writes what it finds, a file at a time. Says whether there was anything.
fn search(mut w: Want, dir: &Path, out: &Mutex<impl Write + Send>) -> Result<bool, String> {
    let text = |e: &dyn std::fmt::Display| e.to_string();
    let bare = w.paths.is_empty();
    if bare { w.paths.push(".".into()); }
    let dot = !bare && w.paths.iter().all(|p| p.as_os_str().as_encoded_bytes().first() == Some(&b'.') && !p.starts_with(".."));
    let mut globs = OverrideBuilder::new(dir);
    for (g, any) in &w.globs { globs.case_insensitive(*any).map_err(|e| text(&e))?; globs.add(g).map_err(|e| text(&e))?; }
    let mut b = RegexMatcherBuilder::new();
    b.multi_line(true).case_insensitive(w.any_case).case_smart(w.smart).fixed_strings(w.fixed).word(w.word).whole_line(w.line);
    // Without this a pattern for one line could run on into the next.
    if w.multi { b.dot_matches_new_line(w.dot_all); } else { b.line_terminator(Some(b'\n')); }
    let matcher = b.build_many(&w.patterns).map_err(|e| text(&e))?;
    let one = w.paths.len() == 1 && dir.join(&w.paths[0]).is_file();
    let name = w.name.unwrap_or(!one);
    let mut walk = WalkBuilder::new(dir.join(&w.paths[0]));
    for p in &w.paths[1..] { walk.add(dir.join(p)); }
    walk.overrides(globs.build().map_err(|e| text(&e))?).standard_filters(!w.all).hidden(!w.hidden).follow_links(w.follow).max_depth(w.depth);
    if !w.all { walk.add_custom_ignore_filename(".rgignore"); }
    let found = AtomicBool::new(false);
    let mut lines = SearcherBuilder::new();
    lines.multi_line(w.multi).line_number(w.number.unwrap_or(false)).invert_match(w.invert).before_context(w.before).after_context(w.after).max_matches(w.most);
    walk.build_parallel().run(|| {
        let (matcher, w, found) = (&matcher, &w, &found);
        let mut searcher = lines.build();
        let mut std = StandardBuilder::new();
        std.path(name).heading(w.heading).column(w.column).per_match(w.each).per_match_one_line(true).only_matching(w.only).max_columns(w.columns);
        let mut sum = SummaryBuilder::new();
        sum.path(name || w.list).kind(if w.count { SummaryKind::Count } else { SummaryKind::PathWithMatch });
        Box::new(move |e| {
            let Ok(e) = e else { return WalkState::Continue };
            if !e.file_type().is_some_and(|t| t.is_file()) { return WalkState::Continue; }
            // Names come out the way the places to search were given.
            let whole = w.paths.iter().any(|p| p.is_absolute() && e.path().starts_with(p));
            let p = if whole { e.path() } else { e.path().strip_prefix(dir).unwrap_or(e.path()) };
            // The dot at the start is lost on the way.
            let p = if bare { p.strip_prefix(".").unwrap_or(p).to_path_buf() } else if dot && !whole && !p.starts_with(".") { Path::new(".").join(p) } else { p.to_path_buf() };
            let p = p.as_path();
            let mut v = vec![];
            if w.files { v.extend(p.as_os_str().as_encoded_bytes()); v.push(b'\n'); }
            else {
                // A file that was named is searched even if it isn't all text.
                searcher.set_binary_detection(if e.depth() == 0 { BinaryDetection::convert(b'\n') } else { BinaryDetection::quit(0) });
                if w.list || w.count { let mut s = sum.build_no_color(&mut v); let _ = searcher.search_path(matcher, e.path(), s.sink_with_path(matcher, p)); }
                else { let mut s = std.build_no_color(&mut v); let _ = searcher.search_path(matcher, e.path(), s.sink_with_path(matcher, p)); }
            }
            if v.is_empty() { return WalkState::Continue; }
            found.store(true, Relaxed);
            // Whoever reads this may have enough.
            if w.quiet || out.lock().unwrap().write_all(&v).is_err() { WalkState::Quit } else { WalkState::Continue }
        })
    });
    Ok(found.into_inner())
}

pub fn run() -> ! {
    let args: Vec<String> = std::env::args_os().skip(1).map(|a| a.to_string_lossy().into_owned()).collect();
    if args.iter().any(|a| a == "--version" || a == "-V") { println!("ripgrep 14 (the search of Kalpa Code)"); std::process::exit(0); }
    let out = Mutex::new(std::io::BufWriter::with_capacity(1 << 16, std::io::stdout()));
    let r = std::env::current_dir().map_err(|e| e.to_string()).and_then(|d| search(read(&args)?, &d, &out));
    let _ = out.lock().unwrap().flush();
    match r { Ok(found) => std::process::exit(!found as i32), Err(e) => { eprintln!("rg: {e}"); std::process::exit(2) } }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn args(s: &[&str]) -> Vec<String> { s.iter().map(|s| s.to_string()).collect() }
    #[test]
    fn finds_what_ripgrep_would() {
        let d = std::fs::canonicalize(std::env::temp_dir()).unwrap().join(format!("kalpa-code-rg-{}", std::process::id()));
        std::fs::create_dir_all(d.join("src/deep")).unwrap();
        std::fs::create_dir_all(d.join(".git")).unwrap();
        for (f, t) in [("src/a.rs", "// TODO one // TODO two\nlet todo = 1;\n//\nTODO\n"), ("src/deep/b.py", "x = 1\n# FIXME héllo TODO\n"), ("out/c.rs", "// TODO ignored\n"), (".hide/d.rs", "// TODO hidden\n"), ("e.bin", "\0// TODO"), (".gitignore", "out\n"), ("long.js", &format!("// TODO {}\n", "x".repeat(90)))] { std::fs::create_dir_all(d.join(f).parent().unwrap()).unwrap(); std::fs::write(d.join(f), t).unwrap(); }
        let go = |a: &[&str]| { let out = Mutex::new(vec![]); let r = search(read(&args(a))?, &d, &out); let mut v: Vec<String> = String::from_utf8(out.into_inner().unwrap()).unwrap().lines().map(String::from).collect(); v.sort(); r.map(|f| { assert_eq!(f, !v.is_empty()); v }) };
        // The way Todo Tree asks.
        let tags = r"(//|#|<!--|;|/\*|^|^[ \t]*(-|\d+.))\s*(TODO|FIXME)";
        let todo = ["--no-messages", "--vimgrep", "-H", "--column", "--line-number", "--color", "never", "--max-columns=40", "--no-config", "-e", tags];
        assert_eq!(go(&[&todo[..], &["-g", "!**/none/**", "."]].concat()).unwrap(), ["./long.js:1:1:[Omitted long line with 1 matches]", "./src/a.rs:1:13:// TODO one // TODO two", "./src/a.rs:1:1:// TODO one // TODO two", "./src/a.rs:4:1:TODO", "./src/deep/b.py:2:1:# FIXME héllo TODO"]);
        // One file, with its whole path, and the pattern from a file.
        std::fs::write(d.join("p.txt"), format!("{tags}\n")).unwrap();
        let (f, p) = (d.join("src/deep/b.py").display().to_string(), d.join("p.txt").display().to_string());
        assert_eq!(go(&["--vimgrep", "-H", "-f", &p, &f]).unwrap(), [format!("{f}:2:1:# FIXME héllo TODO")]);
        assert_eq!(go(&["--files", "-g", "*.rs", "--hidden"]).unwrap(), [".hide/d.rs", "src/a.rs"]);
        assert_eq!(go(&["-il", "todo", "-g*.rs", "--no-ignore"]).unwrap(), ["out/c.rs", "src/a.rs"]);
        assert_eq!(go(&["-U", r"//\nTODO", "src"]).unwrap(), ["src/a.rs://", "src/a.rs:TODO"]);
        assert_eq!(go(&["nowhere"]).unwrap(), Vec::<String>::new());
        assert!(go(&["("]).is_err() && go(&["--json", "x"]).unwrap_err().contains("--json") && go(&["-e"]).is_err() && go(&["-P", "x"]).is_err());
        let _ = std::fs::remove_dir_all(d);
    }
}
