//! What a person keeps about their conversations: names, groups and which are put away.
//! Names go where Claude Code keeps its own, so its terminal shows them too. It has no groups or
//! archive, so those are in a file of ours, by the conversation's id.
use crate::config;
use serde_json::{Value, json};
use std::{collections::HashMap, io::{Error, ErrorKind, Read, Result, Seek, SeekFrom, Write}, path::Path};

#[derive(Clone, Default, PartialEq, Debug)]
pub struct Mark { pub group: Option<String>, pub away: bool }

fn file() -> std::path::PathBuf { config::data_dir().join("conversations.json") }
pub fn marks() -> HashMap<String, Mark> { read(&file()).map(|v| parse(&v)).unwrap_or_default() }
fn read(p: &Path) -> Option<Value> { config::read_jsonc(p).filter(Value::is_object) }
fn parse(v: &Value) -> HashMap<String, Mark> {
    v.as_object().into_iter().flatten().map(|(k, m)| (k.clone(), Mark { group: m["group"].as_str().filter(|g| !g.is_empty()).map(String::from), away: m["archived"] == true })).collect()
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
        o.insert(id.into(), j);
    }
    config::write_atomic(p, serde_json::to_string_pretty(&v).unwrap_or_default().as_bytes())
}

/// Names a conversation the way Claude Code's own /rename does: a line at the end of its file.
pub fn name(p: &Path, id: &str, name: &str) -> Result<()> {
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
    use super::{Mark, mark_in, name, parse, read, tidy};
    use std::prelude::v1::test;
    fn dir(n: &str) -> std::path::PathBuf { let d = std::env::temp_dir().join(format!("kc-talks-{n}-{}", std::process::id())); let _ = std::fs::remove_dir_all(&d); std::fs::create_dir_all(&d).unwrap(); d }
    #[test]
    fn marks_come_and_go() {
        let p = dir("marks").join("c.json");
        mark_in(&p, ["a", "b"], |m| m.group = Some("Work".into())).unwrap();
        mark_in(&p, ["a"], |m| m.away = true).unwrap();
        let v = parse(&read(&p).unwrap());
        assert_eq!((&v["a"], &v["b"]), (&Mark { group: Some("Work".into()), away: true }, &Mark { group: Some("Work".into()), away: false }));
        mark_in(&p, ["b"], |m| m.group = None).unwrap();
        assert_eq!(parse(&read(&p).unwrap()).len(), 1);
        std::fs::write(&p, "{ broken").unwrap();
        assert!(mark_in(&p, ["a"], |m| m.away = false).is_err());
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "{ broken");
    }
    #[test]
    fn a_name_is_a_line_of_its_own() {
        let p = dir("name").join("s.jsonl");
        std::fs::write(&p, "{\"type\":\"user\"}").unwrap();
        let t = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
        std::fs::File::options().append(true).open(&p).unwrap().set_modified(t).unwrap();
        name(&p, "s", "Say \"hi\"").unwrap();
        assert_eq!(std::fs::metadata(&p).unwrap().modified().unwrap(), t);
        let s = std::fs::read_to_string(&p).unwrap();
        let l: Vec<serde_json::Value> = s.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
        assert_eq!((l.len(), &l[1]["customTitle"], &l[1]["type"]), (2, &serde_json::json!("Say \"hi\""), &serde_json::json!("custom-title")));
        assert!(name(&p.with_file_name("none"), "x", "y").is_err());
        assert_eq!((tidy(" a \n b "), tidy(" \n")), (Some("a b".into()), None));
    }
}
