//! The container a Windows program runs in: the runtime's own /usr, read-only,
//! and only what a game needs of the rest. Bubblewrap makes it.
//!
//! It pins libraries. It isn't a wall against malware: the program has the
//! network, the screen and the graphics driver.

use crate::prefix::Prefix;
use std::{
    ffi::{OsStr, OsString},
    path::{Path, PathBuf},
};

pub const BWRAP: &str = "/usr/bin/bwrap";
/// Where Wine, DXVK and VKD3D-Proton are in the container.
const PROTON: &str = "/opt/kalpa-proton";
const SHADERS: &str = "VKD3D_SHADER_CACHE_PATH";

pub struct Runtime {
    pub rootfs: PathBuf,
    pub version: String,
}

impl Runtime {
    pub fn open(dir: &Path) -> Result<Runtime, String> {
        let version = std::fs::read_to_string(dir.join("version")).map_err(|e| format!("Kalpa Proton isn't installed ({}: {e})", dir.display()))?;
        let version = version.trim().to_string();
        let rootfs = dir.join("rootfs");
        let wine = rootfs.join(PROTON.trim_start_matches('/')).join("bin/wine");
        if version.is_empty() || !wine.is_file() {
            return Err(format!("Kalpa Proton in {} is incomplete", dir.display()));
        }
        Ok(Runtime { rootfs, version })
    }
}

/// The session the program is shown in, from the environment.
#[derive(Clone)]
pub struct Session {
    pub home: PathBuf,
    pub runtime_dir: Option<PathBuf>,
    pub vars: Vec<(OsString, OsString)>,
}

impl Session {
    fn var(&self, name: &str) -> Option<&OsStr> {
        self.vars.iter().find(|(k, v)| k == name && !v.is_empty()).map(|(_, v)| v.as_os_str())
    }

    /// For work nobody has to see. A window that asks something would wait
    /// for an answer; without a screen it can't open, and Wine goes on.
    pub fn without_a_screen(&self) -> Session {
        let mut s = self.clone();
        s.vars.retain(|(k, _)| k != "DISPLAY" && k != "WAYLAND_DISPLAY");
        s
    }
}

/// What a player may set for a game from outside.
fn passes(name: &str) -> bool {
    const NAMES: &[&str] = &["LANG", "LANGUAGE", "TZ", "TERM", "USER", "LOGNAME", "DISPLAY", "WAYLAND_DISPLAY"];
    const STARTS: &[&str] = &["LC_", "DXVK_", "VKD3D_", "WINE", "PROTON_", "MESA_", "RADV_", "ANV_", "SDL_"];
    // Ours to say
    const OURS: &[&str] = &["WINEPREFIX", "WINEDLLPATH", "WINELOADER", "WINESERVER", "WINEARCH"];
    !OURS.contains(&name) && (NAMES.contains(&name) || STARTS.iter().any(|s| name.starts_with(s)))
}

/// Bubblewrap's arguments, up to the program's own.
pub fn args(rt: &Runtime, s: &Session, p: &Prefix, exe: &Path, log: bool) -> Vec<OsString> {
    let mut a: Vec<OsString> = Vec::new();
    let mut add = |xs: &[&OsStr]| a.extend(xs.iter().map(|x| x.to_os_string()));
    let o = OsStr::new;

    add(&[o("--unshare-pid"), o("--unshare-uts"), o("--hostname"), o("kalpa"), o("--die-with-parent")]);
    add(&[o("--ro-bind"), rt.rootfs.join("usr").as_os_str(), o("/usr")]);
    add(&[o("--ro-bind"), rt.rootfs.join("opt").as_os_str(), o("/opt")]);
    add(&[o("--ro-bind"), rt.rootfs.join("etc").as_os_str(), o("/etc")]);
    for (to, at) in [("usr/bin", "/bin"), ("usr/lib", "/lib"), ("usr/lib", "/lib64")] {
        add(&[o("--symlink"), o(to), o(at)]);
    }
    add(&[o("--proc"), o("/proc"), o("--dev"), o("/dev"), o("--ro-bind"), o("/sys"), o("/sys")]);
    // The graphics card, controllers, and the kernel's Windows locks. A machine
    // without one of them still runs what doesn't need it.
    for d in ["/dev/dri", "/dev/input", "/dev/uinput", "/dev/ntsync"] {
        add(&[o("--dev-bind-try"), o(d), o(d)]);
    }
    add(&[o("--ro-bind-try"), o("/run/udev"), o("/run/udev")]);
    add(&[o("--tmpfs"), o("/tmp"), o("--ro-bind-try"), o("/tmp/.X11-unix"), o("/tmp/.X11-unix")]);
    for f in ["/etc/resolv.conf", "/etc/hosts", "/etc/localtime", "/etc/machine-id"] {
        add(&[o("--ro-bind-try"), o(f), o(f)]);
    }

    // An empty home, but for the prefix and the game's own folder.
    add(&[o("--tmpfs"), s.home.as_os_str()]);
    add(&[o("--bind"), p.dir.as_os_str(), p.dir.as_os_str()]);
    if !exe.starts_with(&p.dir) {
        let dir = exe.parent().unwrap_or(Path::new("/"));
        // Beside the user's whole home, only the program itself.
        if s.home.starts_with(dir) {
            add(&[o("--ro-bind"), exe.as_os_str(), exe.as_os_str()]);
        } else {
            add(&[o("--bind"), dir.as_os_str(), dir.as_os_str()]);
        }
    }

    if let Some(run) = &s.runtime_dir {
        add(&[o("--perms"), o("0700"), o("--tmpfs"), run.as_os_str()]);
        let wayland = s.var("WAYLAND_DISPLAY").map(PathBuf::from);
        let sockets = [wayland, Some("pipewire-0".into()), Some("pulse/native".into())];
        for at in sockets.into_iter().flatten().map(|n| run.join(n)) {
            add(&[o("--ro-bind-try"), at.as_os_str(), at.as_os_str()]);
        }
    }

    add(&[o("--clearenv")]);
    // Wine takes X11 when it can, and Kalpa's drivers draw only on Wayland.
    let wayland = s.var("WAYLAND_DISPLAY").is_some();
    let shown = |k: &OsStr| !(wayland && k == "DISPLAY");
    for (k, v) in s.vars.iter().filter(|(k, _)| shown(k) && k.to_str().is_some_and(passes)) {
        add(&[o("--setenv"), k, v]);
    }
    if let Some(auth) = s.var("XAUTHORITY") {
        add(&[o("--ro-bind-try"), auth, auth, o("--setenv"), o("XAUTHORITY"), auth]);
    }
    if let Some(run) = &s.runtime_dir {
        add(&[o("--setenv"), o("XDG_RUNTIME_DIR"), run.as_os_str()]);
    }
    // The home is gone when the game ends. What Mesa, fontconfig and GStreamer
    // worked out would be too, and worked out again at every start.
    let cache = p.dir.join("cache");
    let path = format!("{PROTON}/bin:/usr/bin");
    // Wine looks in lib/wine first, then here: its own Direct3D comes last.
    let dlls = ["dxvk", "vkd3d-proton", "wined3d"].map(|d| format!("{PROTON}/lib/{d}")).join(":");
    for (k, v) in [
        ("HOME", s.home.as_os_str()),
        ("PATH", o(&path)),
        ("WINEPREFIX", p.dir.as_os_str()),
        ("XDG_CACHE_HOME", cache.as_os_str()),
        ("WINEDLLPATH", o(&dlls)),
        ("WINEARCH", o("wow64")),
        ("KALPA_GAME_ID", o(&p.id)),
    ] {
        add(&[o("--setenv"), o(k), v]);
    }
    // Quiet unless asked: Wine's messages cost frames.
    for (k, quiet, loud) in [("WINEDEBUG", "-all", "+timestamp,+pid,+tid,+seh,+loaddll"), ("DXVK_LOG_LEVEL", "none", "info"), ("VKD3D_DEBUG", "none", "warn")] {
        if s.var(k).is_none() {
            add(&[o("--setenv"), o(k), o(if log { loud } else { quiet })]);
        }
    }
    // VKD3D-Proton would save its shaders in the game's folder, which may be
    // read-only. Every prefix has this one. (DXVK already saves in the prefix.)
    if s.var(SHADERS).is_none() {
        add(&[o("--setenv"), o(SHADERS), o(r"C:\ProgramData")]);
    }
    add(&[o("--chdir"), exe.parent().unwrap_or(Path::new("/")).as_os_str()]);
    add(&[o("--"), o(&format!("{PROTON}/bin/wine"))]);
    a
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(vars: &[(&str, &str)]) -> Session {
        Session { home: "/home/k".into(), runtime_dir: Some("/run/user/1000".into()), vars: vars.iter().map(|(k, v)| (k.into(), v.into())).collect() }
    }

    fn line(exe: &str, vars: &[(&str, &str)], log: bool) -> String {
        let rt = Runtime { rootfs: "/usr/lib/kalpa-proton/rootfs".into(), version: "1".into() };
        let p = Prefix { id: "g-1".into(), dir: "/home/k/.kalpa/pfx/g-1".into() };
        args(&rt, &session(vars), &p, Path::new(exe), log).iter().map(|a| a.to_string_lossy()).collect::<Vec<_>>().join(" ")
    }

    #[test]
    fn the_home_is_empty_but_for_the_game() {
        let l = line("/home/k/Games/A/g.exe", &[], false);
        let (home, pfx, game) = (l.find("--tmpfs /home/k "), l.find("--bind /home/k/.kalpa/pfx/g-1 "), l.find("--bind /home/k/Games/A /home/k/Games/A"));
        assert!(home.is_some() && home < pfx && home < game && game.is_some(), "{l}");
        assert!(!l.contains("bind /home/k /home/k"));
        assert!(l.contains("--ro-bind /usr/lib/kalpa-proton/rootfs/usr /usr"));
    }

    #[test]
    fn a_program_lying_in_the_home_does_not_open_it() {
        for exe in ["/home/k/setup.exe", "/home/setup.exe", "/setup.exe"] {
            let l = line(exe, &[], false);
            assert!(l.contains(&format!("--ro-bind {exe} {exe}")), "{l}");
            assert!(!l.contains("--bind /home/k /home/k") && !l.contains("--bind /home /home") && !l.contains("--bind / /"));
        }
        let inside = line("/home/k/.kalpa/pfx/g-1/drive_c/g.exe", &[], false);
        assert_eq!(inside.matches("--bind /home").count(), 1);
    }

    #[test]
    fn only_a_games_settings_get_in() {
        let l = line("/g/g.exe", &[("LD_PRELOAD", "/x.so"), ("AWS_SECRET", "s"), ("WINEPREFIX", "/etc"), ("DXVK_HUD", "fps"), ("LANG", "hi_IN.UTF-8"), ("WAYLAND_DISPLAY", "wayland-1")], false);
        assert!(!l.contains("LD_PRELOAD") && !l.contains("AWS_SECRET") && !l.contains("WINEPREFIX /etc"));
        assert!(l.contains("--setenv DXVK_HUD fps") && l.contains("--setenv LANG hi_IN.UTF-8"));
        assert!(l.contains("--ro-bind-try /run/user/1000/wayland-1 "));
        assert!(l.find("--clearenv") < l.find("--setenv"));
    }

    #[test]
    fn games_draw_on_wayland_when_it_is_there() {
        assert!(!line("/g/g.exe", &[("DISPLAY", ":0"), ("WAYLAND_DISPLAY", "wayland-1")], false).contains("DISPLAY :0"));
        assert!(line("/g/g.exe", &[("DISPLAY", ":0")], false).contains("--setenv DISPLAY :0"));
    }

    #[test]
    fn setting_up_has_no_screen() {
        let s = Session { home: "/home/k".into(), runtime_dir: Some("/run/user/1000".into()), vars: [("DISPLAY", ":0"), ("WAYLAND_DISPLAY", "wayland-1"), ("LANG", "C")].map(|(k, v)| (k.into(), v.into())).into() };
        let quiet = s.without_a_screen();
        assert!(quiet.var("DISPLAY").is_none() && quiet.var("WAYLAND_DISPLAY").is_none());
        assert_eq!((quiet.var("LANG"), &quiet.home), (Some(OsStr::new("C")), &s.home));
    }

    #[test]
    fn shaders_are_saved_in_the_prefix_unless_told_otherwise() {
        assert!(line("/g/g.exe", &[("XDG_CACHE_HOME", "/home/k/.cache")], false).contains("--setenv XDG_CACHE_HOME /home/k/.kalpa/pfx/g-1/cache"));
        assert!(line("/g/g.exe", &[], false).contains(r"--setenv VKD3D_SHADER_CACHE_PATH C:\ProgramData"));
        let own = line("/g/g.exe", &[(SHADERS, "0")], false);
        assert!(own.contains("VKD3D_SHADER_CACHE_PATH 0") && !own.contains("ProgramData"));
    }

    #[test]
    fn it_is_quiet_unless_asked() {
        assert!(line("/g/g.exe", &[], false).contains("--setenv WINEDEBUG -all"));
        assert!(line("/g/g.exe", &[], true).contains("--setenv DXVK_LOG_LEVEL info"));
        let own = line("/g/g.exe", &[("WINEDEBUG", "+d3d11")], false);
        assert!(own.contains("WINEDEBUG +d3d11") && !own.contains("WINEDEBUG -all"));
    }
}
