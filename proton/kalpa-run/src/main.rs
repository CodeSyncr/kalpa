//! kalpa-run: run a Windows program (docs/kalpa-proton.md).
//!
//!   kalpa-run [--prefix NAME] [--log] [--prepare | --dry-run] PROGRAM.exe [ARGUMENTS…]
//!
//! --prepare only sets the program's prefix up, so that whoever starts it can
//! say what is taking time, or what is wrong.
//!
//! The program gets a C: drive of its own in ~/.kalpa/pfx/ and the libraries
//! of Kalpa Proton's container. kalpa-run then becomes it.

mod container;
mod pe;
mod prefix;

use container::{Runtime, Session, BWRAP};
use prefix::Prefix;
use std::{
    ffi::OsString,
    fs::{self, File},
    os::unix::process::CommandExt,
    path::{Path, PathBuf},
    process::{Command, ExitCode, Stdio},
};

const RUNTIME: &str = "/usr/lib/kalpa-proton";
const USAGE: &str = "usage: kalpa-run [--prefix NAME] [--log] [--prepare | --dry-run] PROGRAM.exe [ARGUMENTS…]";

#[derive(Default, Debug, PartialEq)]
struct Asked {
    prefix: Option<String>,
    log: bool,
    dry_run: bool,
    prepare: bool,
    program: PathBuf,
    rest: Vec<OsString>,
}

fn parse(args: impl IntoIterator<Item = OsString>) -> Result<Asked, String> {
    let mut a = Asked::default();
    let mut it = args.into_iter();
    while let Some(x) = it.next() {
        match x.to_str() {
            Some("--prefix") => a.prefix = Some(it.next().and_then(|v| v.into_string().ok()).ok_or(USAGE)?),
            Some("--log") => a.log = true,
            Some("--dry-run") => a.dry_run = true,
            Some("--prepare") => a.prepare = true,
            Some("--") => {
                a.program = it.next().ok_or(USAGE)?.into();
                break;
            }
            Some(o) if o.starts_with('-') => return Err(format!("{o}: no such option\n{USAGE}")),
            _ => {
                a.program = x.into();
                break;
            }
        }
    }
    if a.program.as_os_str().is_empty() {
        return Err(USAGE.into());
    }
    // The rest is the program's, options and all.
    a.rest = it.collect();
    Ok(a)
}

fn main() -> ExitCode {
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    match args.first().and_then(|a| a.to_str()) {
        Some("--version") => println!("kalpa-run {}", env!("CARGO_PKG_VERSION")),
        Some("--help" | "-h") => println!("{USAGE}"),
        _ => {
            if let Err(e) = parse(args).and_then(run) {
                eprintln!("kalpa-run: {e}");
                return ExitCode::FAILURE;
            }
        }
    }
    ExitCode::SUCCESS
}

/// Comes back only if something went wrong, or for --dry-run.
fn run(asked: Asked) -> Result<(), String> {
    let home = std::env::var_os("HOME").map(PathBuf::from).filter(|h| h.is_absolute()).ok_or("HOME isn't set")?;
    // Through any links, so that what the container shows is really there.
    let home = home.canonicalize().map_err(|e| format!("{}: {e}", home.display()))?;
    let exe = asked.program.canonicalize().map_err(|e| format!("{}: {e}", asked.program.display()))?;
    let kind = pe::kind(&exe)?;
    let rt = Runtime::open(&std::env::var_os("KALPA_PROTON").map_or(RUNTIME.into(), PathBuf::from))?;
    let prefix = Prefix::choose(&home, &exe, asked.prefix.as_deref())?;
    let session = Session { home, runtime_dir: std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).filter(|p| p.is_absolute()), vars: std::env::vars_os().collect() };

    let mut args = container::args(&rt, &session, &prefix, &exe, asked.log);
    // Without a screen: Wine would stop there to offer .NET support as a download.
    let setup = container::args(&rt, &session.without_a_screen(), &prefix, &exe, asked.log);
    if kind == pe::Kind::Msi {
        args.extend(["msiexec", "/i"].map(OsString::from));
    }
    let game = prefix.game(&exe);
    args.push(exe.clone().into_os_string());
    args.extend(asked.rest);
    if asked.dry_run {
        for a in std::iter::once(OsString::from(BWRAP)).chain(args) {
            println!("{}", a.to_string_lossy());
        }
        return Ok(());
    }

    set_up(&rt, &prefix, setup)?;
    if asked.prepare {
        return Ok(());
    }
    // For the games library; the program runs without it.
    if let Err(e) = prefix.remember(&exe) {
        eprintln!("kalpa-run: {}: {e}", prefix.dir.display());
    }
    // Best effort: Game Mode then knows whose window comes next.
    let _ = Command::new("kalpa-compositor").args(["--ctl", &format!("starting {game}")]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();

    let mut c = Command::new(BWRAP);
    c.args(args);
    if asked.log {
        let (file, at) = log_file(&session.home, &prefix.id)?;
        eprintln!("kalpa-run: logging to {}", at.display());
        c.stdout(file.try_clone().map_err(|e| e.to_string())?).stderr(file);
    }
    Err(format!("{BWRAP}: {}", c.exec()))
}

/// A new prefix, or one an older Kalpa Proton set up, goes through Wine's own
/// set-up first. Two starts at once take turns.
fn set_up(rt: &Runtime, prefix: &Prefix, mut args: Vec<OsString>) -> Result<(), String> {
    let at = |e: std::io::Error| format!("{}: {e}", prefix.dir.display());
    if prefix.ready(&rt.version) {
        return Ok(());
    }
    let _lock = prefix.lock().map_err(at)?;
    if prefix.ready(&rt.version) {
        return Ok(());
    }
    eprintln!("kalpa-run: setting up {} for Kalpa Proton {}", prefix.id, rt.version);
    args.extend(["wineboot", "--update"].map(OsString::from));
    // The prefix's folder is the only one it needs; it exists by now.
    let status = Command::new(BWRAP).args(args).stdin(Stdio::null()).status().map_err(|e| format!("{BWRAP}: {e}"))?;
    if !status.success() {
        return Err(format!("setting up {} failed ({status}); run it again with --log to see why", prefix.id));
    }
    prefix.set_ready(&rt.version).map_err(at)
}

fn log_file(home: &Path, id: &str) -> Result<(File, PathBuf), String> {
    let dir = home.join(".kalpa/log");
    let at = dir.join(format!("{id}.log"));
    fs::create_dir_all(&dir).and_then(|()| File::create(&at)).map(|f| (f, at.clone())).map_err(|e| format!("{}: {e}", at.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(v: &[&str]) -> Result<Asked, String> {
        parse(v.iter().map(OsString::from))
    }

    #[test]
    fn options_before_the_program_are_ours_and_after_it_are_its_own() {
        let a = p(&["--log", "--prefix", "g", "a.exe", "--log", "-w"]).unwrap();
        assert_eq!((a.prefix.as_deref(), a.log, a.program.to_str()), (Some("g"), true, Some("a.exe")));
        assert_eq!(a.rest, ["--log", "-w"]);
        assert!(p(&["--prepare", "a.exe"]).unwrap().prepare && !a.prepare);
        assert_eq!(p(&["--", "-odd.exe"]).unwrap().program.to_str(), Some("-odd.exe"));
        for bad in [&[][..], &["--prefix"], &["--log"], &["--nope", "a.exe"], &["--"]] {
            assert!(p(bad).is_err(), "{bad:?}");
        }
    }
}
