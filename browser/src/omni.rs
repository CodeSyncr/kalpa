//! The address field: search engines, and what it suggests as you type
//! (pages from history and bookmarks, then a search).

use crate::profile::{frecency_at, host, Profile};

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

/// Whether `hay` contains `needle` (in lower case), whatever the case of
/// `hay`; without allocating when both are ASCII, as addresses and most
/// titles are (this runs over the whole history on every key).
fn contains_ci(hay: &str, needle: &str) -> bool {
    if hay.is_ascii() && needle.is_ascii() {
        let (h, n) = (hay.as_bytes(), needle.as_bytes());
        return n.is_empty() || (h.len() >= n.len() && h.windows(n.len()).any(|w| w.eq_ignore_ascii_case(n)));
    }
    hay.to_lowercase().contains(needle)
}

/// Whether `hay` starts with `prefix` (in lower case), whatever its case.
fn starts_ci(hay: &str, prefix: &str) -> bool {
    if hay.is_ascii() && prefix.is_ascii() {
        return hay.len() >= prefix.len() && hay.as_bytes()[..prefix.len()].eq_ignore_ascii_case(prefix.as_bytes());
    }
    hay.to_lowercase().starts_with(prefix)
}

/// Up to `n` suggestions for `typed`: the best page whose address starts
/// with it first (so Enter goes there), then a search, then other matches.
pub fn suggest(p: &Profile, typed: &str, n: usize) -> Vec<Suggestion> {
    let t = typed.trim().to_lowercase();
    if t.is_empty() {
        return Vec::new();
    }
    let words: Vec<&str> = t.split_whitespace().collect();
    let matches = |title: &str, url: &str| words.iter().all(|w| contains_ci(title, w) || contains_ci(bare(url), w));
    // Scored first, by reference; only the few shown are made into
    // suggestions (a short word matches most of a long history).
    enum From {
        Bookmark(usize),
        History(usize),
    }
    let mut scored: Vec<(f64, From)> = Vec::new();
    let mut marked = std::collections::HashSet::new();
    for (i, b) in p.bookmarks.iter().enumerate() {
        if matches(&b.title, &b.url) && marked.insert(b.url.as_str()) {
            let prefix = starts_ci(bare(&b.url), &t);
            scored.push((if prefix { 1000.0 } else { 50.0 }, From::Bookmark(i)));
        }
    }
    let now = crate::profile::now();
    for (i, v) in p.history.visits.iter().enumerate() {
        if marked.contains(v.url.as_str()) || !matches(&v.title, &v.url) {
            continue;
        }
        let b = bare(&v.url);
        let prefix = starts_ci(b, &t) || host(&v.url).starts_with(&t);
        // Prefer the site's front page among pages of a host that matched.
        let short = 1.0 / (1.0 + b.len() as f64 / 40.0);
        let score = frecency_at(v, now) * if prefix { 20.0 } else { 1.0 } * (0.5 + short);
        scored.push((score, From::History(i)));
    }
    // Stable: equal scores keep bookmarks first, then history in order.
    scored.sort_by(|a, b| b.0.total_cmp(&a.0));
    let url_of = |f: &From| match *f {
        From::Bookmark(i) => p.bookmarks[i].url.as_str(),
        From::History(i) => p.history.visits[i].url.as_str(),
    };
    let make = |f: &From| match *f {
        From::Bookmark(i) => {
            let b = &p.bookmarks[i];
            Suggestion { kind: Kind::Bookmark, title: b.title.clone(), detail: bare(&b.url).into(), url: b.url.clone() }
        }
        From::History(i) => {
            let v = &p.history.visits[i];
            let title = if v.title.is_empty() { bare(&v.url).to_string() } else { v.title.clone() };
            Suggestion { kind: Kind::History, title, detail: bare(&v.url).into(), url: v.url.clone() }
        }
    };
    let mut out: Vec<Suggestion> = Vec::new();
    let looks = crate::looks_like_address(typed);
    // A page that the typed text starts goes first, ready for Enter.
    let first = scored.iter().position(|(_, f)| starts_ci(bare(url_of(f)), &t));
    if let Some(pos) = first {
        out.push(make(&scored[pos].1));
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
    let room = n.saturating_sub(out.len());
    out.extend(scored.iter().enumerate().filter(|(i, _)| Some(*i) != first).take(room).map(|(_, (_, f))| make(f)));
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
    fn case_and_letters_beyond_ascii() {
        let mut p = profile();
        p.history.visit("https://münchen.example/Straße", "Über München");
        p.history.visit("https://Example.ORG/Docs", "DOCS Home");
        assert!(suggest(&p, "über", 6).iter().any(|x| x.url.contains("münchen")));
        assert!(suggest(&p, "STRASSE straße", 6).iter().all(|x| !x.url.contains("münchen")), "both words must match");
        let s = suggest(&p, "example.org/d", 6);
        assert_eq!(s[0].url, "https://Example.ORG/Docs");
        assert!(suggest(&p, "docs home", 6).iter().any(|x| x.url == "https://Example.ORG/Docs"));
    }

    #[test]
    fn engines_and_addresses() {
        assert_eq!(resolve_with("rust lang", "google").as_deref(), Some("https://www.google.com/search?q=rust+lang"));
        assert_eq!(resolve_with("kalpa.dev", "google").as_deref(), Some("https://kalpa.dev"));
        let s = suggest(&profile(), "news.ycombinator.com", 4);
        assert_eq!(s[0].kind, Kind::Address);
    }
}
