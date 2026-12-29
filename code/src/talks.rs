//! What a person keeps about their conversations: names, groups and which are put away.
//! Names go where Claude Code keeps its own, so its terminal shows them too. It has no groups or
//! archive, so those are in a file of ours, by the conversation's id.
use crate::config;
use serde_json::{Value, json};
use std::{collections::HashMap, io::{Error, ErrorKind, Read, Result, Seek, SeekFrom, Write}, path::Path};

#[derive(Clone, Default, PartialEq, Debug)]
pub struct Mark { pub group: Option<String>, pub away: bool, /// The name chosen here, and the names it took the place of.
    pub name: Option<String>, pub was: Vec<String> }

fn file() -> std::path::PathBuf { config::data_dir().join("conversations.json") }
pub fn marks() -> HashMap<String, Mark> { read(&file()).map(|v| parse(&v)).unwrap_or_default() }
fn read(p: &Path) -> Option<Value> { config::read_jsonc(p).filter(Value::is_object) }
fn parse(v: &Value) -> HashMap<String, Mark> {
    v.as_object().into_iter().flatten().map(|(k, m)| (k.clone(), Mark { group: m["group"].as_str().filter(|g| !g.is_empty()).map(String::from), away: m["archived"] == true, name: m["name"].as_str().map(String::from), was: m["was"].as_array().into_iter().flatten().filter_map(|n| n.as_str().map(String::from)).collect() })).collect()
}
/// Changes what is kept about some conversations. Read afresh each time, as other windows write it too.
pub fn mark<'a>(ids: impl IntoIterator<Item = &'a str>, f: impl Fn(&mut Mark)) -> Result<()> { mark_in(&file(), ids, f) }
fn mark_in<'a>(p: &Path, ids: impl IntoIterator<Item = &'a str>, f: impl Fn(&mut Mark)) -> Result<()> {
    // Never write over a file that is there but can't be read.
    let mut v = match read(p) { Some(v) => v, None if p.exists() => return Err(Error::new(ErrorKind::InvalidData, format!("{} can't be read, so nothing was changed", p.display()))), None => json!({}) };
    let was = parse(&v);
    for id in ids {
        let mut m = was.get(id).cloned().unwrap_or_default();
        f(&mut m);
        let o = v.as_object_mut().unwrap();
        if m == Mark::default() { o.remove(id); continue; }
        let mut j = json!({});
        if let Some(g) = &m.group { j["group"] = json!(g); }
        if m.away { j["archived"] = json!(true); }
        if let Some(n) = &m.name { j["name"] = json!(n); j["was"] = json!(m.was); }
        o.insert(id.into(), j);
    }
    config::write_atomic(p, serde_json::to_string_pretty(&v).unwrap_or_default().as_bytes())
}

/// The names in a conversation's file: those people gave it, the last one last, and Claude's own.
/// Near the end of the file, where they are written again and again.
fn names(p: &Path) -> Option<(Vec<String>, Option<String>)> {
    let mut f = std::fs::File::open(p).ok()?;
    let n = f.metadata().ok()?.len();
    f.seek(SeekFrom::Start(n.saturating_sub(96 << 10))).ok()?;
    let mut b = vec![];
    f.read_to_end(&mut b).ok()?;
    let t = String::from_utf8_lossy(&b);
    let all = |key: &str| -> Vec<String> { t.lines().filter(|l| l.contains(key)).filter_map(|l| serde_json::from_str::<Value>(l).ok()?[key].as_str().map(String::from)).filter(|s| !s.trim().is_empty()).collect() };
    Some((all("customTitle"), all("aiTitle").pop()))
}
/// What a conversation is called. A terminal that has it open keeps writing back the name it started with,
/// so a name chosen here holds against the ones it replaced. Any other name was given since, and counts.
pub fn title(p: &Path, m: Option<&Mark>) -> Option<String> {
    let (mut given, own) = names(p)?;
    let last = given.pop();
    match m { Some(Mark { name: Some(n), was, .. }) if last.as_ref().is_none_or(|l| was.contains(l)) => Some(n.clone()), _ => last.or(own) }
}
/// Writes the name chosen here into the file again if a terminal wrote an older one over it.
pub fn mend(p: &Path, id: &str, m: Option<&Mark>) {
    if let Some(Mark { name: Some(n), was, .. }) = m && names(p).and_then(|(mut g, _)| g.pop()).is_some_and(|l| was.contains(&l)) { let _ = write_name(p, id, n); }
}
/// Names a conversation, and remembers which names that replaces.
pub fn name(p: &Path, id: &str, name: &str) -> Result<()> { name_in(&file(), p, id, name) }
fn name_in(store: &Path, p: &Path, id: &str, name: &str) -> Result<()> {
    let old = names(p).map(|n| n.0).unwrap_or_default();
    write_name(p, id, name)?;
    // The name itself is saved. Without this it could only be lost to a terminal.
    let _ = mark_in(store, [id], |m| {
        for o in m.name.take().into_iter().chain(old.iter().cloned()) { if !m.was.contains(&o) { m.was.push(o); } }
        m.was.retain(|o| o != name);
        let n = m.was.len().saturating_sub(20);
        m.was.drain(..n);
        m.name = Some(name.into());
    });
    Ok(())
}
/// Names a conversation the way Claude Code's own /rename does: a line at the end of its file.
fn write_name(p: &Path, id: &str, name: &str) -> Result<()> {
    let mut f = std::fs::OpenOptions::new().read(true).append(true).open(p)?;
    let meta = f.metadata()?;
    let mut line = format!("{}\n", json!({"type":"custom-title","customTitle":name,"sessionId":id}));
    if meta.len() > 0 { let mut b = [0]; f.seek(SeekFrom::End(-1))?; f.read_exact(&mut b)?; if b[0] != b'\n' { line.insert(0, '\n'); } }
    f.write_all(line.as_bytes())?;
    // A new name isn't something new said, so it keeps its place in the list.
    if let Ok(t) = meta.modified() { let _ = f.set_modified(t); }
    Ok(())
}
/// A name on one line, or nothing.
pub fn tidy(s: &str) -> Option<String> { let s: String = s.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(90).collect(); (!s.is_empty()).then_some(s) }

#[cfg(test)]
mod tests {
    use super::{Mark, mark_in, mend, name_in, parse, read, tidy, title, write_name};
    use std::prelude::v1::test;
    fn dir(n: &str) -> std::path::PathBuf { let d = std::env::temp_dir().join(format!("kc-talks-{n}-{}", std::process::id())); let _ = std::fs::remove_dir_all(&d); std::fs::create_dir_all(&d).unwrap(); d }
    #[test]
    fn marks_come_and_go() {
        let p = dir("marks").join("c.json");
        mark_in(&p, ["a", "b"], |m| m.group = Some("Work".into())).unwrap();
        mark_in(&p, ["a"], |m| m.away = true).unwrap();
        let v = parse(&read(&p).unwrap());
        assert_eq!((&v["a"], &v["b"]), (&Mark { group: Some("Work".into()), away: true, ..Default::default() }, &Mark { group: Some("Work".into()), ..Default::default() }));
        mark_in(&p, ["b"], |m| m.group = None).unwrap();
        assert_eq!(parse(&read(&p).unwrap()).len(), 1);
        std::fs::write(&p, "{ broken").unwrap();
        assert!(mark_in(&p, ["a"], |m| m.away = false).is_err());
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "{ broken");
    }
    #[test]
    fn a_chosen_name_holds_against_a_terminal() {
        let d = dir("hold");
        let (store, p) = (d.join("c.json"), d.join("s.jsonl"));
        std::fs::write(&p, "{\"type\":\"ai-title\",\"aiTitle\":\"Own\"}\n").unwrap();
        let now = || title(&p, read(&store).map(|v| parse(&v)).unwrap_or_default().get("s"));
        assert_eq!(now().as_deref(), Some("Own"));
        write_name(&p, "s", "Old").unwrap();
        name_in(&store, &p, "s", "Mine").unwrap();
        mark_in(&store, ["s"], |m| m.group = Some("G".into())).unwrap();
        write_name(&p, "s", "Old").unwrap();
        assert_eq!(now().as_deref(), Some("Mine"));
        // Named twice here, the terminal's name is still an old one.
        name_in(&store, &p, "s", "Mine too").unwrap();
        write_name(&p, "s", "Old").unwrap();
        assert_eq!(now().as_deref(), Some("Mine too"));
        mend(&p, "s", parse(&read(&store).unwrap()).get("s"));
        assert_eq!(title(&p, None).as_deref(), Some("Mine too"));
        // A name given in the terminal since is a real one.
        write_name(&p, "s", "From the terminal").unwrap();
        assert_eq!(now().as_deref(), Some("From the terminal"));
        // And one taken up again here is no longer old.
        name_in(&store, &p, "s", "Old").unwrap();
        assert_eq!(now().as_deref(), Some("Old"));
    }
    #[test]
    fn a_name_is_a_line_of_its_own() {
        let p = dir("name").join("s.jsonl");
        std::fs::write(&p, "{\"type\":\"user\"}").unwrap();
        let t = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
        std::fs::File::options().append(true).open(&p).unwrap().set_modified(t).unwrap();
        write_name(&p, "s", "Say \"hi\"").unwrap();
        assert_eq!(std::fs::metadata(&p).unwrap().modified().unwrap(), t);
        let s = std::fs::read_to_string(&p).unwrap();
        let l: Vec<serde_json::Value> = s.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
        assert_eq!((l.len(), &l[1]["customTitle"], &l[1]["type"]), (2, &serde_json::json!("Say \"hi\""), &serde_json::json!("custom-title")));
        assert!(write_name(&p.with_file_name("none"), "x", "y").is_err());
        assert_eq!((tidy(" a \n b "), tidy(" \n")), (Some("a b".into()), None));
    }
}
