//! Kalpa-compositor's Game Mode socket (compositor/src/game.rs): what is in
//! front, how fast it draws, and the frame limit.

use std::{
    os::unix::net::UnixDatagram,
    path::PathBuf,
    sync::atomic::{AtomicU32, Ordering},
    time::Duration,
};

/// Send a command; the answer, or None if there is no such compositor.
pub fn send(command: &str) -> Option<String> {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let dir = PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR")?);
    let to = dir.join(format!("kalpa-game-{}", std::env::var("WAYLAND_DISPLAY").ok()?));
    let me = dir.join(format!("kalpa-game-ctl-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
    let _ = std::fs::remove_file(&me);
    let sock = UnixDatagram::bind(&me).ok()?;
    let answer = sock
        .set_read_timeout(Some(Duration::from_millis(500)))
        .and_then(|()| sock.send_to(command.as_bytes(), &to))
        .and_then(|_| {
            let mut buf = [0; 1024];
            sock.recv(&mut buf).map(|n| String::from_utf8_lossy(&buf[..n]).into_owned())
        });
    let _ = std::fs::remove_file(&me);
    answer.ok().filter(|a| !a.starts_with("error: "))
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Status {
    pub game_mode: bool,
    /// The frame limit; 0 is none.
    pub fps: u32,
    /// What the game draws
    pub rate: f32,
    /// What the screen shows
    pub hz: u32,
    /// The rate the player chose; 0 suits the frame limit
    pub refresh: u32,
    /// The rates the screen has; none if it can't say
    pub rates: Vec<u32>,
    /// The screen's lines, and those the game is asked to draw (0: the same)
    pub lines: u32,
    pub height: u32,
    /// smooth, sharp or pixel
    pub filter: String,
    /// none (the screen hasn't it), off, ready (for a game that has it) or on
    pub hdr: String,
    /// The performance overlay's level
    pub hud: u8,
    /// "" when no game is in front
    pub game: String,
    pub title: String,
}

pub fn parse(answer: &str) -> Status {
    let (first, title) = answer.split_once('\n').unwrap_or((answer, ""));
    let mut s = Status { title: title.into(), ..Status::default() };
    for (k, v) in first.split_whitespace().filter_map(|w| w.split_once('=')) {
        match k {
            "mode" => s.game_mode = v == "game",
            "fps" => s.fps = v.parse().unwrap_or(0),
            "rate" => s.rate = v.parse().unwrap_or(0.0),
            "hz" => s.hz = v.parse().unwrap_or(0),
            "refresh" => s.refresh = v.parse().unwrap_or(0),
            "rates" => s.rates = v.split(',').filter_map(|r| r.parse().ok()).collect(),
            "lines" => s.lines = v.parse().unwrap_or(0),
            "height" => s.height = v.parse().unwrap_or(0),
            "filter" => s.filter = v.into(),
            "hdr" => s.hdr = v.into(),
            "hud" => s.hud = v.parse().unwrap_or(0),
            "game" => s.game = v.into(),
            _ => {}
        }
    }
    s
}

pub fn status() -> Option<Status> {
    send("status").map(|a| parse(&a))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_answer() {
        let s = parse("mode=game fps=40 rate=39.8 hz=60 hud=1 refresh=60 rates=60,120 height=720 filter=sharp hdr=ready lines=1080 new=thing game=steam:620\nPortal 2 = fun");
        assert_eq!((s.game_mode, s.fps, s.rate, s.hz, s.hud), (true, 40, 39.8, 60, 1));
        assert_eq!((s.refresh, s.rates.as_slice(), s.height, s.filter.as_str(), s.lines), (60, &[60, 120][..], 720, "sharp", 1080));
        assert_eq!(s.hdr, "ready");
        assert_eq!((s.game.as_str(), s.title.as_str()), ("steam:620", "Portal 2 = fun"));
        assert_eq!(parse("mode=desktop fps=0 rate=0.0 hz=60 hud=0 rates= game=\n"), Status { hz: 60, ..Status::default() });
    }
}
