//! What there is to show, made from what iwd says.

use serde::Serialize;
use std::collections::HashMap;
use zbus::{OwnedObjectPath, OwnedVariant};

pub type Properties = HashMap<String, OwnedVariant>;
/// GetManagedObjects' answer: object, interface, property
pub type Objects = HashMap<OwnedObjectPath, HashMap<String, Properties>>;

pub const DEVICE: &str = "net.connman.iwd.Device";
pub const ADAPTER: &str = "net.connman.iwd.Adapter";
pub const STATION: &str = "net.connman.iwd.Station";
pub const NETWORK: &str = "net.connman.iwd.Network";

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct State {
    /// "none" (no Wi-Fi card, or no iwd), "off" or "on"
    pub wifi: &'static str,
    pub scanning: bool,
    /// Whether there is a way out to other networks, by Wi-Fi or a cable.
    pub online: bool,
    pub networks: Vec<Network>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Network {
    /// iwd's object path
    pub id: String,
    pub name: String,
    /// "open", "psk" (a password), "8021x" (a work or school account) or "wep"
    pub security: String,
    /// 1 to 4
    pub bars: u8,
    /// Joined before: it needs no password.
    pub known: bool,
    /// "", "connecting" or "connected"
    pub link: &'static str,
}

fn text(p: &Properties, name: &str) -> String {
    p.get(name).and_then(|v| <&str>::try_from(v).ok()).unwrap_or_default().to_string()
}

fn flag(p: &Properties, name: &str) -> bool {
    p.get(name).and_then(|v| bool::try_from(v).ok()).unwrap_or(false)
}

fn path(p: &Properties, name: &str) -> Option<String> {
    p.get(name).and_then(|v| <&zbus::ObjectPath>::try_from(v).ok()).map(|o| o.to_string())
}

/// iwd's strength is in hundredths of a dBm.
pub fn bars(strength: i16) -> u8 {
    match strength / 100 {
        -55.. => 4,
        -67..=-56 => 3,
        -75..=-68 => 2,
        _ => 1,
    }
}

/// The first of the objects that has `interface`. Usually there is one.
pub fn first<'a>(objects: &'a Objects, interface: &str) -> Option<(&'a OwnedObjectPath, &'a Properties)> {
    let mut all: Vec<_> = objects.iter().filter_map(|(p, i)| i.get(interface).map(|i| (p, i))).collect();
    all.sort_by_key(|(p, _)| p.as_str());
    all.into_iter().next()
}

/// `order` is GetOrderedNetworks' answer: the networks in reach and their strength.
pub fn state(objects: &Objects, order: &[(OwnedObjectPath, i16)], online: bool) -> State {
    let Some((_, station)) = first(objects, STATION) else {
        // A device that is off has no station.
        let there = first(objects, DEVICE).or_else(|| first(objects, ADAPTER)).is_some();
        return State { wifi: if there { "off" } else { "none" }, online, ..State::default() };
    };
    let link = text(station, "State");
    let current = path(station, "ConnectedNetwork");
    let mut networks: Vec<Network> = order
        .iter()
        .filter_map(|(id, strength)| {
            let n = objects.get(id)?.get(NETWORK)?;
            let link = match (current.as_deref() == Some(id.as_str()), link.as_str()) {
                (true, "connected" | "roaming") => "connected",
                (true, "connecting") => "connecting",
                _ => "",
            };
            let name = text(n, "Name");
            // Nothing to show a person, or to tell it from another by
            (!name.trim().is_empty()).then(|| Network {
                id: id.to_string(),
                name,
                security: text(n, "Type"),
                bars: bars(*strength),
                known: n.contains_key("KnownNetwork"),
                link,
            })
        })
        .collect();
    // The one in use, then those joined before; iwd's order, the best first, within each.
    networks.sort_by_key(|n| (n.link.is_empty(), !n.known));
    State { wifi: "on", scanning: flag(station, "Scanning"), online, networks }
}

/// Whether /proc/net/route or ipv6_route has a default route on a real interface.
pub fn online(route: &str, route6: &str) -> bool {
    route.lines().skip(1).any(|l| {
        let mut f = l.split_whitespace();
        f.next().is_some_and(|i| i != "lo") && f.next() == Some("00000000")
    }) || route6.lines().any(|l| {
        let f: Vec<&str> = l.split_whitespace().collect();
        // Destination and its length, then the last field but none: the interface. The kernel's
        // own "unreachable" default is on lo.
        f.len() == 10 && f[0].bytes().all(|b| b == b'0') && f[1] == "00" && f[9] != "lo"
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use zbus::{ObjectPath, Variant};

    fn owned(v: Variant<'_>) -> OwnedVariant {
        v.try_to_owned().unwrap()
    }

    fn at(p: &str) -> OwnedObjectPath {
        ObjectPath::try_from(p).unwrap().to_owned().into()
    }

    fn network(name: &str, kind: &str, known: bool) -> HashMap<String, Properties> {
        let mut p = Properties::from([("Name".into(), owned(name.into())), ("Type".into(), owned(kind.into()))]);
        if known {
            p.insert("KnownNetwork".into(), owned(ObjectPath::try_from("/known").unwrap().into()));
        }
        HashMap::from([(NETWORK.into(), p)])
    }

    fn station(state: &str, on: Option<&str>) -> HashMap<String, Properties> {
        let mut p = Properties::from([("State".into(), owned(state.into())), ("Scanning".into(), owned(true.into()))]);
        if let Some(on) = on {
            p.insert("ConnectedNetwork".into(), owned(ObjectPath::try_from(on).unwrap().into()));
        }
        HashMap::from([(STATION.into(), p), (DEVICE.into(), Properties::new())])
    }

    #[test]
    fn the_network_in_use_comes_first_then_known_ones() {
        let objects = Objects::from([
            (at("/w"), station("connected", Some("/w/c"))),
            (at("/w/a"), network("Cafe", "open", false)),
            (at("/w/b"), network("Home", "psk", true)),
            (at("/w/c"), network("Office", "8021x", true)),
            (at("/w/d"), network(" ", "open", false)),
        ]);
        let order = [(at("/w/a"), -4000), (at("/w/b"), -7000), (at("/w/c"), -8000), (at("/w/d"), -3000), (at("/w/gone"), -3000)];
        let s = state(&objects, &order, true);
        assert_eq!((s.wifi, s.scanning, s.online), ("on", true, true));
        let got: Vec<_> = s.networks.iter().map(|n| (n.name.as_str(), n.security.as_str(), n.bars, n.known, n.link)).collect();
        assert_eq!(got, [("Office", "8021x", 1, true, "connected"), ("Home", "psk", 2, true, ""), ("Cafe", "open", 4, false, "")]);
    }

    #[test]
    fn off_and_missing_are_different() {
        assert_eq!(state(&Objects::new(), &[], false).wifi, "none");
        let off = Objects::from([(at("/w"), HashMap::from([(DEVICE.to_string(), Properties::new())]))]);
        assert_eq!(state(&off, &[], false).wifi, "off");
    }

    #[test]
    fn strength_in_bars() {
        assert_eq!([-3000, -5500, -5600, -6700, -6800, -7500, -7600, -10000].map(bars), [4, 4, 3, 3, 2, 2, 1, 1]);
    }

    #[test]
    fn a_way_out() {
        let head = "Iface\tDestination\tGateway\tFlags\n";
        assert!(online(&format!("{head}wlan0\t00000000\t0100A8C0\t0003\n"), ""));
        assert!(!online(&format!("{head}wlan0\t0000A8C0\t00000000\t0001\n"), ""));
        let six = |iface: &str| format!("{0} 00 {0} 00 fe800000000000000000000000000001 00000400 00000001 00000000 00000003 {iface}\n", "0".repeat(32));
        assert!(online("", &six("wlan0")));
        assert!(!online("", &six("lo")));
    }
}
