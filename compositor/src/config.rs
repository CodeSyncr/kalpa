//! `compositor.toml`: keyboard, scale, what to start, and key bindings.
//!
//! Looked up in `$XDG_CONFIG_HOME/kalpa/`, then `/etc/kalpa/`, then
//! `/usr/share/kalpa/`; the first file found wins. Every field has a default,
//! so an empty file (or none) gives the stock Kalpa session.

use serde::Deserialize;
use smithay::input::keyboard::{xkb, Keysym, ModifiersState};
use std::path::PathBuf;

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct Config {
    /// Output scale (1.0, 1.25, 1.5, 2.0 ...); 0, the default, picks one from
    /// the screen's pixel density. `KALPA_SCALE` overrides it.
    pub scale: f64,
    /// "WIDTHxHEIGHT" to use that mode instead of the screen's preferred one
    /// (a VM whose window keeps suggesting sizes, a monitor that lies).
    /// `KALPA_MODE` overrides it.
    pub mode: String,
    /// Commands run once the compositor is up (the shell, mostly).
    pub autostart: Vec<String>,
    pub terminal: String,
    pub launcher: String,
    /// Start in Game Mode (`--game-mode` does too).
    pub game_mode: bool,
    /// Let a full-screen game with vsync off show frames in the middle of a
    /// refresh, where the GPU can.
    pub tearing: bool,
    /// What Game Mode opens when nothing else is running.
    pub game_library: String,
    /// The Quick Access overlay: power, frame limit, brightness.
    pub quick_access: String,
    pub keyboard: Keyboard,
    /// Extra bindings, added after (and so winning over) the defaults.
    pub bind: Vec<BindConfig>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct Keyboard {
    pub layout: String,
    pub variant: String,
    pub options: Option<String>,
    pub repeat_delay: i32,
    pub repeat_rate: i32,
}

#[derive(Debug, Clone, Deserialize)]
pub struct BindConfig {
    /// "Super+Shift+Return": modifiers, then one key name (xkb keysym name).
    pub keys: String,
    /// spawn | launcher | terminal | close | minimize | maximize |
    /// snap-left | snap-right | snap-up | snap-down | space-N | move-to-space-N |
    /// space-prev | space-next | frame-timing | game-mode | library | quick-access | cycle | quit
    pub action: String,
    #[serde(default)]
    pub command: Option<String>,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            scale: 0.0,
            mode: String::new(),
            autostart: vec!["kalpa-shell".into()],
            terminal: "foot".into(),
            launcher: "kalpa-launcher".into(),
            game_mode: false,
            tearing: true,
            game_library: "kalpa-library".into(),
            quick_access: "kalpa-quick".into(),
            keyboard: Keyboard::default(),
            bind: Vec::new(),
        }
    }
}

impl Default for Keyboard {
    fn default() -> Self {
        Keyboard { layout: "us".into(), variant: String::new(), options: None, repeat_delay: 300, repeat_rate: 30 }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    Spawn(String),
    Launcher,
    Terminal,
    Close,
    Minimize,
    Maximize,
    /// Full screen on or off, like the title bar's third button.
    Fullscreen,
    SnapLeft,
    SnapRight,
    /// Super+Up / Super+Down: through quarters, maximized, restored, minimized.
    SnapUp,
    SnapDown,
    /// Show space N (0-based).
    Space(usize),
    /// Send the focused window to space N.
    MoveToSpace(usize),
    SpacePrev,
    SpaceNext,
    /// The frame-timing overlay (and log), on or off.
    FrameTiming,
    /// Game Mode on or off.
    GameMode,
    /// The game library, or back from it to the game; from the desktop, Game Mode.
    Library,
    /// The Quick Access overlay, open or closed.
    Quick,
    Cycle,
    Quit,
    Vt(i32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Mods {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub logo: bool,
}

impl Mods {
    pub fn from_state(m: &ModifiersState) -> Mods {
        Mods { ctrl: m.ctrl, alt: m.alt, shift: m.shift, logo: m.logo }
    }
}

#[derive(Debug, Clone)]
pub struct Bind {
    pub mods: Mods,
    pub key: Keysym,
    pub action: Action,
}

impl Config {
    pub fn load() -> Config {
        let mut dirs: Vec<PathBuf> = Vec::new();
        if let Some(x) = std::env::var_os("XDG_CONFIG_HOME") {
            dirs.push(PathBuf::from(x).join("kalpa"));
        } else if let Some(h) = std::env::var_os("HOME") {
            dirs.push(PathBuf::from(h).join(".config/kalpa"));
        }
        dirs.push("/etc/kalpa".into());
        dirs.push("/usr/share/kalpa".into());
        let mut cfg = Config::default();
        for d in dirs {
            let p = d.join("compositor.toml");
            if let Ok(text) = std::fs::read_to_string(&p) {
                match toml::from_str::<Config>(&text) {
                    Ok(c) => {
                        tracing::info!("config: {}", p.display());
                        cfg = c;
                    }
                    Err(e) => tracing::warn!("config {}: {e}; using defaults", p.display()),
                }
                break;
            }
        }
        if let Some(s) = std::env::var("KALPA_SCALE").ok().and_then(|s| s.parse::<f64>().ok()) {
            cfg.scale = s;
        }
        if cfg.scale > 0.0 {
            cfg.scale = cfg.scale.clamp(0.5, 4.0);
        }
        if let Ok(m) = std::env::var("KALPA_MODE") {
            cfg.mode = m;
        }
        cfg
    }

    /// The pinned mode's size, if `mode` names one.
    pub fn mode_size(&self) -> Option<(u16, u16)> {
        let (w, h) = self.mode.trim().split_once('x')?;
        Some((w.trim().parse().ok()?, h.trim().parse().ok()?))
    }

    /// The default bindings, then the configured ones.
    pub fn binds(&self) -> Vec<Bind> {
        let mut out = Vec::new();
        let defaults: &[(&str, Action)] = &[
            ("Super+space", Action::Launcher),
            // On a Mac keyboard in a VM, Cmd+Space never arrives (Spotlight
            // has it); Option+Space does.
            ("Alt+space", Action::Launcher),
            ("Super+Return", Action::Terminal),
            ("Super+q", Action::Close),
            ("Super+m", Action::Minimize),
            // Ctrl+Cmd+F, as on a Mac.
            ("Ctrl+Super+f", Action::Fullscreen),
            ("Super+Up", Action::SnapUp),
            ("Super+Down", Action::SnapDown),
            ("Super+Left", Action::SnapLeft),
            ("Super+Right", Action::SnapRight),
            ("Ctrl+Super+Left", Action::SpacePrev),
            ("Ctrl+Super+Right", Action::SpaceNext),
            ("Super+Shift+t", Action::FrameTiming),
            ("Super+Shift+g", Action::GameMode),
            // The Steam Deck's Steam button and its like, from kalpa-pad.
            ("XF86Launch5", Action::Library),
            // The button with the dots, and its like.
            ("XF86Launch6", Action::Quick),
            ("Alt+Tab", Action::Cycle),
            ("Super+Tab", Action::Cycle),
            ("Ctrl+Alt+BackSpace", Action::Quit),
        ];
        for (keys, action) in defaults {
            if let Some((mods, key)) = parse_keys(keys) {
                out.push(Bind { mods, key, action: action.clone() });
            }
        }
        for n in 0..crate::wm::SPACES {
            if let Some((mods, key)) = parse_keys(&format!("Super+{}", n + 1)) {
                out.push(Bind { mods, key, action: Action::Space(n) });
            }
            if let Some((mods, key)) = parse_keys(&format!("Super+Shift+{}", n + 1)) {
                out.push(Bind { mods, key, action: Action::MoveToSpace(n) });
            }
        }
        for vt in 1..=12 {
            if let Some((mods, key)) = parse_keys(&format!("Ctrl+Alt+XF86Switch_VT_{vt}")) {
                out.push(Bind { mods, key, action: Action::Vt(vt) });
            }
        }
        // shortcuts.toml (the Shortcuts app's file) last, so it wins.
        let user = Shortcuts::load();
        for b in self.bind.iter().chain(user.bind.iter()) {
            let action = match (b.action.as_str(), &b.command) {
                ("spawn", Some(c)) => Action::Spawn(c.clone()),
                ("launcher", _) => Action::Launcher,
                ("terminal", _) => Action::Terminal,
                ("close", _) => Action::Close,
                ("minimize", _) => Action::Minimize,
                ("maximize", _) => Action::Maximize,
                ("fullscreen", _) => Action::Fullscreen,
                ("snap-left", _) => Action::SnapLeft,
                ("snap-right", _) => Action::SnapRight,
                ("snap-up", _) => Action::SnapUp,
                ("snap-down", _) => Action::SnapDown,
                ("space-prev", _) => Action::SpacePrev,
                ("space-next", _) => Action::SpaceNext,
                ("frame-timing", _) => Action::FrameTiming,
                ("game-mode", _) => Action::GameMode,
                ("library", _) => Action::Library,
                ("quick-access", _) => Action::Quick,
                (a, _) if space_number(a, "space-").is_some() => Action::Space(space_number(a, "space-").unwrap()),
                (a, _) if space_number(a, "move-to-space-").is_some() => {
                    Action::MoveToSpace(space_number(a, "move-to-space-").unwrap())
                }
                ("cycle", _) => Action::Cycle,
                ("quit", _) => Action::Quit,
                (a, _) => {
                    tracing::warn!("bind {}: unknown action {a}", b.keys);
                    continue;
                }
            };
            match parse_keys(&b.keys) {
                Some((mods, key)) => out.push(Bind { mods, key, action }),
                None => tracing::warn!("bind {}: can't parse the keys", b.keys),
            }
        }
        out
    }
}

/// `shortcuts.toml`, next to the user's `compositor.toml`: only `[[bind]]`
/// entries, written by the Shortcuts app. Separate so that adding a shortcut
/// never stops the system's `compositor.toml` from applying. Reloaded when it
/// changes (see `Kalpa::reload_shortcuts`).
#[derive(Debug, Default, Deserialize)]
pub struct Shortcuts {
    #[serde(default)]
    pub bind: Vec<BindConfig>,
}

impl Shortcuts {
    pub fn path() -> Option<PathBuf> {
        if let Some(x) = std::env::var_os("XDG_CONFIG_HOME") {
            return Some(PathBuf::from(x).join("kalpa/shortcuts.toml"));
        }
        std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config/kalpa/shortcuts.toml"))
    }

    /// When the file last changed; None if there is none.
    pub fn modified() -> Option<std::time::SystemTime> {
        std::fs::metadata(Self::path()?).ok()?.modified().ok()
    }

    pub fn load() -> Shortcuts {
        let Some(p) = Self::path() else { return Shortcuts::default() };
        let Ok(text) = std::fs::read_to_string(&p) else { return Shortcuts::default() };
        match toml::from_str::<Shortcuts>(&text) {
            Ok(s) => s,
            Err(e) => {
                tracing::warn!("shortcuts {}: {e}; ignoring it", p.display());
                Shortcuts::default()
            }
        }
    }
}

/// "space-2" → Some(1): spaces are 1-based in the config.
fn space_number(action: &str, prefix: &str) -> Option<usize> {
    let n: usize = action.strip_prefix(prefix)?.parse().ok()?;
    (1..=crate::wm::SPACES).contains(&n).then(|| n - 1)
}

/// "Super+Shift+q" → modifiers and the key's keysym (lower case).
pub fn parse_keys(s: &str) -> Option<(Mods, Keysym)> {
    let mut mods = Mods::default();
    let parts: Vec<&str> = s.split('+').map(str::trim).collect();
    let (key, mod_names) = parts.split_last()?;
    for m in mod_names {
        match m.to_ascii_lowercase().as_str() {
            "super" | "logo" | "mod4" | "win" => mods.logo = true,
            "ctrl" | "control" => mods.ctrl = true,
            "alt" | "mod1" => mods.alt = true,
            "shift" => mods.shift = true,
            _ => return None,
        }
    }
    let sym = xkb::keysym_from_name(key, xkb::KEYSYM_NO_FLAGS);
    let sym = if sym.raw() == 0 { xkb::keysym_from_name(key, xkb::KEYSYM_CASE_INSENSITIVE) } else { sym };
    if sym.raw() == 0 {
        return None;
    }
    Some((mods, lower(sym)))
}

/// Keysyms compare case-insensitively for bindings (Shift+Q gives "Q").
pub fn lower(sym: Keysym) -> Keysym {
    let c = sym.raw();
    if (0x41..=0x5a).contains(&c) {
        Keysym::new(c + 0x20)
    } else {
        sym
    }
}
