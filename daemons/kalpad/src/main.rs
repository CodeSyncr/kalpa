//! kalpad: Kalpa's system daemon. Phase 2 commands: updates, health checks
//! and the /etc merge (docs/adr/0010 to 0013).

mod etcmerge;
mod fastcdc;
mod health;
mod manifest;
mod report;
mod system;
mod update;

use std::path::Path;
use std::process::ExitCode;

const USAGE: &str = "usage:
  kalpad status                 running version and slot, pending update
  kalpad update [--check]       fetch the channel's latest release into the other slot
  kalpad update --auto          the same for kalpa-update.timer: not twice, nor one that failed to start
  kalpad report                 show what a report from this device would say
  kalpad report --on | --off    let kalpa-report.timer send reports, or not
  kalpad report --send          send what is new, if that is on
  kalpad health                 run the boot health checks (kalpa-health.service)
  kalpad etc-merge [--root DIR] merge /etc with the defaults in /usr/share/factory/etc
";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let r = match args.first().map(String::as_str) {
        Some("status") => status(),
        Some("update") => cmd_update(args.iter().any(|a| a == "--check"), args.iter().any(|a| a == "--auto")),
        Some("report") => cmd_report(args.get(1).map(String::as_str)),
        Some("health") => cmd_health(),
        Some("etc-merge") => {
            let root = args.iter().position(|a| a == "--root").and_then(|i| args.get(i + 1)).map_or("/", String::as_str);
            cmd_etc_merge(Path::new(root))
        }
        _ => {
            eprint!("{USAGE}");
            return ExitCode::from(2);
        }
    };
    match r {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("kalpad: {e}");
            ExitCode::FAILURE
        }
    }
}

fn status() -> Result<(), String> {
    let cur = update::current()?;
    println!("image:   {} ({})", cur.image, cur.arch);
    println!("version: {}", cur.version);
    println!("slot:    {}", cur.slot.letter());
    if let Ok(p) = std::fs::read_to_string("/var/lib/kalpa/pending") {
        print!("pending: {}", p.replace('\n', " "));
        println!();
    }
    Ok(())
}

fn cmd_update(check_only: bool, auto: bool) -> Result<(), String> {
    let cfg = update::load_config(Path::new("/"))?;
    let cur = update::current()?;
    let m = update::check(&cfg, &cur)?;
    if m.version == cur.version {
        println!("kalpad: {} is up to date ({})", cur.image, cur.version);
        return Ok(());
    }
    if m.version.as_str() < cur.version.as_str() {
        return Err(format!("the channel offers {}, older than the running {}; not downgrading", m.version, cur.version));
    }
    println!("kalpad: {} available (running {})", m.version, cur.version);
    if check_only {
        return Ok(());
    }
    match update::tried(&cur, &m.version) {
        Some(update::Fate::Waiting) if auto => {
            println!("kalpad: {} is ready; it starts at the next restart", m.version);
            return Ok(());
        }
        Some(update::Fate::Failed) if auto => {
            println!("kalpad: {} didn't start on this device; waiting for a newer one", m.version);
            return Ok(());
        }
        _ => {}
    }
    update::apply(&cfg, &cur, &m).map(|_| ())
}

fn cmd_report(what: Option<&str>) -> Result<(), String> {
    let root = Path::new("/");
    match what {
        Some("--on") => report::want(root, true),
        Some("--off") => report::want(root, false),
        Some("--send") if !report::wanted(root) => {
            println!("kalpad: reports are off (kalpad report --on)");
            Ok(())
        }
        Some("--send") => {
            let cfg = update::load_config(root)?;
            let n = report::send(&cfg.server, &report::collect(&update::current()?))?;
            println!("kalpad: sent {n} new report(s)");
            Ok(())
        }
        None => {
            let all = report::collect(&update::current()?);
            println!("{}", serde_json::to_string_pretty(&all).map_err(|e| e.to_string())?);
            eprintln!("kalpad: {} report(s). Sending is {}.", all.len(), if report::wanted(root) { "on" } else { "off" });
            Ok(())
        }
        Some(other) => Err(format!("report {other}: not --on, --off or --send")),
    }
}

fn cmd_health() -> Result<(), String> {
    let failures = health::run();
    if failures.is_empty() {
        println!("kalpad health: all checks passed");
        return Ok(());
    }
    for f in &failures {
        eprintln!("kalpad health: FAILED: {f}");
    }
    Err(format!("{} health check(s) failed", failures.len()))
}

fn cmd_etc_merge(root: &Path) -> Result<(), String> {
    let r = etcmerge::merge(
        &root.join("usr/share/factory/etc"),
        &root.join("etc"),
        &root.join("var/lib/kalpa/etc-base"),
        &root.join("var/lib/kalpa/etc-base.stamp"),
    )
    .map_err(|e| format!("etc-merge: {e}"))?;
    if r.skipped {
        println!("kalpad etc-merge: defaults unchanged");
        return Ok(());
    }
    println!(
        "kalpad etc-merge: {} installed, {} updated, {} removed, {} kept as you changed them, {} conflicts",
        r.installed,
        r.updated,
        r.removed,
        r.kept_local,
        r.conflicts.len()
    );
    for c in &r.conflicts {
        println!("kalpad etc-merge: kept your /etc/{0}; the new default is /etc/{0}.kalpa-new", c.display());
    }
    Ok(())
}
