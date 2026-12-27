//! The command line's side: ask the running daemon. The compositor and the
//! Quick Access overlay use these.

use crate::{
    dbus::{NAME, PATH},
    pad::Button,
};
use serde::Serialize;
use std::{
    io::{ErrorKind, Read, Write},
    sync::mpsc::{RecvTimeoutError, channel},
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
}

/// `kalpa-pad mode` and `game`
pub fn tell(method: &str, arg: &str) -> Done {
    Daemon::find()?.ask(method, &(arg,)).map(|_| ())
}

pub fn set(what: &[&str]) -> Done {
    let switch = |v: &str| match v {
        "on" => Ok(true),
        "off" => Ok(false),
        _ => Err(format!("on or off, not {v:?}")),
    };
    let d = Daemon::find()?;
    match *what {
        ["button", button, target] => d.ask("SetButton", &(button, target))?,
        ["buttons", "usual"] => d.ask("ResetButtons", &())?,
        ["own-profile", v] => d.ask("UseOwnProfile", &(switch(v)?,))?,
        // One of the gyro's settings; the others stay.
        [part, v] if part.starts_with("gyro") => {
            let all: serde_json::Value = serde_json::from_str(&d.everything()?).map_err(|e| e.to_string())?;
            let g = &all["gyro"];
            let (mut mode, mut hold) = (g["as"].as_str().unwrap_or("off"), g["hold"].as_str().unwrap_or("always"));
            let mut speed = g["sensitivity"].as_f64().unwrap_or(1.0);
            let (mut x, mut y) = (g["invert_x"] == true, g["invert_y"] == true);
            match part {
                "gyro" => mode = v,
                "gyro-hold" => hold = v,
                "gyro-speed" => speed = v.parse().map_err(|_| format!("{v:?} is not a number"))?,
                "gyro-invert-x" => x = switch(v)?,
                "gyro-invert-y" => y = switch(v)?,
                _ => return Err(format!("can't set {part:?}")),
            }
            let hold = if hold == "always" { "" } else { hold };
            d.ask("SetGyro", &(mode, hold, speed, x, y))?
        }
        _ => return Err("can't set that: see kalpa-pad --help".into()),
    };
    Ok(())
}

/// Everything, one line of JSON a second, for as long as stdin is open; and
/// meanwhile every button does its usual job. Whoever is being steered by the
/// pad holds the other end, so that even its crash gives the game its buttons back.
pub fn watch() -> Done {
    let d = Daemon::find()?;
    let (tell, gone) = channel::<()>();
    std::thread::spawn(move || {
        let _tell = tell;
        let mut buf = [0u8; 64];
        while !matches!(std::io::stdin().read(&mut buf), Ok(0) | Err(_)) {}
    });
    let mut out = std::io::stdout().lock();
    let done = loop {
        if let Err(e) = d.ask("Menu", &(true,)) {
            break Err(e);
        }
        match writeln!(out, "{}", d.everything()?).and_then(|()| out.flush()) {
            Err(e) if e.kind() == ErrorKind::BrokenPipe => break Ok(()),
            Err(e) => break Err(e.to_string()),
            Ok(()) => {}
        }
        if gone.recv_timeout(Duration::from_secs(1)) != Err(RecvTimeoutError::Timeout) {
            break Ok(());
        }
    };
    d.ask("Menu", &(false,)).map(|_| ()).and(done)
}

/// What `watch` prints
#[derive(Serialize)]
pub struct Everything {
    pub model: &'static str,
    /// The built-in controls are there.
    pub connected: bool,
    pub game: String,
    pub own_profile: bool,
    pub gyro: crate::settings::Gyro,
    /// The buttons an Xbox pad doesn't have
    pub extra: &'static [Button],
    /// What each button does that may do something else
    pub buttons: std::collections::BTreeMap<Button, crate::settings::Target>,
}
