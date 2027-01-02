//! Asking for an extension that doesn't work here, as a ticket on GitHub.
//! The browser opens with the ticket filled in, and whoever asked sends it from there.
use crate::extensions::{Found, fetch};
use serde_json::Value;

const REPO: &str = "CodeSyncr/kalpa";

fn api() -> String {
    #[cfg(feature = "shot")] if let Ok(a) = std::env::var("KALPA_CODE_GITHUB") { return a; }
    "https://api.github.com".into()
}
fn enc(s: &str) -> String { s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect() }

/// A new ticket with everything filled in but what the extension is wanted for.
pub fn new(f: &Found) -> String {
    let name: String = f.name.chars().filter(|c| !c.is_control()).take(100).collect();
    let page = if crate::zed::theirs(&f.id) { crate::zed::page(&f.id) } else { f.id.split_once('.').map(|(a, b)| format!("https://open-vsx.org/extension/{}/{}", enc(a), enc(b))).unwrap_or_default() };
    let version: String = f.version.chars().filter(|c| c.is_ascii_alphanumeric() || ".-+".contains(*c)).take(40).collect();
    let system = match std::env::consts::OS { "macos" => "macOS", "windows" => "Windows", "linux" => "Linux", o => o };
    let body = format!("**What I use this extension for:**\n\n\n\n---\nExtension: `{}` {version}\nPage: {page}\nKalpa Code: {} on {system} ({})\n", f.id, env!("CARGO_PKG_VERSION"), std::env::consts::ARCH);
    format!("https://github.com/{REPO}/issues/new?title={}&body={}", enc(&format!("Support {name} ({})", f.id)), enc(&body))
}

/// The open ticket for an extension, if somebody has asked already.
pub fn asked(id: &str) -> Option<String> {
    let q = enc(&format!("repo:{REPO} is:issue is:open in:title \"{id}\""));
    pick(&serde_json::from_slice(&fetch(&format!("{}/search/issues?q={q}&per_page=20", api()), 2 << 20).ok()?).ok()?, id)
}
fn pick(found: &Value, id: &str) -> Option<String> {
    // The search also gives titles that are only alike.
    let end = format!("({})", id.to_lowercase());
    let ours = format!("https://github.com/{REPO}/issues/");
    found["items"].as_array()?.iter().filter(|i| i["title"].as_str().is_some_and(|t| t.to_lowercase().contains(&end)))
        .filter_map(|i| i["html_url"].as_str()).find(|u| u.strip_prefix(&ours).is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))).map(Into::into)
}

/// Opens it in the browser. A test that drives the window only says what would open.
pub fn open(url: &str, cx: &gpui::App) {
    #[cfg(feature = "shot")] if std::env::var_os("KALPA_CODE_SHOT").is_some() { return eprintln!("would open {url}"); }
    cx.open_url(url);
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn a_ticket_is_filled_in_and_found_again() {
        let f = Found { id: "Some.ext-pack".into(), name: "A & B #1\n\"ü\"".into(), publisher: String::new(), about: String::new(), downloads: 0, version: "1.2.3".into(), manifest_url: String::new(), download: String::new(), icon: None };
        let u = new(&f);
        assert!(u.starts_with("https://github.com/CodeSyncr/kalpa/issues/new?title=Support%20A%20%26%20B%20%231%22%C3%BC%22%20%28Some.ext-pack%29&body="), "{u}");
        assert!(u.contains("%60Some.ext-pack%60%201.2.3") && u.contains(env!("CARGO_PKG_VERSION")) && !u.contains(['\n', ' ', '"', '#']));
        let hit = |title: &str, url: &str| pick(&json!({ "items": [{ "title": title, "html_url": url }] }), "some.ext-pack");
        let good = "https://github.com/CodeSyncr/kalpa/issues/12";
        assert_eq!(hit("Support A (Some.Ext-Pack)", good).as_deref(), Some(good));
        assert_eq!(hit("Support A (some.ext-pack2)", good), None);
        assert_eq!(hit("Support A (some.ext-pack)", "https://example.com/12"), None);
        assert_eq!(hit("Support A (some.ext-pack)", "https://github.com/CodeSyncr/kalpa/issues/12/../../x"), None);
        assert_eq!(pick(&json!({ "message": "slow down" }), "a.b"), None);
    }
}
