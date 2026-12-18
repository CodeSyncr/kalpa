//! Tracker blocking: a content-blocker rule list in WebKit's JSON format
//! (the same on macOS and WPE). It blocks requests to common advertising and
//! analytics hosts when a page loads them from another site; visiting the
//! host itself still works.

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

/// The rule list, as WebKit compiles it.
pub fn rules() -> String {
    let rules: Vec<serde_json::Value> = HOSTS
        .iter()
        .map(|h| {
            let (host, path) = h.split_once('/').map(|(a, b)| (a, format!("/{b}"))).unwrap_or((h, String::new()));
            // Any subdomain, any scheme; with a path, that path's prefix.
            let filter = format!("^[a-z]+://([^/]+\\.)?{}(:[0-9]+)?{}", escape(host), if path.is_empty() { "[/?#]".to_string() } else { escape(&path) });
            serde_json::json!({"trigger": {"url-filter": filter, "load-type": ["third-party"]}, "action": {"type": "block"}})
        })
        .collect();
    serde_json::Value::Array(rules).to_string()
}

/// Changes when HOSTS does, so a compiled list can be reused until then.
pub fn version() -> String {
    let mut h: u64 = 1469598103934665603;
    for b in rules().bytes() {
        h = (h ^ b as u64).wrapping_mul(1099511628211);
    }
    format!("kalpa-trackers-{h:016x}")
}

#[cfg(test)]
mod tests {
    #[test]
    fn rules_are_json_with_escaped_hosts() {
        let r: serde_json::Value = serde_json::from_str(&super::rules()).unwrap();
        let first = r[0]["trigger"]["url-filter"].as_str().unwrap();
        assert_eq!(first, "^[a-z]+://([^/]+\\.)?doubleclick\\.net(:[0-9]+)?[/?#]");
        assert!(r.as_array().unwrap().iter().any(|x| x["trigger"]["url-filter"].as_str().unwrap().ends_with("facebook\\.com(:[0-9]+)?/tr")));
    }
}
