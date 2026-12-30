//! Game Mode's Wi-Fi screen (ADR-0052): what it shows, and what the buttons
//! do. `kalpa-wifi watch` finds the networks and joins them, a line of JSON at
//! a time each way (gamemode/kalpa-wifi/src/main.rs); ui/wifi.slint draws it.

use crate::{
    keyboard::{Did, Keyboard},
    pad::Nav,
};
use serde::Deserialize;

/// What a Wi-Fi password may be long
const SHORTEST: usize = 8;
const LONGEST: usize = 63;

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct State {
    /// "none", "off" or "on"; empty until it has been said
    pub wifi: String,
    pub scanning: bool,
    pub online: bool,
    pub networks: Vec<Network>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Network {
    pub id: String,
    pub name: String,
    pub security: String,
    pub bars: u8,
    pub known: bool,
    pub link: String,
}

#[derive(Debug, PartialEq, Deserialize)]
#[serde(untagged)]
pub enum Said {
    State { state: State },
    Joined { joined: String },
    Failed { failed: String, why: String },
}

pub fn said(line: &str) -> Option<Said> {
    serde_json::from_str(line).ok()
}

/// A network whose password is being typed
#[derive(Clone, Debug)]
pub struct Typing {
    pub id: String,
    pub name: String,
    pub keyboard: Keyboard,
}

#[derive(Debug, Default)]
pub struct Wifi {
    pub state: State,
    pub open: bool,
    pub at: usize,
    pub typing: Option<Typing>,
    /// The network being joined: its id and name
    joining: Option<(String, String)>,
    /// X was pressed on this one once.
    forgetting: Option<String>,
    pub trouble: String,
    /// Why it was opened, if not by the person: "to download Steam"
    pub reason: String,
}

fn request(what: serde_json::Value) -> Vec<String> {
    vec![what.to_string()]
}

impl Wifi {
    /// There is a card, and nothing it leads to.
    pub fn needed(&self) -> bool {
        matches!(self.state.wifi.as_str(), "on" | "off") && !self.state.online
    }

    /// Lines for kalpa-wifi, as from everything below.
    pub fn show(&mut self, reason: &str) -> Vec<String> {
        *self = Wifi { state: std::mem::take(&mut self.state), joining: self.joining.take(), open: true, reason: reason.into(), ..Wifi::default() };
        self.look()
    }

    pub fn close(&mut self) {
        self.open = false;
        self.typing = None;
        self.forgetting = None;
    }

    pub fn look(&self) -> Vec<String> {
        // Looking for others would hold up joining this one.
        if self.joining.is_some() || self.state.wifi != "on" { Vec::new() } else { request(serde_json::json!({ "do": "scan" })) }
    }

    fn selected(&self) -> Option<&Network> {
        self.state.networks.get(self.at)
    }

    pub fn select(&mut self, at: usize) {
        self.at = at.min(self.state.networks.len().saturating_sub(1));
        self.forgetting = None;
    }

    pub fn hear(&mut self, said: Said) {
        match said {
            Said::State { state } => {
                // The list changes order under the selection: stay on the network, not the row.
                let on = self.selected().map(|n| n.id.clone());
                self.state = state;
                let found = on.and_then(|id| self.state.networks.iter().position(|n| n.id == id));
                self.at = found.unwrap_or(self.at).min(self.state.networks.len().saturating_sub(1));
            }
            Said::Joined { joined } => {
                if self.joining.take_if(|j| j.0 == joined).is_some() {
                    self.typing = None;
                    self.trouble.clear();
                    if !self.reason.is_empty() {
                        self.reason = "Connected. Press B to go back to your download.".into();
                    }
                    self.at = self.state.networks.iter().position(|n| n.id == joined).unwrap_or(self.at);
                }
            }
            Said::Failed { failed, why } => {
                let Some((id, name)) = self.joining.take_if(|j| j.0 == failed) else { return };
                match why.as_str() {
                    "password" if self.open => {
                        // What was typed is still there, to be put right.
                        let again = self.typing.is_some();
                        self.trouble = if again { "That password didn't work.".into() } else { format!("{name} wants its password again.") };
                        if !again {
                            self.typing = Some(Typing { id, name, keyboard: Keyboard::new(LONGEST) });
                        }
                    }
                    "account" => self.trouble = format!("{name} needs a work or school account, which Kalpa can't use yet."),
                    _ => self.trouble = format!("Couldn't join {name}. Is it still in reach?"),
                }
                if why != "password" {
                    self.typing = None;
                }
            }
        }
    }

    fn join(&mut self, id: String, name: String, password: Option<&str>) -> Vec<String> {
        self.trouble.clear();
        let mut ask = serde_json::json!({ "do": "join", "id": id });
        if let Some(p) = password {
            ask["password"] = p.into();
        }
        self.joining = Some((id, name));
        request(ask)
    }

    fn press(&mut self) -> Vec<String> {
        if self.state.wifi == "off" {
            return request(serde_json::json!({ "do": "on" }));
        }
        let Some(n) = self.selected().cloned() else { return self.look() };
        if self.joining.is_some() || n.link == "connected" {
            return Vec::new();
        }
        match n.security.as_str() {
            "open" => self.join(n.id, n.name, None),
            _ if n.known => self.join(n.id, n.name, None),
            "psk" => {
                self.trouble.clear();
                self.typing = Some(Typing { id: n.id, name: n.name, keyboard: Keyboard::new(LONGEST) });
                Vec::new()
            }
            "8021x" => {
                self.trouble = format!("{} needs a work or school account, which Kalpa can't use yet.", n.name);
                Vec::new()
            }
            _ => {
                self.trouble = format!("{} is protected in an old, unsafe way (WEP) that Kalpa doesn't use.", n.name);
                Vec::new()
            }
        }
    }

    pub fn password_ready(&self) -> bool {
        self.typing.as_ref().is_some_and(|t| t.keyboard.text().chars().count() >= SHORTEST) && self.joining.is_none()
    }

    fn typed(&mut self, did: Did) -> Vec<String> {
        match did {
            Did::Moved => {
                if self.joining.is_none() {
                    self.trouble.clear();
                }
            }
            Did::Back => {
                self.typing = None;
                self.trouble.clear();
            }
            Did::Done if self.password_ready() => {
                if let Some(t) = self.typing.clone() {
                    return self.join(t.id, t.name, Some(t.keyboard.text()));
                }
            }
            Did::Done if self.joining.is_none() => self.trouble = format!("A Wi-Fi password has at least {SHORTEST} characters."),
            Did::Done => {}
        }
        Vec::new()
    }

    /// A key of the on-screen keyboard, touched
    pub fn touch(&mut self, key: usize) -> Vec<String> {
        let did = self.typing.as_mut().map(|t| t.keyboard.touch(key));
        did.map_or_else(Vec::new, |d| self.typed(d))
    }

    /// From a real keyboard; "\u{8}" is Backspace
    pub fn type_text(&mut self, text: &str) {
        if let Some(t) = &mut self.typing {
            if text == "\u{8}" { t.keyboard.delete() } else { t.keyboard.type_text(text) }
            self.typed(Did::Moved);
        }
    }

    pub fn nav(&mut self, n: Nav) -> Vec<String> {
        if let Some(t) = &mut self.typing {
            let did = t.keyboard.nav(n);
            return self.typed(did);
        }
        match n {
            Nav::Back => self.close(),
            Nav::Up => self.select(self.at.saturating_sub(1)),
            Nav::Down => self.select(self.at + 1),
            Nav::Accept => return self.press(),
            Nav::Y => return self.look(),
            Nav::X => {
                let Some(n) = self.selected().filter(|n| n.known).cloned() else { return Vec::new() };
                if self.forgetting.take().as_ref() == Some(&n.id) {
                    self.trouble.clear();
                    return request(serde_json::json!({ "do": "forget", "id": n.id }));
                }
                self.trouble = format!("Press X again to forget {} and its password.", n.name);
                self.forgetting = Some(n.id);
                return Vec::new();
            }
            _ => {}
        }
        self.trouble.clear();
        Vec::new()
    }

    /// Under a network's name
    pub fn note(&self, n: &Network) -> &'static str {
        if self.joining.as_ref().is_some_and(|j| j.0 == n.id) || n.link == "connecting" {
            return "Connecting…";
        }
        match (n.link.as_str(), n.known, n.security.as_str()) {
            ("connected", ..) if self.state.online => "Connected",
            ("connected", ..) => "Connected, no internet yet",
            (_, true, _) => "Saved",
            (.., "open") => "Open: others can see what you send",
            (.., "8021x") => "Work or school account",
            (.., "wep") => "Old and unsafe",
            _ => "",
        }
    }

    /// What A does
    pub fn verb(&self) -> &'static str {
        match (self.state.wifi.as_str(), self.selected()) {
            ("off", _) => "Turn on",
            ("on", Some(n)) if n.link == "connected" || self.joining.is_some() => "",
            ("on", Some(_)) => "Join",
            _ => "",
        }
    }

    pub fn can_forget(&self) -> bool {
        self.selected().is_some_and(|n| n.known)
    }

    pub fn joining(&self) -> bool {
        self.joining.is_some()
    }

    /// For the corner of the library: the bars of the network in use, 0 without
    /// one, or -1 if there is no Wi-Fi here.
    pub fn bars(&self) -> i32 {
        match self.state.wifi.as_str() {
            "on" | "off" => self.state.networks.iter().find(|n| n.link == "connected").map_or(0, |n| n.bars.into()),
            _ => -1,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn network(id: &str, security: &str, known: bool, link: &str) -> Network {
        Network { id: id.into(), name: id.to_uppercase(), security: security.into(), bars: 3, known, link: link.into() }
    }

    fn with(networks: Vec<Network>) -> Wifi {
        let mut w = Wifi::default();
        w.hear(Said::State { state: State { wifi: "on".into(), networks, ..State::default() } });
        assert_eq!(w.show(""), [r#"{"do":"scan"}"#]);
        w
    }

    #[test]
    fn what_kalpa_wifi_says() {
        let s = said(r#"{"state":{"wifi":"on","scanning":true,"online":false,"networks":[{"id":"/a","name":"A","security":"psk","bars":2,"known":false,"link":""}]}}"#);
        assert!(matches!(s, Some(Said::State { state }) if state.networks[0].bars == 2 && state.scanning));
        assert_eq!(said(r#"{"joined":"/a"}"#), Some(Said::Joined { joined: "/a".into() }));
        assert_eq!(said(r#"{"failed":"/a","why":"password"}"#), Some(Said::Failed { failed: "/a".into(), why: "password".into() }));
        assert_eq!(said("nonsense"), None);
    }

    #[test]
    fn a_new_network_asks_for_its_password() {
        let mut w = with(vec![network("a", "psk", false, "")]);
        assert!(w.nav(Nav::Accept).is_empty());
        w.type_text("seven77");
        assert!(w.nav(Nav::Menu).is_empty() && w.trouble.contains("at least 8"));
        w.type_text("\"");
        assert_eq!(w.trouble, "");
        assert_eq!(w.nav(Nav::Menu), [r#"{"do":"join","id":"a","password":"seven77\""}"#]);
        // Not twice
        assert!(w.nav(Nav::Menu).is_empty() && w.joining());
        assert_eq!(w.note(&w.state.networks[0]), "Connecting…");
        // Wrong: it is still there, to be put right.
        w.hear(Said::Failed { failed: "a".into(), why: "password".into() });
        assert_eq!((w.trouble.as_str(), w.typing.as_ref().unwrap().keyboard.text()), ("That password didn't work.", "seven77\""));
        w.nav(Nav::X);
        w.type_text("8");
        assert_eq!(w.nav(Nav::Menu), [r#"{"do":"join","id":"a","password":"seven778"}"#]);
        w.hear(Said::Joined { joined: "a".into() });
        assert!(!w.joining());
    }

    #[test]
    fn joined_closes_the_keyboard() {
        let mut w = with(vec![network("a", "psk", false, "")]);
        w.nav(Nav::Accept);
        w.type_text("password");
        w.nav(Nav::Menu);
        w.hear(Said::Joined { joined: "a".into() });
        assert!(w.typing.is_none() && w.open);
    }

    #[test]
    fn it_no_longer_asks_for_a_network_once_joined() {
        let mut w = with(vec![network("a", "open", false, "")]);
        w.reason = "Join a network to download Steam.".into();
        w.nav(Nav::Accept);
        w.hear(Said::Joined { joined: "a".into() });
        assert!(w.reason.starts_with("Connected."));
    }

    #[test]
    fn saved_and_open_ones_need_none() {
        let mut w = with(vec![network("a", "psk", true, ""), network("b", "open", false, "")]);
        assert_eq!(w.nav(Nav::Accept), [r#"{"do":"join","id":"a"}"#]);
        // Its password was changed since.
        w.hear(Said::Failed { failed: "a".into(), why: "password".into() });
        assert!(w.typing.is_some() && w.trouble.contains("password again"));
        w.nav(Nav::Back);
        w.nav(Nav::Down);
        assert_eq!(w.nav(Nav::Accept), [r#"{"do":"join","id":"b"}"#]);
    }

    #[test]
    fn one_kalpa_cannot_join_says_why() {
        let mut w = with(vec![network("a", "8021x", false, ""), network("b", "wep", false, "")]);
        assert!(w.nav(Nav::Accept).is_empty() && w.trouble.contains("work or school"));
        w.nav(Nav::Down);
        assert_eq!(w.trouble, "");
        assert!(w.nav(Nav::Accept).is_empty() && w.trouble.contains("WEP"));
    }

    #[test]
    fn forgetting_takes_two_presses() {
        let mut w = with(vec![network("a", "psk", true, "connected"), network("b", "psk", true, "")]);
        assert!(w.nav(Nav::X).is_empty());
        w.nav(Nav::Down);
        assert!(w.nav(Nav::X).is_empty(), "another one");
        assert_eq!(w.nav(Nav::X), [r#"{"do":"forget","id":"b"}"#]);
    }

    #[test]
    fn the_selection_stays_on_its_network() {
        let mut w = with(vec![network("a", "psk", false, ""), network("b", "psk", false, "")]);
        w.nav(Nav::Down);
        let list = |n| Said::State { state: State { wifi: "on".into(), networks: n, ..State::default() } };
        w.hear(list(vec![network("b", "psk", false, ""), network("c", "psk", false, ""), network("a", "psk", false, "")]));
        assert_eq!(w.at, 0);
        w.nav(Nav::Down);
        w.nav(Nav::Down);
        w.hear(list(vec![network("b", "psk", false, "")]));
        assert_eq!(w.at, 0, "it went");
    }

    #[test]
    fn off_can_be_turned_on() {
        let mut w = Wifi::default();
        assert!(!w.needed(), "not known yet");
        assert_eq!(w.bars(), -1);
        w.hear(Said::State { state: State { wifi: "off".into(), ..State::default() } });
        assert!(w.needed());
        assert!(w.show("").is_empty());
        assert_eq!((w.verb(), w.nav(Nav::Accept)), ("Turn on", vec![r#"{"do":"on"}"#.to_string()]));
    }
}
