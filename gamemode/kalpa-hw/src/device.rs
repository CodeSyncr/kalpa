//! Which handheld this is, from the firmware's DMI strings.

use crate::sysfs::{Sysfs, read};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Model {
    SteamDeck,
    RogAlly,
    LegionGo,
    /// Not a handheld we know: nothing is controlled, only read.
    Other,
}

impl Model {
    pub fn detect(sys: &Sysfs) -> Model {
        let dmi = |f: &str| read(&sys.path(&format!("sys/class/dmi/id/{f}"))).unwrap_or_default();
        let vendor = dmi("sys_vendor");
        // The same strings the kernel's own quirk tables match on.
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
