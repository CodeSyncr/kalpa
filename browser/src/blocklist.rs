//! Tracker and ad blocking: one content-blocker rule list in WebKit's JSON
//! format (the same on macOS and WPE). WebKit compiles it once and applies
//! it in its own processes, as Safari's content blockers are, so blocking
//! costs the browser nothing per page or per request (ADR-0037).
//!
//! It blocks requests to common tracking and advertising hosts when a page
//! loads them from another site (visiting the host itself still works),
//! hides the places pages keep for ads, and stops at the sites where the
//! user turned blocking off.

use crate::easylist::{under, Popups};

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

/// EasyList (ADR-0039). On Kalpa not yet: WPE has still to be tried with a
/// list this long, and asked about pop-ups.
#[cfg(target_os = "macos")]
pub const EASYLIST: &str = include_str!("../lists/easylist.txt");
#[cfg(not(target_os = "macos"))]
pub const EASYLIST: &str = "";

fn popups() -> &'static Popups<'static> {
    static POPUPS: std::sync::OnceLock<Popups<'static>> = std::sync::OnceLock::new();
    POPUPS.get_or_init(|| Popups::read(EASYLIST))
}

/// What is to be blocked, and a name for the rules that say so, which
/// changes when they do (WebKit keeps compiled lists by name, from one
/// launch to the next). The rules are only made when WebKit has none by
/// that name.
#[derive(Clone, Debug, PartialEq)]
pub struct Rules {
    pub id: String,
    pub trackers: bool,
    pub ads: bool,
    /// Sites where nothing is, as WebKit takes them.
    pub unblocked: Vec<String>,
}

impl Rules {
    pub fn json(&self) -> String {
        json(self.trackers, self.ads, &self.unblocked, EASYLIST)
    }

    /// Whether a window that the page at `opener` opened, going to `url`,
    /// is an ad. `link`: a link opened it, not a script.
    pub fn is_ad_popup(&self, opener: &str, url: &str, link: bool) -> bool {
        if !self.ads || !(url.starts_with("http://") || url.starts_with("https://")) {
            return false;
        }
        let (from, to) = (site(crate::profile::host(opener)), site(crate::profile::host(url)));
        if unblocked_by(&from, &self.unblocked).is_some() || under(&to, &from) || under(&from, &to) {
            return false;
        }
        popups().is_ad(&from, &to, link) || (!link && AD_HOSTS.iter().any(|h| under(&to, h)))
    }
}

/// The rules for what is to be blocked; None for nothing. `unblocked` are
/// sites (hosts, with their subdomains) where nothing is.
pub fn rules(trackers: bool, ads: bool, unblocked: &[String]) -> Option<Rules> {
    if !trackers && !ads {
        return None;
    }
    // Only names WebKit takes as domains: one that isn't would stop the
    // whole list compiling.
    let domain = |h: &String| !h.is_empty() && h.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-');
    let unblocked: Vec<String> = unblocked.iter().map(|h| site(h)).filter(domain).collect();
    // The code and lists the rules come from are in the name (build.rs).
    let mut h: u64 = 1469598103934665603;
    for b in format!("{} {trackers} {ads} {}", env!("KALPA_BLOCKLIST_HASH"), unblocked.join(" ")).bytes() {
        h = (h ^ b as u64).wrapping_mul(1099511628211);
    }
    Some(Rules { id: format!("{h:016x}"), trackers, ads, unblocked })
}

fn json(trackers: bool, ads: bool, unblocked: &[String], easylist: &str) -> String {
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
        let list = crate::easylist::convert(easylist);
        rules.extend(list.block);
        rules.extend(list.hide);
        // After every rule they are exceptions to, ours too.
        rules.extend(list.allow);
    }
    let sites: Vec<String> = unblocked.iter().map(|h| format!("*{h}")).collect();
    if !sites.is_empty() {
        rules.push(serde_json::json!({"trigger": {"url-filter": ".*", "if-domain": sites}, "action": {"type": "ignore-previous-rules"}}));
    }
    serde_json::Value::Array(rules).to_string()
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
        let r: serde_json::Value = serde_json::from_str(&json(true, false, &[], "")).unwrap();
        let first = r[0]["trigger"]["url-filter"].as_str().unwrap();
        assert_eq!(first, "^[a-z]+://([^/]+\\.)?doubleclick\\.net(:[0-9]+)?[/?#]");
        assert!(r.as_array().unwrap().iter().any(|x| x["trigger"]["url-filter"].as_str().unwrap().ends_with("facebook\\.com(:[0-9]+)?/tr")));
    }

    #[test]
    fn ads_add_hosts_and_hidden_slots() {
        let trackers = rules(true, false, &[]).unwrap();
        let both = rules(true, true, &[]).unwrap();
        assert_ne!(trackers.id, both.id);
        let r: serde_json::Value = serde_json::from_str(&json(true, true, &[], "")).unwrap();
        let r = r.as_array().unwrap();
        assert_eq!(r.len(), HOSTS.len() + AD_HOSTS.len() + 1);
        let hide = r.last().unwrap();
        assert_eq!(hide["action"]["type"], "css-display-none");
        assert!(hide["action"]["selector"].as_str().unwrap().contains("ins.adsbygoogle, .adsbygoogle"));
        // Ads alone: no tracker hosts.
        let ads: serde_json::Value = serde_json::from_str(&json(false, true, &[], "")).unwrap();
        assert_eq!(ads.as_array().unwrap().len(), AD_HOSTS.len() + 1);
        assert_eq!(rules(false, false, &["example.com".into()]), None);
    }

    #[test]
    fn sites_with_blocking_off_come_last() {
        let r = rules(true, true, &["www.Example.com:8080".into(), "[::1]".into(), "news.site.org".into()]).unwrap();
        let v: serde_json::Value = serde_json::from_str(&json(true, true, &r.unblocked, "||x.test^\n@@||x.test/ok.js$script")).unwrap();
        let last = v.as_array().unwrap().last().unwrap().clone();
        assert_eq!(last["action"]["type"], "ignore-previous-rules");
        assert_eq!(last["trigger"]["if-domain"], serde_json::json!(["*example.com", "*news.site.org"]));
        assert_ne!(r.id, rules(true, true, &[]).unwrap().id);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn easylist_fits_what_webkit_takes() {
        let list = crate::easylist::convert(EASYLIST);
        // Far fewer would mean the list's format has changed under us.
        assert!(list.block.len() > 50_000, "{} blocking", list.block.len());
        assert!(list.hide.len() > 2_000, "{} hiding", list.hide.len());
        assert!(list.allow.len() > 500, "{} exceptions", list.allow.len());
        // WebKit's limit for one list.
        let all = list.block.len() + list.hide.len() + list.allow.len() + HOSTS.len() + AD_HOSTS.len() + 2;
        assert!(all < 150_000, "{all} rules");
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn ad_popups_are_known() {
        let r = rules(true, true, &["mine.test".into()]).unwrap();
        let ad = "https://www.adglare.net/x?y";
        assert!(r.is_ad_popup("https://films.test/a", ad, true));
        assert!(r.is_ad_popup("https://films.test/a", "https://adnxs.com/", false));
        assert!(!r.is_ad_popup("https://films.test/a", "https://adnxs.com/", true));
        assert!(!r.is_ad_popup("https://www.mine.test/", ad, false), "blocking is off there");
        assert!(!r.is_ad_popup("https://adglare.net/", ad, false), "its own site");
        for fine in ["https://accounts.google.com/o/oauth2", "https://github.com/login", "https://appleid.apple.com/auth", "https://www.facebook.com/v1/dialog/oauth", "https://www.paypal.com/checkoutnow", "about:blank"] {
            assert!(!r.is_ad_popup("https://films.test/", fine, false), "{fine}");
        }
        assert!(!rules(true, false, &[]).unwrap().is_ad_popup("https://films.test/a", ad, false));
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
