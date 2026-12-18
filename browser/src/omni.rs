//! The address field: search engines, and what it suggests as you type
//! (pages from history and bookmarks, then a search).

use crate::profile::{frecency, host, Profile};

pub struct Engine {
    pub id: &'static str,
    pub name: &'static str,
    /// The search address, `{}` standing for the encoded query.
    pub url: &'static str,
}

pub const ENGINES: [Engine; 6] = [
    Engine { id: "duckduckgo", name: "DuckDuckGo", url: "https://duckduckgo.com/?q={}" },
    Engine { id: "google", name: "Google", url: "https://www.google.com/search?q={}" },
    Engine { id: "bing", name: "Bing", url: "https://www.bing.com/search?q={}" },
    Engine { id: "brave", name: "Brave Search", url: "https://search.brave.com/search?q={}" },
    Engine { id: "ecosia", name: "Ecosia", url: "https://www.ecosia.org/search?q={}" },
    Engine { id: "startpage", name: "Startpage", url: "https://www.startpage.com/do/search?q={}" },
];

pub fn engine(id: &str) -> &'static Engine {
    ENGINES.iter().find(|e| e.id == id).unwrap_or(&ENGINES[0])
}

pub fn search_url(engine_id: &str, q: &str) -> String {
    engine(engine_id).url.replace("{}", &crate::url_encode(q))
}

/// What typed text means: an address if it looks like one, else a search
/// with the chosen engine.
pub fn resolve_with(text: &str, engine_id: &str) -> Option<String> {
    let r = crate::resolve(text)?;
    if r.starts_with("https://duckduckgo.com/?q=") && !crate::looks_like_address(text) {
        return Some(search_url(engine_id, text.trim()));
    }
    Some(r)
}

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    Search,
    History,
    Bookmark,
    Address,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Suggestion {
    pub kind: Kind,
    pub title: String,
    pub detail: String,
    /// Where it goes.
    pub url: String,
}

/// An address without its scheme and "www.", for matching and showing.
pub fn bare(url: &str) -> &str {
    let u = url.split_once("://").map(|(_, r)| r).unwrap_or(url);
    let u = u.strip_prefix("www.").unwrap_or(u);
    u.strip_suffix('/').unwrap_or(u)
}

/// Up to `n` suggestions for `typed`: the best page whose address starts
/// with it first (so Enter goes there), then a search, then other matches.
pub fn suggest(p: &Profile, typed: &str, n: usize) -> Vec<Suggestion> {
    let t = typed.trim().to_lowercase();
    if t.is_empty() {
        return Vec::new();
    }
    let words: Vec<&str> = t.split_whitespace().collect();
    let mut scored: Vec<(f64, Suggestion)> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for b in &p.bookmarks {
        let hay = format!("{} {}", b.title.to_lowercase(), bare(&b.url).to_lowercase());
        if words.iter().all(|w| hay.contains(w)) && seen.insert(b.url.clone()) {
            let prefix = bare(&b.url).to_lowercase().starts_with(&t);
            scored.push((if prefix { 1000.0 } else { 50.0 }, Suggestion { kind: Kind::Bookmark, title: b.title.clone(), detail: bare(&b.url).into(), url: b.url.clone() }));
        }
    }
    for v in &p.history.visits {
        if seen.contains(&v.url) {
            continue;
        }
        let b = bare(&v.url).to_lowercase();
        let hay = format!("{} {}", v.title.to_lowercase(), b);
        if !words.iter().all(|w| hay.contains(w)) {
            continue;
        }
        let prefix = b.starts_with(&t) || host(&v.url).starts_with(&t);
        // Prefer the site's front page among pages of a host that matched.
        let short = 1.0 / (1.0 + b.len() as f64 / 40.0);
        let score = frecency(v) * if prefix { 20.0 } else { 1.0 } * (0.5 + short);
        seen.insert(v.url.clone());
        let title = if v.title.is_empty() { bare(&v.url).to_string() } else { v.title.clone() };
        scored.push((score, Suggestion { kind: Kind::History, title, detail: bare(&v.url).into(), url: v.url.clone() }));
    }
    scored.sort_by(|a, b| b.0.total_cmp(&a.0));
    let mut out: Vec<Suggestion> = Vec::new();
    let looks = crate::looks_like_address(typed);
    // A page that the typed text starts goes first, ready for Enter.
    if let Some(pos) = scored.iter().position(|(_, s)| bare(&s.url).to_lowercase().starts_with(&t)) {
        out.push(scored.remove(pos).1);
    } else if looks {
        if let Some(u) = crate::resolve(typed) {
            out.push(Suggestion { kind: Kind::Address, title: bare(&u).into(), detail: String::new(), url: u });
        }
    }
    let engine = engine(&p.settings.search);
    out.push(Suggestion {
        kind: Kind::Search,
        title: typed.trim().to_string(),
        detail: format!("Search {}", engine.name),
        url: search_url(engine.id, typed.trim()),
    });
    out.extend(scored.into_iter().map(|(_, s)| s));
    out.truncate(n);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profile::Profile;

    fn profile() -> Profile {
        let mut p = Profile::open(std::env::temp_dir().join("kalpa-omni-test-none"));
        p.history.visit("https://www.wikipedia.org/", "Wikipedia");
        p.history.visit("https://www.wikipedia.org/", "Wikipedia");
        p.history.visit("https://en.wikipedia.org/wiki/Kalpa", "Kalpa - Wikipedia");
        p.history.visit("https://example.com/", "Example");
        p
    }

    #[test]
    fn prefix_match_comes_first() {
        let s = suggest(&profile(), "wiki", 6);
        assert_eq!(s[0].url, "https://www.wikipedia.org/");
        assert_eq!(s[1].kind, Kind::Search);
        assert!(s.iter().any(|x| x.url.contains("Kalpa")));
    }

    #[test]
    fn words_match_titles() {
        let s = suggest(&profile(), "kalpa wiki", 6);
        assert_eq!(s[0].kind, Kind::Search);
        assert!(s[1].url.contains("Kalpa"));
    }

    #[test]
    fn engines_and_addresses() {
        assert_eq!(resolve_with("rust lang", "google").as_deref(), Some("https://www.google.com/search?q=rust+lang"));
        assert_eq!(resolve_with("kalpa.dev", "google").as_deref(), Some("https://kalpa.dev"));
        let s = suggest(&profile(), "news.ycombinator.com", 4);
        assert_eq!(s[0].kind, Kind::Address);
    }
}
