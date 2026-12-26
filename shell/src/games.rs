//! What Games and the controller's library (kalpa-library) both do: list the
//! installed games, draw their tiles, start them, and remember which were
//! played last.

use crate::{
    apps,
    gamelib::{self, Game, Roots},
    store, GameTile,
};
use slint::Image;
use std::path::PathBuf;

const TINTS: [u32; 7] = [0x2F6B4F, 0x2E5E8C, 0x7A4E9C, 0xB9603D, 0x3B2F52, 0x6F8C6B, 0xC07A57];

pub fn tile(g: &Game) -> GameTile {
    let art = g.art.as_ref().and_then(|p| Image::load_from_path(p).ok());
    let icon = g.icon.as_ref().and_then(|p| Image::load_from_path(p).ok());
    let icon = icon.filter(|_| art.is_none());
    let h = g.title.bytes().fold(0u32, |h, b| h.wrapping_mul(31).wrapping_add(b as u32));
    let tint = icon_tint(&icon).unwrap_or_else(|| {
        let t = TINTS[h as usize % TINTS.len()];
        slint::Color::from_rgb_u8((t >> 16) as u8, (t >> 8) as u8, t as u8)
    });
    let initials: String = g.title.split_whitespace().filter_map(|w| w.chars().find(|c| c.is_alphanumeric())).take(2).collect();
    GameTile {
        title: g.title.as_str().into(),
        source: g.source.name().into(),
        has_art: art.is_some(),
        art: art.unwrap_or_default(),
        has_icon: icon.is_some(),
        icon: icon.unwrap_or_default(),
        tint,
        initials: initials.to_uppercase().into(),
    }
}

/// A backdrop for a game that has only an icon: the icon's own colour,
/// a shade darker so the icon stands out on it.
fn icon_tint(icon: &Option<Image>) -> Option<slint::Color> {
    let px = icon.as_ref()?.to_rgba8()?;
    let (mut r, mut g, mut b, mut n) = (0u64, 0u64, 0u64, 0u64);
    for p in px.as_slice() {
        let a = p.a as u64;
        // Skip the near-white and near-black of outlines and highlights.
        let (hi, lo) = (p.r.max(p.g).max(p.b), p.r.min(p.g).min(p.b));
        if a < 128 || hi < 30 || lo > 230 {
            continue;
        }
        r += p.r as u64 * a;
        g += p.g as u64 * a;
        b += p.b as u64 * a;
        n += a;
    }
    (n > 0).then(|| {
        let f = |c: u64| ((c / n) as f32 * 0.78) as u8;
        slint::Color::from_rgb_u8(f(r), f(g), f(b))
    })
}

fn desktop_entries() -> Vec<gamelib::Entry> {
    apps::load()
        .iter()
        .map(|d| gamelib::Entry { id: d.id.clone(), name: d.name.clone(), command: apps::command(d), categories: d.categories.clone(), icon: d.icon.clone() })
        .collect()
}

fn on_path(cmd: &str) -> bool {
    std::env::var_os("PATH").is_some_and(|p| std::env::split_paths(&p).any(|d| d.join(cmd).is_file()))
}

/// Every store's games, and the stores themselves. Asking Lutris takes a
/// moment: call this on a thread.
pub fn installed() -> (Vec<Game>, Vec<gamelib::Entry>) {
    let desktop = desktop_entries();
    let lutris = on_path("lutris")
        .then(|| std::process::Command::new("lutris").args(["--list-games", "--installed", "--json"]).stderr(std::process::Stdio::null()).output().ok())
        .flatten()
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned());
    let games = gamelib::scan(&Roots::from_env(), &desktop, lutris.as_deref());
    let launchers = gamelib::launchers(&desktop);
    (games, launchers)
}

pub fn start(argv: &[String]) -> bool {
    let Some((cmd, args)) = argv.split_first() else { return false };
    match std::process::Command::new(cmd).args(args).stdin(std::process::Stdio::null()).spawn() {
        Ok(mut child) => {
            // Reaped when it ends, so finished games leave nothing behind.
            std::thread::spawn(move || child.wait());
            true
        }
        Err(e) => {
            eprintln!("kalpa: couldn't start {cmd}: {e}");
            false
        }
    }
}

fn games_file() -> PathBuf {
    store::data_dir().join("games.json")
}

/// Game id and when it was last started, in seconds since 1970. The file is
/// the Games app's, which keeps its chess game there too.
pub fn played() -> Vec<(String, u64)> {
    let all: serde_json::Value = store::load(&games_file());
    all.get("played").and_then(|p| serde_json::from_value(p.clone()).ok()).unwrap_or_default()
}

pub fn mark_played(id: &str, now: u64) -> std::io::Result<()> {
    let mut played = played();
    played.retain(|(g, _)| g != id);
    played.push((id.into(), now));
    let mut all: serde_json::Value = store::load(&games_file());
    if !all.is_object() {
        all = serde_json::json!({});
    }
    all["played"] = serde_json::to_value(played)?;
    store::save(&games_file(), &all)
}
