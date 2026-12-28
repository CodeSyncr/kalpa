//! The Games app's library: the games installed on this computer, from
//! wherever they came. Each store is read where it keeps its own list of
//! installed games (Steam's app manifests, Heroic's installed.json, Bottles'
//! bottle.yml, RetroArch's playlists, Lutris' list); nothing here starts a
//! store. Windows programs are those kalpa-run has run, and those an installer
//! put into its Start menu. Native games are the desktop entries in the Game category.

use std::{
    os::unix::ffi::OsStringExt,
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Source {
    Native,
    Steam,
    Heroic,
    Lutris,
    Bottles,
    RetroArch,
    Windows,
}

impl Source {
    pub const ALL: [Source; 7] = [Source::Native, Source::Windows, Source::Steam, Source::Heroic, Source::Lutris, Source::Bottles, Source::RetroArch];

    pub fn name(self) -> &'static str {
        match self {
            Source::Native => "Kalpa",
            Source::Steam => "Steam",
            Source::Heroic => "Heroic",
            Source::Lutris => "Lutris",
            Source::Bottles => "Bottles",
            Source::RetroArch => "RetroArch",
            Source::Windows => "Windows",
        }
    }
}

#[derive(Clone, PartialEq, Debug)]
pub struct Game {
    /// Stable across scans: "steam:620", "heroic:legendary:Quail", …
    pub id: String,
    pub title: String,
    pub source: Source,
    /// The command that starts it.
    pub launch: Vec<String>,
    /// Portrait cover art, when the store keeps one.
    pub art: Option<PathBuf>,
    /// A square icon (native games).
    pub icon: Option<PathBuf>,
}

/// A desktop entry, as apps.rs reads it.
#[derive(Clone, Default, Debug)]
pub struct Entry {
    pub id: String,
    pub name: String,
    /// The command line, field codes removed.
    pub command: String,
    pub categories: String,
    pub icon: String,
}

/// Where to look: the user's home and the data directories (XDG).
#[derive(Clone, Debug)]
pub struct Roots {
    pub home: PathBuf,
    pub data_dirs: Vec<PathBuf>,
}

impl Roots {
    pub fn from_env() -> Roots {
        let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| "/".into());
        let sys = std::env::var("XDG_DATA_DIRS").unwrap_or_else(|_| "/usr/local/share:/usr/share".into());
        let mut data_dirs: Vec<PathBuf> = sys.split(':').filter(|d| !d.is_empty()).map(PathBuf::from).collect();
        data_dirs.push("/var/lib/flatpak/exports/share".into());
        data_dirs.push(home.join(".local/share/flatpak/exports/share"));
        Roots { home, data_dirs }
    }
}

/// Every installed game: the stores', then the native ones that aren't a
/// store's shortcut; sorted by title.
pub fn scan(roots: &Roots, desktop: &[Entry], lutris_json: Option<&str>) -> Vec<Game> {
    let mut games = Vec::new();
    games.extend(steam(roots));
    games.extend(heroic(roots));
    if let Some(j) = lutris_json {
        games.extend(lutris(roots, j));
    }
    games.extend(bottles(roots));
    games.extend(retroarch(roots));
    games.extend(windows(roots));
    games.extend(native(roots, desktop));
    let mut seen = std::collections::HashSet::new();
    games.retain(|g| seen.insert(g.id.clone()));
    games.sort_by_key(|g| g.title.to_lowercase());
    games
}

/// The stores themselves, when installed (their own desktop entries), so the
/// library can offer to open them.
pub fn launchers(desktop: &[Entry]) -> Vec<Entry> {
    desktop.iter().filter(|e| launcher_id(&e.id)).cloned().collect()
}

fn launcher_id(id: &str) -> bool {
    const IDS: &[&str] = &[
        "steam",
        "com.valvesoftware.steam",
        "heroic",
        "com.heroicgameslauncher.hgl",
        "net.lutris.lutris",
        "lutris",
        "com.usebottles.bottles",
        "org.libretro.retroarch",
        "retroarch",
    ];
    IDS.contains(&id.to_lowercase().as_str())
}

fn dirs_that_exist(v: Vec<PathBuf>) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    for d in v {
        let real = std::fs::canonicalize(&d).unwrap_or(d);
        if real.is_dir() && !out.contains(&real) {
            out.push(real);
        }
    }
    out
}

fn read(p: &Path) -> Option<String> {
    std::fs::read_to_string(p).ok()
}

// ------------------------------------------------------------------ Steam

/// `"key"  "value"` pairs of a Valve KeyValues file, in order, at any depth.
fn vdf_pairs(text: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for line in text.lines() {
        let mut quoted = Vec::new();
        let mut rest = line.trim();
        while let Some(start) = rest.find('"') {
            let after = &rest[start + 1..];
            let mut end = None;
            let mut escaped = false;
            for (i, c) in after.char_indices() {
                if escaped {
                    escaped = false;
                } else if c == '\\' {
                    escaped = true;
                } else if c == '"' {
                    end = Some(i);
                    break;
                }
            }
            let Some(end) = end else { break };
            quoted.push(after[..end].replace("\\\\", "\\").replace("\\\"", "\""));
            rest = &after[end + 1..];
        }
        if quoted.len() == 2 {
            out.push((quoted[0].to_lowercase(), quoted[1].clone()));
        }
    }
    out
}

/// Steam's own tools that it installs as apps.
fn steam_tool(appid: &str, name: &str) -> bool {
    matches!(appid, "228980" | "1070560" | "1391110" | "1628350" | "1493710" | "1826330" | "2180100")
        || name.starts_with("Proton")
        || name.starts_with("Steam Linux Runtime")
        || name.starts_with("Steamworks")
        || name.starts_with("SteamVR")
}

fn steam(roots: &Roots) -> Vec<Game> {
    let h = &roots.home;
    let mut games = Vec::new();
    let installs = [
        (h.join(".local/share/Steam"), false),
        (h.join(".steam/steam"), false),
        (h.join(".var/app/com.valvesoftware.Steam/.local/share/Steam"), true),
    ];
    let mut done: Vec<PathBuf> = Vec::new();
    for (root, flatpak) in installs {
        let Some(root) = dirs_that_exist(vec![root]).pop() else { continue };
        if done.contains(&root) {
            continue;
        }
        done.push(root.clone());
        let mut libraries = vec![root.clone()];
        if let Some(text) = read(&root.join("steamapps/libraryfolders.vdf")) {
            libraries.extend(vdf_pairs(&text).into_iter().filter(|(k, _)| k == "path").map(|(_, v)| PathBuf::from(v)));
        }
        for lib in dirs_that_exist(libraries) {
            let Ok(rd) = std::fs::read_dir(lib.join("steamapps")) else { continue };
            let mut manifests: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
            manifests.sort();
            for m in manifests {
                let is_manifest = m.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("appmanifest_") && n.ends_with(".acf"));
                if !is_manifest {
                    continue;
                }
                let Some(text) = read(&m) else { continue };
                let pairs = vdf_pairs(&text);
                let get = |k: &str| pairs.iter().find(|(key, _)| key == k).map(|(_, v)| v.clone());
                let (Some(appid), Some(name)) = (get("appid"), get("name")) else { continue };
                if steam_tool(&appid, &name) {
                    continue;
                }
                let url = format!("steam://rungameid/{appid}");
                let launch = if flatpak { vec!["flatpak".into(), "run".into(), "com.valvesoftware.Steam".into(), url] } else { vec!["steam".into(), url] };
                games.push(Game { id: format!("steam:{appid}"), title: name, source: Source::Steam, launch, art: steam_art(&root, &appid), icon: None });
            }
        }
    }
    games
}

/// The tall cover Steam keeps for its library: `<id>_library_600x900.jpg`,
/// or (newer) `<id>/library_600x900.jpg`, maybe a folder further down.
fn steam_art(root: &Path, appid: &str) -> Option<PathBuf> {
    let cache = root.join("appcache/librarycache");
    let old = cache.join(format!("{appid}_library_600x900.jpg"));
    if old.is_file() {
        return Some(old);
    }
    let dir = cache.join(appid);
    let direct = dir.join("library_600x900.jpg");
    if direct.is_file() {
        return Some(direct);
    }
    std::fs::read_dir(&dir).ok()?.flatten().map(|e| e.path().join("library_600x900.jpg")).find(|p| p.is_file())
}

// ----------------------------------------------------------------- Heroic

fn heroic(roots: &Roots) -> Vec<Game> {
    let h = &roots.home;
    let mut games = Vec::new();
    for root in dirs_that_exist(vec![h.join(".config/heroic"), h.join(".var/app/com.heroicgameslauncher.hgl/config/heroic")]) {
        let launch = |runner: &str, app: &str| vec!["xdg-open".to_string(), format!("heroic://launch/{runner}/{app}")];
        // Epic, through legendary: appName → { title, is_dlc }.
        if let Some(v) = read(&root.join("legendaryConfig/legendary/installed.json")).and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok()) {
            if let Some(map) = v.as_object() {
                for (app, g) in map {
                    if g.get("is_dlc").and_then(|d| d.as_bool()) == Some(true) {
                        continue;
                    }
                    let title = g.get("title").and_then(|t| t.as_str()).unwrap_or(app).to_string();
                    games.push(Game { id: format!("heroic:legendary:{app}"), title, source: Source::Heroic, launch: launch("legendary", app), art: None, icon: None });
                }
            }
        }
        // GOG: installed.json names them; the library caches have titles.
        let mut gog_titles = std::collections::HashMap::new();
        for lib in ["store_cache/gog_library.json", "gog_store/library.json"] {
            if let Some(v) = read(&root.join(lib)).and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok()) {
                for g in v.get("games").and_then(|g| g.as_array()).into_iter().flatten() {
                    if let (Some(a), Some(t)) = (g.get("app_name").and_then(|x| x.as_str()), g.get("title").and_then(|x| x.as_str())) {
                        gog_titles.insert(a.to_string(), t.to_string());
                    }
                }
            }
        }
        if let Some(v) = read(&root.join("gog_store/installed.json")).and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok()) {
            for g in v.get("installed").and_then(|g| g.as_array()).into_iter().flatten() {
                let Some(app) = g.get("appName").and_then(|a| a.as_str()) else { continue };
                let title = gog_titles.get(app).cloned().unwrap_or_else(|| app.to_string());
                games.push(Game { id: format!("heroic:gog:{app}"), title, source: Source::Heroic, launch: launch("gog", app), art: None, icon: None });
            }
        }
        // Games added by hand.
        if let Some(v) = read(&root.join("sideload_apps/library.json")).and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok()) {
            for g in v.get("games").and_then(|g| g.as_array()).into_iter().flatten() {
                if g.get("is_installed").and_then(|i| i.as_bool()) == Some(false) {
                    continue;
                }
                let Some(app) = g.get("app_name").and_then(|a| a.as_str()) else { continue };
                let title = g.get("title").and_then(|t| t.as_str()).unwrap_or(app).to_string();
                games.push(Game { id: format!("heroic:sideload:{app}"), title, source: Source::Heroic, launch: launch("sideload", app), art: None, icon: None });
            }
        }
    }
    games
}

// ----------------------------------------------------------------- Lutris

/// From `lutris --list-games --installed --json` (Lutris keeps its list in
/// SQLite; asking it is simpler than reading that).
pub fn lutris(roots: &Roots, json: &str) -> Vec<Game> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(json) else { return Vec::new() };
    let h = &roots.home;
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(|g| {
            let id = g.get("id")?.as_i64()?;
            let title = g.get("name")?.as_str()?.to_string();
            let slug = g.get("slug").and_then(|s| s.as_str()).unwrap_or_default();
            let art = [h.join(format!(".cache/lutris/coverart/{slug}.jpg")), h.join(format!(".local/share/lutris/coverart/{slug}.jpg"))]
                .into_iter()
                .find(|p| !slug.is_empty() && p.is_file());
            Some(Game {
                id: format!("lutris:{id}"),
                title,
                source: Source::Lutris,
                launch: vec!["lutris".into(), format!("lutris:rungameid/{id}")],
                art,
                icon: None,
            })
        })
        .collect()
}

// ---------------------------------------------------------------- Bottles

/// The programs added to each bottle (bottle.yml's External_Programs).
fn bottles(roots: &Roots) -> Vec<Game> {
    let h = &roots.home;
    let mut games = Vec::new();
    for (root, flatpak) in [(h.join(".local/share/bottles/bottles"), false), (h.join(".var/app/com.usebottles.bottles/data/bottles/bottles"), true)] {
        let Ok(rd) = std::fs::read_dir(&root) else { continue };
        let mut dirs: Vec<PathBuf> = rd.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
        dirs.sort();
        for dir in dirs {
            let Some(text) = read(&dir.join("bottle.yml")) else { continue };
            let bottle = yaml_top(&text, "Name").unwrap_or_else(|| dir.file_name().unwrap_or_default().to_string_lossy().into_owned());
            for name in bottle_programs(&text) {
                let mut launch: Vec<String> =
                    if flatpak { vec!["flatpak".into(), "run".into(), "--command=bottles-cli".into(), "com.usebottles.bottles".into()] } else { vec!["bottles-cli".into()] };
                launch.extend(["run".into(), "-b".into(), bottle.clone(), "-p".into(), name.clone()]);
                games.push(Game { id: format!("bottles:{bottle}:{name}"), title: name, source: Source::Bottles, launch, art: None, icon: None });
            }
        }
    }
    games
}

fn unquote(v: &str) -> String {
    let v = v.trim();
    v.strip_prefix('\'').and_then(|x| x.strip_suffix('\'')).or_else(|| v.strip_prefix('"').and_then(|x| x.strip_suffix('"'))).unwrap_or(v).to_string()
}

/// A top-level `Key: value` of a YAML file.
fn yaml_top(text: &str, key: &str) -> Option<String> {
    text.lines().find_map(|l| l.strip_prefix(key)?.strip_prefix(':').map(unquote)).filter(|v| !v.is_empty())
}

/// The `name:` of each program under `External_Programs:` (a map of maps).
fn bottle_programs(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut inside = false;
    let mut indent = None;
    for line in text.lines() {
        if line.trim().is_empty() {
            continue;
        }
        let depth = line.len() - line.trim_start().len();
        if depth == 0 {
            inside = line.trim_end() == "External_Programs:";
            indent = None;
            continue;
        }
        if !inside {
            continue;
        }
        // The program's id is one level in; its fields one further.
        let first = *indent.get_or_insert(depth);
        if depth > first {
            if let Some(v) = line.trim().strip_prefix("name:") {
                let v = unquote(v);
                if !v.is_empty() {
                    out.push(v);
                }
            }
        }
    }
    out
}

// -------------------------------------------------------------- RetroArch

fn retroarch(roots: &Roots) -> Vec<Game> {
    let h = &roots.home;
    let mut games = Vec::new();
    for (root, flatpak) in [(h.join(".config/retroarch"), false), (h.join(".var/app/org.libretro.RetroArch/config/retroarch"), true)] {
        let Ok(rd) = std::fs::read_dir(root.join("playlists")) else { continue };
        let mut lists: Vec<PathBuf> = rd.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "lpl")).collect();
        lists.sort();
        for list in lists {
            let system = list.file_stem().unwrap_or_default().to_string_lossy().into_owned();
            let Some(v) = read(&list).and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok()) else { continue };
            for item in v.get("items").and_then(|i| i.as_array()).into_iter().flatten() {
                let Some(path) = item.get("path").and_then(|p| p.as_str()) else { continue };
                let label = item.get("label").and_then(|l| l.as_str()).filter(|l| !l.is_empty()).map(str::to_string).unwrap_or_else(|| {
                    Path::new(path).file_stem().unwrap_or_default().to_string_lossy().into_owned()
                });
                let core = item.get("core_path").and_then(|c| c.as_str()).filter(|c| !c.is_empty() && *c != "DETECT");
                let mut launch: Vec<String> = if flatpak { vec!["flatpak".into(), "run".into(), "org.libretro.RetroArch".into()] } else { vec!["retroarch".into()] };
                if let Some(c) = core {
                    launch.extend(["-L".into(), c.into()]);
                }
                launch.push(path.into());
                // Boxart is named after the label, with characters files
                // can't have made "_".
                let safe: String = label.chars().map(|c| if "&*/:`<>?\\|".contains(c) { '_' } else { c }).collect();
                let art = root.join("thumbnails").join(&system).join("Named_Boxarts").join(format!("{safe}.png"));
                games.push(Game {
                    id: format!("retroarch:{system}:{path}"),
                    title: label,
                    source: Source::RetroArch,
                    launch,
                    art: art.is_file().then_some(art),
                    icon: None,
                });
            }
        }
    }
    games
}

// ---------------------------------------------------------------- Windows

/// What Kalpa Proton has set up, a prefix each (proton/kalpa-run). An
/// installer's prefix has the programs of its Start menu and desktop; any other
/// has the one program it was made for.
fn windows(roots: &Roots) -> Vec<Game> {
    let Ok(rd) = std::fs::read_dir(roots.home.join(".kalpa/pfx")) else { return Vec::new() };
    let mut dirs: Vec<PathBuf> = rd.flatten().map(|e| e.path()).filter(|p| p.join("kalpa.version").is_file()).collect();
    dirs.sort();
    let mut games = Vec::new();
    for dir in dirs {
        let Some(id) = dir.file_name().and_then(|n| n.to_str()) else { continue };
        let game = |id: String, title: String, exe: &Path| Game {
            id,
            title,
            source: Source::Windows,
            launch: vec!["kalpa-run".into(), "--".into(), exe.to_string_lossy().into_owned()],
            art: None,
            icon: None,
        };
        let before = games.len();
        for (title, exe) in shortcuts(&dir) {
            // The name kalpa-run gives it too (prefix.rs, game).
            let stem = exe.file_stem().unwrap_or_default().to_string_lossy().to_lowercase();
            games.push(game(format!("kalpa:{id}:{stem}"), title, &exe));
        }
        if games.len() > before {
            continue;
        }
        let Ok(exe) = std::fs::read(dir.join("kalpa.program")).map(|b| PathBuf::from(std::ffi::OsString::from_vec(b))) else { continue };
        // An installer that left nothing behind isn't a game.
        let stem = exe.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        let is = |words: &[&str]| words.iter().any(|w| stem.to_lowercase().contains(w));
        if !exe.is_file() || !exe.extension().is_some_and(|x| x.eq_ignore_ascii_case("exe")) || is(&["setup", "install"]) {
            continue;
        }
        // "game.exe" says less than its folder.
        let vague = ["game", "launcher", "start", "run", "play", "main"].contains(&stem.to_lowercase().as_str());
        let folder = exe.parent().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned());
        games.push(game(format!("kalpa:{id}"), folder.filter(|_| vague).unwrap_or(stem), &exe));
    }
    games
}

/// The programs a prefix's Start menu and desktop point to: their names there,
/// and where they are. Not uninstallers, documents or web pages.
fn shortcuts(prefix: &Path) -> Vec<(String, PathBuf)> {
    let c = prefix.join("drive_c");
    let mut places = vec![c.join("ProgramData/Microsoft/Windows/Start Menu/Programs"), c.join("users/Public/Desktop")];
    for user in std::fs::read_dir(c.join("users")).into_iter().flatten().flatten().map(|e| e.path()) {
        places.push(user.join("AppData/Roaming/Microsoft/Windows/Start Menu/Programs"));
        places.push(user.join("Desktop"));
    }
    let mut files = Vec::new();
    for p in places {
        links_in(&p, 4, &mut files);
    }
    let mut out: Vec<(String, PathBuf)> = Vec::new();
    for f in files {
        let title = f.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        let Some(exe) = std::fs::read(&f).ok().and_then(|b| lnk_target(&b)).and_then(|t| on_disk(&c, &t)) else { continue };
        let name = exe.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
        if !name.ends_with(".exe") || name.contains("unins") || title.to_lowercase().contains("uninstall") || out.iter().any(|(_, e)| *e == exe) {
            continue;
        }
        // Windows' own programs aren't what was installed.
        if exe.starts_with(c.join("windows")) {
            continue;
        }
        out.push((title, exe));
    }
    out
}

fn links_in(dir: &Path, depth: u8, out: &mut Vec<PathBuf>) {
    let mut here: Vec<PathBuf> = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).collect();
    here.sort();
    for p in here {
        // Not through links: a prefix may point anywhere.
        let Ok(m) = p.symlink_metadata() else { continue };
        if m.is_dir() && depth > 0 {
            links_in(&p, depth - 1, out);
        } else if m.is_file() && m.len() < 1 << 20 && p.extension().is_some_and(|x| x.eq_ignore_ascii_case("lnk")) {
            out.push(p);
        }
    }
}

/// Where a Windows shortcut points, as `C:\Games\River.exe` ([MS-SHLLINK]: the
/// local path of its LinkInfo).
fn lnk_target(b: &[u8]) -> Option<String> {
    let u16_at = |at: usize| Some(u16::from_le_bytes(b.get(at..at.checked_add(2)?)?.try_into().ok()?) as usize);
    let u32_at = |at: usize| Some(u32::from_le_bytes(b.get(at..at.checked_add(4)?)?.try_into().ok()?) as usize);
    if u32_at(0)? != 0x4C || u16_at(4)? != 0x1401 {
        return None;
    }
    let flags = u32_at(20)?;
    let mut info = 0x4C;
    if flags & 1 != 0 {
        info += 2 + u16_at(info)?;
    }
    // LinkInfo, with a path on this computer
    if flags & 2 == 0 || u32_at(info + 8)? & 1 == 0 {
        return None;
    }
    if u32_at(info + 4)? >= 0x24 {
        let at = info.checked_add(u32_at(info + 28)?)?;
        let wide: Vec<u16> = b.get(at..)?.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|c| *c != 0).collect();
        return String::from_utf16(&wide).ok();
    }
    let at = info.checked_add(u32_at(info + 16)?)?;
    let text = b.get(at..)?.split(|c| *c == 0).next()?;
    String::from_utf8(text.to_vec()).ok()
}

/// A `C:\` path in the prefix's C: drive. Windows doesn't mind the case of
/// letters; the file system does.
fn on_disk(c: &Path, target: &str) -> Option<PathBuf> {
    let rest = target.strip_prefix("C:\\").or_else(|| target.strip_prefix("c:\\"))?;
    let mut at = c.to_path_buf();
    for part in rest.split('\\').filter(|p| !p.is_empty()) {
        if part == ".." || part == "." || part.contains('/') {
            return None;
        }
        let names: Vec<_> = std::fs::read_dir(&at).ok()?.flatten().map(|e| e.file_name()).collect();
        let same = |n: &&std::ffi::OsString| n.to_string_lossy().to_lowercase() == part.to_lowercase();
        at = at.join(names.iter().find(|n| *n == part).or_else(|| names.iter().find(same))?);
    }
    at.is_file().then_some(at)
}

// ----------------------------------------------------------------- native

fn native(roots: &Roots, desktop: &[Entry]) -> Vec<Game> {
    desktop
        .iter()
        .filter(|e| e.categories.split(';').any(|c| c.trim() == "Game"))
        .filter(|e| !launcher_id(&e.id) && e.id != "org.kalpa.games")
        // A store's shortcut to one of its games: the store's entry has it.
        .filter(|e| !["steam://rungameid", "heroic://launch", "lutris:rungameid"].iter().any(|u| e.command.contains(u)))
        .map(|e| Game {
            id: format!("desktop:{}", e.id),
            title: e.name.clone(),
            source: Source::Native,
            launch: vec!["sh".into(), "-c".into(), e.command.clone()],
            art: None,
            icon: icon(roots, &e.icon),
        })
        .collect()
}

/// A PNG for an icon name: the biggest in the hicolor theme, else pixmaps.
pub fn icon(roots: &Roots, name: &str) -> Option<PathBuf> {
    if name.is_empty() {
        return None;
    }
    let p = Path::new(name);
    if p.is_absolute() {
        return p.is_file().then(|| p.to_path_buf());
    }
    let mut bases = vec![roots.home.join(".local/share/icons")];
    bases.extend(roots.data_dirs.iter().map(|d| d.join("icons")));
    for size in ["512x512", "256x256", "192x192", "128x128", "96x96", "64x64", "48x48"] {
        for b in &bases {
            let f = b.join("hicolor").join(size).join("apps").join(format!("{name}.png"));
            if f.is_file() {
                return Some(f);
            }
        }
    }
    roots.data_dirs.iter().map(|d| d.join("pixmaps").join(format!("{name}.png"))).find(|f| f.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(p: PathBuf, text: &str) {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }

    fn home(name: &str) -> Roots {
        let h = std::env::temp_dir().join(format!("kalpa-gamelib-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&h);
        std::fs::create_dir_all(&h).unwrap();
        Roots { home: h.clone(), data_dirs: vec![h.join("usr/share")] }
    }

    #[test]
    fn steam_games_in_every_library_and_not_its_tools() {
        let r = home("steam");
        let root = r.home.join(".local/share/Steam");
        let second = r.home.join("Games/SteamLibrary");
        write(
            root.join("steamapps/libraryfolders.vdf"),
            &format!("\"libraryfolders\"\n{{\n\t\"0\"\n\t{{\n\t\t\"path\"\t\t\"{}\"\n\t}}\n\t\"1\"\n\t{{\n\t\t\"path\"\t\t\"{}\"\n\t}}\n}}\n", root.display(), second.display()),
        );
        let acf = |id: &str, name: &str| format!("\"AppState\"\n{{\n\t\"appid\"\t\t\"{id}\"\n\t\"name\"\t\t\"{name}\"\n\t\"StateFlags\"\t\t\"4\"\n}}\n");
        write(root.join("steamapps/appmanifest_620.acf"), &acf("620", "Portal 2"));
        write(root.join("steamapps/appmanifest_1493710.acf"), &acf("1493710", "Proton Experimental"));
        write(second.join("steamapps/appmanifest_105600.acf"), &acf("105600", "Terraria"));
        write(root.join("appcache/librarycache/620/abc/library_600x900.jpg"), "jpg");
        write(root.join("appcache/librarycache/105600_library_600x900.jpg"), "jpg");
        // ~/.steam/steam is usually a link to the same place.
        std::fs::create_dir_all(r.home.join(".steam")).unwrap();
        std::os::unix::fs::symlink(&root, r.home.join(".steam/steam")).unwrap();
        let games = scan(&r, &[], None);
        let titles: Vec<_> = games.iter().map(|g| g.title.as_str()).collect();
        assert_eq!(titles, ["Portal 2", "Terraria"]);
        assert_eq!(games[0].launch, ["steam", "steam://rungameid/620"]);
        assert!(games[0].art.as_ref().unwrap().ends_with("620/abc/library_600x900.jpg"));
        assert!(games[1].art.as_ref().unwrap().ends_with("105600_library_600x900.jpg"));
    }

    #[test]
    fn heroic_epic_gog_and_added_by_hand() {
        let r = home("heroic");
        let root = r.home.join(".config/heroic");
        write(
            root.join("legendaryConfig/legendary/installed.json"),
            r#"{"Quail": {"app_name": "Quail", "title": "Hollow Path", "is_dlc": false}, "QuailDLC": {"title": "Hollow Path: More", "is_dlc": true}}"#,
        );
        write(root.join("gog_store/installed.json"), r#"{"installed": [{"appName": "1207658924", "platform": "windows"}]}"#);
        write(root.join("store_cache/gog_library.json"), r#"{"games": [{"app_name": "1207658924", "title": "Old Castle"}]}"#);
        write(root.join("sideload_apps/library.json"), r#"{"games": [{"app_name": "x1", "title": "My Mod", "is_installed": true}]}"#);
        let games = scan(&r, &[], None);
        let got: Vec<_> = games.iter().map(|g| (g.title.as_str(), g.launch[1].as_str())).collect();
        assert_eq!(
            got,
            [("Hollow Path", "heroic://launch/legendary/Quail"), ("My Mod", "heroic://launch/sideload/x1"), ("Old Castle", "heroic://launch/gog/1207658924")]
        );
    }

    #[test]
    fn lutris_bottles_and_retroarch() {
        let r = home("others");
        write(r.home.join(".cache/lutris/coverart/star-field.jpg"), "jpg");
        let l = lutris(&r, r#"[{"id": 7, "slug": "star-field", "name": "Star Field", "runner": "wine"}]"#);
        assert_eq!(l[0].launch, ["lutris", "lutris:rungameid/7"]);
        assert!(l[0].art.is_some());

        write(
            r.home.join(".local/share/bottles/bottles/Gaming/bottle.yml"),
            "Arch: win64\nExternal_Programs:\n  a1b2:\n    executable: game.exe\n    id: a1b2\n    name: 'River Run'\n    path: /home/k/river/game.exe\n  c3d4:\n    name: Tide\nName: Gaming\nRunner: soda\n",
        );
        write(
            r.home.join(".config/retroarch/playlists/Nintendo - Game Boy.lpl"),
            r#"{"version": "1.5", "items": [{"path": "/roms/hero.gb", "label": "Hero: Quest", "core_path": "/cores/gambatte_libretro.so"}]}"#,
        );
        write(r.home.join(".config/retroarch/thumbnails/Nintendo - Game Boy/Named_Boxarts/Hero_ Quest.png"), "png");
        let games = scan(&r, &[], Some(r#"[{"id": 7, "slug": "star-field", "name": "Star Field"}]"#));
        let got: Vec<_> = games.iter().map(|g| (g.title.as_str(), g.source)).collect();
        assert_eq!(got, [("Hero: Quest", Source::RetroArch), ("River Run", Source::Bottles), ("Star Field", Source::Lutris), ("Tide", Source::Bottles)]);
        assert_eq!(games[1].launch, ["bottles-cli", "run", "-b", "Gaming", "-p", "River Run"]);
        assert_eq!(games[0].launch, ["retroarch", "-L", "/cores/gambatte_libretro.so", "/roms/hero.gb"]);
        assert!(games[0].art.is_some(), "boxart named with ':' made '_'");
    }

    /// A shortcut as Wine writes one: an ID list, then LinkInfo with an ANSI path.
    fn lnk(target: &str) -> Vec<u8> {
        let mut b = vec![0u8; 0x4C];
        b[0] = 0x4C;
        b[4..6].copy_from_slice(&[0x01, 0x14]);
        b[20] = 3;
        b.extend([4, 0, 9, 9, 0, 0]);
        let mut info = vec![0u8; 0x1C];
        info[4] = 0x1C;
        info[8] = 1;
        info[16] = 0x1C;
        info.extend(target.as_bytes());
        info.push(0);
        info[0] = info.len() as u8;
        b.extend(info);
        b
    }

    #[test]
    fn windows_programs_that_were_run_or_installed() {
        let r = home("windows");
        let pfx = r.home.join(".kalpa/pfx");
        let made = |id: &str, exe: &str| {
            write(pfx.join(id).join("kalpa.version"), "1");
            write(pfx.join(id).join("kalpa.program"), r.home.join(exe).to_str().unwrap());
            write(r.home.join(exe), "MZ");
        };
        made("tide-1", "Games/Tide.exe");
        made("game-2", "Games/Star Field/game.exe");
        made("setup-3", "Downloads/setup.exe");
        made("setup-4", "Downloads/setup_other.exe");
        // Not finished, so not there
        write(pfx.join("half-5/kalpa.program"), r.home.join("Games/Tide.exe").to_str().unwrap());
        let c = pfx.join("setup-3/drive_c");
        write(c.join("Games/River/River.exe"), "MZ");
        write(c.join("Games/River/unins000.exe"), "MZ");
        write(c.join("windows/notepad.exe"), "MZ");
        let menu = c.join("ProgramData/Microsoft/Windows/Start Menu/Programs/River");
        for (name, to) in [("River Run", r"C:\games\RIVER\river.exe"), ("Uninstall River", r"C:\Games\River\unins000.exe"), ("Notes", r"C:\windows\notepad.exe"), ("Gone", r"C:\Games\gone.exe"), ("Out", r"C:\..\..\kalpa.version")] {
            std::fs::create_dir_all(&menu).unwrap();
            std::fs::write(menu.join(format!("{name}.lnk")), lnk(to)).unwrap();
        }
        std::fs::create_dir_all(c.join("users/Public/Desktop")).unwrap();
        std::fs::write(c.join("users/Public/Desktop/River.lnk"), lnk(r"C:\Games\River\River.exe")).unwrap();
        let games = scan(&r, &[], None);
        let got: Vec<_> = games.iter().map(|g| (g.title.as_str(), g.id.as_str())).collect();
        assert_eq!(got, [("River Run", "kalpa:setup-3:river"), ("Star Field", "kalpa:game-2"), ("Tide", "kalpa:tide-1")]);
        assert_eq!(games[0].launch[0], "kalpa-run");
        assert!(games[0].launch[2].ends_with("drive_c/Games/River/River.exe"));
    }

    #[test]
    fn a_broken_shortcut_is_no_shortcut() {
        let whole = lnk(r"C:\g.exe");
        assert_eq!(lnk_target(&whole).as_deref(), Some(r"C:\g.exe"));
        for n in 0..whole.len() - 7 {
            assert_ne!(lnk_target(&whole[..n]).as_deref(), Some(r"C:\g.exe"));
        }
        let mut far = whole.clone();
        far[0x4C + 6 + 16..0x4C + 6 + 20].copy_from_slice(&[255; 4]);
        assert_eq!(lnk_target(&far), None);
    }

    #[test]
    fn native_games_but_not_stores_or_their_shortcuts() {
        let r = home("native");
        write(r.data_dirs[0].join("icons/hicolor/256x256/apps/org.example.Blocks.png"), "png");
        write(r.data_dirs[0].join("icons/hicolor/48x48/apps/org.example.Blocks.png"), "png");
        let e = |id: &str, name: &str, cmd: &str, cat: &str| Entry { id: id.into(), name: name.into(), command: cmd.into(), categories: cat.into(), icon: id.into() };
        let desktop = [
            e("org.example.Blocks", "Blocks", "blocks --fullscreen", "Game;PuzzleGame;"),
            e("org.example.Notes", "Notes", "notes", "Utility;"),
            e("com.valvesoftware.Steam", "Steam", "steam", "Network;Game;"),
            e("Portal 2", "Portal 2", "steam steam://rungameid/620", "Game;"),
            e("org.kalpa.games", "Games", "kalpa-games", "Game;"),
        ];
        let games = scan(&r, &desktop, None);
        assert_eq!(games.len(), 1);
        assert_eq!(games[0].launch, ["sh", "-c", "blocks --fullscreen"]);
        assert!(games[0].icon.as_ref().unwrap().to_string_lossy().contains("256x256"));
        assert_eq!(launchers(&desktop).len(), 1);
    }

    #[test]
    fn nothing_installed_is_an_empty_library() {
        assert!(scan(&home("empty"), &[], None).is_empty());
    }
}
