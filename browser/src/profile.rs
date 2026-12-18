//! What Kalpa Browser keeps between runs: history, bookmarks, settings, the
//! open tabs, and recent downloads. Small JSON files in the profile folder
//! ($XDG_DATA_HOME/kalpa-browser on Kalpa; ~/Library/Application
//! Support/Kalpa Browser on macOS), each written whole and atomically.

use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

pub fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

/// Where the profile lives; KALPA_BROWSER_PROFILE puts it elsewhere (tests,
/// a second profile).
pub fn dir() -> PathBuf {
    if let Some(d) = std::env::var_os("KALPA_BROWSER_PROFILE") {
        return PathBuf::from(d);
    }
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| "/".into());
    if cfg!(target_os = "macos") {
        return home.join("Library/Application Support/Kalpa Browser");
    }
    std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).unwrap_or_else(|| home.join(".local/share")).join("kalpa-browser")
}

pub fn downloads_dir() -> PathBuf {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| "/".into());
    home.join("Downloads")
}

fn load<T: DeserializeOwned + Default>(p: &Path) -> T {
    std::fs::read(p).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

fn save<T: Serialize>(p: &Path, v: &T) {
    let Ok(bytes) = serde_json::to_vec_pretty(v) else { return };
    if let Some(d) = p.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let tmp = p.with_extension("tmp");
    if std::fs::write(&tmp, bytes).is_ok() {
        let _ = std::fs::rename(&tmp, p);
    }
}

// ------------------------------------------------------------------ history

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Visit {
    pub url: String,
    pub title: String,
    /// Last visit, seconds since 1970.
    pub last: i64,
    pub count: u32,
}

#[derive(Default)]
pub struct History {
    pub visits: Vec<Visit>,
    index: HashMap<String, usize>,
}

const HISTORY_MAX: usize = 20_000;

impl History {
    fn from(visits: Vec<Visit>) -> Self {
        let mut h = History { visits, index: HashMap::new() };
        h.reindex();
        h
    }

    fn reindex(&mut self) {
        self.index = self.visits.iter().enumerate().map(|(i, v)| (v.url.clone(), i)).collect();
    }

    /// Worth remembering: real pages, not the browser's own or data.
    pub fn keeps(url: &str) -> bool {
        url.starts_with("http://") || url.starts_with("https://") || url.starts_with("file://")
    }

    pub fn visit(&mut self, url: &str, title: &str) {
        if !Self::keeps(url) {
            return;
        }
        match self.index.get(url) {
            Some(&i) => {
                let v = &mut self.visits[i];
                v.count += 1;
                v.last = now();
                if !title.is_empty() {
                    v.title = title.to_string();
                }
            }
            None => {
                self.index.insert(url.to_string(), self.visits.len());
                self.visits.push(Visit { url: url.into(), title: title.into(), last: now(), count: 1 });
                if self.visits.len() > HISTORY_MAX {
                    // Drop the oldest tenth.
                    self.visits.sort_by_key(|v| std::cmp::Reverse(v.last));
                    self.visits.truncate(HISTORY_MAX * 9 / 10);
                    self.reindex();
                }
            }
        }
    }

    pub fn set_title(&mut self, url: &str, title: &str) {
        if let Some(&i) = self.index.get(url) {
            if !title.is_empty() {
                self.visits[i].title = title.to_string();
            }
        }
    }

    pub fn remove(&mut self, url: &str) {
        self.visits.retain(|v| v.url != url);
        self.reindex();
    }

    pub fn clear(&mut self) {
        self.visits.clear();
        self.index.clear();
    }

    /// Newest first.
    pub fn recent(&self, n: usize) -> Vec<&Visit> {
        let mut v: Vec<&Visit> = self.visits.iter().collect();
        v.sort_by_key(|v| std::cmp::Reverse(v.last));
        v.truncate(n);
        v
    }

    /// The sites visited most, one page per host.
    pub fn top_sites(&self, n: usize) -> Vec<&Visit> {
        let mut by_host: HashMap<String, &Visit> = HashMap::new();
        for v in &self.visits {
            let h = host(&v.url).to_string();
            let e = by_host.entry(h).or_insert(v);
            if frecency(v) > frecency(e) {
                *e = v;
            }
        }
        let mut v: Vec<&Visit> = by_host.into_values().collect();
        v.sort_by(|a, b| frecency(b).total_cmp(&frecency(a)));
        v.truncate(n);
        v
    }
}

/// How much a visit counts: often and lately.
pub fn frecency(v: &Visit) -> f64 {
    let days = ((now() - v.last).max(0) as f64) / 86_400.0;
    v.count as f64 / (1.0 + days / 7.0)
}

pub fn host(url: &str) -> &str {
    let rest = url.split_once("://").map(|(_, r)| r).unwrap_or(url);
    let h = rest.split(['/', '?', '#']).next().unwrap_or("");
    let h = h.rsplit_once('@').map(|(_, h)| h).unwrap_or(h);
    h.strip_prefix("www.").unwrap_or(h)
}

// ---------------------------------------------------------------- bookmarks

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Bookmark {
    pub url: String,
    pub title: String,
    pub added: i64,
}

// ----------------------------------------------------------------- settings

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Settings {
    /// One of search::ENGINES' ids.
    pub search: String,
    /// "restore" (the tabs from last time) or "new" (a new tab).
    pub startup: String,
    pub block_trackers: bool,
    pub bookmarks_bar: bool,
    /// Percent.
    pub zoom: u32,
    pub ask_where_to_save: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            search: "duckduckgo".into(),
            startup: "restore".into(),
            block_trackers: true,
            bookmarks_bar: true,
            zoom: 100,
            ask_where_to_save: false,
        }
    }
}

// ------------------------------------------------------------------ session

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct SavedTab {
    pub url: String,
    pub title: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct SavedWindow {
    pub tabs: Vec<SavedTab>,
    pub active: usize,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Session {
    pub windows: Vec<SavedWindow>,
}

// ---------------------------------------------------------------- downloads

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Download {
    pub id: u64,
    pub url: String,
    pub path: String,
    /// Bytes; 0 when not known.
    pub size: u64,
    pub received: u64,
    /// "running", "done", "failed" or "cancelled".
    pub state: String,
    pub started: i64,
}

// ------------------------------------------------------------------ profile

pub struct Profile {
    pub dir: PathBuf,
    pub history: History,
    pub bookmarks: Vec<Bookmark>,
    pub settings: Settings,
    pub downloads: Vec<Download>,
}

impl Profile {
    pub fn open(dir: PathBuf) -> Profile {
        Profile {
            history: History::from(load(&dir.join("history.json"))),
            bookmarks: load(&dir.join("bookmarks.json")),
            settings: load(&dir.join("settings.json")),
            downloads: load(&dir.join("downloads.json")),
            dir,
        }
    }

    pub fn save_history(&self) {
        save(&self.dir.join("history.json"), &self.history.visits);
    }
    pub fn save_bookmarks(&self) {
        save(&self.dir.join("bookmarks.json"), &self.bookmarks);
    }
    pub fn save_settings(&self) {
        save(&self.dir.join("settings.json"), &self.settings);
    }
    pub fn save_downloads(&self) {
        let keep: Vec<&Download> = self.downloads.iter().rev().take(200).rev().collect();
        save(&self.dir.join("downloads.json"), &keep);
    }
    pub fn load_session(&self) -> Session {
        load(&self.dir.join("session.json"))
    }
    pub fn save_session(&self, s: &Session) {
        save(&self.dir.join("session.json"), s);
    }

    pub fn is_bookmarked(&self, url: &str) -> bool {
        self.bookmarks.iter().any(|b| b.url == url)
    }

    /// Adds or removes a bookmark for `url`; true if it is now bookmarked.
    pub fn toggle_bookmark(&mut self, url: &str, title: &str) -> bool {
        let on = if self.is_bookmarked(url) {
            self.bookmarks.retain(|b| b.url != url);
            false
        } else {
            self.bookmarks.push(Bookmark { url: url.into(), title: if title.is_empty() { host(url).into() } else { title.into() }, added: now() });
            true
        };
        self.save_bookmarks();
        on
    }
}

/// A file name for a download that is not taken yet in `dir`:
/// "report.pdf", then "report (1).pdf".
pub fn unique_path(dir: &Path, name: &str) -> PathBuf {
    let clean: String = name.chars().map(|c| if c == '/' || c == '\0' { '_' } else { c }).collect();
    let clean = if clean.trim().is_empty() || clean.starts_with('.') { format!("download{clean}") } else { clean };
    let p = dir.join(&clean);
    if !p.exists() {
        return p;
    }
    let (stem, ext) = match clean.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() => (s.to_string(), format!(".{e}")),
        _ => (clean.clone(), String::new()),
    };
    (1..).map(|i| dir.join(format!("{stem} ({i}){ext}"))).find(|p| !p.exists()).unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_counts_and_titles() {
        let mut h = History::default();
        h.visit("https://a.test/", "A");
        h.visit("https://a.test/", "");
        h.visit("kalpa://newtab", "New tab");
        assert_eq!(h.visits.len(), 1);
        assert_eq!(h.visits[0].count, 2);
        assert_eq!(h.visits[0].title, "A");
        h.remove("https://a.test/");
        assert!(h.visits.is_empty());
    }

    #[test]
    fn hosts() {
        assert_eq!(host("https://www.example.com/a?b"), "example.com");
        assert_eq!(host("http://user@x.test:8080/"), "x.test:8080");
    }

    #[test]
    fn unique_names() {
        let d = std::env::temp_dir().join(format!("kalpa-browser-test-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("a.pdf"), b"x").unwrap();
        assert_eq!(unique_path(&d, "a.pdf"), d.join("a (1).pdf"));
        assert_eq!(unique_path(&d, "b"), d.join("b"));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn settings_fill_in_missing_fields() {
        let s: Settings = serde_json::from_str(r#"{"search":"google"}"#).unwrap();
        assert_eq!(s.search, "google");
        assert!(s.block_trackers);
    }
}
