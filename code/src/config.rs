//! Where things live on disk, the settings file, and the environment a login shell has.
use gpui::{App, Global};
use serde_json::{Map, Value, json};
use std::{collections::HashMap, path::{Path, PathBuf}, sync::OnceLock};

pub fn home() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| "/".into())
}

/// Settings, extensions and state. KALPA_CODE_HOME moves it, for tests.
pub fn data_dir() -> PathBuf {
    std::env::var_os("KALPA_CODE_HOME").map(PathBuf::from)
        .unwrap_or_else(|| home().join("Library/Application Support/Kalpa Code"))
}

/// The files shipped with the app: in the bundle's Resources, or the source tree when run by cargo.
pub fn assets() -> &'static Path {
    static DIR: OnceLock<PathBuf> = OnceLock::new();
    DIR.get_or_init(|| {
        let bundled = std::env::current_exe().ok()
            .and_then(|p| Some(p.parent()?.parent()?.join("Resources/assets")));
        match bundled {
            Some(p) if p.is_dir() => p,
            _ => Path::new(env!("CARGO_MANIFEST_DIR")).join("assets"),
        }
    })
}

/// Reads JSON with comments and trailing commas, as VS Code's files have.
pub fn read_jsonc(path: &Path) -> Option<Value> {
    let bytes = std::fs::read(path).ok()?;
    serde_json::from_slice(&irosashi::jsonc_to_json(&bytes)).ok()
}

/// Writes through a temporary file, so a crash never leaves half a file.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    // Follow a symlink, so saving does not replace it with a plain file.
    let path = &std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let dir = path.parent().unwrap_or(Path::new("."));
    std::fs::create_dir_all(dir)?;
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let tmp = dir.join(format!(".{name}.kalpa-{}", std::process::id()));
    let done = (|| {
        std::fs::write(&tmp, bytes)?;
        if let Ok(meta) = std::fs::metadata(path) { std::fs::set_permissions(&tmp, meta.permissions())?; }
        std::fs::rename(&tmp, path)
    })();
    if done.is_err() { let _ = std::fs::remove_file(&tmp); }
    done
}

/// The settings this app knows, as they are when nobody changed them, for extensions that ask.
pub const DEFAULTS: &str = r#"{"editor.autoClosingBrackets":"languageDefined","editor.bracketPairColorization.enabled":true,"editor.detectIndentation":true,"editor.fontFamily":"Geist Mono","editor.fontLigatures":true,
    "editor.fontSize":13,"editor.formatOnSave":false,"editor.insertSpaces":true,"editor.lineHeight":0,"editor.minimap.enabled":true,"editor.quickSuggestions":true,"editor.tabSize":4,"editor.wordWrap":"off",
    "files.autoSave":"off","files.autoSaveDelay":1000,"files.exclude":{"**/.git":true,"**/.svn":true,"**/.hg":true,"**/.DS_Store":true,"**/Thumbs.db":true},"files.insertFinalNewline":false,"files.trimTrailingWhitespace":false,
    "extensions.autoUpdate":true,"kalpa.checkForUpdates":true,"kalpa.languageServers":true,"kalpa.offerLanguageTools":true,"kalpa.reduceMotion":false,"kalpa.voiceLanguage":"","task.saveBeforeRun":"always","terminal.integrated.fontSize":12,"workbench.colorTheme":"Kalpa Comet","workbench.iconTheme":"vs-seti"}"#;

pub struct Settings { pub map: Map<String, Value> }
impl Global for Settings {}

impl Settings {
    pub fn path() -> PathBuf { data_dir().join("settings.json") }
    pub fn load() -> Self {
        let map = match read_jsonc(&Self::path()) { Some(Value::Object(m)) => m, _ => Map::new() };
        Settings { map }
    }
    pub fn get(cx: &App) -> &Settings { cx.global::<Settings>() }
    pub fn str<'a>(&'a self, key: &str, or: &'a str) -> &'a str { self.map.get(key).and_then(Value::as_str).unwrap_or(or) }
    pub fn num(&self, key: &str, or: f64) -> f64 { self.map.get(key).and_then(Value::as_f64).unwrap_or(or) }
    pub fn bool(&self, key: &str, or: bool) -> bool { self.map.get(key).and_then(Value::as_bool).unwrap_or(or) }
    pub fn font_size(&self) -> f32 { self.num("editor.fontSize", 13.).clamp(6., 60.) as f32 }
    pub fn line_height(&self) -> f32 {
        let v = self.num("editor.lineHeight", 0.) as f32;
        let size = self.font_size();
        (if v <= 0. { size * 1.6 } else if v < 8. { size * v } else { v }).round().max(size)
    }
    pub fn motion(&self) -> bool { !self.bool("kalpa.reduceMotion", false) }

    /// Changes one setting, or with null takes it out of the file. A file with comments is edited only when it parses.
    pub fn set(cx: &mut App, key: &str, value: Value) {
        let path = Self::path();
        let fresh = Settings::load().map;
        let unreadable = path.exists() && read_jsonc(&path).is_none()
            && std::fs::read_to_string(&path).is_ok_and(|s| !s.trim().is_empty());
        let s = cx.global_mut::<Settings>();
        let put = |m: &mut Map<String, Value>, v: Value| if v.is_null() { m.shift_remove(key); } else { m.insert(key.into(), v); };
        put(&mut s.map, value.clone());
        if unreadable { return; }
        let mut out = fresh;
        put(&mut out, value);
        let _ = write_atomic(&path, serde_json::to_string_pretty(&out).unwrap_or_default().as_bytes());
    }
}

/// What the app remembers between runs: recent folders, open files, sizes.
pub fn load_state() -> Value { read_jsonc(&data_dir().join("state.json")).unwrap_or_else(|| json!({})) }
pub fn save_state(v: &Value) { let _ = write_atomic(&data_dir().join("state.json"), v.to_string().as_bytes()); }

/// The environment of a login shell. An app opened from Finder has almost no PATH,
/// so tools such as claude, gopls and git would not be found without this.
pub fn shell_env() -> &'static HashMap<String, String> {
    static ENV: OnceLock<HashMap<String, String>> = OnceLock::new();
    ENV.get_or_init(|| {
        let mut env: HashMap<String, String> = std::env::vars().collect();
        // Started from a terminal: it already has the shell's environment.
        if env.contains_key("TERM") { return env; }
        let shell = env.get("SHELL").cloned().unwrap_or("/bin/zsh".into());
        let mark = "__KALPA_ENV__";
        let out = std::process::Command::new(shell).args(["-lic", &format!("echo {mark}; /usr/bin/env -0")])
            .stdin(std::process::Stdio::null()).stderr(std::process::Stdio::null()).output();
        if let Ok(out) = out {
            let text = String::from_utf8_lossy(&out.stdout).into_owned();
            if let Some((_, vars)) = text.split_once(mark) {
                for kv in vars.trim_start().split('\0') {
                    if let Some((k, v)) = kv.split_once('=') { env.insert(k.into(), v.into()); }
                }
            }
        }
        env
    })
}

pub fn which(name: &str) -> Option<PathBuf> {
    let path = shell_env().get("PATH").cloned().unwrap_or_default();
    let h = home();
    std::env::split_paths(&path)
        .chain([h.join(".local/bin"), h.join(".cargo/bin"), h.join("go/bin"), "/opt/homebrew/bin".into(), "/usr/local/bin".into(), "/usr/bin".into()])
        .map(|d| d.join(name)).find(|p| p.is_file())
}

/// Gives memory that was freed back to the Mac, which otherwise counts it as still in use.
pub fn release_memory() {
    #[cfg(target_os = "macos")]
    {
        unsafe extern "C" { fn malloc_zone_pressure_relief(zone: *mut std::ffi::c_void, goal: usize) -> usize; }
        // Safety: a null zone means every zone, and a goal of 0 means as much as possible.
        unsafe { malloc_zone_pressure_relief(std::ptr::null_mut(), 0); }
    }
}

pub fn command(program: impl AsRef<std::ffi::OsStr>) -> std::process::Command {
    let mut c = std::process::Command::new(program);
    c.envs(shell_env());
    c
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn the_defaults_are_the_ones_in_use() {
        let all: Map<String, Value> = serde_json::from_str(DEFAULTS).unwrap();
        let ask = regex::Regex::new(r#"\.(bool|num|str)\("([a-zA-Z.]+)", ([^()]+)\)"#).unwrap();
        let (mut n, mut seen) = (0, std::collections::HashSet::new());
        for f in std::fs::read_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("src")).unwrap().flatten() {
            let t = std::fs::read_to_string(f.path()).unwrap();
            for c in ask.captures_iter(&t) {
                let v = &all[&c[2]];
                let same = match &c[1] { "num" => v.as_f64() == c[3].parse().ok(), "bool" => v.as_bool() == c[3].parse().ok(), _ if &c[3] == "theme::DEFAULT" => v == crate::theme::DEFAULT, _ => c[3].trim_matches('"') == v };
                assert!(same, "{} is {v} in the table and {} in {}", &c[2], &c[3], f.path().display());
                n += 1;
                seen.insert(c[2].to_string());
            }
        }
        assert!(n > 20);
        assert_eq!(all.keys().filter(|k| !seen.contains(*k)).collect::<Vec<_>>(), ["files.exclude"]);
    }
}
