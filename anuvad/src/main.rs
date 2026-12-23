//! `anuvad`: open Mac disk images, packages and Xcode archives, and report
//! what Mac apps need from macOS.

use anuvad::vfs::{self, Kind, Volume};
use anuvad::{cpio, image, missing, pbzx, xar};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

const USAGE: &str = "\
anuvad: Kalpa's macOS compatibility layer (phase A1)

Disk images (.dmg, and raw .cdr/.iso/.img):
  anuvad info IMAGE                    the image's format, compression and volumes
  anuvad ls IMAGE [PATH] [-R]          list a folder (-R: and everything under it)
  anuvad cat IMAGE PATH                write a file to standard output
  anuvad extract IMAGE DEST [PATH]     copy everything (or PATH) out to DEST
  anuvad mount IMAGE DIR               mount it, read-only (Linux; -f: stay in front)
  anuvad open IMAGE                    mount it in your session and show it in Files
  anuvad eject IMAGE|DIR               unmount it
  (--volume N picks a volume when an image has more than one)

Installer packages and Xcode archives:
  anuvad pkg ls PKG [--files]          the packages inside, and their files
  anuvad pkg extract PKG DEST          unpack every package's payload and scripts
  anuvad xip expand XIP DEST           unpack a .xip (Xcode) into DEST

Mac programs (built for this computer's CPU; ./PROGRAM works too):
  anuvad run APP|PROGRAM [ARGUMENT...] run it, or an app's main program

What a Mac app needs:
  anuvad missing APP|BINARY [--arch A] [--root DIR] [--tsv FILE] [--top N]
      every system library and symbol it imports that Anuvad doesn't provide
";

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Err(e) = run(args) {
        eprintln!("anuvad: {e}");
        std::process::exit(1);
    }
}

/// Pulls `--name VALUE` out of the arguments.
fn opt(args: &mut Vec<String>, name: &str) -> Option<String> {
    let i = args.iter().position(|a| a == name)?;
    args.remove(i);
    (i < args.len()).then(|| args.remove(i))
}

fn flag(args: &mut Vec<String>, names: &[&str]) -> bool {
    let before = args.len();
    args.retain(|a| !names.contains(&a.as_str()));
    args.len() != before
}

fn need(args: &[String], n: usize, what: &str) -> io::Result<()> {
    if args.len() < n {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, format!("usage: anuvad {what}")));
    }
    Ok(())
}

fn volume(img: &image::Image, pick: Option<String>) -> io::Result<Arc<dyn Volume>> {
    let i = match pick {
        Some(n) => n.parse::<usize>().map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "--volume takes a number"))?,
        None => 0,
    };
    img.volumes.get(i).cloned().ok_or_else(|| {
        let why = img.skipped.first().cloned().unwrap_or_else(|| "no such volume".into());
        io::Error::new(io::ErrorKind::NotFound, why)
    })
}

fn run(mut args: Vec<String>) -> io::Result<()> {
    if args.is_empty() || flag(&mut args, &["-h", "--help", "help"]) {
        print!("{USAGE}");
        return Ok(());
    }
    if flag(&mut args, &["--version"]) {
        println!("anuvad {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    let cmd = args.remove(0);
    let vol = opt(&mut args, "--volume");
    match cmd.as_str() {
        "info" => {
            need(&args, 1, "info IMAGE")?;
            info(Path::new(&args[0]))
        }
        "ls" => {
            let recursive = flag(&mut args, &["-R"]);
            need(&args, 1, "ls IMAGE [PATH] [-R]")?;
            let img = image::open(Path::new(&args[0]))?;
            let v = volume(&img, vol)?;
            let path = args.get(1).cloned().unwrap_or_else(|| "/".into());
            let id = v.resolve(&path)?;
            let mut out = io::BufWriter::new(io::stdout().lock());
            ls(&*v, id, &path, recursive, &mut out)
        }
        "cat" => {
            need(&args, 2, "cat IMAGE PATH")?;
            let img = image::open(Path::new(&args[0]))?;
            let v = volume(&img, vol)?;
            let id = v.resolve(&args[1])?;
            let mut out = io::stdout().lock();
            let mut buf = vec![0u8; 1 << 20];
            let mut off = 0;
            loop {
                let n = v.read(id, off, &mut buf)?;
                if n == 0 {
                    return Ok(());
                }
                out.write_all(&buf[..n])?;
                off += n as u64;
            }
        }
        "extract" => {
            need(&args, 2, "extract IMAGE DEST [PATH]")?;
            let img = image::open(Path::new(&args[0]))?;
            let v = volume(&img, vol)?;
            let id = v.resolve(args.get(2).map(|s| s.as_str()).unwrap_or("/"))?;
            let dest = PathBuf::from(&args[1]);
            let n = vfs::extract(&*v, id, &dest, &mut |_| {})?;
            eprintln!("anuvad: copied {n} items from \"{}\" to {}", v.label(), dest.display());
            Ok(())
        }
        #[cfg(target_os = "linux")]
        "mount" => {
            let front = flag(&mut args, &["-f"]);
            need(&args, 2, "mount IMAGE DIR")?;
            let img = image::open(Path::new(&args[0]))?;
            let v = volume(&img, vol.clone())?;
            anuvad::mount::mount(v, Path::new(&args[1]), &args[0], front, vol.as_deref())
        }
        #[cfg(target_os = "linux")]
        "open" => {
            need(&args, 1, "open IMAGE")?;
            anuvad::mount::open(Path::new(&args[0]), vol)
        }
        #[cfg(target_os = "linux")]
        "eject" => {
            need(&args, 1, "eject IMAGE|DIR")?;
            anuvad::mount::eject(Path::new(&args[0]))
        }
        #[cfg(not(target_os = "linux"))]
        "mount" | "open" | "eject" => Err(io::Error::new(io::ErrorKind::Unsupported, "mounting needs Linux (FUSE); use ls, cat or extract here")),
        "pkg" => {
            let files = flag(&mut args, &["--files"]);
            need(&args, 2, "pkg ls|extract PKG [DEST]")?;
            let sub = args.remove(0);
            match sub.as_str() {
                "ls" => pkg_ls(Path::new(&args[0]), files),
                "extract" => {
                    need(&args, 2, "pkg extract PKG DEST")?;
                    pkg_extract(Path::new(&args[0]), Path::new(&args[1]))
                }
                _ => Err(io::Error::new(io::ErrorKind::InvalidInput, "usage: anuvad pkg ls|extract PKG [DEST]")),
            }
        }
        "xip" => {
            need(&args, 3, "xip expand XIP DEST")?;
            if args[0] != "expand" {
                return Err(io::Error::new(io::ErrorKind::InvalidInput, "usage: anuvad xip expand XIP DEST"));
            }
            xip_expand(Path::new(&args[1]), Path::new(&args[2]))
        }
        "run" => {
            need(&args, 1, "run APP|PROGRAM [ARGUMENT...]")?;
            run_program(&args)
        }
        "missing" => {
            let arch = opt(&mut args, "--arch").unwrap_or_else(|| if cfg!(target_arch = "aarch64") { "arm64".into() } else { "x86_64".into() });
            let root = opt(&mut args, "--root").or_else(|| std::env::var("ANUVAD_ROOT").ok()).unwrap_or_else(|| "/usr/lib/anuvad/root".into());
            let tsv = opt(&mut args, "--tsv");
            let top = opt(&mut args, "--top").and_then(|t| t.parse().ok()).unwrap_or(40);
            need(&args, 1, "missing APP|BINARY")?;
            let target = Path::new(&args[0]);
            let r = missing::scan(target, &arch, Path::new(&root))?;
            let name = target.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            print!("{}", r.text(&name, top));
            if let Some(t) = tsv {
                std::fs::write(&t, r.tsv())?;
                println!("\nEvery missing symbol: {t}");
            }
            Ok(())
        }
        c => Err(io::Error::new(io::ErrorKind::InvalidInput, format!("unknown command {c:?}; see anuvad --help"))),
    }
}

/// Runs a Mac program, or an app bundle's main program, through anuvad-dyld
/// (ADR-A003), which takes over this process.
#[cfg(target_os = "linux")]
fn run_program(args: &[String]) -> io::Result<()> {
    use std::os::unix::process::CommandExt;
    let target = Path::new(&args[0]);
    let exe = if target.is_dir() {
        missing::bundle_executable(target)
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, format!("{}: no program in Contents/MacOS", target.display())))?
    } else {
        target.to_path_buf()
    };
    let dyld = std::env::var_os("ANUVAD_DYLD").map(PathBuf::from).unwrap_or_else(|| "/usr/lib/anuvad/dyld".into());
    let err = std::process::Command::new(&dyld).arg(&exe).args(&args[1..]).exec();
    Err(io::Error::new(err.kind(), format!("{}: {err}", dyld.display())))
}

#[cfg(not(target_os = "linux"))]
fn run_program(_: &[String]) -> io::Result<()> {
    Err(io::Error::new(io::ErrorKind::Unsupported, "anuvad run is for Linux; on a Mac, run the program itself"))
}

fn size(n: u64) -> String {
    const U: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut f = n as f64;
    let mut i = 0;
    while f >= 1000.0 && i < U.len() - 1 {
        f /= 1000.0;
        i += 1;
    }
    if i == 0 {
        format!("{n} B")
    } else {
        format!("{f:.1} {}", U[i])
    }
}

fn info(path: &Path) -> io::Result<()> {
    let img = image::open(path)?;
    println!("{}: {} disk image, {} disk", path.display(), img.format, size(img.disk.size()));
    if !img.methods.is_empty() {
        let parts: Vec<String> = img.methods.iter().map(|(m, n)| format!("{m} {}", size(*n))).collect();
        println!("  chunks: {}", parts.join(", "));
    }
    for (i, v) in img.volumes.iter().enumerate() {
        let root = v.list(v.root())?;
        let names: Vec<&str> = root.iter().map(|e| e.name.as_str()).filter(|n| !n.starts_with('.')).take(8).collect();
        println!(
            "  volume {i}: \"{}\" ({}{}): {}",
            v.label(),
            v.fs(),
            if v.case_insensitive() { "" } else { ", case-sensitive" },
            names.join(", ")
        );
    }
    for s in &img.skipped {
        println!("  skipped: {s}");
    }
    Ok(())
}

fn ls(v: &dyn Volume, id: u64, path: &str, recursive: bool, out: &mut dyn Write) -> io::Result<()> {
    let m = v.meta(id)?;
    if m.kind != Kind::Dir {
        return line(v, id, path, out);
    }
    let base = path.trim_end_matches('/');
    for e in v.list(id)? {
        let p = format!("{base}/{}", e.name);
        line(v, e.id, &p, out)?;
        if recursive && e.kind == Kind::Dir {
            ls(v, e.id, &p, true, out)?;
        }
    }
    Ok(())
}

fn line(v: &dyn Volume, id: u64, path: &str, out: &mut dyn Write) -> io::Result<()> {
    let m = v.meta(id)?;
    let t = match m.kind {
        Kind::Dir => 'd',
        Kind::Symlink => 'l',
        Kind::File => '-',
        Kind::Other => '?',
    };
    let mut perm = String::new();
    for (i, c) in "rwxrwxrwx".chars().enumerate() {
        perm.push(if m.perm & (0o400 >> i) != 0 { c } else { '-' });
    }
    let link = if m.kind == Kind::Symlink {
        format!(" -> {}", v.readlink(id).unwrap_or_default())
    } else if let Some(c) = m.compressed {
        format!("  (compressed, {})", vfs::method(c))
    } else {
        String::new()
    };
    writeln!(out, "{t}{perm} {:>12} {path}{link}", m.size)
}

// ---------------------------------------------------------------- packages

fn pkg_ls(path: &Path, files: bool) -> io::Result<()> {
    let x = xar::Xar::open(path)?;
    let payloads: Vec<&xar::Item> = x.items.iter().filter(|i| i.path == "Payload" || i.path.ends_with("/Payload")).collect();
    println!("{}: {} items in the archive, {} package(s)", path.display(), x.items.len(), payloads.len());
    for p in payloads {
        let comp = p.path.strip_suffix("/Payload").unwrap_or("(root)");
        let mut r = pbzx::payload(x.reader(p)?)?;
        let entries = cpio::list(&mut r)?;
        let bytes: u64 = entries.iter().map(|e| e.2).sum();
        println!("  {comp}: {} files, {}", entries.len(), size(bytes));
        if files {
            for (name, mode, sz) in entries {
                let t = match mode & 0o170000 {
                    0o040000 => 'd',
                    0o120000 => 'l',
                    _ => '-',
                };
                println!("    {t} {sz:>12} {name}");
            }
        }
    }
    Ok(())
}

fn pkg_extract(path: &Path, dest: &Path) -> io::Result<()> {
    let x = xar::Xar::open(path)?;
    std::fs::create_dir_all(dest)?;
    for item in &x.items {
        let Some(out) = cpio::safe_join(dest, &item.path) else { continue };
        let name = item.path.rsplit('/').next().unwrap_or("");
        match (item.kind, name) {
            (xar::Kind::Dir, _) => std::fs::create_dir_all(&out)?,
            (xar::Kind::File, "Payload") | (xar::Kind::File, "Scripts") => {
                let to = out.with_file_name(if name == "Payload" { "Payload" } else { "Scripts" });
                let mut r = pbzx::payload(x.reader(item)?)?;
                let st = cpio::extract(&mut r, &to, &mut |_, _| {})?;
                eprintln!("anuvad: {}: {} files, {} folders, {}", item.path, st.files, st.dirs, size(st.bytes));
            }
            (xar::Kind::File, _) => {
                if let Some(p) = out.parent() {
                    std::fs::create_dir_all(p)?;
                }
                let mut r = x.reader(item)?;
                io::copy(&mut r, &mut std::fs::File::create(&out)?)?;
            }
            _ => {}
        }
    }
    Ok(())
}

fn xip_expand(path: &Path, dest: &Path) -> io::Result<()> {
    let x = xar::Xar::open(path)?;
    let content = x.find("Content").ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "not a .xip (no Content)"))?;
    eprintln!("anuvad: expanding {} ({} compressed) into {}", path.display(), size(content.length), dest.display());
    eprintln!("anuvad: Apple's signature on the archive isn't checked.");
    let mut r = pbzx::payload(x.reader(content)?)?;
    let start = std::time::Instant::now();
    let mut last = std::time::Instant::now();
    let st = cpio::extract(&mut r, dest, &mut |st, _| {
        if last.elapsed().as_secs() >= 5 {
            last = std::time::Instant::now();
            eprintln!("anuvad: {} files, {}", st.files, size(st.bytes));
        }
    })?;
    eprintln!(
        "anuvad: done: {} files, {} folders, {} links, {} in {:.0}s",
        st.files,
        st.dirs,
        st.links,
        size(st.bytes),
        start.elapsed().as_secs_f64()
    );
    Ok(())
}
