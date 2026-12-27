//! How the desktop looks and behaves, as Settings ▸ Desktop & Dock sets it:
//! `~/.config/kalpa/shell.json`. kalpa-shell reads it again whenever it
//! changes, so a change shows at once (ADR-0035).

use crate::store;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct DockPrefs {
    /// The size of a tile at rest, in pixels.
    pub size: u32,
    /// Tiles grow as the pointer passes over them.
    pub magnify: bool,
    /// The size of the tile under the pointer when magnifying.
    pub magnified_size: u32,
    /// The dock slides away until the pointer reaches the bottom edge.
    pub autohide: bool,
    /// A tile hops when its app opens.
    pub animate: bool,
    /// A dot under each app that is open.
    pub indicators: bool,
    /// The tiles' order once any has been dragged, by `dockorder`'s keys.
    pub order: Vec<String>,
}

impl Default for DockPrefs {
    fn default() -> Self {
        DockPrefs { size: 52, magnify: true, magnified_size: 76, autohide: false, animate: true, indicators: true, order: Vec::new() }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct DesktopPrefs {
    /// The clock, calendar and Ask Kalpa on the desktop.
    pub widgets: bool,
    /// Kalpa, Surya and Chandra, and a sky that follows the time (ADR-0041).
    pub characters: bool,
    /// Things change in place instead of moving (ADR-0047).
    pub reduce_motion: bool,
}

impl Default for DesktopPrefs {
    fn default() -> Self {
        DesktopPrefs { widgets: true, characters: true, reduce_motion: false }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ShellPrefs {
    pub dock: DockPrefs,
    pub desktop: DesktopPrefs,
}

pub const DOCK_MIN: u32 = 36;
pub const DOCK_MAX: u32 = 80;
pub const MAGNIFIED_MAX: u32 = 128;

impl ShellPrefs {
    /// Sizes kept to what the dock can draw.
    pub fn clamped(mut self) -> Self {
        self.dock.size = self.dock.size.clamp(DOCK_MIN, DOCK_MAX);
        self.dock.magnified_size = self.dock.magnified_size.clamp(self.dock.size, MAGNIFIED_MAX);
        self
    }
}

pub fn path() -> PathBuf {
    store::config_dir().join("shell.json")
}

pub fn load() -> ShellPrefs {
    store::load::<ShellPrefs>(&path()).clamped()
}

pub fn save(p: &ShellPrefs) -> std::io::Result<()> {
    store::save(&path(), p)
}

/// When the file last changed, to notice Settings' changes.
pub fn stamp() -> Option<std::time::SystemTime> {
    std::fs::metadata(path()).and_then(|m| m.modified()).ok()
}
