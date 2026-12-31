//! Source maps: which line of TypeScript a line of the JavaScript made from it came from, and back.
use base64::Engine;
use serde::Deserialize;
use std::{borrow::Cow, path::{Component, Path, PathBuf}, sync::{Mutex, OnceLock}};

#[derive(Clone, Copy, Debug, PartialEq)]
struct Seg { line: u32, col: u32, src: u32, to: u32, to_col: u32 }
/// Part of a map that hasn't been read yet, which is how most of them stay.
#[derive(Debug)]
struct Raw { text: String, first: i64, count: i64, down: u32, over: u32 }
#[derive(Debug)]
pub struct Map { segs: OnceLock<Vec<Seg>>, raw: Mutex<Vec<Raw>>, pub files: Vec<Option<PathBuf>> }

#[derive(Deserialize)]
struct Json<'a> { #[serde(default)] sources: Vec<Option<String>>, #[serde(default, rename = "sourceRoot")] root: Option<String>, #[serde(borrow, default)] mappings: Cow<'a, str>, #[serde(borrow, default)] sections: Vec<Section<'a>> }
#[derive(Deserialize)]
struct Section<'a> { #[serde(default)] offset: Offset, #[serde(borrow)] map: Json<'a> }
#[derive(Deserialize, Default)]
struct Offset { line: u32, column: u32 }
#[derive(Deserialize)]
struct Names { #[serde(default)] sources: Vec<Option<String>>, #[serde(default)] sections: Vec<NamesIn> }
#[derive(Deserialize)]
struct NamesIn { map: Names }

/// A line past the last one of any script.
pub const END: u32 = 1 << 30;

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

/// What a `sourceMappingURL` leads to. `script` is the file it is in.
fn text(url: &str, script: &Path) -> Option<Vec<u8>> {
    let mut text = if let Some(d) = url.strip_prefix("data:") {
        let (head, body) = d.split_once(',')?;
        if head.ends_with("base64") { base64::engine::general_purpose::STANDARD.decode(body).ok()? } else { unescape(body).into_bytes() }
    } else {
        let u = unescape(url.split(['?', '#']).next()?);
        std::fs::read(if let Some(p) = u.strip_prefix("file://") { PathBuf::from(p) } else { script.parent()?.join(u) }).ok()?
    };
    // Some have a line in front that keeps browsers from running them.
    if text.starts_with(b")]}") { let n = text.iter().position(|b| *b == b'\n')?; text.drain(..n); }
    Some(text)
}
/// A number for the last part of a name, to tell quickly whether a map may be about a file.
pub fn tag(name: &str) -> u32 {
    let n = name.split('?').next().unwrap_or("");
    unescape(n.rsplit('/').next().unwrap_or("")).bytes().fold(0x811c9dc5, |h, b| (h ^ b as u32).wrapping_mul(0x01000193))
}
/// What a map is about, as `tag` puts it. Nothing else in it is kept.
pub fn names(url: &str, script: &Path) -> Vec<u32> {
    fn all(n: Names, out: &mut Vec<u32>) { out.extend(n.sources.iter().flatten().map(|s| tag(s))); for s in n.sections { all(s.map, out); } }
    let mut out = vec![];
    if let Some(n) = text(url, script).and_then(|t| serde_json::from_slice(&t).ok()) { all(n, &mut out); }
    out
}

impl Map {
    /// Reads what a `sourceMappingURL` leads to. `script` is the file it is in.
    pub fn load(url: &str, script: &Path, root: &Path) -> Option<Map> {
        let base = if url.starts_with("data:") || url.contains("://") { script.to_path_buf() } else { script.parent()?.join(unescape(url.split(['?', '#']).next()?)) };
        Self::parse(&text(url, script)?, base.parent()?, root)
    }
    pub fn parse(text: &[u8], dir: &Path, root: &Path) -> Option<Map> {
        let (mut files, mut raw) = (vec![], vec![]);
        let mut add = |j: Json, down, over| {
            let (first, at) = (files.len() as i64, j.root.unwrap_or_default());
            files.extend(j.sources.iter().map(|s| s.as_deref().and_then(|s| find(s, &at, dir, root))));
            raw.push(Raw { text: j.mappings.into_owned(), first, count: j.sources.len() as i64, down, over });
        };
        let mut j: Json = serde_json::from_slice(text).ok()?;
        // One made of several, as some bundlers write it.
        for p in std::mem::take(&mut j.sections) { add(p.map, p.offset.line, p.offset.column); }
        add(j, 0, 0);
        Some(Map { segs: OnceLock::new(), raw: Mutex::new(raw), files })
    }
    fn segs(&self) -> &[Seg] {
        self.segs.get_or_init(|| {
            let mut out = vec![];
            for r in std::mem::take(&mut *self.raw.lock().unwrap()) {
                let (mut src, mut to, mut to_col) = (0i64, 0i64, 0i64);
                for (line, l) in r.text.split(';').enumerate() {
                    let mut col = 0i64;
                    for s in l.split(',').filter(|s| !s.is_empty()) {
                        let (f, n) = digits(s);
                        if n == 0 { continue; }
                        col += f[0];
                        if n < 4 { continue; }
                        (src, to, to_col) = (src + f[1], to + f[2], to_col + f[3]);
                        if src < 0 || src >= r.count || to < 0 || to_col < 0 || col < 0 { continue; }
                        out.push(Seg { line: line as u32 + r.down, col: col as u32 + if line == 0 { r.over } else { 0 }, src: (r.first + src) as u32, to: to as u32, to_col: to_col as u32 });
                    }
                }
            }
            out.sort_by_key(|s| (s.line, s.col));
            out.shrink_to_fit();
            out
        })
    }
    /// Where a place in the JavaScript came from. Lines and columns count from 0.
    pub fn back(&self, line: u32, col: u32) -> Option<(&Path, u32, u32)> {
        let all = self.segs();
        let i = all.partition_point(|s| (s.line, s.col) <= (line, col));
        let s = all[..i].last().filter(|s| s.line == line).or_else(|| all.get(i).filter(|s| s.line == line))?;
        Some((self.files[s.src as usize].as_deref()?, s.to, s.to_col))
    }
    /// Where a line of a file ended up: itself, or the next one that is part of the program. It can be in several
    /// places, and the first is the one that runs first. For a line where a function begins that may be what exports
    /// it, which runs once, so there it is the one that goes on to say most about the function.
    pub fn there(&self, file: &Path, line: u32, function: bool) -> Option<(u32, u32)> {
        let of: Vec<bool> = self.files.iter().map(|f| f.as_deref() == Some(file)).collect();
        let ours = |s: &&Seg| of[s.src as usize] && s.to >= line;
        let to = self.segs().iter().filter(ours).map(|s| s.to).min()?;
        let at: Vec<&Seg> = self.segs().iter().filter(ours).filter(|s| s.to == to).collect();
        let all = at.chunk_by(|a, b| a.line == b.line);
        let far = |l: &&[&Seg]| l.iter().map(|s| s.to_col).max();
        let most = if function && to == line { all.clone().map(|l| far(&l)).max()? } else { None };
        all.into_iter().find(|l| most.is_none() || far(l) == most).map(|l| (l[0].line, l[0].col))
    }
    /// The parts of the JavaScript that are in no file, each from one place up to another, and those that came from
    /// the line given.
    pub fn apart(&self, line: Option<(&Path, u32)>) -> Vec<[(u32, u32); 2]> {
        let of: Vec<(bool, bool)> = self.files.iter().map(|f| (f.is_none(), f.is_some() && f.as_deref() == line.map(|l| l.0))).collect();
        let mut out: Vec<[(u32, u32); 2]> = vec![];
        let mut add = |a, z| if a < z { match out.last_mut() { Some(l) if l[1] == a => l[1] = z, _ => out.push([a, z]) } };
        let mut next = 0;
        for l in self.segs().chunk_by(|a, b| a.line == b.line) {
            let n = l[0].line;
            add((next, 0), (n, 0));
            next = n + 1;
            for (i, s) in l.iter().enumerate() {
                let (none, same) = of[s.src as usize];
                if none || same && Some(s.to) == line.map(|l| l.1) { add((n, if i == 0 { 0 } else { s.col }), l.get(i + 1).map_or((next, 0), |s| (n, s.col))); }
            }
        }
        add((next, 0), (END, 0));
        out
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
        // In a project made of several, the nearest folder that has it is the one meant.
        return dir.ancestors().take_while(|d| d.starts_with(root)).chain([root]).map(|d| d.join(tail)).chain([root.join(rest.trim_start_matches('/')), dir.join(tail)]).find(|p| p.is_file()).map(|p| tidy(&p));
    }
    let full = unescape(&full);
    Some(tidy(&dir.join(full)))
}
/// The numbers in one piece of `mappings`, and how many there are.
fn digits(s: &str) -> ([i64; 5], usize) {
    let (mut out, mut k, mut n, mut shift) = ([0; 5], 0, 0i64, 0);
    for b in s.bytes() {
        let d = match b { b'A'..=b'Z' => b - b'A', b'a'..=b'z' => b - b'a' + 26, b'0'..=b'9' => b - b'0' + 52, b'+' => 62, b'/' => 63, _ => break } as i64;
        if shift > 55 || k == 5 { break; }
        n |= (d & 31) << shift;
        if d & 32 != 0 { shift += 5; } else { out[k] = if n & 1 == 1 { -(n >> 1) } else { n >> 1 }; k += 1; (n, shift) = (0, 0); }
    }
    (out, k)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn parse(v: serde_json::Value, dir: &str) -> Map { Map::parse(v.to_string().as_bytes(), Path::new(dir), Path::new("/w")).unwrap() }
    #[test]
    fn reads_the_numbers() { assert_eq!((digits("AAgBC"), digits("D"), digits("gggggggggggggggggB").1, digits("AAAAAAAA").1), (([0, 0, 16, 1, 0], 4), ([-1, 0, 0, 0, 0], 1), 0, 5)); }
    #[test]
    fn goes_both_ways() {
        // Line 0 came from line 2, and line 1 from line 3 and, from column 4 on, line 5.
        let m = parse(json!({"sources": ["../src/m.ts"], "mappings": "AAEA;AACA,IAEE"}), "/w/dist");
        let f = Path::new("/w/src/m.ts");
        assert_eq!((m.back(0, 9), m.back(1, 0), m.back(1, 7), m.back(2, 0)), (Some((f, 2, 0)), Some((f, 3, 0)), Some((f, 5, 2)), None));
        assert_eq!((m.there(f, 0, false), m.there(f, 3, false), m.there(f, 4, false), m.there(f, 6, false)), (Some((0, 0)), Some((1, 0)), Some((1, 4)), None));
        assert!(m.has(f) && !m.has(Path::new("/w/src/n.ts")));
    }
    #[test]
    fn finds_the_place_that_matters() {
        // What TypeScript makes of `export function add(a, b) {` for CommonJS: `exports.add = add;`, then the function.
        let m = parse(json!({"sources": ["m.ts"], "mappings": "AAAA,kBAEC;AAFD,SAAgB,GAAG,CAAC,CAAS,EAAE,CAAS;IACtC,OAAO,CAAC,GAAG,CAAC,CAAC;AACf,CAAC"}), "/w");
        let f = Path::new("/w/m.ts");
        assert_eq!((m.there(f, 0, true), m.there(f, 0, false), m.there(f, 1, true)), (Some((1, 0)), Some((0, 0)), Some((2, 4))));
        // `const a = await b();` for ES5: the call, and in the next round what came of it, which is what the line begins with.
        let m = parse(json!({"sources": ["m.ts"], "mappings": "oBAAU,GAAE;QAAZ"}), "/w");
        assert_eq!((m.back(1, 8), m.there(f, 0, false)), (Some((f, 0, 0)), Some((0, 20))));
    }
    #[test]
    fn finds_what_is_in_no_file() {
        // Line 1 is nobody's. Line 2 is line 5 of m.ts, then of a file that can't be found, then line 5 and line 6.
        let m = parse(json!({"sources": ["m.ts", "webpack://a/webpack/bootstrap"], "mappings": "AAAA;;AAKA,ICKA,IDLA,IACA"}), "/w");
        let f = Path::new("/w/m.ts");
        assert_eq!((m.back(2, 1), m.back(2, 5), m.back(2, 9), m.back(2, 13)), (Some((f, 5, 0)), None, Some((f, 5, 0)), Some((f, 6, 0))));
        assert_eq!(m.apart(None), [[(1, 0), (2, 0)], [(2, 4), (2, 8)], [(3, 0), (END, 0)]]);
        assert_eq!(m.apart(Some((f, 5))), [[(1, 0), (2, 12)], [(3, 0), (END, 0)]]);
    }
    #[test]
    fn joins_sections_and_reads_urls() {
        let part = json!({"sources": ["a.ts"], "mappings": "AAAA"});
        let m = parse(json!({"version": 3, "sections": [{"offset": {"line": 0, "column": 0}, "map": part}, {"offset": {"line": 4, "column": 2}, "map": {"sources": ["b.ts"], "mappings": "AACA"}}]}), "/w");
        assert_eq!(m.back(4, 3), Some((Path::new("/w/b.ts"), 1, 0)));
        let m = Map::load("data:application/json,%7B%22sources%22%3A%5B%22file%3A%2F%2F%2Fw%2Fa%2520b.ts%22%5D%2C%22mappings%22%3A%22AAAA%22%7D", Path::new("/w/x.js"), Path::new("/w")).unwrap();
        assert_eq!(m.files, [Some(PathBuf::from("/w/a b.ts"))]);
        assert!(Map::load("nowhere.js.map", Path::new("/w/x.js"), Path::new("/w")).is_none());
    }
    #[test]
    fn tells_what_a_map_is_about() {
        let u = "data:application/json,".to_string() + r#"{"sourcesContent":["\"sources\":[\"no.ts\"]"],"sources":["webpack://a/./src/a%20b.ts?1f",null,"c.ts"],"mappings":""}"#;
        assert_eq!(names(&u, Path::new("/w/x.js")), [tag("/w/src/a b.ts"), tag("c.ts")]);
        let u = r#"data:application/json,{"sections":[{"offset":{"line":0,"column":0},"map":{"sources":["d.ts"]}}]}"#;
        assert_eq!((names(u, Path::new("/w/x.js")), names("nowhere.map", Path::new("/w/x.js"))), (vec![tag("d.ts")], vec![]));
    }
    #[test]
    fn finds_what_a_bundler_named() {
        let d = tidy(&std::env::temp_dir()).join(format!("kalpa map {}", std::process::id()));
        for f in ["src/x.ts", "packages/api/src/x.ts", "packages/api/src/y.ts"] { let p = d.join(f); std::fs::create_dir_all(p.parent().unwrap()).unwrap(); std::fs::write(p, "").unwrap(); }
        let at = |s: &str, dir: &str| find(s, "", &d.join(dir), &d).map(|p| p.strip_prefix(&d).unwrap().display().to_string());
        assert_eq!((at("webpack://api/./src/x.ts", "packages/api/dist"), at("webpack://app/./src/x.ts?ab", "dist"), at("webpack:///./packages/api/src/y.ts", "dist"), at("webpack://app/webpack/bootstrap", "dist")), (Some("packages/api/src/x.ts".into()), Some("src/x.ts".into()), Some("packages/api/src/y.ts".into()), None));
        std::fs::remove_dir_all(d).unwrap();
    }
}
