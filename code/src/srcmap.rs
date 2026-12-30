//! Source maps: which line of TypeScript a line of the JavaScript made from it came from, and back.
use base64::Engine;
use serde_json::Value;
use std::path::{Component, Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq)]
struct Seg { line: u32, col: u32, src: u32, to: u32, to_col: u32 }
#[derive(Debug)]
pub struct Map { segs: Vec<Seg>, pub files: Vec<Option<PathBuf>> }

/// `%20` and the like, undone.
pub fn unescape(s: &str) -> String {
    let (b, mut out, mut i) = (s.as_bytes(), vec![], 0);
    while i < b.len() {
        if b[i] == b'%' && let Some(n) = s.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(h, 16).ok()) { out.push(n); i += 3; } else { out.push(b[i]); i += 1; }
    }
    String::from_utf8_lossy(&out).into_owned()
}
/// The path without `.` and `..`, and without links if it is there.
pub fn tidy(p: &Path) -> PathBuf {
    if let Ok(p) = std::fs::canonicalize(p) { return p; }
    let mut out = PathBuf::new();
    for c in p.components() { match c { Component::ParentDir => { out.pop(); } Component::CurDir => {} c => out.push(c) } }
    out
}

impl Map {
    /// Reads what a `sourceMappingURL` leads to. `script` is the file it is in.
    pub fn load(url: &str, script: &Path, root: &Path) -> Option<Map> {
        let text = if let Some(d) = url.strip_prefix("data:") {
            let (head, body) = d.split_once(',')?;
            if head.ends_with("base64") { base64::engine::general_purpose::STANDARD.decode(body).ok()? } else { unescape(body).into_bytes() }
        } else {
            let u = unescape(url.split(['?', '#']).next()?);
            std::fs::read(if let Some(p) = u.strip_prefix("file://") { PathBuf::from(p) } else { script.parent()?.join(u) }).ok()?
        };
        // Some have a line in front that keeps browsers from running them.
        let text = if text.starts_with(b")]}") { &text[text.iter().position(|b| *b == b'\n')?..] } else { &text[..] };
        let base = if url.starts_with("data:") || url.contains("://") { script.to_path_buf() } else { script.parent()?.join(unescape(url.split(['?', '#']).next()?)) };
        Some(Self::parse(&serde_json::from_slice(text).ok()?, base.parent()?, root))
    }
    pub fn parse(v: &Value, dir: &Path, root: &Path) -> Map {
        let mut m = Map { segs: vec![], files: vec![] };
        // One made of several, as some bundlers write it.
        if let Some(parts) = v["sections"].as_array() { for p in parts { m.add(&p["map"], dir, root, p["offset"]["line"].as_u64().unwrap_or(0) as u32, p["offset"]["column"].as_u64().unwrap_or(0) as u32); } } else { m.add(v, dir, root, 0, 0); }
        m.segs.sort_by_key(|s| (s.line, s.col));
        m
    }
    fn add(&mut self, v: &Value, dir: &Path, root: &Path, down: u32, over: u32) {
        let first = self.files.len() as i64;
        let at = v["sourceRoot"].as_str().unwrap_or("");
        for s in v["sources"].as_array().into_iter().flatten() { self.files.push(s.as_str().and_then(|s| find(s, at, dir, root))); }
        let (mut src, mut to, mut to_col) = (0i64, 0i64, 0i64);
        for (line, l) in v["mappings"].as_str().unwrap_or("").split(';').enumerate() {
            let mut col = 0i64;
            for s in l.split(',').filter(|s| !s.is_empty()) {
                let f = digits(s);
                let Some(c) = f.first() else { continue };
                col += c;
                if f.len() < 4 { continue; }
                (src, to, to_col) = (src + f[1], to + f[2], to_col + f[3]);
                if first + src < 0 || first + src >= self.files.len() as i64 || to < 0 || to_col < 0 || col < 0 { continue; }
                self.segs.push(Seg { line: line as u32 + down, col: col as u32 + if line == 0 { over } else { 0 }, src: (first + src) as u32, to: to as u32, to_col: to_col as u32 });
            }
        }
    }
    /// Where a place in the JavaScript came from. Lines and columns count from 0.
    pub fn back(&self, line: u32, col: u32) -> Option<(&Path, u32, u32)> {
        let i = self.segs.partition_point(|s| (s.line, s.col) <= (line, col));
        let s = self.segs[..i].last().filter(|s| s.line == line).or_else(|| self.segs.get(i).filter(|s| s.line == line))?;
        Some((self.files[s.src as usize].as_deref()?, s.to, s.to_col))
    }
    /// Where a line of a file ended up: itself, or the next one that is part of the program.
    pub fn there(&self, file: &Path, line: u32) -> Option<(u32, u32)> {
        let ours = |s: &&Seg| self.files[s.src as usize].as_deref() == Some(file) && s.to >= line;
        let to = self.segs.iter().filter(ours).map(|s| s.to).min()?;
        self.segs.iter().filter(ours).filter(|s| s.to == to).min_by_key(|s| (s.to_col, s.line, s.col)).map(|s| (s.line, s.col))
    }
    pub fn has(&self, file: &Path) -> bool { self.files.iter().any(|f| f.as_deref() == Some(file)) }
}
fn find(s: &str, at: &str, dir: &Path, root: &Path) -> Option<PathBuf> {
    let full = if at.is_empty() || s.contains("://") || s.starts_with('/') { s.to_string() } else { format!("{}/{s}", at.trim_end_matches('/')) };
    if let Some(p) = full.strip_prefix("file://") { return Some(tidy(Path::new(&unescape(p)))); }
    if let Some((_, rest)) = full.split_once("://") {
        // "webpack://name/./src/a.ts": the folder it is from isn't said.
        let rest = unescape(rest.split('?').next()?);
        let tail = rest.split_once('/').map_or("", |x| x.1).trim_start_matches("./");
        return [root.join(tail), root.join(rest.trim_start_matches('/')), dir.join(tail)].iter().find(|p| p.is_file()).map(|p| tidy(p));
    }
    let full = unescape(&full);
    Some(tidy(&dir.join(full)))
}
/// The numbers in one piece of `mappings`.
fn digits(s: &str) -> Vec<i64> {
    let (mut out, mut n, mut shift) = (vec![], 0i64, 0);
    for b in s.bytes() {
        let d = match b { b'A'..=b'Z' => b - b'A', b'a'..=b'z' => b - b'a' + 26, b'0'..=b'9' => b - b'0' + 52, b'+' => 62, b'/' => 63, _ => return out } as i64;
        if shift > 55 { return out; }
        n |= (d & 31) << shift;
        if d & 32 != 0 { shift += 5; } else { out.push(if n & 1 == 1 { -(n >> 1) } else { n >> 1 }); (n, shift) = (0, 0); }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn reads_the_numbers() { assert_eq!((digits("AAgBC"), digits("D"), digits("gggggggggggggggggB").len()), (vec![0, 0, 16, 1], vec![-1], 0)); }
    #[test]
    fn goes_both_ways() {
        // Line 0 came from line 2, and line 1 from line 3 and, from column 4 on, line 5.
        let m = Map::parse(&json!({"sources": ["../src/m.ts"], "mappings": "AAEA;AACA,IAEE"}), Path::new("/w/dist"), Path::new("/w"));
        let f = Path::new("/w/src/m.ts");
        assert_eq!((m.back(0, 9), m.back(1, 0), m.back(1, 7), m.back(2, 0)), (Some((f, 2, 0)), Some((f, 3, 0)), Some((f, 5, 2)), None));
        assert_eq!((m.there(f, 0), m.there(f, 3), m.there(f, 4), m.there(f, 6)), (Some((0, 0)), Some((1, 0)), Some((1, 4)), None));
        assert!(m.has(f) && !m.has(Path::new("/w/src/n.ts")));
    }
    #[test]
    fn joins_sections_and_reads_urls() {
        let part = json!({"sources": ["a.ts"], "mappings": "AAAA"});
        let m = Map::parse(&json!({"sections": [{"offset": {"line": 0, "column": 0}, "map": part}, {"offset": {"line": 4, "column": 2}, "map": {"sources": ["b.ts"], "mappings": "AACA"}}]}), Path::new("/w"), Path::new("/w"));
        assert_eq!(m.back(4, 3), Some((Path::new("/w/b.ts"), 1, 0)));
        let m = Map::load("data:application/json,%7B%22sources%22%3A%5B%22file%3A%2F%2F%2Fw%2Fa%2520b.ts%22%5D%2C%22mappings%22%3A%22AAAA%22%7D", Path::new("/w/x.js"), Path::new("/w")).unwrap();
        assert_eq!(m.files, [Some(PathBuf::from("/w/a b.ts"))]);
        assert!(Map::load("nowhere.js.map", Path::new("/w/x.js"), Path::new("/w")).is_none());
    }
}
