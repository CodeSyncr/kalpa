//! Tracker and ad blocking: one content-blocker rule list in WebKit's JSON
//! format (the same on macOS and WPE). WebKit compiles it once and applies
//! it in its own processes, as Safari's content blockers are, so blocking
//! costs the browser nothing per page or per request (ADR-0037).
//!
//! It blocks requests to common tracking and advertising hosts when a page
//! loads them from another site (visiting the host itself still works),
//! hides the places pages keep for ads, and stops at the sites where the
//! user turned blocking off.

/// Hosts whose third-party loads are blocked. Kept short and well known:
/// a wrong entry breaks sites, a missing one only lets a tracker through.
pub const HOSTS: &[&str] = &[
    "doubleclick.net",
    "googleadservices.com",
    "googlesyndication.com",
    "google-analytics.com",
    "googletagservices.com",
    "adservice.google.com",
    "pagead2.googlesyndication.com",
    "analytics.google.com",
    "connect.facebook.net",
    "facebook.com/tr",
    "ads-twitter.com",
    "analytics.twitter.com",
    "static.ads-twitter.com",
    "ads.linkedin.com",
    "px.ads.linkedin.com",
    "snap.licdn.com",
    "bat.bing.com",
    "clarity.ms",
    "scorecardresearch.com",
    "quantserve.com",
    "quantcount.com",
    "adnxs.com",
    "adsrvr.org",
    "criteo.com",
    "criteo.net",
    "taboola.com",
    "outbrain.com",
    "rubiconproject.com",
    "pubmatic.com",
    "openx.net",
    "casalemedia.com",
    "moatads.com",
    "amazon-adsystem.com",
    "advertising.com",
    "yieldmo.com",
    "smartadserver.com",
    "bidswitch.net",
    "3lift.com",
    "sharethrough.com",
    "media.net",
    "hotjar.com",
    "mouseflow.com",
    "fullstory.com",
    "mixpanel.com",
    "segment.io",
    "cdn.segment.com",
    "amplitude.com",
    "heap.io",
    "heapanalytics.com",
    "newrelic.com",
    "nr-data.net",
    "branch.io",
    "app-measurement.com",
    "adjust.com",
    "appsflyer.com",
    "kochava.com",
    "chartbeat.com",
    "chartbeat.net",
    "parsely.com",
    "krxd.net",
    "bluekai.com",
    "demdex.net",
    "omtrdc.net",
    "everesttech.net",
    "tapad.com",
    "agkn.com",
    "rlcdn.com",
    "liadm.com",
    "zemanta.com",
    "yandex.ru/metrika",
    "mc.yandex.ru",
    "tiktok.com/i18n/pixel",
    "analytics.tiktok.com",
    "ads.pinterest.com",
    "ct.pinterest.com",
    "redditstatic.com/ads",
];

fn escape(s: &str) -> String {
    let mut o = String::new();
    for c in s.chars() {
        if ".*+?^$()[]\\".contains(c) {
            o.push('\\');
        }
        o.push(c);
    }
    o
}

/// Ad servers and ad exchanges, beyond those in HOSTS: blocked, as those
/// are, only when another site loads them.
pub const AD_HOSTS: &[&str] = &[
    "adform.net",
    "adformdsp.net",
    "teads.tv",
    "33across.com",
    "indexww.com",
    "gumgum.com",
    "lijit.com",
    "contextweb.com",
    "spotxchange.com",
    "spotx.tv",
    "springserve.com",
    "yieldlab.net",
    "adition.com",
    "revcontent.com",
    "mgid.com",
    "propellerads.com",
    "popads.net",
    "popcash.net",
    "exoclick.com",
    "exosrv.com",
    "juicyads.com",
    "trafficjunky.net",
    "adsterra.com",
    "hilltopads.net",
    "onclickads.net",
    "adcash.com",
    "infolinks.com",
    "bidvertiser.com",
    "serving-sys.com",
    "flashtalking.com",
    "adroll.com",
    "zedo.com",
    "adsafeprotected.com",
    "doubleverify.com",
    "carbonads.net",
    "buysellads.com",
    "ads.yahoo.com",
    "smaato.net",
    "inmobi.com",
    "unityads.unity3d.com",
    "applovin.com",
    "vungle.com",
    "chartboost.com",
    "mathtag.com",
    "bidr.io",
    "sonobi.com",
    "emxdgt.com",
    "pubnative.net",
    "adzerk.net",
    "ads.reddit.com",
];

/// Where pages put ads: hidden on every page. Only selectors that name ad
/// slots and nothing else, so no page loses what it shows.
pub const AD_SELECTORS: &[&str] = &[
    "ins.adsbygoogle",
    ".adsbygoogle",
    "[id^=\"div-gpt-ad\"]",
    "[id^=\"google_ads_iframe\"]",
    "[data-google-query-id]",
    ".GoogleActiveViewElement",
    "iframe[src*=\"googlesyndication.com\"]",
    "iframe[src*=\"doubleclick.net\"]",
    "iframe[src*=\"amazon-adsystem.com\"]",
    "a[href^=\"https://ad.doubleclick.net/\"]",
    "a[href*=\"googleadservices.com/pagead/aclk\"]",
    "amp-ad",
    "amp-sticky-ad",
    "amp-embed[type=\"taboola\"]",
    "[id^=\"taboola-\"]",
    ".trc_related_container",
    ".OUTBRAIN",
    "[id^=\"ezoic-pub-ad\"]",
    ".adthrive-ad",
];

/// A rule list: its JSON, and a name that changes when it does (WebKit
/// keeps compiled lists by name, from one launch to the next).
#[derive(Clone, Debug, PartialEq)]
pub struct Rules {
    pub id: String,
    pub json: String,
}

/// The rules for what is to be blocked; None for nothing. `unblocked` are
/// sites (hosts, with their subdomains) where nothing is.
pub fn rules(trackers: bool, ads: bool, unblocked: &[String]) -> Option<Rules> {
    if !trackers && !ads {
        return None;
    }
    let mut rules: Vec<serde_json::Value> = Vec::new();
    let hosts = trackers.then_some(HOSTS).into_iter().chain(ads.then_some(AD_HOSTS)).flatten();
    for h in hosts {
        let (host, path) = h.split_once('/').map(|(a, b)| (a, format!("/{b}"))).unwrap_or((h, String::new()));
        // Any subdomain, any scheme; with a path, that path's prefix.
        let filter = format!("^[a-z]+://([^/]+\\.)?{}(:[0-9]+)?{}", escape(host), if path.is_empty() { "[/?#]".to_string() } else { escape(&path) });
        rules.push(serde_json::json!({"trigger": {"url-filter": filter, "load-type": ["third-party"]}, "action": {"type": "block"}}));
    }
    if ads {
        rules.push(serde_json::json!({"trigger": {"url-filter": ".*"}, "action": {"type": "css-display-none", "selector": AD_SELECTORS.join(", ")}}));
    }
    // Only names WebKit takes as domains: one that isn't would stop the
    // whole list compiling.
    let domain = |h: &String| !h.is_empty() && h.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-');
    let sites: Vec<String> = unblocked.iter().map(|h| site(h)).filter(domain).map(|h| format!("*{h}")).collect();
    if !sites.is_empty() {
        rules.push(serde_json::json!({"trigger": {"url-filter": ".*", "if-domain": sites}, "action": {"type": "ignore-previous-rules"}}));
    }
    let json = serde_json::Value::Array(rules).to_string();
    let mut h: u64 = 1469598103934665603;
    for b in json.bytes() {
        h = (h ^ b as u64).wrapping_mul(1099511628211);
    }
    Some(Rules { id: format!("{h:016x}"), json })
}

/// How a site is kept in the list where blocking is off: its host, in
/// lower case, without "www." or a port.
pub fn site(host: &str) -> String {
    let host = host.trim().to_ascii_lowercase();
    let host = host.rsplit_once(':').filter(|(_, p)| p.chars().all(|c| c.is_ascii_digit())).map_or(host.as_str(), |(h, _)| h);
    host.strip_prefix("www.").unwrap_or(host).to_string()
}

/// Whether blocking is off on `host`: it, or a site it is under, is in
/// `unblocked`. The entry that makes it so, if any.
pub fn unblocked_by<'a>(host: &str, unblocked: &'a [String]) -> Option<&'a String> {
    let host = site(host);
    unblocked.iter().find(|u| {
        let u = site(u);
        !u.is_empty() && (host == u || host.ends_with(&format!(".{u}")))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rules_are_json_with_escaped_hosts() {
        let r: serde_json::Value = serde_json::from_str(&rules(true, false, &[]).unwrap().json).unwrap();
        let first = r[0]["trigger"]["url-filter"].as_str().unwrap();
        assert_eq!(first, "^[a-z]+://([^/]+\\.)?doubleclick\\.net(:[0-9]+)?[/?#]");
        assert!(r.as_array().unwrap().iter().any(|x| x["trigger"]["url-filter"].as_str().unwrap().ends_with("facebook\\.com(:[0-9]+)?/tr")));
    }

    #[test]
    fn ads_add_hosts_and_hidden_slots() {
        let trackers = rules(true, false, &[]).unwrap();
        let both = rules(true, true, &[]).unwrap();
        assert_ne!(trackers.id, both.id);
        let r: serde_json::Value = serde_json::from_str(&both.json).unwrap();
        let r = r.as_array().unwrap();
        assert_eq!(r.len(), HOSTS.len() + AD_HOSTS.len() + 1);
        let hide = r.last().unwrap();
        assert_eq!(hide["action"]["type"], "css-display-none");
        assert!(hide["action"]["selector"].as_str().unwrap().contains("ins.adsbygoogle, .adsbygoogle"));
        // Ads alone: no tracker hosts.
        let ads: serde_json::Value = serde_json::from_str(&rules(false, true, &[]).unwrap().json).unwrap();
        assert_eq!(ads.as_array().unwrap().len(), AD_HOSTS.len() + 1);
        assert_eq!(rules(false, false, &["example.com".into()]), None);
    }

    #[test]
    fn sites_with_blocking_off_come_last() {
        let r = rules(true, true, &["www.Example.com:8080".into(), "[::1]".into(), "news.site.org".into()]).unwrap();
        let v: serde_json::Value = serde_json::from_str(&r.json).unwrap();
        let last = v.as_array().unwrap().last().unwrap().clone();
        assert_eq!(last["action"]["type"], "ignore-previous-rules");
        assert_eq!(last["trigger"]["if-domain"], serde_json::json!(["*example.com", "*news.site.org"]));
        assert_ne!(r.id, rules(true, true, &[]).unwrap().id);
    }

    #[test]
    fn a_site_is_off_with_the_sites_under_it() {
        let off = vec!["example.com".to_string()];
        assert_eq!(site("WWW.Example.COM:443"), "example.com");
        assert!(unblocked_by("www.example.com", &off).is_some());
        assert!(unblocked_by("news.example.com", &off).is_some());
        assert!(unblocked_by("example.com:8080", &off).is_some());
        assert!(unblocked_by("badexample.com", &off).is_none());
        assert!(unblocked_by("example.org", &off).is_none());
    }
}
