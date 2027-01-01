//! What `assets/node.js` needs from outside: files, programs, sockets and the like. Only extensions that someone allowed get this.
//! Whatever takes long runs in a thread of its own and comes back as an event with the number of what it belongs to.
use crate::{config, host::{self, In, Val}};
use rquickjs::{Ctx, Exception, Function, IntoJs, Object, TypedArray, Value, function::Opt};
use serde::Deserialize;
use serde_json::json;
use std::{cell::RefCell, collections::HashMap, ffi::CString, fs, io::{self, BufRead, BufReader, Read, Write}, net::{Shutdown, TcpListener, TcpStream, ToSocketAddrs}, os::{fd::{AsRawFd, FromRawFd, OwnedFd}, unix::{ffi::OsStrExt, fs::{MetadataExt, PermissionsExt, symlink}, net::{UnixListener, UnixStream}, process::{CommandExt, ExitStatusExt}}}, path::{Path, PathBuf}, process::{Command, Stdio}, rc::Rc, sync::{Arc, Mutex, atomic::{AtomicBool, Ordering}, mpsc::{Receiver, Sender, SyncSender, channel}}, time::{Duration, Instant, UNIX_EPOCH}};

const CODE: &str = include_str!("../assets/node.js");
type Bytes<'js> = TypedArray<'js, u8>;
type Tx = SyncSender<In>;

// ---- errors, as Node has them ----

fn code(n: i32) -> &'static str {
    match n {
        libc::EPERM => "EPERM", libc::ENOENT => "ENOENT", libc::ESRCH => "ESRCH", libc::EINTR => "EINTR", libc::EIO => "EIO", libc::EBADF => "EBADF", libc::ENOMEM => "ENOMEM", libc::EACCES => "EACCES", libc::EBUSY => "EBUSY", libc::EEXIST => "EEXIST",
        libc::EXDEV => "EXDEV", libc::ENOTDIR => "ENOTDIR", libc::EISDIR => "EISDIR", libc::EINVAL => "EINVAL", libc::EMFILE => "EMFILE", libc::ETXTBSY => "ETXTBSY", libc::EFBIG => "EFBIG", libc::ENOSPC => "ENOSPC", libc::EROFS => "EROFS", libc::EPIPE => "EPIPE",
        libc::EADDRINUSE => "EADDRINUSE", libc::EADDRNOTAVAIL => "EADDRNOTAVAIL", libc::ECONNREFUSED => "ECONNREFUSED", libc::ECONNRESET => "ECONNRESET", libc::ETIMEDOUT => "ETIMEDOUT", libc::EHOSTUNREACH => "EHOSTUNREACH", libc::ENETUNREACH => "ENETUNREACH", libc::ELOOP => "ELOOP", libc::ENAMETOOLONG => "ENAMETOOLONG", libc::ENOTEMPTY => "ENOTEMPTY", libc::ENOEXEC => "ENOEXEC", libc::ENOTSUP => "ENOTSUP", _ => "EIO",
    }
}
fn words(e: &io::Error) -> String {
    match e.raw_os_error() {
        Some(libc::EEXIST) => "file already exists".into(), Some(libc::EISDIR) => "illegal operation on a directory".into(), Some(libc::EPERM) => "operation not permitted".into(), Some(libc::ENOTEMPTY) => "directory not empty".into(),
        _ => { let s = e.to_string(); let s = s.split(" (os error").next().unwrap_or(""); s[..s.len().min(1)].to_lowercase() + s.get(1..).unwrap_or("") }
    }
}
fn number(e: &io::Error) -> i32 { e.raw_os_error().unwrap_or(match e.kind() { io::ErrorKind::NotFound => libc::ENOENT, io::ErrorKind::TimedOut => libc::ETIMEDOUT, io::ErrorKind::InvalidInput => libc::EINVAL, _ => libc::EIO }) }
fn thrown(cx: &Ctx, e: io::Error, call: &str, path: Option<&str>, to: Option<&str>) -> rquickjs::Error {
    let (n, mut m) = (number(&e), String::new());
    m += &format!("{}: {}, {call}", code(n), words(&e));
    if let Some(p) = path { m += &format!(" '{p}'"); }
    if let Some(p) = to { m += &format!(" -> '{p}'"); }
    let made = || -> rquickjs::Result<rquickjs::Error> {
        let x = Exception::from_message(cx.clone(), &m)?;
        let o = x.as_object();
        o.set("errno", -n)?; o.set("code", code(n))?; o.set("syscall", call)?;
        if let Some(p) = path { o.set("path", p)?; }
        if let Some(p) = to { o.set("dest", p)?; }
        Ok(x.throw())
    };
    made().unwrap_or_else(|e| e)
}
fn odd(cx: &Ctx, code: &str, m: &str) -> rquickjs::Error { match Exception::from_message(cx.clone(), m) { Ok(x) => { let _ = x.as_object().set("code", code); x.throw() } Err(e) => e } }
fn last(r: libc::c_int) -> io::Result<libc::c_int> { if r < 0 { Err(io::Error::last_os_error()) } else { Ok(r) } }
fn last_big(r: isize) -> io::Result<usize> { usize::try_from(r).map_err(|_| io::Error::last_os_error()) }
fn c(p: &str) -> io::Result<CString> { CString::new(p).map_err(|_| io::ErrorKind::InvalidInput.into()) }
/// Used only while no JavaScript runs that could change or drop them.
fn slice<'a>(b: &'a Bytes) -> &'a [u8] { /* Safety: see above. */ unsafe { b.as_bytes() }.unwrap_or(&[]) }

// ---- text as bytes ----

fn encode(s: String, how: String) -> Vec<u8> {
    match how.as_str() {
        "utf8" => s.into_bytes(),
        "utf16le" => s.encode_utf16().flat_map(u16::to_le_bytes).collect(),
        "latin1" | "ascii" => s.chars().map(|c| c as u32 as u8).collect(),
        "hex" => { let b = s.as_bytes(); let d = |c: u8| (c as char).to_digit(16); b.chunks_exact(2).map_while(|p| Some((d(p[0])? * 16 + d(p[1])?) as u8)).collect() }
        // Both alphabets are taken, and what belongs to neither is left out.
        _ => {
            let (mut v, mut bits, mut n) = (Vec::with_capacity(s.len() / 4 * 3), 0u32, 0);
            for c in s.bytes() {
                let d = match c { b'A'..=b'Z' => c - b'A', b'a'..=b'z' => c - b'a' + 26, b'0'..=b'9' => c - b'0' + 52, b'+' | b'-' => 62, b'/' | b'_' => 63, b'=' => break, _ => continue };
                bits = bits << 6 | d as u32; n += 6;
                if n >= 8 { n -= 8; v.push((bits >> n) as u8); }
            }
            v
        }
    }
}
fn decode(b: Bytes, how: String) -> String {
    use base64::Engine;
    let b = slice(&b);
    match how.as_str() {
        "utf8" => String::from_utf8_lossy(b).into_owned(),
        "utf16le" => String::from_utf16_lossy(&b.chunks_exact(2).map(|p| u16::from_le_bytes([p[0], p[1]])).collect::<Vec<_>>()),
        "latin1" => b.iter().map(|b| *b as char).collect(),
        "ascii" => b.iter().map(|b| (b & 127) as char).collect(),
        "hex" => { let mut s = String::with_capacity(b.len() * 2); for x in b { for d in [x >> 4, x & 15] { s.push(char::from_digit(d as u32, 16).unwrap()); } } s }
        "base64" => base64::prelude::BASE64_STANDARD.encode(b),
        _ => base64::prelude::BASE64_URL_SAFE_NO_PAD.encode(b),
    }
}
/// The parts of an address, after one of them was changed if that is wanted.
fn address(s: String, base: Opt<Option<String>>, part: Opt<Option<String>>, to: Opt<Option<String>>) -> Option<Vec<String>> {
    use url::{Url, quirks as q};
    let mut u = match base.0.flatten() { Some(b) => Url::parse(&b).ok()?.join(&s), None => Url::parse(&s) }.ok()?;
    if let (Some(p), Some(t)) = (part.0.flatten(), to.0.flatten()) {
        match p.as_str() {
            "href" => u = Url::parse(&t).ok()?, "search" => q::set_search(&mut u, &t), "hash" => q::set_hash(&mut u, &t), "pathname" => q::set_pathname(&mut u, &t),
            p => { let _ = match p { "protocol" => q::set_protocol(&mut u, &t), "username" => q::set_username(&mut u, &t), "password" => q::set_password(&mut u, &t), "host" => q::set_host(&mut u, &t), "hostname" => q::set_hostname(&mut u, &t), "port" => q::set_port(&mut u, &t), _ => Ok(()) }; }
        }
    }
    Some([q::href(&u), q::protocol(&u), q::username(&u), q::password(&u), q::host(&u), q::hostname(&u), q::port(&u), q::pathname(&u), q::search(&u), q::hash(&u)].map(Into::into).into_iter().chain([q::origin(&u)]).collect())
}
fn hash(a: &str, key: Option<&[u8]>, b: &[u8]) -> Vec<u8> {
    use hmac::{Hmac, KeyInit, Mac};
    use sha2::Digest;
    macro_rules! by { ($t:ty) => { match key { Some(k) => { let mut m = <Hmac<$t> as KeyInit>::new_from_slice(k).unwrap(); m.update(b); m.finalize().into_bytes().to_vec() } None => <$t>::digest(b).to_vec() } } }
    match a { "md5" => by!(md5::Md5), "sha1" => by!(sha1::Sha1), "sha224" => by!(sha2::Sha224), "sha256" => by!(sha2::Sha256), "sha384" => by!(sha2::Sha384), _ => by!(sha2::Sha512) }
}
/// The most that packed data may become, so that a small file can't fill the memory.
const UNPACKED: u64 = 256 << 20;
fn zlib(how: &str, b: &[u8], level: i32) -> io::Result<Vec<u8>> {
    use flate2::{Compression, read::*};
    let l = if level < 0 { Compression::default() } else { Compression::new(level.min(9) as u32) };
    let mut v = vec![];
    let r: &mut dyn Read = match how {
        "gzip" => &mut GzEncoder::new(b, l), "deflate" => &mut ZlibEncoder::new(b, l), "deflateRaw" => &mut DeflateEncoder::new(b, l), "inflate" => &mut ZlibDecoder::new(b), "inflateRaw" => &mut DeflateDecoder::new(b),
        "unzip" if !b.starts_with(&[0x1f, 0x8b]) => &mut ZlibDecoder::new(b), _ => &mut MultiGzDecoder::new(b),
    };
    if r.take(UNPACKED + 1).read_to_end(&mut v)? as u64 > UNPACKED { return Err(io::Error::other("too much data")); }
    Ok(v)
}

// ---- files ----

fn stat(m: &fs::Metadata) -> Vec<f64> {
    let t = |s: i64, n: i64| s as f64 * 1000. + n as f64 / 1e6;
    let born = m.created().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0., |d| d.as_secs_f64() * 1000.);
    vec![m.dev() as f64, m.ino() as f64, m.mode() as f64, m.nlink() as f64, m.uid() as f64, m.gid() as f64, m.size() as f64, m.blksize() as f64, m.blocks() as f64, t(m.atime(), m.atime_nsec()), t(m.mtime(), m.mtime_nsec()), t(m.ctime(), m.ctime_nsec()), born]
}
/// Runs something with a file that JavaScript has by its number, which stays open.
fn with<T>(fd: i32, f: impl FnOnce(&mut fs::File) -> io::Result<T>) -> io::Result<T> {
    if fd < 0 { return Err(io::Error::from_raw_os_error(libc::EBADF)); }
    // Safety: the file isn't closed here. A number that is nothing gives an error with each call.
    let mut h = std::mem::ManuallyDrop::new(unsafe { fs::File::from_raw_fd(fd) });
    f(&mut h)
}
fn mkdir(p: &str, all: bool, mode: u32) -> io::Result<Option<String>> {
    use std::os::unix::fs::DirBuilderExt;
    let make = |p: &Path| fs::DirBuilder::new().mode(mode).create(p);
    if !all { return make(Path::new(p)).map(|_| None); }
    let new: Vec<&Path> = Path::new(p).ancestors().take_while(|a| !a.as_os_str().is_empty() && !a.is_dir()).collect();
    for d in new.iter().rev() { if let Err(e) = make(d) && !d.is_dir() { return Err(e); } }
    Ok(new.last().map(|p| p.to_string_lossy().into_owned()))
}
fn remove(p: &str, all: bool, quiet: bool) -> io::Result<()> {
    let r = match fs::symlink_metadata(p) {
        Ok(m) if m.is_dir() => if all { fs::remove_dir_all(p) } else { Err(io::Error::from_raw_os_error(libc::EISDIR)) },
        Ok(_) => fs::remove_file(p), Err(e) => Err(e),
    };
    r.or_else(|e| if quiet && e.kind() == io::ErrorKind::NotFound { Ok(()) } else { Err(e) })
}
fn files<'js>(cx: &Ctx<'js>, s: &Object<'js>) -> rquickjs::Result<()> {
    macro_rules! path { ($name:literal, $call:literal, |$p:ident $(, $a:ident: $t:ty)*| $do:expr) => { s.set($name, Function::new(cx.clone(), |cx: Ctx<'js>, $p: String $(, $a: $t)*| -> rquickjs::Result<_> { let $p = $p.as_str(); (|| $do)().map_err(|e: io::Error| thrown(&cx, e, $call, Some($p), None)) })?)?; } }
    macro_rules! two { ($name:literal, $call:literal, |$a:ident, $b:ident $(, $x:ident: $t:ty)*| $do:expr) => { s.set($name, Function::new(cx.clone(), |cx: Ctx<'js>, $a: String, $b: String $(, $x: $t)*| -> rquickjs::Result<_> { let ($a, $b) = ($a.as_str(), $b.as_str()); (|| $do)().map_err(|e: io::Error| thrown(&cx, e, $call, Some($a), Some($b))) })?)?; } }
    macro_rules! fd { ($name:literal, $call:literal, |$f:ident $(, $a:ident: $t:ty)*| $do:expr) => { s.set($name, Function::new(cx.clone(), |cx: Ctx<'js>, n: i32 $(, $a: $t)*| -> rquickjs::Result<_> { with(n, |$f| $do).map_err(|e| thrown(&cx, e, $call, None, None)) })?)?; } }
    s.set("readFile", Function::new(cx.clone(), |cx: Ctx<'js>, p: String| -> rquickjs::Result<Bytes<'js>> {
        // `/dev/fd` and the like have no length, so it is only a hint.
        match fs::read(&p) { Ok(b) => Bytes::new(cx, b), Err(e) => { let k = if number(&e) == libc::EISDIR { "read" } else { "open" }; Err(thrown(&cx, e, k, (k == "open").then_some(&p), None)) } }
    })?)?;
    s.set("stat", Function::new(cx.clone(), |cx: Ctx<'js>, p: String, link: bool| if link { fs::symlink_metadata(&p) } else { fs::metadata(&p) }.map(|m| stat(&m)).map_err(|e| thrown(&cx, e, if link { "lstat" } else { "stat" }, Some(&p), None)))?)?;
    path!("access", "access", |p, mode: i32| { let c = c(p)?; /* Safety: it is a C string. */ last(unsafe { libc::access(c.as_ptr(), mode) }).map(|_| ()) });
    path!("readdir", "scandir", |p| { let mut v = vec![]; for e in fs::read_dir(p)? { let e = e?; let t = e.file_type()?; v.push((e.file_name().to_string_lossy().into_owned(), if t.is_dir() { 0o040000 } else if t.is_symlink() { 0o120000 } else if t.is_file() { 0o100000 } else { fs::symlink_metadata(e.path()).map_or(0, |m| m.mode() & 0o170000) })); } v.sort(); Ok(v.into_iter().map(|(n, m): (String, u32)| rquickjs::convert::List((n, m))).collect::<Vec<_>>()) });
    path!("mkdir", "mkdir", |p, all: bool, mode: u32| mkdir(p, all, mode));
    path!("mkdtemp", "mkdtemp", |p| { let t = c(&format!("{p}XXXXXX"))?.into_raw(); /* Safety: it is a C string that is taken back afterwards, changed in place. */ unsafe { let r = libc::mkdtemp(t); let e = io::Error::last_os_error(); let t = CString::from_raw(t); if r.is_null() { Err(e) } else { Ok(t.to_string_lossy().into_owned()) } } });
    path!("rm", "rm", |p, all: bool, quiet: bool| remove(p, all, quiet));
    path!("unlink", "unlink", |p| fs::remove_file(p));
    path!("rmdir", "rmdir", |p| fs::remove_dir(p));
    path!("realpath", "realpath", |p| fs::canonicalize(p).map(|p| p.to_string_lossy().into_owned()));
    path!("readlink", "readlink", |p| fs::read_link(p).map(|p| p.to_string_lossy().into_owned()));
    path!("chmod", "chmod", |p, mode: u32| fs::set_permissions(p, fs::Permissions::from_mode(mode)));
    path!("utimes", "utime", |p, a: f64, m: f64| { let t = |s: f64| UNIX_EPOCH + Duration::try_from_secs_f64(s).unwrap_or_default(); fs::File::open(p)?.set_times(fs::FileTimes::new().set_accessed(t(a)).set_modified(t(m))) });
    path!("open", "open", |p, flags: i32, mode: u32| { let c = c(p)?; /* Safety: it is a C string. */ last(unsafe { libc::open(c.as_ptr(), flags | libc::O_CLOEXEC, mode as libc::c_uint) }) });
    two!("rename", "rename", |a, b| fs::rename(a, b));
    two!("copy", "copyfile", |a, b, new: bool| if new && Path::new(b).exists() { Err(io::Error::from_raw_os_error(libc::EEXIST)) } else { fs::copy(a, b).map(|_| ()) });
    two!("symlink", "symlink", |a, b| symlink(a, b));
    two!("link", "link", |a, b| fs::hard_link(a, b));
    s.set("closeFd", Function::new(cx.clone(), |cx: Ctx<'js>, n: i32| if n < 3 { Ok(()) } else { /* Safety: whoever opened it is done with it. */ last(unsafe { libc::close(n) }).map(|_| ()).map_err(|e| thrown(&cx, e, "close", None, None)) })?)?;
    fd!("fstat", "fstat", |f| f.metadata().map(|m| stat(&m)));
    fd!("truncate", "ftruncate", |f, n: f64| f.set_len(n.max(0.) as u64));
    fd!("sync", "fsync", |f| f.sync_all());
    s.set("read", Function::new(cx.clone(), |cx: Ctx<'js>, n: i32, most: f64, at: f64| -> rquickjs::Result<Bytes<'js>> {
        let mut b = vec![0; (most.max(0.) as usize).min(64 << 20)];
        // Safety: the kernel writes at most as many bytes as there are.
        let got = last_big(unsafe { if at < 0. { libc::read(n, b.as_mut_ptr().cast(), b.len()) } else { libc::pread(n, b.as_mut_ptr().cast(), b.len(), at as i64) } }).map_err(|e| thrown(&cx, e, "read", None, None))?;
        b.truncate(got);
        Bytes::new(cx, b)
    })?)?;
    s.set("writeFd", Function::new(cx.clone(), |cx: Ctx<'js>, n: i32, b: Bytes<'js>, at: f64| {
        let b = slice(&b);
        // Safety: the kernel reads only what is there.
        last_big(unsafe { if at < 0. { libc::write(n, b.as_ptr().cast(), b.len()) } else { libc::pwrite(n, b.as_ptr().cast(), b.len(), at as i64) } }).map(|n| n as f64).map_err(|e| thrown(&cx, e, "write", None, None))
    })?)
}

// ---- programs ----

#[derive(Deserialize)]
struct Plan { file: String, args: Vec<String>, cwd: Option<String>, env: HashMap<String, String>, #[serde(default)] detached: bool, argv0: Option<String>, stdio: Vec<serde_json::Value>, /// Whether this program itself is meant, to run a script.
    #[serde(default)] node: bool, #[serde(default)] timeout: f64 }
fn start(p: &Plan, script: bool) -> io::Result<(std::process::Child, Option<UnixStream>)> {
    let mut args = p.args.iter().map(String::as_str).peekable();
    // A program is looked for the way its own surroundings say.
    let dirs = p.env.get("PATH").map_or("/usr/bin:/bin:/usr/sbin:/sbin", String::as_str);
    let file = if p.file.contains('/') { Path::new(p.cwd.as_deref().unwrap_or("")).join(&p.file) } else { std::env::split_paths(dirs).map(|d| d.join(&p.file)).find(|f| f.is_file()).ok_or_else(|| io::Error::from_raw_os_error(libc::ENOENT))? };
    if let Some(d) = &p.cwd && !Path::new(d).is_dir() { return Err(io::Error::from_raw_os_error(libc::ENOENT)); }
    let mut c = Command::new(file);
    if let Some(a) = &p.argv0 { c.arg0(a); }
    // What is only for Node's own engine means nothing here.
    if p.node { while args.peek().is_some_and(|a| a.starts_with("--") || a.starts_with("-r")) { args.next(); } c.args([host::NODE, &host::version()]); }
    c.args(args).env_clear().envs(&p.env).env_remove("NODE_CHANNEL_FD");
    if let Some(d) = &p.cwd { c.current_dir(d); }
    let mut io = (0..3).map(|i| {
        let v = p.stdio.get(i).cloned().unwrap_or_default();
        let fd = v.as_str().and_then(|s| s.parse().ok()).or(v.as_i64().map(|n| n as i32));
        Ok(match (v.as_str(), fd) {
            (Some("pipe"), _) => Stdio::piped(),
            // In the helper of the window, the first two are the line to the window.
            (Some("inherit"), _) if script => Stdio::inherit(),
            (Some("inherit"), _) if i == 0 => Stdio::null(),
            (Some("inherit"), _) => Stdio::from(copy(2)?),
            (_, Some(n)) if script || n > 2 => Stdio::from(copy(n)?),
            _ => Stdio::null(),
        })
    }).collect::<io::Result<Vec<_>>>()?.into_iter();
    c.stdin(io.next().unwrap()).stdout(io.next().unwrap()).stderr(io.next().unwrap());
    let line = if p.stdio.iter().any(|s| s == "ipc") { Some(UnixStream::pair()?) } else { None };
    let (fd, detached) = (line.as_ref().map(|l| l.1.as_raw_fd()), p.detached);
    if fd.is_some() { c.env("NODE_CHANNEL_FD", "3"); }
    // Safety: only calls that may be made between fork and exec.
    unsafe { c.pre_exec(move || {
        if detached { libc::setsid(); }
        if let Some(fd) = fd { if fd == 3 { last(libc::fcntl(3, libc::F_SETFD, 0))?; } else { last(libc::dup2(fd, 3))?; } }
        Ok(())
    }); }
    let child = c.spawn()?;
    Ok((child, line.map(|l| l.0)))
}
fn copy(fd: i32) -> io::Result<OwnedFd> {
    // Safety: a new number comes back, which nobody else has.
    unsafe { Ok(OwnedFd::from_raw_fd(last(libc::fcntl(fd, libc::F_DUPFD_CLOEXEC, 10))?)) }
}
/// How a program ended. A signal is told by a number above 256.
fn ended(s: std::process::ExitStatus) -> i32 { s.code().unwrap_or_else(|| 256 + s.signal().unwrap_or(9)) }

/// Passes on what can be read, until there is no more.
fn listen(tx: &Tx, n: u32, kind: &'static str, mut r: impl Read) {
    let mut b = vec![0; 65536];
    loop { match r.read(&mut b) { Ok(0) => break, Ok(k) => if tx.send(In::Event(n, kind, Val::Bytes(b[..k].to_vec()))).is_err() { return }, Err(e) if e.kind() == io::ErrorKind::Interrupted => {}, Err(_) => break } }
    let _ = tx.send(In::Event(n, kind, Val::None));
}
enum Out { Data(Vec<u8>, u32), Shut }
/// Writes what comes, and says when each piece is written. That way, whoever writes much waits for whoever reads slowly.
fn feed(tx: &Tx, rx: Receiver<Out>, w: &mut impl Write) {
    let mut ok = true;
    for o in rx { match o { Out::Data(b, id) => { ok = ok && w.write_all(&b).and_then(|_| w.flush()).is_ok(); let _ = tx.send(In::Event(id, if ok { "did" } else { "bad" }, Val::None)); } Out::Shut => break } }
}
fn messages(tx: &Tx, n: u32, s: UnixStream) {
    for l in BufReader::new(s).lines() { let Ok(l) = l else { break }; if tx.send(In::Event(n, "ipc", Val::Text(l))).is_err() { return; } }
    let _ = tx.send(In::Event(n, "ipc", Val::None));
}

// ---- sockets ----

enum Sock { Tcp(TcpStream), Unix(UnixStream) }
impl Sock {
    fn copy(&self) -> io::Result<Sock> { Ok(match self { Sock::Tcp(s) => Sock::Tcp(s.try_clone()?), Sock::Unix(s) => Sock::Unix(s.try_clone()?) }) }
    fn shut(&self, how: Shutdown) { let _ = match self { Sock::Tcp(s) => s.shutdown(how), Sock::Unix(s) => s.shutdown(how) }; }
}
impl Read for Sock { fn read(&mut self, b: &mut [u8]) -> io::Result<usize> { match self { Sock::Tcp(s) => s.read(b), Sock::Unix(s) => s.read(b) } } }
impl Write for Sock { fn write(&mut self, b: &[u8]) -> io::Result<usize> { match self { Sock::Tcp(s) => s.write(b), Sock::Unix(s) => s.write(b) } } fn flush(&mut self) -> io::Result<()> { Ok(()) } }
type Shared = Arc<Mutex<(Option<Sock>, bool)>>;
fn join(path: Option<String>, host: &str, port: u16) -> io::Result<Sock> {
    if let Some(p) = path { return UnixStream::connect(p).map(Sock::Unix); }
    let mut bad = io::Error::from_raw_os_error(libc::EHOSTUNREACH);
    for a in (host, port).to_socket_addrs()? { match TcpStream::connect_timeout(&a, Duration::from_secs(30)) { Ok(s) => { let _ = s.set_nodelay(true); return Ok(Sock::Tcp(s)); } Err(e) => bad = e } }
    Err(bad)
}
fn talk(tx: Tx, n: u32, shared: Shared, rx: Receiver<Out>, made: io::Result<Sock>) {
    let bad = |e: io::Error| { let _ = tx.send(In::Event(n, "bad", Val::Text(json!([if e.raw_os_error().is_none() { "ENOTFOUND" } else { code(number(&e)) }, format!("connect {}", if e.raw_os_error().is_none() { "ENOTFOUND" } else { code(number(&e)) })]).to_string()))); };
    let (mut s, r) = match made.and_then(|s| { let r = s.copy()?; Ok((s, r)) }) { Ok(v) => v, Err(e) => return bad(e) };
    { let mut g = shared.lock().unwrap(); if g.1 { return s.shut(Shutdown::Both); } g.0 = s.copy().ok(); }
    let at = match &s { Sock::Tcp(s) => (s.peer_addr().ok(), s.local_addr().ok()), _ => (None, None) };
    let _ = tx.send(In::Event(n, "open", Val::Text(json!([at.0.map(|a| a.ip().to_string()), at.0.map(|a| a.port()), at.1.map(|a| a.port())]).to_string())));
    { let tx = tx.clone(); std::thread::spawn(move || listen(&tx, n, "out", r)); }
    feed(&tx, rx, &mut s);
    s.shut(Shutdown::Write);
}

// ---- web requests ----

#[derive(Deserialize)]
struct Ask { url: String, method: String, heads: Vec<(String, String)>, loose: bool }
fn web(tx: Tx, n: u32, a: Ask, body: Vec<u8>, stop: Arc<AtomicBool>) {
    let bad = |code: &str, m: String| { let _ = tx.send(In::Event(n, "bad", Val::Text(json!([code, m]).to_string()))); };
    let agent: ureq::Agent = ureq::Agent::config_builder().http_status_as_error(false).max_redirects(0).max_redirects_will_error(false).allow_non_standard_methods(true).user_agent("kalpa-code").accept_encoding("identity").timeout_connect(Some(Duration::from_secs(30))).tls_config(ureq::tls::TlsConfig::builder().disable_verification(a.loose).build()).build().into();
    let mut r = ureq::http::Request::builder().method(a.method.as_str()).uri(&a.url);
    for (k, v) in &a.heads { if !matches!(k.as_str(), "content-length" | "transfer-encoding" | "connection" | "host" | "accept-encoding") { r = r.header(k, v); } }
    let sends = !body.is_empty() || matches!(a.method.as_str(), "POST" | "PUT" | "PATCH");
    let got = if sends { r.body(body).map_err(|e| e.to_string()).map(|r| agent.run(r)) } else { r.body(()).map_err(|e| e.to_string()).map(|r| agent.run(r)) };
    let mut r = match got { Ok(Ok(r)) => r, Err(m) => return bad("ERR_INVALID_URL", m), Ok(Err(e)) => return match e { ureq::Error::Io(e) => bad(code(number(&e)), format!("connect {}", code(number(&e)))), ureq::Error::HostNotFound => bad("ENOTFOUND", format!("getaddrinfo ENOTFOUND {}", a.url)), ureq::Error::Timeout(_) => bad("ETIMEDOUT", "connect ETIMEDOUT".into()), e => bad("ECONNRESET", e.to_string()) } };
    let heads: Vec<_> = r.headers().iter().map(|(k, v)| (k.as_str().to_string(), String::from_utf8_lossy(v.as_bytes()).into_owned())).collect();
    let _ = tx.send(In::Event(n, "open", Val::Text(json!({"status":r.status().as_u16(),"reason":r.status().canonical_reason().unwrap_or(""),"heads":heads}).to_string())));
    let (mut b, mut read) = (vec![0; 65536], r.body_mut().as_reader());
    loop { if stop.load(Ordering::Relaxed) { return; } match read.read(&mut b) { Ok(0) => break, Ok(k) => if tx.send(In::Event(n, "out", Val::Bytes(b[..k].to_vec()))).is_err() { return }, Err(e) => return bad("ECONNRESET", e.to_string()) } }
    let _ = tx.send(In::Event(n, "out", Val::None));
}

// ---- all of it together ----

/// Something that goes on outside, by its number.
#[derive(Default)]
struct Thing { to: Option<Sender<Out>>, line: Option<UnixStream>, child: Option<(u32, bool, Arc<AtomicBool>)>, sock: Option<Shared>, over: Option<Arc<AtomicBool>>, wake: Option<(Option<String>, u16)>, /// It watches for as long as it is kept.
    _watch: Option<notify::RecommendedWatcher> }
/// Everything that was started. The programs among it end with it.
#[derive(Clone, Default)]
pub struct Things(Rc<RefCell<HashMap<u32, Thing>>>);
impl Things {
    pub fn end(&self) {
        for t in self.0.borrow().values() { if let Some((pid, false, gone)) = &t.child && !gone.load(Ordering::SeqCst) { /* Safety: it is a child that hasn't been waited for. */ unsafe { libc::kill(*pid as i32, libc::SIGTERM); } } }
    }
}
type Peers = Arc<Mutex<HashMap<u32, Sock>>>;

/// `sys`, and the function of `node.js` that wants it. `argv` is what a script was started with, and nothing in the helper of a window.
pub fn set<'js>(cx: &Ctx<'js>, host: &Object<'js>, tx: Tx, argv: Option<&[String]>, things: Things) -> rquickjs::Result<()> {
    let (s, all, script) = (Object::new(cx.clone())?, things.0, argv.is_some());
    macro_rules! f { ($name:literal, $f:expr) => { s.set($name, Function::new(cx.clone(), $f)?)?; } }
    let born = Instant::now();
    f!("now", move || born.elapsed().as_secs_f64() * 1000.);
    f!("encode", |cx: Ctx<'js>, t: String, how: String| Bytes::new(cx, encode(t, how)));
    f!("decode", |b: Bytes<'js>, how: String| decode(b, how));
    f!("valid", |b: Bytes<'js>| std::str::from_utf8(slice(&b)).is_ok());
    f!("url", address);
    f!("glob", |p: String, g: String| globset::GlobBuilder::new(&g).literal_separator(true).build().is_ok_and(|g| g.compile_matcher().is_match(p)));
    f!("cwd", || std::env::current_dir().map_or("/".into(), |p| p.to_string_lossy().into_owned()));
    f!("chdir", |cx: Ctx<'js>, p: String| std::env::set_current_dir(&p).map_err(|e| thrown(&cx, e, "chdir", Some(&p), None)));
    f!("hash", |cx: Ctx<'js>, a: String, key: Option<Bytes<'js>>, b: Bytes<'js>| Bytes::new(cx, hash(&a, key.as_ref().map(|k| slice(k)), slice(&b))));
    f!("random", |cx: Ctx<'js>, n: usize| { let mut b = vec![0u8; n.min(64 << 20)]; if ring::rand::SecureRandom::fill(&ring::rand::SystemRandom::new(), &mut b).is_err() { return Err(odd(&cx, "ERR_OPERATION_FAILED", "The system gave no random numbers")); } Bytes::new(cx, b) });
    f!("zlib", |cx: Ctx<'js>, how: String, b: Bytes<'js>, level: i32| match zlib(&how, slice(&b), level) { Ok(v) => Bytes::new(cx, v), Err(e) => Err(odd(&cx, "Z_DATA_ERROR", &e.to_string())) });
    f!("memory", || { let mut u = std::mem::MaybeUninit::<libc::rusage>::zeroed(); /* Safety: it fills in `u`, which is also valid as it was. */ unsafe { libc::getrusage(libc::RUSAGE_SELF, u.as_mut_ptr()); u.assume_init().ru_maxrss as f64 } });
    f!("exit", { let all = Things(all.clone()); move |code: i32| -> () { all.end(); let _ = io::stdout().flush(); std::process::exit(code) } });
    f!("os", system);
    f!("about", { let argv = argv.map(<[String]>::to_vec); move || about(argv.as_deref()) });
    files(cx, &s)?;

    f!("spawn", { let (all, tx) = (all.clone(), tx.clone()); move |cx: Ctx<'js>, n: u32, plan: String| -> rquickjs::Result<u32> {
        let p: Plan = serde_json::from_str(&plan).map_err(|e| odd(&cx, "ERR_INVALID_ARG_VALUE", &e.to_string()))?;
        let (mut c, line) = start(&p, script).map_err(|e| thrown(&cx, e, "spawn", None, None))?;
        let (pid, gone) = (c.id(), Arc::new(AtomicBool::new(false)));
        let mut t = Thing { child: Some((pid, p.detached, gone.clone())), ..Default::default() };
        if let Some(mut i) = c.stdin.take() { let (a, rx) = channel(); t.to = Some(a); let tx = tx.clone(); std::thread::spawn(move || feed(&tx, rx, &mut i)); }
        if let Some(o) = c.stdout.take() { let tx = tx.clone(); std::thread::spawn(move || listen(&tx, n, "out", o)); }
        if let Some(e) = c.stderr.take() { let tx = tx.clone(); std::thread::spawn(move || listen(&tx, n, "err", e)); }
        if let Some(l) = line { if let Ok(r) = l.try_clone() { let tx = tx.clone(); std::thread::spawn(move || messages(&tx, n, r)); } t.line = Some(l); }
        let tx = tx.clone();
        std::thread::spawn(move || {
            // It is only marked as gone, and then its number is given back. Otherwise a signal could reach another program.
            let mut i = std::mem::MaybeUninit::<libc::siginfo_t>::zeroed();
            // Safety: it only fills in `i`.
            while unsafe { libc::waitid(libc::P_PID, pid, i.as_mut_ptr(), libc::WEXITED | libc::WNOWAIT) } < 0 && io::Error::last_os_error().kind() == io::ErrorKind::Interrupted {}
            gone.store(true, Ordering::SeqCst);
            let _ = tx.send(In::Event(n, "exit", c.wait().map_or(Val::Text("1".into()), |s| Val::Text(ended(s).to_string()))));
        });
        all.borrow_mut().insert(n, t);
        Ok(pid)
    } });
    f!("spawnSync", move |cx: Ctx<'js>, plan: String, input: Opt<Option<Bytes<'js>>>| -> rquickjs::Result<rquickjs::convert::List<(u32, i32, Bytes<'js>, Bytes<'js>)>> {
        let p: Plan = serde_json::from_str(&plan).map_err(|e| odd(&cx, "ERR_INVALID_ARG_VALUE", &e.to_string()))?;
        let (mut c, _) = start(&p, script).map_err(|e| thrown(&cx, e, "spawnSync", None, None))?;
        let (pid, i) = (c.id(), input.0.flatten().map(|b| slice(&b).to_vec()).unwrap_or_default());
        if let Some(mut w) = c.stdin.take() { std::thread::spawn(move || w.write_all(&i)); }
        let all = |r: Option<Box<dyn Read + Send>>| std::thread::spawn(move || { let mut v = vec![]; if let Some(mut r) = r { let _ = r.read_to_end(&mut v); } v });
        let (a, b) = (all(c.stdout.take().map(|r| Box::new(r) as _)), all(c.stderr.take().map(|r| Box::new(r) as _)));
        let end = (p.timeout > 0.).then(|| Instant::now() + Duration::from_secs_f64(p.timeout / 1000.));
        let s = loop { match end { None => break c.wait(), Some(e) => match c.try_wait() { Ok(Some(s)) => break Ok(s), Ok(None) if Instant::now() > e => { /* Safety: it hasn't been waited for, so the number is still its own. */ unsafe { libc::kill(pid as i32, libc::SIGTERM); } std::thread::sleep(Duration::from_millis(200)); if let Ok(Some(s)) = c.try_wait() { break Ok(s); } let _ = c.kill(); break c.wait(); } Ok(None) => std::thread::sleep(Duration::from_millis(5)), Err(e) => break Err(e) } } };
        let s = s.map_err(|e| thrown(&cx, e, "spawnSync", None, None))?;
        Ok(rquickjs::convert::List((pid, ended(s), Bytes::new(cx.clone(), a.join().unwrap_or_default())?, Bytes::new(cx, b.join().unwrap_or_default())?)))
    });
    f!("kill", { let all = all.clone(); move |pid: i32, sig: i32| {
        // A child of ours that has ended isn't there any more, whoever has its number now.
        if all.borrow().values().any(|t| t.child.as_ref().is_some_and(|c| c.0 as i32 == pid && c.2.load(Ordering::SeqCst))) { return false; }
        /* Safety: a plain system call. */ unsafe { libc::kill(pid, sig) == 0 }
    } });
    f!("write", { let (all, tx) = (all.clone(), tx.clone()); move |n: u32, b: Bytes<'js>, id: u32| { let ok = all.borrow().get(&n).and_then(|t| t.to.as_ref()).is_some_and(|s| s.send(Out::Data(slice(&b).to_vec(), id)).is_ok()); if !ok { let tx = tx.clone(); std::thread::spawn(move || tx.send(In::Event(id, "bad", Val::None))); } } });
    f!("shut", { let all = all.clone(); move |n: u32| { if let Some(t) = all.borrow_mut().get_mut(&n) && let Some(s) = t.to.take() { let _ = s.send(Out::Shut); } } });
    f!("close", { let all = all.clone(); move |n: u32| {
        let Some(t) = all.borrow_mut().remove(&n) else { return };
        if let Some(s) = t.sock { let mut g = s.lock().unwrap(); g.1 = true; if let Some(s) = g.0.take() { s.shut(Shutdown::Both); } }
        if let Some(o) = t.over { o.store(true, Ordering::SeqCst); }
        // Whoever waits for someone to come is woken by a last visit, and sees that it is over.
        if let Some((path, port)) = t.wake { let _ = join(path.clone(), "127.0.0.1", port); if let Some(p) = path { let _ = fs::remove_file(p); } }
    } });
    let line = |s: &UnixStream, m: String| { let mut s = s; s.write_all((m + "\n").as_bytes()).is_ok() };
    f!("ipc", { let all = all.clone(); move |n: u32, m: String| all.borrow().get(&n).and_then(|t| t.line.as_ref()).is_some_and(|s| line(s, m)) });
    f!("unipc", { let all = all.clone(); move |n: u32| if let Some(s) = all.borrow_mut().get_mut(&n).and_then(|t| t.line.take()) { let _ = s.shutdown(Shutdown::Both); } });
    // The same line, seen from the other end.
    let up: Rc<RefCell<Option<UnixStream>>> = Default::default();
    f!("joinIpc", { let (up, tx) = (up.clone(), tx.clone()); move |n: u32| {
        // Safety: whoever started this program left the line open under this number, and it is taken only once.
        let s = unsafe { UnixStream::from_raw_fd(host::line().unwrap_or(3)) };
        let _ = unsafe { libc::fcntl(s.as_raw_fd(), libc::F_SETFD, libc::FD_CLOEXEC) };
        if let Ok(r) = s.try_clone() { let tx = tx.clone(); std::thread::spawn(move || messages(&tx, n, r)); }
        *up.borrow_mut() = Some(s);
    } });
    f!("sendIpc", { let up = up.clone(); move |m: String| up.borrow().as_ref().is_some_and(|s| line(s, m)) });
    f!("leaveIpc", { let up = up.clone(); move || if let Some(s) = up.borrow_mut().take() { let _ = s.shutdown(Shutdown::Both); } });
    f!("stdin", { let tx = tx.clone(); move |n: u32| { let tx = tx.clone(); std::thread::spawn(move || listen(&tx, n, "out", io::stdin())); } });

    let peers: Peers = Default::default();
    f!("connect", { let (all, tx) = (all.clone(), tx.clone()); move |n: u32, path: Option<String>, host: String, port: u16| {
        let ((to, rx), shared) = (channel(), Shared::default());
        all.borrow_mut().insert(n, Thing { to: Some(to), sock: Some(shared.clone()), ..Default::default() });
        let tx = tx.clone();
        std::thread::spawn(move || { let made = join(path, &host, port); talk(tx, n, shared, rx, made) });
    } });
    f!("accept", { let (all, tx, peers) = (all.clone(), tx.clone(), peers.clone()); move |n: u32, k: u32| {
        let Some(s) = peers.lock().unwrap().remove(&k) else { return };
        let ((to, rx), shared) = (channel(), Shared::default());
        all.borrow_mut().insert(n, Thing { to: Some(to), sock: Some(shared.clone()), ..Default::default() });
        let tx = tx.clone();
        std::thread::spawn(move || talk(tx, n, shared, rx, Ok(s)));
    } });
    f!("listen", { let (all, tx) = (all.clone(), tx.clone()); move |cx: Ctx<'js>, n: u32, path: Option<String>, host: String, port: u16| -> rquickjs::Result<Value<'js>> {
        let over = Arc::new(AtomicBool::new(false));
        static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(1);
        let (tx, peers, o) = (tx.clone(), peers.clone(), over.clone());
        let come = move |s: io::Result<Sock>| { if o.load(Ordering::SeqCst) { return false; } if let Ok(s) = s { let k = NEXT.fetch_add(1, Ordering::Relaxed); peers.lock().unwrap().insert(k, s); return tx.send(In::Event(n, "peer", Val::Text(k.to_string()))).is_ok(); } true };
        let (at, wake) = if let Some(p) = path {
            let l = UnixListener::bind(&p).map_err(|e| thrown(&cx, e, "listen", Some(&p), None))?;
            std::thread::spawn(move || while come(l.accept().map(|a| Sock::Unix(a.0))) {});
            (p.clone().into_js(&cx)?, (Some(p), 0))
        } else {
            // Without another wish only this Mac can reach it.
            let l = TcpListener::bind((host.as_str(), port)).map_err(|e| thrown(&cx, e, "listen", None, None))?;
            let port = l.local_addr().map_or(port, |a| a.port());
            std::thread::spawn(move || while come(l.accept().map(|a| Sock::Tcp(a.0))) {});
            (port.into_js(&cx)?, (None, port))
        };
        all.borrow_mut().insert(n, Thing { over: Some(over), wake: Some(wake), ..Default::default() });
        Ok(at)
    } });
    f!("lookup", { let tx = tx.clone(); move |n: u32, host: String| { let tx = tx.clone(); std::thread::spawn(move || { let r = (host.as_str(), 0).to_socket_addrs().map(|a| { let mut v: Vec<String> = vec![]; for x in a { let x = x.ip().to_string(); if !v.contains(&x) { v.push(x); } } v }); let _ = tx.send(match r { Ok(v) if !v.is_empty() => In::Event(n, "did", Val::Text(json!(v).to_string())), _ => In::Event(n, "bad", Val::None) }); }); } });
    f!("http", { let (all, tx) = (all.clone(), tx.clone()); move |cx: Ctx<'js>, n: u32, a: String, body: Bytes<'js>| -> rquickjs::Result<()> {
        let (a, stop): (Ask, _) = (serde_json::from_str(&a).map_err(|e| odd(&cx, "ERR_INVALID_ARG_VALUE", &e.to_string()))?, Arc::new(AtomicBool::new(false)));
        all.borrow_mut().insert(n, Thing { over: Some(stop.clone()), ..Default::default() });
        let (tx, body) = (tx.clone(), slice(&body).to_vec());
        std::thread::spawn(move || web(tx, n, a, body, stop));
        Ok(())
    } });
    f!("watch", { let (all, tx) = (all.clone(), tx.clone()); move |cx: Ctx<'js>, n: u32, p: String, deep: bool| -> rquickjs::Result<()> {
        use notify::{EventKind as K, RecursiveMode, Watcher, event::ModifyKind};
        let bad = |e: notify::Error| match e.kind { notify::ErrorKind::Io(e) => thrown(&cx, e, "watch", Some(&p), None), notify::ErrorKind::PathNotFound => thrown(&cx, io::Error::from_raw_os_error(libc::ENOENT), "watch", Some(&p), None), e => odd(&cx, "EIO", &format!("{e:?}")) };
        // The Mac tells of the real place, whatever way led there.
        let (root, tx) = (fs::canonicalize(&p).map_err(|e| thrown(&cx, e, "watch", Some(&p), None))?, tx.clone());
        let (real, given) = (root.clone(), PathBuf::from(&p));
        let mut w = notify::recommended_watcher(move |e: notify::Result<notify::Event>| {
            let Ok(e) = e else { return };
            let kind = match e.kind { K::Create(_) | K::Remove(_) | K::Modify(ModifyKind::Name(_)) => "rename", K::Modify(_) => "change", _ => return };
            for f in e.paths { let _ = tx.send(In::Event(n, "file", Val::Text(json!([kind, f.strip_prefix(&real).map_or(f.clone(), |r| if r.as_os_str().is_empty() { given.clone() } else { given.join(r) })]).to_string()))); }
        }).map_err(bad)?;
        w.watch(&root, if deep { RecursiveMode::Recursive } else { RecursiveMode::NonRecursive }).map_err(bad)?;
        all.borrow_mut().insert(n, Thing { _watch: Some(w), ..Default::default() });
        Ok(())
    } });

    let mut o = rquickjs::context::EvalOptions::default();
    o.filename = Some("node.js".into());
    host.set("sys", s)?;
    host.set("node", cx.eval_with_options::<Function, _>(CODE, o)?)
}

/// What Node calls the system.
const SYSTEM: &str = if cfg!(target_os = "macos") { "darwin" } else { "linux" };
/// The processor's name, the memory in bytes and the seconds since the start.
#[cfg(target_os = "macos")]
fn machine() -> (String, u64, f64) {
    let up = sysctl(c"kern.boottime").first_chunk::<8>().map_or(0., |b| UNIX_EPOCH.elapsed().unwrap_or_default().as_secs_f64() - i64::from_ne_bytes(*b) as f64);
    (String::from_utf8_lossy(&sysctl(c"machdep.cpu.brand_string")).trim_end_matches('\0').to_string(), <[u8; 8]>::try_from(sysctl(c"hw.memsize")).map_or(0, u64::from_ne_bytes), up)
}
#[cfg(not(target_os = "macos"))]
fn machine() -> (String, u64, f64) {
    let read = |p: &str| fs::read_to_string(p).unwrap_or_default();
    let after = |t: &str, k: &str| t.lines().find_map(|l| l.strip_prefix(k)?.split_once(':').map(|v| v.1.trim().to_string())).unwrap_or_default();
    let memory = after(&read("/proc/meminfo"), "MemTotal").split(' ').next().and_then(|n| n.parse::<u64>().ok()).unwrap_or(0) << 10;
    (after(&read("/proc/cpuinfo"), "model name"), memory, read("/proc/uptime").split(' ').next().and_then(|n| n.parse().ok()).unwrap_or(0.))
}
#[cfg(target_os = "macos")]
fn sysctl(name: &std::ffi::CStr) -> Vec<u8> {
    let mut n = 0;
    // Safety: the first call only asks for the length, and the second fills in no more than that.
    unsafe { if libc::sysctlbyname(name.as_ptr(), std::ptr::null_mut(), &mut n, std::ptr::null_mut(), 0) != 0 { return vec![]; } let mut v = vec![0u8; n]; if libc::sysctlbyname(name.as_ptr(), v.as_mut_ptr().cast(), &mut n, std::ptr::null_mut(), 0) != 0 { return vec![]; } v.truncate(n); v }
}
fn arch() -> &'static str { if cfg!(target_arch = "aarch64") { "arm64" } else { "x64" } }
fn system() -> String {
    let mut u = std::mem::MaybeUninit::<libc::utsname>::zeroed();
    // Safety: all zeros is a valid `utsname`, and each of its texts ends with a zero.
    let u = unsafe { libc::uname(u.as_mut_ptr()); u.assume_init() };
    let s = |c: &[libc::c_char]| unsafe { std::ffi::CStr::from_ptr(c.as_ptr()) }.to_string_lossy().into_owned();
    let (cpu, memory, up) = machine();
    // Safety: plain system calls.
    let (uid, gid) = unsafe { (libc::getuid(), libc::getgid()) };
    json!({"platform":SYSTEM,"type":s(&u.sysname),"release":s(&u.release),"version":s(&u.version),"machine":s(&u.machine),"host":s(&u.nodename),"arch":arch(),"home":config::home(),"cpus":std::thread::available_parallelism().map_or(1, usize::from),"cpu":cpu,"memory":memory,"uptime":up,"uid":uid,"gid":gid}).to_string()
}
fn about(argv: Option<&[String]>) -> String {
    let exe = std::env::current_exe().unwrap_or_default();
    let env: HashMap<String, String> = std::env::vars_os().filter_map(|(k, v)| Some((k.into_string().ok()?, String::from_utf8_lossy(v.as_bytes()).into_owned()))).filter(|(k, _)| k != "NODE_CHANNEL_FD").collect();
    // Safety: plain system calls.
    let (uid, gid) = unsafe { (libc::getuid(), libc::getgid()) };
    let all: Vec<String> = [exe.to_string_lossy().into_owned()].into_iter().chain(argv.unwrap_or_default().iter().cloned()).collect();
    json!({"exe":exe,"argv":all,"env":env,"pid":std::process::id(),"ppid":std::os::unix::process::parent_id(),"platform":SYSTEM,"arch":arch(),"uid":uid,"gid":gid,"ipc":argv.is_some() && host::line().is_some()}).to_string()
}
