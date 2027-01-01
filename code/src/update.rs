//! Replaces the app with a newer one. The new one is fetched and checked while the old one runs, and changes places
//! with it once that has ended: the old one still reads its own files until then.
use crate::{config::{self, Settings}, library::{self, File}, resume};
use gpui::{App, AppContext, BorrowAppContext, Global};
use serde::Deserialize;
use std::{collections::HashMap, path::PathBuf, process::{Command, Stdio}, sync::{Arc, atomic::{AtomicUsize, Ordering}}, time::Duration};

pub const ARG: &str = "--update";
pub const NOW: &str = env!("CARGO_PKG_VERSION");
const ARCH: &str = if cfg!(target_arch = "aarch64") { "arm64" } else { "x86_64" };

#[derive(Deserialize, Clone, Debug)]
pub struct New { pub version: String, #[serde(default)] pub notes: Vec<String>, #[serde(default)] mac: HashMap<String, File>, #[serde(default)] others: Vec<Other> }
/// An installer for Windows or Linux. People run those themselves.
#[derive(Deserialize, Clone, Debug)]
struct Other { os: String, arch: String }
impl New { /// Whether there is one for this computer.
    fn here(&self) -> bool { if cfg!(target_os = "macos") { self.mac.contains_key(ARCH) } else { self.others.iter().any(|o| o.os == std::env::consts::OS && o.arch == ARCH) } } }
#[derive(Clone)]
pub enum State { None, Found(New), Getting(New, Arc<AtomicUsize>), Ready(New, PathBuf) }
pub struct Updates { pub state: State, /// Put off until the next start.
    pub later: bool, /// Start again after quitting, with these folders.
    again: Option<Vec<PathBuf>> }
impl Global for Updates {}

/// The .app we run from, if it is one that can be replaced.
#[cfg(not(target_os = "macos"))]
fn bundle() -> Option<PathBuf> { None }
#[cfg(target_os = "macos")]
fn bundle() -> Option<PathBuf> {
    let p = std::env::current_exe().ok()?.canonicalize().ok()?;
    let app = p.ancestors().find(|p| p.extension().is_some_and(|e| e == "app"))?.to_path_buf();
    let dir = std::ffi::CString::new(app.parent()?.as_os_str().as_encoded_bytes()).ok()?;
    // Opened from the disk image, or from where macOS runs what was just downloaded, it isn't where it will stay.
    let kept = !p.to_string_lossy().contains("/AppTranslocation/") && unsafe { libc::access(dir.as_ptr(), libc::W_OK) } == 0;
    kept.then_some(app)
}
pub fn can() -> bool { bundle().is_some() }

pub fn start(cx: &mut App) {
    cx.set_global(Updates { state: State::None, later: false, again: None });
    cx.on_app_quit(|cx| { swap(cx); async {} }).detach();
    #[cfg(feature = "shot")]
    if std::env::var_os("KALPA_CODE_SITE").is_none() { return; }
    cx.spawn(async move |cx| {
        // Not while everything else is starting.
        cx.background_executor().timer(Duration::from_secs(if cfg!(feature = "shot") { 1 } else { 20 })).await;
        // One that was cut short is offered again at once, not a day later.
        let mut first = true;
        loop {
            let first = std::mem::take(&mut first);
            if cx.update(|cx| Settings::get(cx).bool("kalpa.checkForUpdates", true)) && cx.background_spawn(async move { library::due() || first && resume::any() }).await {
                look(cx).await.ok();
                freshen(cx).await;
            }
            cx.background_executor().timer(Duration::from_secs(3600)).await;
        }
    }).detach();
}
/// Asks whether there is a newer version. Gives whether there is.
pub async fn look(cx: &mut gpui::AsyncApp) -> Result<bool, String> {
    if cx.update(|cx| !matches!(cx.global::<Updates>().state, State::None)) { cx.update(|cx| set(cx, |u| u.later = false)); return Ok(true); }
    let new: Option<New> = cx.background_spawn(async {
        match library::list("app") {
            // None is published.
            Err(e) if matches!(e.downcast_ref(), Some(ureq::Error::StatusCode(404))) => Ok(None),
            l => Ok(Some(serde_json::from_value(l?)?)),
        }
    }).await.map_err(|e: anyhow::Error| e.to_string())?;
    let Some(new) = new else { return Ok(false) };
    let yes = library::newer(&new.version, NOW) && new.here();
    if yes { cx.update(|cx| set(cx, |u| { u.state = State::Found(new); u.later = false; })); }
    Ok(yes)
}
/// Updates what came from Kalpa's library.
async fn freshen(cx: &mut gpui::AsyncApp) {
    if !cx.update(|cx| Settings::get(cx).bool("extensions.autoUpdate", true)) || config::load_state()["library"].as_object().is_none_or(|l| l.is_empty()) { return; }
    let Ok(v) = cx.background_spawn(async { library::refresh() }).await else { return };
    if v.is_empty() { return; }
    cx.update(|cx| for (i, w) in cx.windows().into_iter().filter_map(|w| w.downcast::<crate::workspace::Workspace>()).enumerate() {
        let _ = w.update(cx, |w, _, cx| { w.rescan_extensions(cx); if i == 0 { w.toast(format!("Updated {}", v.join(", ")), false, cx); } });
    });
}
fn set(cx: &mut App, f: impl FnOnce(&mut Updates)) { cx.update_global::<Updates, _>(|u, _| f(u)); cx.refresh_windows(); }
pub fn put_off(cx: &mut App) { set(cx, |u| u.later = true); }

/// Fetches the version that was found. Gives what went wrong.
pub fn get(cx: &mut App) -> gpui::Task<Result<(), String>> {
    let State::Found(new) = cx.global::<Updates>().state.clone() else { return gpui::Task::ready(Ok(())) };
    let got = Arc::new(AtomicUsize::new(0));
    set(cx, |u| u.state = State::Getting(new.clone(), got.clone()));
    // Redraws the count while it runs.
    cx.spawn(async move |cx| while cx.update(|cx| { let on = matches!(cx.global::<Updates>().state, State::Getting(..)); if on { cx.refresh_windows(); } on }) { cx.background_executor().timer(Duration::from_millis(400)).await; }).detach();
    let (n, g) = (new.clone(), got);
    let work = cx.background_spawn(async move { stage(&n, &g).map_err(|e| e.to_string()) });
    cx.spawn(async move |cx| {
        let r = work.await;
        let (state, r) = match r { Ok(p) => (State::Ready(new, p), Ok(())), Err(e) => (State::Found(new), Err(e)) };
        cx.update(|cx| set(cx, |u| u.state = state));
        r
    })
}
pub fn size(n: &New) -> u64 { n.mac.get(ARCH).map_or(0, |f| f.size) >> 20 }
/// How many MB of it came before the download was cut short.
pub fn begun(n: &New) -> u64 { n.mac.get(ARCH).map_or(0, |f| resume::begun(&f.sha256)) >> 20 }
fn stage(n: &New, got: &AtomicUsize) -> anyhow::Result<PathBuf> {
    let f = n.mac.get(ARCH).ok_or_else(|| anyhow::anyhow!("there is none for this Mac"))?;
    let b = library::file(f, |n| got.store(n, Ordering::Relaxed))?;
    let dir = config::data_dir().join("update");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir)?;
    let zip = dir.join("new.zip");
    std::fs::write(&zip, b)?;
    let run = |c: &mut Command| c.stdin(Stdio::null()).output().map(|o| (o.status.success(), String::from_utf8_lossy(&o.stdout).trim().to_string()));
    // It keeps what the signature covers.
    let done = run(Command::new("/usr/bin/ditto").args(["-x", "-k"]).arg(&zip).arg(&dir))?.0;
    let _ = std::fs::remove_file(&zip);
    let app = dir.join("Kalpa Code.app");
    let says = |k: &str| run(Command::new("/usr/bin/plutil").args(["-extract", k, "raw"]).arg(app.join("Contents/Info.plist"))).map(|r| r.1).unwrap_or_default();
    let ok = done && run(Command::new("/usr/bin/codesign").args(["--verify", "--deep", "--strict"]).arg(&app))?.0 && says("CFBundleIdentifier") == "org.kalpa.code" && says("CFBundleShortVersionString") == n.version;
    if !ok { let _ = std::fs::remove_dir_all(&dir); anyhow::bail!("the new version is damaged"); }
    Ok(app)
}

/// Quits, puts the new version in place and starts it with these folders.
pub fn restart(roots: Vec<PathBuf>, cx: &mut App) {
    set(cx, |u| u.again = Some(roots));
    cx.dispatch_action(&crate::Quit);
    // Someone may keep the app open to save something, and quit for good later.
    cx.spawn(async move |cx| { cx.background_executor().timer(Duration::from_secs(60)).await; cx.update(|cx| cx.global_mut::<Updates>().again = None); }).detach();
}
/// As the app ends: leaves the new one to change places with it.
fn swap(cx: &mut App) {
    let u = cx.global::<Updates>();
    let (State::Ready(_, new), Some(old)) = (&u.state, bundle()) else { return };
    let mut c = Command::new(new.join("Contents/MacOS/kalpa-code"));
    c.arg(ARG).arg(std::process::id().to_string()).arg(new).arg(old).arg(if u.again.is_some() { "open" } else { "stay" }).args(u.again.iter().flatten());
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut c, 0);
    let _ = c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
}
/// What the new one does when the old one starts it like that. Only on a Mac.
#[cfg(not(unix))]
pub fn run() -> ! { std::process::exit(2) }
#[cfg(unix)]
pub fn run() -> ! {
    let a: Vec<PathBuf> = std::env::args_os().skip(2).map(PathBuf::from).collect();
    let [pid, new, old, open, roots @ ..] = &a[..] else { std::process::exit(2) };
    let pid: i32 = pid.to_string_lossy().parse().unwrap_or(0);
    for _ in 0..1200 { if pid <= 1 || unsafe { libc::kill(pid, 0) } != 0 { break; } std::thread::sleep(Duration::from_millis(50)); }
    let done = replace(new, old);
    let _ = std::fs::remove_dir_all(new.parent().unwrap_or(new));
    if open.as_os_str() == "open" {
        let mut c = Command::new("/usr/bin/open");
        if let Some(h) = std::env::var_os("KALPA_CODE_HOME") { c.arg("--env").arg(format!("KALPA_CODE_HOME={}", h.to_string_lossy())); }
        let _ = c.arg("-n").arg(old).arg("--args").args(roots).status();
    }
    std::process::exit(done.is_err() as i32)
}
#[cfg(unix)]
/// Puts `new` where `old` is, or leaves everything as it was.
fn replace(new: &std::path::Path, old: &std::path::Path) -> std::io::Result<()> {
    let dir = old.parent().ok_or(std::io::ErrorKind::NotFound)?;
    let [next, last] = ["next", "last"].map(|n| dir.join(format!(".Kalpa Code {n}-{}.app", std::process::id())));
    // It may be on another disk.
    if std::fs::rename(new, &next).is_err() && !Command::new("/usr/bin/ditto").arg(new).arg(&next).status()?.success() { let _ = std::fs::remove_dir_all(&next); return Err(std::io::ErrorKind::Other.into()); }
    let r = std::fs::rename(old, &last).and_then(|_| std::fs::rename(&next, old).inspect_err(|_| { let _ = std::fs::rename(&last, old); }));
    let _ = std::fs::remove_dir_all(if r.is_ok() { &last } else { &next });
    r
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;
    #[test]
    fn changes_places_or_leaves_it() {
        let d = std::env::temp_dir().join(format!("kalpa-update-{}", std::process::id()));
        let (new, old) = (d.join("update/Kalpa Code.app"), d.join("Apps/Kalpa Code.app"));
        for (p, t) in [(&new, "new"), (&old, "old")] { std::fs::create_dir_all(p.join("Contents")).unwrap(); std::fs::write(p.join("Contents/x"), t).unwrap(); }
        let read = || std::fs::read_to_string(old.join("Contents/x")).unwrap();
        replace(&new, &old).unwrap();
        assert_eq!((read().as_str(), std::fs::read_dir(d.join("Apps")).unwrap().count()), ("new", 1));
        assert!(replace(&new, &old).is_err());
        let left = (read(), std::fs::read_dir(d.join("Apps")).unwrap().count());
        std::fs::remove_dir_all(&d).unwrap();
        assert_eq!(left, ("new".to_string(), 1));
    }
}
