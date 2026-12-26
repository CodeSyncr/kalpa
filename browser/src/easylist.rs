//! EasyList (lists/easylist.txt), turned into WebKit's content-blocker rules
//! and into the hosts that pop-ups are refused for (ADR-0039).
//!
//! WebKit's rules can say less than EasyList's: a regex without
//! alternation, one kind of domain condition a rule, plain CSS. A rule that
//! can't be said exactly is left out rather than widened, so that what is
//! lost is an ad blocked and not a page.

use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap, HashSet};

/// What a list becomes. WebKit runs rules in order: exceptions go after
/// everything they are exceptions to.
#[derive(Default)]
pub struct Converted {
    pub block: Vec<Value>,
    pub hide: Vec<Value>,
    pub allow: Vec<Value>,
}

/// Selectors in one hiding rule. WebKit drops a rule whose selector it
/// can't read, so one bad selector costs at most this many.
const CHUNK: usize = 50;

/// Hosts EasyList blocks that video players need (ADR-0037).
const KEEP: &[&str] = &["imasdk.googleapis.com"];

/// Every kind of load except pages themselves, in WebKit's names.
const TYPES: &[&str] = &["image", "style-sheet", "script", "font", "media", "svg-document", "fetch", "websocket", "other", "ping"];

fn webkit_types(option: &str) -> Option<&'static [&'static str]> {
    Some(match option {
        "script" => &["script"],
        "image" => &["image", "svg-document"],
        "stylesheet" | "css" => &["style-sheet"],
        "xmlhttprequest" | "xhr" => &["fetch"],
        "font" => &["font"],
        "media" => &["media"],
        "websocket" => &["websocket"],
        "ping" => &["ping"],
        "other" => &["other"],
        "object" => &["other"],
        _ => return None,
    })
}

#[derive(Default, Debug)]
struct Options<'a> {
    /// Kinds of load it names; empty, any.
    types: Vec<&'static str>,
    not_types: Vec<&'static str>,
    frames: bool,
    not_frames: bool,
    popup: bool,
    /// The page as a whole ($document, $elemhide): for exceptions.
    page: bool,
    generichide: bool,
    /// Some(true), other sites' loads only; Some(false), the site's own.
    third_party: Option<bool>,
    on: Vec<&'a str>,
    not_on: Vec<&'a str>,
    match_case: bool,
}

/// None for an option WebKit has nothing for.
fn options(s: &str) -> Option<Options<'_>> {
    let mut o = Options::default();
    for part in s.split(',').filter(|p| !p.is_empty()) {
        let (off, name) = part.strip_prefix('~').map_or((false, part), |n| (true, n));
        match (name, off) {
            ("third-party" | "3p", _) => o.third_party = Some(!off),
            ("match-case", false) => o.match_case = true,
            ("popup", false) => o.popup = true,
            ("popup", true) => {}
            ("subdocument" | "frame", false) => o.frames = true,
            ("subdocument" | "frame", true) => o.not_frames = true,
            ("document" | "doc" | "elemhide" | "ehide", false) => o.page = true,
            ("generichide" | "ghide", false) => o.generichide = true,
            _ => {
                if let Some(d) = part.strip_prefix("domain=") {
                    for d in d.split('|') {
                        match d.strip_prefix('~') {
                            Some(d) => o.not_on.push(d),
                            None => o.on.push(d),
                        }
                    }
                } else {
                    let t = webkit_types(name)?;
                    if off { o.not_types.extend(t) } else { o.types.extend(t) }
                }
            }
        }
    }
    Some(o)
}

/// A name WebKit takes as a domain: one that isn't stops a list compiling.
fn is_domain(d: &str) -> bool {
    !d.is_empty() && d.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'.' || c == b'-') && d.contains('.')
}

fn with_subdomains<'a>(d: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    let mut v: Vec<String> = d.into_iter().map(|d| format!("*{d}")).collect();
    v.sort();
    v.dedup();
    v
}

/// Puts a rule's sites on its trigger; false if WebKit can't say them.
fn sites(trigger: &mut Value, on: &[&str], not_on: &[&str]) -> bool {
    match (on.is_empty(), not_on.is_empty()) {
        (true, true) => true,
        (false, true) => {
            let on: Vec<&str> = on.iter().copied().filter(|d| is_domain(d)).collect();
            trigger["if-domain"] = json!(with_subdomains(on.iter().copied()));
            !on.is_empty()
        }
        (true, false) => {
            trigger["unless-domain"] = json!(with_subdomains(not_on.iter().copied()));
            not_on.iter().all(|d| is_domain(d))
        }
        (false, false) => false,
    }
}

/// `||host^`: the host.
fn whole_host(pattern: &str) -> Option<&str> {
    pattern.strip_prefix("||")?.strip_suffix('^').filter(|h| is_domain(h))
}

/// A filter's pattern in WebKit's regex. Two when it ends in `^`, which
/// also matches the end of the address.
fn regexes(pattern: &str) -> Option<Vec<String>> {
    if !pattern.is_ascii() || (pattern.len() > 1 && pattern.starts_with('/') && pattern.ends_with('/')) {
        return None;
    }
    let (mut out, mut p) = match pattern.strip_prefix("||") {
        Some(p) => ("^[a-z]+://([^/]+\\.)?".to_string(), p),
        None => match pattern.strip_prefix('|') {
            Some(p) => ("^".to_string(), p),
            None => (String::new(), pattern),
        },
    };
    let host = pattern.starts_with("||");
    let end = p.ends_with('|');
    p = p.strip_suffix('|').unwrap_or(p);
    if !host && !pattern.starts_with('|') {
        p = p.trim_start_matches('*');
    }
    if !end {
        p = p.trim_end_matches('*');
    }
    let at_end = !end && p.ends_with('^') && whole_host(pattern).is_none();
    if at_end {
        p = &p[..p.len() - 1];
    }
    for c in p.chars() {
        match c {
            '*' => out.push_str(".*"),
            '^' => out.push_str("[^a-z0-9_.%-]"),
            '.' | '+' | '?' | '$' | '(' | ')' | '[' | ']' | '{' | '}' | '\\' | '|' => {
                out.push('\\');
                out.push(c);
            }
            c => out.push(c),
        }
    }
    if out.is_empty() {
        out.push_str(".*");
    }
    if end {
        out.push('$');
    }
    Some(if at_end { vec![format!("{out}[^a-z0-9_.%-]"), format!("{out}$")] } else { vec![out] })
}

/// WebKit's rules for a filter. They never match a page the user goes to,
/// only what pages load and the frames in them.
fn network(pattern: &str, o: &Options, action: &str, out: &mut Vec<Value>) {
    let Some(regexes) = regexes(pattern) else { return };
    let mut party = o.third_party;
    let any = o.types.is_empty() && o.not_types.is_empty() && !o.frames && !o.not_frames;
    // A whole host is one rule, not two: as another site's load it can't be
    // the page itself. A site's own files under it aren't ads on that site.
    if any && party.is_none() && action == "block" && whole_host(pattern).is_some() {
        party = Some(true);
    }
    let mut kinds: Vec<Value> = Vec::new();
    if any && party == Some(true) {
        kinds.push(json!({}));
    } else {
        let named = !o.types.is_empty() || o.frames;
        let types: Vec<&str> = if named { o.types.clone() } else { TYPES.iter().copied().filter(|t| !o.not_types.contains(t)).collect() };
        if !types.is_empty() {
            kinds.push(json!({"resource-type": types}));
        }
        if o.frames || (!named && !o.not_frames) {
            kinds.push(json!({"resource-type": ["document"], "load-context": ["child-frame"]}));
        }
    }
    for r in &regexes {
        for k in &kinds {
            let mut t = k.clone();
            t["url-filter"] = json!(r);
            if o.match_case {
                t["url-filter-is-case-sensitive"] = json!(true);
            }
            if let Some(p) = party {
                t["load-type"] = json!([if p { "third-party" } else { "first-party" }]);
            }
            if sites(&mut t, &o.on, &o.not_on) {
                out.push(json!({"trigger": t, "action": {"type": action}}));
            }
        }
    }
}

/// CSS as WebKit knows it, and nothing of the filter languages' own.
fn plain_css(s: &str) -> bool {
    const OWN: &[&str] = &[":-abp-", ":has-text(", ":contains(", ":xpath(", ":style(", ":remove(", ":upward(", ":matches-", ":min-text-", ":watch-", ":others("];
    !s.is_empty() && !s.starts_with('+') && !s.contains(['{', '}']) && !OWN.iter().any(|o| s.contains(o)) && !nested_has(s)
}

/// `:has()` inside `:has()`, which CSS doesn't allow.
fn nested_has(s: &str) -> bool {
    s.match_indices(":has(").any(|(i, m)| {
        let inside = &s[i + m.len()..];
        let mut depth = 1;
        let end = inside.find(|c| {
            depth += (c == '(') as i32 - (c == ')') as i32;
            depth == 0
        });
        inside[..end.unwrap_or(inside.len())].contains(":has(")
    })
}

fn is_comment(l: &str) -> bool {
    l.is_empty() || l.starts_with('!') || l.starts_with('[')
}

/// Splits a filter from its options; None if they aren't understood.
fn split(l: &str) -> Option<(&str, Options<'_>)> {
    match l.rfind('$').filter(|i| !l[*i..].contains('/')) {
        Some(i) => Some((&l[..i], options(&l[i + 1..])?)),
        None => Some((l, Options::default())),
    }
}

/// Where `##` or `#@#` splits a hiding rule, and whether it's an exception.
fn hiding(l: &str) -> Option<(&str, &str, bool)> {
    let i = l.find('#')?;
    let (sites, rest) = l.split_at(i);
    if let Some(s) = rest.strip_prefix("#@#") {
        return Some((sites, s, true));
    }
    rest.strip_prefix("##").map(|s| (sites, s, false))
}

/// Rules of another kind (scripts, their own CSS): `#?#`, `#$#`.
fn foreign(l: &str) -> bool {
    ["#?#", "#$#", "#%#", "#$?#", "#@?#", "#@$#", "##^", "##+js"].iter().any(|m| l.contains(m))
}

pub fn convert(list: &str) -> Converted {
    let mut out = Converted::default();
    let mut generic: Vec<&str> = Vec::new();
    let mut specific: BTreeMap<Vec<&str>, Vec<&str>> = BTreeMap::new();
    let mut not_on: HashMap<&str, Vec<&str>> = HashMap::new();
    let mut nowhere: HashSet<&str> = HashSet::new();
    // Sites where only rules naming them hide anything ($generichide).
    let mut named_only: Vec<&str> = Vec::new();
    let mut found: Vec<(Vec<&str>, Vec<&str>, &str)> = Vec::new();

    for l in list.lines().map(str::trim).filter(|l| !is_comment(l)) {
        if foreign(l) {
            continue;
        }
        if let Some((on, selector, exception)) = hiding(l) {
            let (no, yes): (Vec<&str>, Vec<&str>) = on.split(',').filter(|d| !d.is_empty()).partition(|d| d.starts_with('~'));
            if exception {
                if on.is_empty() {
                    nowhere.insert(selector);
                } else {
                    not_on.entry(selector).or_default().extend(yes);
                }
            } else if plain_css(selector) {
                found.push((yes, no.iter().map(|d| &d[1..]).collect(), selector));
            }
            continue;
        }
        let (exception, l) = l.strip_prefix("@@").map_or((false, l), |l| (true, l));
        let Some((pattern, o)) = split(l) else { continue };
        if !exception {
            // $popup alone is for popups(); $document would be the page.
            let only_popup = (o.popup || o.page) && o.types.is_empty() && !o.frames;
            if !only_popup && !o.generichide && whole_host(pattern).is_none_or(|h| !KEEP.contains(&h)) {
                network(pattern, &o, "block", &mut out.block);
            }
            continue;
        }
        if o.generichide {
            named_only.extend(whole_host(pattern));
        } else if o.page {
            // Nothing is blocked on that page.
            if let (Some(h), true) = (whole_host(pattern), o.on.is_empty() && o.not_on.is_empty()) {
                out.allow.push(json!({"trigger": {"url-filter": ".*", "if-domain": [format!("*{h}")]}, "action": {"type": "ignore-previous-rules"}}));
            }
        } else if !(o.popup && o.types.is_empty() && !o.frames) {
            network(pattern, &o, "ignore-previous-rules", &mut out.allow);
        }
    }

    for (yes, no, selector) in found {
        if nowhere.contains(selector) {
            continue;
        }
        let except = not_on.get(selector).map(Vec::as_slice).unwrap_or_default();
        if yes.is_empty() {
            if no.is_empty() && except.is_empty() {
                generic.push(selector);
            } else {
                let mut t = json!({"url-filter": ".*"});
                let not: Vec<&str> = no.iter().chain(except).chain(&named_only).copied().filter(|d| is_domain(d)).collect();
                // Every site it's not for has to be one WebKit can name.
                if no.iter().chain(except).all(|d| is_domain(d)) && sites(&mut t, &[], &not) {
                    out.hide.push(json!({"trigger": t, "action": {"type": "css-display-none", "selector": selector}}));
                }
            }
        } else if no.is_empty() {
            let mut yes: Vec<&str> = yes.into_iter().filter(|d| is_domain(d) && !except.contains(d)).collect();
            yes.sort_unstable();
            yes.dedup();
            if !yes.is_empty() {
                specific.entry(yes).or_default().push(selector);
            }
        }
    }
    let named_only: Vec<&str> = named_only.into_iter().filter(|d| is_domain(d)).collect();
    let mut hide = |on: &[&str], not: &[&str], selectors: &[&str]| {
        for c in selectors.chunks(CHUNK) {
            let mut t = json!({"url-filter": ".*"});
            if sites(&mut t, on, not) {
                out.hide.push(json!({"trigger": t, "action": {"type": "css-display-none", "selector": c.join(", ")}}));
            }
        }
    };
    hide(&[], &named_only, &generic);
    for (on, selectors) in &specific {
        hide(on, &[], selectors);
    }
    out
}

/// Where pop-ups lead that are ads.
#[derive(Default)]
pub struct Popups<'a> {
    /// Hosts listed for their pop-ups ($popup).
    popup: HashSet<&'a str>,
    /// Hosts listed whole: ad servers.
    servers: HashSet<&'a str>,
    /// Pop-ups to a host that are fine from these sites.
    fine: HashMap<&'a str, Vec<&'a str>>,
}

/// `host`, then each domain it is under.
fn up(host: &str) -> impl Iterator<Item = &str> {
    std::iter::successors(Some(host), |h| h.split_once('.').map(|(_, r)| r))
}

/// Whether `host` is `site` or under it.
pub fn under(host: &str, site: &str) -> bool {
    host.strip_suffix(site).is_some_and(|r| r.is_empty() || r.ends_with('.'))
}

impl<'a> Popups<'a> {
    pub fn read(list: &'a str) -> Self {
        let mut p = Popups::default();
        for l in list.lines().map(str::trim) {
            if is_comment(l) || l.contains('#') {
                continue;
            }
            let (exception, l) = l.strip_prefix("@@").map_or((false, l), |l| (true, l));
            let Some((Some(host), o)) = split(l).map(|(l, o)| (whole_host(l), o)) else { continue };
            if exception {
                if o.popup {
                    p.fine.entry(host).or_default().extend(o.on);
                }
            } else if !o.on.is_empty() || !o.not_on.is_empty() || o.third_party == Some(false) {
                // Only on some sites.
            } else if o.popup {
                p.popup.insert(host);
            } else if o.types.is_empty() && o.not_types.is_empty() && !o.frames && !o.not_frames && !KEEP.contains(&host) {
                p.servers.insert(host);
            }
        }
        p
    }

    /// Whether a window that a page on `opener` opened at `host` is an ad.
    /// One opened by a link (`link`) is only if `host` is listed for its
    /// pop-ups: people do follow links to ad companies.
    pub fn is_ad(&self, opener: &str, host: &str, link: bool) -> bool {
        if up(host).any(|h| self.fine.get(h).is_some_and(|on| on.is_empty() || on.iter().any(|s| under(opener, s)))) {
            return false;
        }
        up(host).any(|h| self.popup.contains(h) || (!link && self.servers.contains(h)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one(rule: &str) -> Vec<Value> {
        let c = convert(rule);
        c.block.into_iter().chain(c.hide).chain(c.allow).collect()
    }

    #[test]
    fn a_host_is_blocked_on_other_sites_only() {
        let r = one("||ads.test^");
        assert_eq!(r, [json!({"trigger": {"url-filter": "^[a-z]+://([^/]+\\.)?ads\\.test[^a-z0-9_.%-]", "load-type": ["third-party"]}, "action": {"type": "block"}})]);
    }

    #[test]
    fn a_path_never_blocks_the_page_itself() {
        let r = one("/banner/ads?");
        assert_eq!(r.len(), 2);
        assert_eq!(r[0]["trigger"]["url-filter"], "/banner/ads\\?");
        assert!(!r[0]["trigger"]["resource-type"].as_array().unwrap().contains(&json!("document")));
        assert_eq!(r[1]["trigger"]["load-context"], json!(["child-frame"]));
        // "^" at the end is also the end of the address.
        let r = one("/ads.js^$script");
        assert_eq!(r[0]["trigger"]["url-filter"], "/ads\\.js[^a-z0-9_.%-]");
        assert_eq!(r[1]["trigger"]["url-filter"], "/ads\\.js$");
    }

    #[test]
    fn options_become_triggers() {
        let r = one("||x.test/a*b$script,xmlhttprequest,~third-party,domain=one.test|two.test");
        assert_eq!(r[0]["trigger"], json!({"url-filter": "^[a-z]+://([^/]+\\.)?x\\.test/a.*b", "resource-type": ["script", "fetch"], "load-type": ["first-party"], "if-domain": ["*one.test", "*two.test"]}));
        assert_eq!(one("/ad.$image,domain=~one.test")[0]["trigger"]["unless-domain"], json!(["*one.test"]));
        // What can't be said exactly is left out.
        for r in ["||x.test^$csp=script-src", "/ads[0-9]+/", "/ad.$domain=a.test|~b.a.test", "||x.test^$popup", "||x.test^$document", "||imasdk.googleapis.com^"] {
            assert!(one(r).is_empty(), "{r}");
        }
    }

    #[test]
    fn exceptions_come_last_and_keep_to_their_sites() {
        let c = convert("||ads.test^\n@@||ads.test/player.js$script,domain=video.test\n@@||whole.test^$document");
        assert_eq!((c.block.len(), c.allow.len()), (1, 2));
        assert_eq!(c.allow[0]["action"]["type"], "ignore-previous-rules");
        assert_eq!(c.allow[0]["trigger"]["if-domain"], json!(["*video.test"]));
        assert_eq!(c.allow[1]["trigger"]["if-domain"], json!(["*whole.test"]));
    }

    #[test]
    fn hiding_rules_keep_to_their_sites() {
        let c = convert("##.ad\n##.promo\nshop.test#@#.promo\na.test,b.test##.x\na.test,b.test##.y\nc.test##.x:has-text(Ad)\nc.test##a:has(b:has(i))\n@@||plain.test^$generichide\n##.gone\n#@#.gone");
        let find = |s: &str| c.hide.iter().find(|r| r["action"]["selector"] == s).unwrap_or_else(|| panic!("{s}"))["trigger"].clone();
        assert_eq!(c.hide.len(), 3);
        assert_eq!(find(".ad")["unless-domain"], json!(["*plain.test"]));
        assert_eq!(find(".promo")["unless-domain"], json!(["*plain.test", "*shop.test"]));
        assert_eq!(find(".x, .y")["if-domain"], json!(["*a.test", "*b.test"]));
    }

    #[test]
    fn has_in_has() {
        assert!(nested_has("a:has(b:not(.c):has(i))"));
        assert!(!nested_has("a:has(b:not(.c)) d:has(i)"));
    }

    #[test]
    fn ad_popups() {
        let p = Popups::read("||pop.test^$popup\n||server.test^\n||only.test^$domain=x.test\n||img.test^$image\n@@||pop.test^$popup,domain=ok.test");
        assert!(p.is_ad("films.test", "www.pop.test", true));
        assert!(p.is_ad("films.test", "a.server.test", false));
        assert!(!p.is_ad("films.test", "server.test", true), "a link followed");
        assert!(!p.is_ad("www.ok.test", "pop.test", false));
        for fine in ["notpop.test", "only.test", "img.test", "test"] {
            assert!(!p.is_ad("films.test", fine, false), "{fine}");
        }
    }
}
