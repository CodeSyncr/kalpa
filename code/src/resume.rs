//! Downloads that continue where they stopped. What has come is kept in `downloads` under the hash of the whole file,
//! so the next try asks only for the rest, also after the app was closed. Nothing counts until that hash is right.
use crate::{config, extensions};
use sha2::{Digest, Sha256};
use std::{fs::{File, OpenOptions}, io::{Read, Write}, path::{Path, PathBuf}, time::Duration};

enum Broken { /// Asking again may help.
    Lost(String), No(anyhow::Error) }

fn dir() -> PathBuf { config::data_dir().join("downloads") }
fn part(dir: &Path, sum: &str) -> PathBuf { dir.join(format!("{sum}.part")) }
/// How much of a file is here from before.
pub fn begun(sum: &str) -> u64 { part(&dir(), sum).metadata().map_or(0, |m| m.len()) }
/// Whether any download was cut short.
pub fn any() -> bool { std::fs::read_dir(dir()).is_ok_and(|mut d| d.any(|f| f.is_ok_and(|f| f.metadata().is_ok_and(|m| m.len() > 0)))) }

/// Fetches the file with this SHA-256. `so_far` is told how much of it is here, with what came earlier.
pub fn fetch(url: &str, sum: &str, limit: u64, so_far: impl Fn(usize)) -> anyhow::Result<Vec<u8>> { fetch_in(&dir(), url, sum, limit, so_far, Duration::from_secs(1)) }
fn fetch_in(dir: &Path, url: &str, sum: &str, limit: u64, so_far: impl Fn(usize), pause: Duration) -> anyhow::Result<Vec<u8>> {
    extensions::secure(url)?;
    anyhow::ensure!(sum.len() == 64 && sum.bytes().all(|b| b.is_ascii_hexdigit()), "a bad hash");
    std::fs::create_dir_all(dir)?;
    // Of versions nobody wants any more.
    for f in std::fs::read_dir(dir)?.flatten() { if f.metadata().and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().is_ok_and(|t| t.as_secs() > 14 * 86400)) { let _ = std::fs::remove_file(f.path()); } }
    let path = part(dir, sum);
    let mut f = OpenOptions::new().read(true).append(true).create(true).open(&path)?;
    // Another window may be fetching the same file. Then this one finds it finished.
    f.lock()?;
    let mut v = vec![];
    f.read_to_end(&mut v)?;
    let right = |v: &[u8]| Sha256::digest(v).iter().map(|b| format!("{b:02x}")).collect::<String>().eq_ignore_ascii_case(sum);
    let (mut old, mut came, mut tries) = (!v.is_empty(), false, 0u32);
    if !(old && right(&v)) {
        loop {
            so_far(v.len());
            let before = v.len();
            match more(url, &mut v, &mut f, limit, &so_far) {
                Ok(()) if right(&v) => break,
                // What was here from before may have been damaged, so once more without it.
                Ok(()) if old => { old = false; v.clear(); f.set_len(0)?; }
                Ok(()) => { f.set_len(0)?; let _ = std::fs::remove_file(&path); anyhow::bail!("the download isn't the file that was expected"); }
                Err(Broken::No(e)) => return Err(e),
                Err(Broken::Lost(e)) => {
                    if v.len() > before { came = true; tries = 0; }
                    tries += 1;
                    if tries > if came { 6 } else { 3 } {
                        if v.is_empty() { anyhow::bail!("{e}"); }
                        anyhow::bail!("the connection was lost ({e}). What has come is kept, and the next try goes on from there");
                    }
                    std::thread::sleep(pause * (1 << (tries - 1)).min(15));
                }
            }
        }
    }
    let _ = std::fs::remove_file(&path);
    Ok(v)
}
/// Asks for what is missing and adds it to `v` and `f`.
fn more(url: &str, v: &mut Vec<u8>, f: &mut File, limit: u64, so_far: &impl Fn(usize)) -> Result<(), Broken> {
    let lost = |e: &dyn std::fmt::Display| Broken::Lost(e.to_string());
    let s = |n| Some(Duration::from_secs(n));
    let mut ask = ureq::get(url).config().timeout_connect(s(8)).timeout_recv_response(s(30)).timeout_per_read(s(30)).build().header("User-Agent", "Kalpa-Code").header("Accept-Encoding", "identity");
    if !v.is_empty() { ask = ask.header("Range", format!("bytes={}-", v.len())); }
    let mut r = match ask.call() {
        Ok(r) => r,
        // There is nothing after what we have.
        Err(ureq::Error::StatusCode(416)) => return Ok(()),
        Err(e @ ureq::Error::StatusCode(408 | 429 | 500..)) => return Err(lost(&e)),
        Err(e @ ureq::Error::StatusCode(_)) => return Err(Broken::No(e.into())),
        Err(e) => return Err(lost(&e)),
    };
    let head = |k: &str| r.headers().get(k).and_then(|h| h.to_str().ok()).unwrap_or("").to_string();
    let goes_on = r.status() == 206;
    if goes_on && !head("content-range").starts_with(&format!("bytes {}-", v.len())) { return Err(Broken::No(anyhow::anyhow!("the server sent another part than was asked for"))); }
    let size = head("content-length").parse::<u64>().ok();
    // A server that can't go on sends it all again.
    let mut skip = if goes_on { 0 } else { v.len() };
    let (mut from, mut buf, mut got) = (r.body_mut().as_reader(), vec![0; 64 << 10], 0u64);
    loop {
        let n = from.read(&mut buf).map_err(|e| lost(&e))?;
        if n == 0 { break; }
        got += n as u64;
        let new = &buf[skip.min(n)..n];
        skip -= skip.min(n);
        if (v.len() + new.len()) as u64 > limit { return Err(Broken::No(anyhow::anyhow!("the file is too large"))); }
        f.write_all(new).map_err(|e| Broken::No(e.into()))?;
        v.extend_from_slice(new);
        so_far(v.len());
    }
    if size.is_some_and(|s| got < s) { return Err(lost(&"it ended early")); }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{io::{BufRead, BufReader}, net::TcpListener, prelude::v1::test, sync::{Arc, Mutex}};

    /// Serves `body`, and hangs up after `cut` bytes of each answer. Notes where each request wanted to start.
    fn serve(body: Vec<u8>, cut: usize, ranges: bool) -> (String, Arc<Mutex<Vec<usize>>>) {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let (at, asked) = (format!("http://127.0.0.1:{}/f", l.local_addr().unwrap().port()), Arc::new(Mutex::new(vec![])));
        let a = asked.clone();
        std::thread::spawn(move || for c in l.incoming().flatten() {
            let mut from = 0;
            for line in BufReader::new(&c).lines().map_while(Result::ok).take_while(|l| !l.is_empty()) { if let Some(r) = line.to_lowercase().strip_prefix("range: bytes=") { from = r.trim_end_matches('-').parse().unwrap(); } }
            a.lock().unwrap().push(from);
            let mut c = c;
            let _ = if ranges && from >= body.len() { write!(c, "HTTP/1.1 416 No\r\nContent-Length: 0\r\nConnection: close\r\n\r\n") }
            else {
                let (start, line) = if ranges && from > 0 { (from, format!("206 Part\r\nContent-Range: bytes {from}-{}/{}", body.len() - 1, body.len())) } else { (0, "200 OK".into()) };
                write!(c, "HTTP/1.1 {line}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len() - start).and_then(|_| c.write_all(&body[start..body.len().min(start + cut)]))
            };
        });
        (at, asked)
    }
    fn sum(b: &[u8]) -> String { Sha256::digest(b).iter().map(|b| format!("{b:02x}")).collect() }
    fn body() -> Vec<u8> { (0..300_000u32).map(|i| (i * 7 % 251) as u8).collect() }
    struct Dir(PathBuf);
    impl Drop for Dir { fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.0); } }
    fn tmp(n: &str) -> Dir { Dir(std::env::temp_dir().join(format!("kalpa-resume-{n}-{}", std::process::id()))) }
    const FAST: Duration = Duration::from_millis(1);

    #[test]
    fn goes_on_after_each_cut() {
        let (d, b) = (tmp("cut"), body());
        let (url, asked) = serve(b.clone(), 100_000, true);
        let told = Mutex::new(vec![]);
        assert!(fetch_in(&d.0, &url, &sum(&b), 1 << 20, |n| told.lock().unwrap().push(n), FAST).unwrap() == b);
        assert_eq!(*asked.lock().unwrap(), [0, 100_000, 200_000]);
        let told = told.into_inner().unwrap();
        assert!(told.is_sorted() && told.last() == Some(&b.len()));
        assert!(!part(&d.0, &sum(&b)).exists());
    }
    #[test]
    fn goes_on_after_the_app_was_closed() {
        let (d, b) = (tmp("closed"), body());
        std::fs::create_dir_all(&d.0).unwrap();
        for (have, want) in [(&b[..120_000], vec![120_000]), (&b[..], vec![])] {
            std::fs::write(part(&d.0, &sum(&b)), have).unwrap();
            let (url, asked) = serve(b.clone(), usize::MAX / 2, true);
            assert!(fetch_in(&d.0, &url, &sum(&b), 1 << 20, |_| {}, FAST).unwrap() == b);
            assert_eq!(*asked.lock().unwrap(), want);
        }
    }
    #[test]
    fn a_damaged_part_is_fetched_again() {
        let (d, b) = (tmp("bad"), body());
        std::fs::create_dir_all(&d.0).unwrap();
        for n in [5000, 300_000, 400_000] {
            std::fs::write(part(&d.0, &sum(&b)), vec![9; n]).unwrap();
            let (url, asked) = serve(b.clone(), usize::MAX / 2, true);
            assert!(fetch_in(&d.0, &url, &sum(&b), 1 << 20, |_| {}, FAST).unwrap() == b);
            assert_eq!(*asked.lock().unwrap(), [n, 0]);
        }
    }
    #[test]
    fn a_server_that_cannot_go_on() {
        let (d, b) = (tmp("all"), body());
        std::fs::create_dir_all(&d.0).unwrap();
        std::fs::write(part(&d.0, &sum(&b)), &b[..70_000]).unwrap();
        let (url, _) = serve(b.clone(), usize::MAX / 2, false);
        assert!(fetch_in(&d.0, &url, &sum(&b), 1 << 20, |_| {}, FAST).unwrap() == b);
    }
    #[test]
    fn keeps_what_came_and_refuses_what_is_wrong() {
        let (d, b) = (tmp("no"), body());
        // It never gets past the first bytes, as the server can't go on.
        let (url, asked) = serve(b.clone(), 1000, false);
        let e = fetch_in(&d.0, &url, &sum(&b), 1 << 20, |_| {}, FAST).unwrap_err().to_string();
        assert!(e.contains("What has come is kept"), "{e}");
        assert_eq!((asked.lock().unwrap().len(), part(&d.0, &sum(&b)).metadata().unwrap().len()), (7, 1000));
        let (url, _) = serve(b.clone(), usize::MAX / 2, true);
        assert!(fetch_in(&d.0, &url, &sum(b"other"), 1 << 20, |_| {}, FAST).unwrap_err().to_string().contains("expected"));
        assert!(!part(&d.0, &sum(b"other")).exists());
        assert!(fetch_in(&d.0, &url, &sum(b"large"), 1000, |_| {}, FAST).unwrap_err().to_string().contains("too large"));
        assert!(fetch_in(&d.0, "http://kalpa.example/f", &sum(&b), 1000, |_| {}, FAST).is_err() && fetch_in(&d.0, &url, "../x", 1000, |_| {}, FAST).is_err());
    }
    #[test]
    fn two_at_once_fetch_it_once() {
        let (d, b) = (tmp("two"), body());
        let (url, asked) = serve(b.clone(), 100_000, true);
        std::thread::scope(|s| for _ in 0..2 { s.spawn(|| assert!(fetch_in(&d.0, &url, &sum(&b), 1 << 20, |_| {}, Duration::from_millis(30)).unwrap() == b)); });
        assert_eq!(asked.lock().unwrap().len(), 3);
    }
}
