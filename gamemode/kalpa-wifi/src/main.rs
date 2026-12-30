//! kalpa-wifi: Wi-Fi for Game Mode's screens (ADR-0052). iwd does the work and
//! keeps the passwords; shell/src/wifi.rs reads what this says.
//!
//!   kalpa-wifi watch    until its input ends: a line of JSON whenever something
//!                       changes, and requests as lines of JSON on its input
//!
//! It says {"state": {...}} (state.rs) and, for each request to join,
//! {"joined": ID} or {"failed": ID, "why": WHY}, where WHY is "password" (it
//! needs one, or another one), "account" (a work or school network) or "other".
//!
//! It is asked {"do": "scan"}, {"do": "on"}, {"do": "join", "id": ID,
//! "password": TEXT} and {"do": "forget", "id": ID}. A password comes this way
//! because everyone can read a command line. It is never printed.

use futures_lite::StreamExt;
use serde::Deserialize;
use state::{ADAPTER, DEVICE, NETWORK, Objects, STATION, State};
use std::{
    io::{self, BufRead, Write},
    process::ExitCode,
    sync::{
        Arc, Mutex,
        mpsc::{Receiver, RecvTimeoutError, Sender, channel},
    },
    time::{Duration, Instant},
};
use zbus::{
    Connection, MatchRule, MessageStream, ObjectPath, OwnedObjectPath, OwnedVariant, Variant, block_on,
};

mod state;

const IWD: &str = "net.connman.iwd";
const AGENT: &str = "/in/kalpa/WifiAgent";
/// iwd says a lot at once: read it when it has been quiet this long.
const QUIET: Duration = Duration::from_millis(120);
/// And read it anyway this often, for the strength and the way out, which nobody announces.
const LOOK: Duration = Duration::from_secs(4);

#[derive(Deserialize)]
#[serde(tag = "do", rename_all = "lowercase")]
enum Request {
    Scan,
    On,
    Join {
        id: String,
        #[serde(default)]
        password: Option<String>,
    },
    Forget {
        id: String,
    },
}

enum Event {
    /// Something of iwd's
    Changed,
    Asked(Request),
    Joined(String, Result<(), &'static str>),
    /// Nobody is listening any more.
    End,
}

/// The network being joined, its password, and whether iwd wanted it.
#[derive(Default)]
struct Joining {
    id: String,
    password: Option<String>,
    asked: bool,
}

/// iwd asks this for passwords.
struct Agent(Arc<Mutex<Joining>>);

#[derive(Debug, zbus::DBusError)]
#[zbus(prefix = "net.connman.iwd.Agent.Error")]
enum AgentError {
    #[zbus(error)]
    ZBus(zbus::Error),
    Canceled(String),
}

#[zbus::interface(name = "net.connman.iwd.Agent")]
impl Agent {
    fn release(&self) {}

    fn cancel(&self, _reason: &str) {}

    fn request_passphrase(&self, network: ObjectPath<'_>) -> Result<String, AgentError> {
        let mut j = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if j.id != network.as_str() {
            return Err(AgentError::Canceled("not joining this one".into()));
        }
        j.asked = true;
        // Once: a second time means it was wrong.
        j.password.take().ok_or_else(|| AgentError::Canceled("no password yet".into()))
    }
}

/// Why a network wasn't joined, for the screen to act on.
fn why(error: &str, asked: bool, security: &str) -> &'static str {
    match error.rsplit('.').next().unwrap_or_default() {
        _ if security == "8021x" => "account",
        "Aborted" | "InvalidFormat" if asked => "password",
        // It had one, and got no further with it.
        "Failed" if asked => "password",
        _ => "other",
    }
}

#[derive(Clone)]
struct Iwd {
    bus: Connection,
    joining: Arc<Mutex<Joining>>,
}

impl Iwd {
    fn call<R>(&self, path: &str, interface: &str, method: &str) -> zbus::Result<R>
    where
        R: for<'d> zbus::zvariant::DynamicDeserialize<'d>,
    {
        block_on(self.bus.call_method(Some(IWD), path, Some(interface), method, &()))?.body().deserialize()
    }

    fn objects(&self) -> Objects {
        // Not running: as if there were no card.
        self.call("/", "org.freedesktop.DBus.ObjectManager", "GetManagedObjects").unwrap_or_default()
    }

    fn state(&self) -> State {
        let objects = self.objects();
        let order: Vec<(OwnedObjectPath, i16)> =
            state::first(&objects, STATION).and_then(|(p, _)| self.call(p.as_str(), STATION, "GetOrderedNetworks").ok()).unwrap_or_default();
        let read = |f: &str| std::fs::read_to_string(f).unwrap_or_default();
        state::state(&objects, &order, state::online(&read("/proc/net/route"), &read("/proc/net/ipv6_route")))
    }

    fn agent(&self) -> zbus::Result<()> {
        let path = ObjectPath::try_from(AGENT)?;
        block_on(self.bus.call_method(Some(IWD), "/net/connman/iwd", Some("net.connman.iwd.AgentManager"), "RegisterAgent", &(path,))).map(|_| ())
    }

    fn scan(&self) {
        let objects = self.objects();
        if let Some((station, _)) = state::first(&objects, STATION) {
            // Busy means that it is already looking, or joining.
            let _: zbus::Result<()> = self.call(station.as_str(), STATION, "Scan");
        }
    }

    fn turn_on(&self) {
        let objects = self.objects();
        // The card, then the device on it, which comes back with the card.
        for interface in [ADAPTER, DEVICE] {
            for (path, _) in objects.iter().filter(|(_, i)| i.contains_key(interface)) {
                let r = block_on(self.bus.call_method(
                    Some(IWD),
                    path.as_str(),
                    Some("org.freedesktop.DBus.Properties"),
                    "Set",
                    &(interface, "Powered", Variant::from(true)),
                ));
                if let Err(e) = r {
                    eprintln!("kalpa-wifi: turning on {}: {e}", path.as_str());
                }
            }
        }
    }

    fn join(&self, id: &str, password: Option<String>) -> Result<(), &'static str> {
        let security = self.property(id, "Type").and_then(|v| String::try_from(v).ok()).unwrap_or_default();
        *self.lock() = Joining { id: id.into(), password, asked: false };
        // iwd may have been restarted since. It keeps one agent for each of us.
        let _ = self.agent();
        let done: zbus::Result<()> = self.call(id, NETWORK, "Connect");
        let asked = std::mem::take(&mut *self.lock()).asked;
        done.map_err(|e| {
            // iwd's words have no password in them.
            eprintln!("kalpa-wifi: joining: {e}");
            match e {
                zbus::Error::MethodError(name, ..) => why(name.as_str(), asked, &security),
                _ => "other",
            }
        })
    }

    fn forget(&self, id: &str) {
        let known = self.property(id, "KnownNetwork").and_then(|v| OwnedObjectPath::try_from(v).ok());
        if let Some(known) = known {
            let r: zbus::Result<()> = self.call(known.as_str(), "net.connman.iwd.KnownNetwork", "Forget");
            if let Err(e) = r {
                eprintln!("kalpa-wifi: forgetting: {e}");
            }
        }
    }

    fn property(&self, network: &str, name: &str) -> Option<OwnedVariant> {
        let path = ObjectPath::try_from(network).ok()?;
        self.objects().remove(&OwnedObjectPath::from(path.to_owned()))?.remove(NETWORK)?.remove(name)
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Joining> {
        self.joining.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// Tell about everything iwd announces, and about its coming and going.
fn listen(bus: Connection, tell: Sender<Event>) -> zbus::Result<()> {
    let from_iwd = MatchRule::builder().msg_type(zbus::message::Type::Signal).sender(IWD).build()?;
    let comes = MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .sender("org.freedesktop.DBus")
        .member("NameOwnerChanged")
        .arg(0, IWD)
        .build()?;
    for rule in [from_iwd, comes] {
        let mut stream = block_on(MessageStream::for_match_rule(rule, &bus, None))?;
        let tell = tell.clone();
        std::thread::spawn(move || {
            while block_on(stream.next()).is_some() {
                if tell.send(Event::Changed).is_err() {
                    return;
                }
            }
        });
    }
    Ok(())
}

fn requests(tell: &Sender<Event>) {
    for line in io::stdin().lock().lines().map_while(Result::ok) {
        match serde_json::from_str(&line) {
            Ok(r) => {
                if tell.send(Event::Asked(r)).is_err() {
                    return;
                }
            }
            // Not the line: it may have a password in it.
            Err(e) => eprintln!("kalpa-wifi: a request I don't know, at column {}", e.column()),
        }
    }
    let _ = tell.send(Event::End);
}

fn say(line: &serde_json::Value) -> io::Result<()> {
    let mut out = io::stdout().lock();
    writeln!(out, "{line}")?;
    out.flush()
}

fn watch(iwd: &Iwd, events: &Receiver<Event>, tell: &Sender<Event>) -> io::Result<()> {
    let mut said = None;
    let mut due = Instant::now();
    loop {
        match events.recv_timeout(due.saturating_duration_since(Instant::now())) {
            // Not later than it was going to be
            Ok(Event::Changed) => due = due.min(Instant::now() + QUIET),
            Ok(Event::Joined(id, r)) => {
                say(&match r {
                    Ok(()) => serde_json::json!({ "joined": id }),
                    Err(why) => serde_json::json!({ "failed": id, "why": why }),
                })?;
                due = Instant::now();
            }
            // Each takes iwd a while.
            Ok(Event::Asked(r)) => {
                let (iwd, tell) = (iwd.clone(), tell.clone());
                std::thread::spawn(move || {
                    match r {
                        Request::Scan => iwd.scan(),
                        Request::On => iwd.turn_on(),
                        Request::Join { id, password } => {
                            let r = iwd.join(&id, password);
                            let _ = tell.send(Event::Joined(id, r));
                        }
                        Request::Forget { id } => iwd.forget(&id),
                    }
                    let _ = tell.send(Event::Changed);
                });
            }
            Ok(Event::End) | Err(RecvTimeoutError::Disconnected) => return Ok(()),
            Err(RecvTimeoutError::Timeout) => {
                let now = iwd.state();
                if said.as_ref() != Some(&now) {
                    say(&serde_json::json!({ "state": now }))?;
                    said = Some(now);
                }
                due = Instant::now() + LOOK;
            }
        }
    }
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let bus = block_on(Connection::system())?;
    let joining = Arc::new(Mutex::new(Joining::default()));
    block_on(bus.object_server().at(AGENT, Agent(joining.clone())))?;
    let iwd = Iwd { bus: bus.clone(), joining };
    let (tell, events) = channel();
    listen(bus, tell.clone())?;
    let asked = tell.clone();
    std::thread::spawn(move || requests(&asked));
    match watch(&iwd, &events, &tell) {
        // The screen is gone.
        Err(e) if e.kind() == io::ErrorKind::BrokenPipe => Ok(()),
        r => Ok(r?),
    }
}

fn main() -> ExitCode {
    match std::env::args().nth(1).as_deref() {
        Some("watch") => match run() {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("kalpa-wifi: {e}");
                ExitCode::FAILURE
            }
        },
        Some("--version") => {
            println!("kalpa-wifi {}", env!("CARGO_PKG_VERSION"));
            ExitCode::SUCCESS
        }
        _ => {
            eprintln!("usage: kalpa-wifi watch");
            ExitCode::from(2)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_are_lines_of_json() {
        let join: Request = serde_json::from_str(r#"{"do":"join","id":"/a","password":"a \"b\" c"}"#).unwrap();
        assert!(matches!(join, Request::Join { id, password: Some(p) } if id == "/a" && p == "a \"b\" c"));
        assert!(matches!(serde_json::from_str(r#"{"do":"join","id":"/a"}"#), Ok(Request::Join { password: None, .. })));
        assert!(matches!(serde_json::from_str(r#"{"do":"scan"}"#), Ok(Request::Scan)));
        assert!(serde_json::from_str::<Request>(r#"{"do":"dance"}"#).is_err());
    }

    #[test]
    fn why_it_failed() {
        assert_eq!(why("net.connman.iwd.Aborted", true, "psk"), "password", "it needs one");
        assert_eq!(why("net.connman.iwd.Failed", true, "psk"), "password", "it was wrong");
        assert_eq!(why("net.connman.iwd.InvalidFormat", true, "psk"), "password");
        assert_eq!(why("net.connman.iwd.Failed", false, "open"), "other");
        assert_eq!(why("net.connman.iwd.NotConfigured", false, "8021x"), "account");
    }

    #[test]
    fn a_password_is_given_once_and_only_for_its_network() {
        let j = Arc::new(Mutex::new(Joining { id: "/a".into(), password: Some("secret".into()), asked: false }));
        let agent = Agent(j.clone());
        let ask = |p: &'static str| agent.request_passphrase(ObjectPath::try_from(p).unwrap());
        assert!(ask("/b").is_err());
        assert!(!j.lock().unwrap().asked);
        assert_eq!(ask("/a").unwrap(), "secret");
        assert!(ask("/a").is_err());
        assert!(j.lock().unwrap().asked);
    }
}
