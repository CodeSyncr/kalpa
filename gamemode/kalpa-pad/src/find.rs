//! Which input devices are the handheld's own. Pads the player plugs in are
//! left alone: games read those themselves.

use crate::pad::{BTN_SOUTH, KEY_F15, KEY_PROG1, Layout};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Model {
    SteamDeck,
    RogAlly,
    LegionGo,
    Other,
}

impl Model {
    /// From DMI, under `root` ("/", or a test's copy). The same strings as kalpa-hw.
    pub fn detect(root: &std::path::Path) -> Model {
        let dmi = |f: &str| std::fs::read_to_string(root.join("sys/class/dmi/id").join(f)).unwrap_or_default().trim().to_string();
        let vendor = dmi("sys_vendor");
        if vendor == "Valve" && matches!(dmi("product_name").as_str(), "Jupiter" | "Galileo") {
            Model::SteamDeck
        } else if vendor.starts_with("ASUS") && ["RC71", "RC72", "RC73"].iter().any(|b| dmi("board_name").starts_with(b)) {
            Model::RogAlly
        } else if vendor == "LENOVO" && dmi("product_version").starts_with("Legion Go") {
            Model::LegionGo
        } else {
            Model::Other
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Model::SteamDeck => "steam-deck",
            Model::RogAlly => "rog-ally",
            Model::LegionGo => "legion-go",
            Model::Other => "other",
        }
    }
}

pub struct Seen<'a> {
    pub vendor: u16,
    pub product: u16,
    pub name: &'a str,
    /// Its USB port says a person can unplug it.
    pub removable: bool,
    pub has_key: &'a dyn Fn(u16) -> bool,
}

pub const ASUS: u16 = 0x0b05;
pub const ALLY: [u16; 2] = [0x1abe, 0x1b4c];
pub const LENOVO: u16 = 0x17ef;
/// Go and Go 2: Xbox, DInput attached, DInput detached, FPS
pub const LEGION: [u16; 8] = [0x6182, 0x6183, 0x6184, 0x6185, 0x61eb, 0x61ec, 0x61ed, 0x61ee];

pub fn layout(model: Model, d: &Seen) -> Option<Layout> {
    let pad = (d.has_key)(BTN_SOUTH);
    match (model, d.vendor, d.product) {
        (Model::SteamDeck, 0x28de, 0x1205) if pad => Some(Layout::Deck),
        (Model::SteamDeck, 0x28de, 0x1205) if d.name.ends_with("Motion Sensors") => Some(Layout::DeckMotion),
        // The Ally's own pad calls itself a wired Xbox 360 pad, as many others do.
        (Model::RogAlly, 0x045e, 0x028e) if pad && !d.removable => Some(Layout::Xbox),
        (Model::RogAlly, ASUS, p) if ALLY.contains(&p) => {
            if pad {
                Some(Layout::AllyX)
            } else {
                ((d.has_key)(KEY_PROG1) || (d.has_key)(KEY_F15)).then_some(Layout::AllyKeys)
            }
        }
        // Xbox mode only; the daemon asks the controllers for it.
        (Model::LegionGo, LENOVO, 0x6182 | 0x61eb) if pad => Some(Layout::Xbox),
        _ => None,
    }
}

/// Ask the Ally's controller to send F14 and F15 for its back buttons, which
/// otherwise repeat others. Feature reports on interface 2; the format is what
/// Handheld Daemon and InputPlumber's driver send. A button is 22 bytes:
/// what it sends, then what it sends as a modifier (nothing here).
pub fn ally_setup() -> Vec<[u8; 64]> {
    let report = |start: &[u8]| {
        let mut r = [0; 64];
        r[..start.len()].copy_from_slice(start);
        r
    };
    // Set 2 scan codes, as an IBM 122-key keyboard has them
    const F14: u8 = 0x10;
    const F15: u8 = 0x18;
    let mut back = report(&[0x5a, 0xd1, 0x02, 0x08, 0x2c]);
    // M1 is the right one.
    for (at, key) in [(5, F15), (5 + 22, F14)] {
        back[at] = 0x02;
        back[at + 2] = key;
    }
    vec![
        // Gamepad mode
        report(&[0x5a, 0xd1, 0x01, 0x01, 0x01]),
        back,
        // No turbo buttons; ends the set
        report(&[0x5a, 0xd1, 0x0f, 0x20]),
    ]
}
