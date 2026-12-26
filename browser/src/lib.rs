//! The parts of Kalpa Browser that need no particular WebKit: the toolbar,
//! the browser itself (core), the profile, address suggestions, and the pages
//! the browser makes itself. linux/ puts it on WPE WebKit, mac/ on the
//! Mac's own WebKit.

slint::include_modules!();

pub mod blocklist;
pub mod browser;
pub mod easylist;
pub mod hybrid;
pub mod omni;
pub mod pages;
pub mod passkeys;
pub mod profile;

/// Whether a tab shows the start page (loaded with no address).
pub fn is_start(uri: &str) -> bool {
    uri.is_empty() || uri == "about:blank"
}

/// What the address field shows for a page.
pub fn display_uri(uri: &str) -> String {
    if is_start(uri) {
        String::new()
    } else {
        uri.to_string()
    }
}

/// An address for what was typed: a URL as it is, something that looks like
/// a host name over https, anything else a web search.
pub fn resolve(text: &str) -> Option<String> {
    let t = text.trim();
    if t.is_empty() {
        return None;
    }
    Some(address(t).unwrap_or_else(|| format!("https://duckduckgo.com/?q={}", url_encode(t))))
}

/// Whether what was typed is an address rather than words to search for.
pub fn looks_like_address(text: &str) -> bool {
    address(text.trim()).is_some()
}

fn address(t: &str) -> Option<String> {
    if t.is_empty() {
        return None;
    }
    let lower = t.to_ascii_lowercase();
    if lower.contains("://") || ["about:", "file:", "data:", "view-source:", "kalpa:"].iter().any(|p| lower.starts_with(p)) {
        return Some(t.to_string());
    }
    if t.contains(char::is_whitespace) {
        return None;
    }
    let host = t.split(['/', '?', '#']).next().unwrap_or("");
    let host_only = host.rsplit_once(':').filter(|(_, p)| p.chars().all(|c| c.is_ascii_digit())).map_or(host, |(h, _)| h);
    let tld_ok = host_only
        .rsplit_once('.')
        .is_some_and(|(name, tld)| !name.is_empty() && tld.len() >= 2 && tld.chars().all(|c| c.is_ascii_alphabetic()));
    let ip = host_only.split('.').count() == 4 && host_only.split('.').all(|p| p.parse::<u8>().is_ok());
    if tld_ok || ip {
        return Some(format!("https://{t}"));
    }
    if host_only == "localhost" {
        return Some(format!("http://{t}"));
    }
    None
}

pub fn url_encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

pub fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

pub fn crashed_page(uri: &str) -> String {
    let link = if uri.is_empty() || is_start(uri) {
        String::new()
    } else {
        format!("<p><a href=\"{0}\">Load {0} again</a></p>", html_escape(uri))
    };
    include_str!("crashed.html").replace("{{again}}", &link)
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses() {
        assert_eq!(resolve("kalpa.dev").as_deref(), Some("https://kalpa.dev"));
        assert_eq!(resolve("en.wikipedia.org/wiki/Kalpa").as_deref(), Some("https://en.wikipedia.org/wiki/Kalpa"));
        assert_eq!(resolve("http://example.com").as_deref(), Some("http://example.com"));
        assert_eq!(resolve("localhost:8080/x").as_deref(), Some("http://localhost:8080/x"));
        assert_eq!(resolve("10.0.2.2:8000").as_deref(), Some("https://10.0.2.2:8000"));
        assert_eq!(resolve("about:blank").as_deref(), Some("about:blank"));
        assert_eq!(resolve("what is kalpa").as_deref(), Some("https://duckduckgo.com/?q=what+is+kalpa"));
        assert_eq!(resolve("c++").as_deref(), Some("https://duckduckgo.com/?q=c%2B%2B"));
        assert_eq!(resolve("   "), None);
    }

    #[test]
    fn crashed_page_escapes() {
        let p = crashed_page("https://x.test/?a=<b>");
        assert!(p.contains("https://x.test/?a=&lt;b&gt;"));
        assert!(!p.contains("{{again}}"));
    }
}
