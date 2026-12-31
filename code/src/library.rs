//! Kalpa's own extensions, and new versions of the app, from Kalpa's server. Both lists are signed, and name each
//! file by its hash, so nothing depends on the server or the way there. `kalpa publish-code` writes them.
use crate::{config, extensions::{self, Details, Found}};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{sync::{Arc, Mutex}, time::{Duration, Instant}};

pub const SITE: &str = "https://kalpa.nimbusgo.space/code";
const KEY: &str = include_str!("../../keys/kalpa-code.pub");
/// The library's part of the names. What the marketplace has under it isn't shown.
const NAME: &str = "kalpa.";

#[derive(Deserialize, Clone, Debug)]
pub struct File { pub file: String, pub sha256: String, pub size: u64 }
#[derive(Deserialize, Clone, Debug)]
pub struct Entry { pub id: String, pub name: String, pub about: String, pub version: String, #[serde(default)] pub license: String, #[serde(default)] pub categories: Vec<String>, #[serde(default)] pub depends: Vec<String>, #[serde(default)] pub readme: String, #[serde(flatten)] pub file: File }

pub fn ours(id: &str) -> bool { id.get(..NAME.len()).is_some_and(|n| n.eq_ignore_ascii_case(NAME)) }
fn site() -> String {
    #[cfg(any(test, feature = "shot"))]
    if let Ok(s) = std::env::var("KALPA_CODE_SITE") { return s; }
    SITE.into()
}

/// Whether the key we were built with signed this.
fn signed_by(key: &str, text: &[u8], sig: &[u8]) -> bool {
    use base64::{Engine, prelude::BASE64_STANDARD as B};
    let mut l = key.lines();
    let id = l.next().and_then(|h| h.strip_prefix("kalpa-ed25519-public ")).unwrap_or("").trim();
    let Some(key) = l.next().and_then(|k| B.decode(k.trim()).ok()) else { return false };
    let s: Value = serde_json::from_slice(sig).unwrap_or_default();
    !id.is_empty() && s["key_id"] == id && s["sig"].as_str().and_then(|s| B.decode(s).ok()).is_some_and(|s| ring::signature::UnparsedPublicKey::new(&ring::signature::ED25519, key).verify(text, &s).is_ok())
}
/// One of the two lists.
pub fn list(name: &str) -> anyhow::Result<Value> {
    let get = |end: &str| extensions::fetch(&format!("{}/v1/{name}.json{end}", site()), 8 << 20);
    let (text, sig) = (get("")?, get(".sig")?);
    anyhow::ensure!(signed_by(KEY, &text, &sig), "the list isn't signed by Kalpa");
    let v: Value = serde_json::from_slice(&text)?;
    anyhow::ensure!(v["format"] == 1, "a newer Kalpa Code is needed for this list");
    Ok(v)
}
/// A file that one of the lists names.
pub fn file(f: &File, so_far: impl Fn(usize)) -> anyhow::Result<Vec<u8>> {
    let plain = |s: &str| !s.is_empty() && !s.starts_with('.') && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b));
    anyhow::ensure!(plain(&f.file) && plain(&f.sha256) && f.size < 500 << 20, "the list has a bad name in it");
    let b = extensions::fetch_with(&format!("{}/v1/files/{}/{}", site(), f.sha256, f.file), f.size, so_far)?;
    let sum: String = Sha256::digest(&b).iter().map(|b| format!("{b:02x}")).collect();
    anyhow::ensure!(sum == f.sha256, "the download isn't the file that was expected");
    Ok(b)
}

type Shelf = Arc<Vec<Entry>>;
static LAST: Mutex<Option<(Instant, Shelf)>> = Mutex::new(None);
/// What the library has. Asks again after a while.
pub fn all() -> anyhow::Result<Shelf> {
    if let Some((t, v)) = &*LAST.lock().unwrap() && t.elapsed() < Duration::from_secs(600) { return Ok(v.clone()); }
    let v: Vec<Entry> = serde_json::from_value(list("library")?["extensions"].take())?;
    let v = Arc::new(v.into_iter().filter(|e| ours(&e.id)).collect());
    *LAST.lock().unwrap() = Some((Instant::now(), v));
    Ok(LAST.lock().unwrap().as_ref().unwrap().1.clone())
}
/// One that was in the list the last time.
pub fn known(id: &str) -> Option<Entry> { LAST.lock().unwrap().as_ref()?.1.iter().find(|e| e.id.eq_ignore_ascii_case(id)).cloned() }
fn entry(id: &str) -> anyhow::Result<Entry> { all()?.iter().find(|e| e.id.eq_ignore_ascii_case(id)).cloned().ok_or_else(|| anyhow::anyhow!("Kalpa's library has no {id}")) }

impl Entry {
    pub fn found(&self) -> Found { Found { id: self.id.clone(), name: self.name.clone(), publisher: "Kalpa".into(), about: self.about.clone(), downloads: 0, version: self.version.clone(), manifest_url: String::new(), download: String::new(), icon: None } }
    /// How well it fits what was typed. Every word has to be somewhere.
    fn fits(&self, words: &[String]) -> Option<u8> {
        let (id, name, rest) = (self.id.to_lowercase(), self.name.to_lowercase(), format!("{} {}", self.about, self.categories.join(" ")).to_lowercase());
        words.iter().map(|w| if name.starts_with(w) { Some(0) } else if name.contains(w) || id.contains(w) { Some(1) } else if rest.contains(w) { Some(2) } else { None }).collect::<Option<Vec<u8>>>().map(|v| v.into_iter().max().unwrap_or(0))
    }
}
fn pick(v: &[Entry], q: &str) -> Vec<Found> {
    let words: Vec<String> = q.to_lowercase().split_whitespace().map(Into::into).collect();
    let mut v: Vec<_> = v.iter().filter_map(|e| Some((e.fits(&words)?, e))).collect();
    v.sort_by_key(|x| x.0);
    v.into_iter().map(|x| x.1.found()).collect()
}
pub fn search(q: &str) -> Vec<Found> { all().map(|v| pick(&v, q)).unwrap_or_default() }
pub fn find(id: &str) -> anyhow::Result<Found> { Ok(entry(id)?.found()) }
pub fn details(id: &str) -> anyhow::Result<Details> {
    let e = entry(id)?;
    Ok(Details { categories: e.categories, license: e.license, readme: crate::readme::pieces(&e.readme, ""), ..Default::default() })
}

/// Installs one, after what it needs.
pub fn install(id: &str) -> anyhow::Result<String> { put(&entry(id)?, 0) }
fn put(e: &Entry, depth: u8) -> anyhow::Result<String> {
    anyhow::ensure!(depth < 5, "{} needs itself", e.name);
    for d in &e.depends { let d = entry(d)?; if here(&d.id) != Some(d.version.clone()) { put(&d, depth + 1)?; } }
    let id = extensions::unpack(&file(&e.file, |_| {})?)?;
    anyhow::ensure!(id.eq_ignore_ascii_case(&e.id), "the package is {id}");
    crate::kit::trust(&id, Some(&e.version));
    Ok(id)
}
/// The version that was installed from here, if one was.
fn here(id: &str) -> Option<String> { config::load_state()["library"][id.to_lowercase()].as_str().map(Into::into) }
/// Whether the library has a newer one than is installed.
pub fn stale(id: &str) -> bool { known(id).is_some_and(|e| here(id).is_some_and(|v| newer(&e.version, &v))) }
/// Brings what was installed from here up to date. Gives the names of those that changed.
pub fn refresh() -> anyhow::Result<Vec<String>> {
    Ok(all()?.iter().filter(|e| stale(&e.id)).filter_map(|e| put(e, 0).map_err(|x| crate::output::say("Extensions", &format!("{} wasn't updated: {x}", e.name))).ok().map(|_| e.name.clone())).collect())
}

/// Whether version `a` comes after `b`.
pub fn newer(a: &str, b: &str) -> bool {
    let n = |v: &str| v.split(['-', '+']).next().unwrap_or("").split('.').map(|p| p.parse::<u64>().ok()).collect::<Option<Vec<_>>>();
    match (n(a), n(b)) { (Some(a), Some(b)) => a > b, _ => false }
}
/// Whether a day has passed since the last look, and that this is one.
pub fn due() -> bool {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let mut s = config::load_state();
    if s["looked"].as_u64().is_some_and(|t| t <= now && now - t < 86400) { return false; }
    s["looked"] = json!(now);
    config::save_state(&s);
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;
    fn entries() -> Vec<Entry> {
        serde_json::from_value(json!([
            {"id":"kalpa.dart","name":"Dart","about":"From the Dart SDK","version":"1.0.0","categories":["Debuggers"],"file":"a.zip","sha256":"00","size":1},
            {"id":"kalpa.flutter","name":"Flutter","about":"Runs Dart apps","version":"1.0.0","file":"b.zip","sha256":"00","size":1,"depends":["kalpa.dart"]}])).unwrap()
    }
    #[test]
    fn only_what_kalpa_signed() {
        use base64::{Engine, prelude::BASE64_STANDARD as B};
        use ring::signature::{Ed25519KeyPair, KeyPair};
        let k = Ed25519KeyPair::from_seed_unchecked(&[7; 32]).unwrap();
        let key = format!("kalpa-ed25519-public abc\n{}\n", B.encode(k.public_key()));
        let sig = |id: &str, t: &[u8]| json!({"key_id": id, "sig": B.encode(k.sign(t))}).to_string();
        assert!(signed_by(&key, b"one", sig("abc", b"one").as_bytes()));
        assert!(!signed_by(&key, b"two", sig("abc", b"one").as_bytes()) && !signed_by(&key, b"one", sig("abd", b"one").as_bytes()) && !signed_by(&key, b"one", b"") && !signed_by("", b"one", sig("", b"one").as_bytes()));
        assert!(!signed_by(KEY, b"one", sig("abc", b"one").as_bytes()));
        assert_eq!(KEY.lines().count(), 2);
    }
    #[test]
    fn finds_and_compares() {
        let ids = |q: &str| pick(&entries(), q).into_iter().map(|f| f.id).collect::<Vec<_>>();
        assert_eq!((ids("dart"), ids("FLUT"), ids("dart debuggers"), ids("go").len()), (vec!["kalpa.dart".into(), "kalpa.flutter".into()], vec!["kalpa.flutter".into()], vec!["kalpa.dart".to_string()], 0));
        assert!(newer("0.10.0", "0.9.9") && newer("1.0.1", "1.0") && !newer("1.0.0", "1.0.0") && !newer("x", "1.0.0") && !newer("0.1.0", "0.2.0"));
        assert!(ours("Kalpa.dart") && !ours("kalpana.dart") && !ours("é") && !ours("kalp"));
    }
    #[test]
    fn a_bad_name_asks_for_nothing() {
        for f in ["../x", "", ".x", "a/b"] { assert!(file(&File { file: f.into(), sha256: "00".into(), size: 1 }, |_| {}).is_err()); }
    }
    /// The page on the web lists what we list ourselves.
    #[test]
    fn tested_ones_are_the_ones_that_run() {
        let v: Vec<Value> = serde_json::from_str(include_str!("../library/tested.json")).unwrap();
        let mut ids: Vec<String> = v.iter().map(|x| x["id"].as_str().unwrap().to_lowercase()).collect();
        let mut run = extensions::tried();
        ids.sort(); run.sort();
        assert_eq!(ids, run);
    }
}
