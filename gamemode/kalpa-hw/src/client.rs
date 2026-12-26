//! The command line's side: ask the running daemon. The compositor and the
//! Quick Access overlay use these.

use crate::dbus::{NAME, PATH};
use serde::Serialize;
use std::{
    io::{ErrorKind, Write},
    os::unix::net::UnixDatagram,
    path::PathBuf,
    time::Duration,
};
use zbus::{Connection, block_on, zvariant::DynamicType};

type Done = Result<(), String>;

struct Daemon(Connection);

impl Daemon {
    fn find() -> Result<Daemon, String> {
        block_on(Connection::system()).map(Daemon).map_err(|e| e.to_string())
    }

    fn ask(&self, method: &str, args: &(impl Serialize + DynamicType)) -> Result<zbus::Message, String> {
        block_on(self.0.call_method(Some(NAME), PATH, Some(NAME), method, args)).map_err(|e| match e {
            // Only the words, for a person to read.
            zbus::Error::MethodError(_, Some(text), _) => text,
            e => e.to_string(),
        })
    }

    fn everything(&self) -> Result<String, String> {
        self.ask("Everything", &())?.body().deserialize().map_err(|e| e.to_string())
    }

    /// The frame limit and the picture are the compositor's to keep. Without a
    /// session there is no one to tell.
    fn tell_compositor(&self) -> Done {
        let Some(to) = socket() else { return Ok(()) };
        let all: serde_json::Value = serde_json::from_str(&self.everything()?).map_err(|e| e.to_string())?;
        let sock = UnixDatagram::unbound().map_err(|e| e.to_string())?;
        let filter = all["filter"].as_str().unwrap_or("smooth");
        // The size last: the game may draw anew for it, and the filter is ready then.
        let hdr = if all["hdr"].as_bool().unwrap_or(true) { "on" } else { "off" };
        let commands = [
            format!("fps {}", all["fps"]),
            format!("refresh {}", all["refresh"]),
            format!("hdr {hdr}"),
            format!("filter {filter}"),
            format!("height {}", all["height"]),
        ];
        commands.iter().try_for_each(|c| sock.send_to(c.as_bytes(), &to).map(|_| ())).map_err(|e| format!("{}: {e}", to.display()))
    }
}

/// kalpa-compositor's (compositor/src/game.rs)
fn socket() -> Option<PathBuf> {
    let display = std::env::var("WAYLAND_DISPLAY").ok()?;
    Some(PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR")?).join(format!("kalpa-game-{display}")))
}

/// The game now in front: its settings take over.
pub fn game(id: &str) -> Done {
    let d = Daemon::find()?;
    // A setting that doesn't apply doesn't keep the frame limit from it.
    let applied = d.ask("SetGame", &(id,)).map(|_| ());
    d.tell_compositor()?;
    applied
}

pub fn set(what: &str, value: &str) -> Done {
    let number = || value.parse::<u32>().map_err(|_| format!("{value:?} is not a number"));
    let switch = || match value {
        "on" => Ok(true),
        "off" => Ok(false),
        _ => Err(format!("{what} is on or off")),
    };
    let d = Daemon::find()?;
    match what {
        "tdp" => d.ask("SetTdpLimit", &(number()?,))?,
        "brightness" => d.ask("SetBrightness", &(number()?.min(255) as u8,))?,
        "fps" => d.ask("SetFrameLimit", &(number()?,))?,
        "refresh" => d.ask("SetRefreshRate", &(number()?,))?,
        "height" => d.ask("SetResolution", &(number()?,))?,
        "filter" => d.ask("SetUpscaling", &(value,))?,
        "hdr" => d.ask("SetHdr", &(switch()?,))?,
        "own-profile" => d.ask("UseOwnProfile", &(switch()?,))?,
        _ => return Err(format!("can't set {what:?}: tdp, fps, refresh, height, filter, hdr, brightness or own-profile")),
    };
    if !matches!(what, "tdp" | "brightness") { d.tell_compositor() } else { Ok(()) }
}

/// Everything, one line of JSON a second, until nobody reads it.
pub fn watch() -> Done {
    let d = Daemon::find()?;
    let mut out = std::io::stdout().lock();
    loop {
        match writeln!(out, "{}", d.everything()?).and_then(|()| out.flush()) {
            Err(e) if e.kind() == ErrorKind::BrokenPipe => return Ok(()),
            r => r.map_err(|e| e.to_string())?,
        }
        std::thread::sleep(Duration::from_secs(1));
    }
}
