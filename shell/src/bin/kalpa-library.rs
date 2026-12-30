//! kalpa-library: Game Mode's library, made for a controller (ADR-0038). It
//! lists the games the Games app does, and stays open behind the game; the
//! compositor starts it, and brings it back with the library button.

use kalpa_shell::{
    gamectl,
    gamelib::{Entry, Game, Source},
    games,
    getapps::{self, App, Press, Said, Stage},
    keyboard::Shift,
    pad::{self, Nav},
    wifi::{self, Wifi},
    Fetch, GameTile, LibraryWindow, WifiRow,
};
use slint::{
    winit_030::{winit::event::WindowEvent, EventResult, WinitWindowAccessor},
    ComponentHandle, ModelRc, SharedString, Timer, TimerMode, VecModel,
};
use std::{
    cell::RefCell,
    collections::HashMap,
    io::{BufRead, BufReader, Write},
    process::{Child, ChildStdin, Command, Stdio},
    rc::Rc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

const COLUMNS: usize = 6;
/// A game that shows no window in this long isn't going to.
const STARTING: Duration = Duration::from_secs(20);
const DESKTOP: &str = "Switch to desktop";
const LOOK_AGAIN: &str = "Look for new games";
const WIFI: &str = "Wi-Fi";
/// How often to look for networks while they are on the screen
const SCAN: Duration = Duration::from_secs(15);

/// Where a step leads from `at`, in `count` tiles.
fn step(at: usize, count: usize, nav: Nav) -> usize {
    if count == 0 {
        return 0;
    }
    let last = count - 1;
    match nav {
        Nav::Left => at.saturating_sub(1),
        Nav::Right => (at + 1).min(last),
        Nav::Up if at >= COLUMNS => at - COLUMNS,
        // Into a last row that is shorter: its end.
        Nav::Down if at / COLUMNS < last / COLUMNS => (at + COLUMNS).min(last),
        _ => at,
    }
}

/// What a tile is: an index into the games or the apps.
#[derive(Clone, Copy, PartialEq)]
enum Item {
    Game(usize),
    App(usize),
}

struct Library {
    ui: LibraryWindow,
    games: Vec<Game>,
    stores: Vec<Entry>,
    /// Steam and the like, installed or not.
    apps: Vec<App>,
    /// The download under way: whose, which one it is, and its process.
    getting: Option<(String, u64, Child)>,
    runs: u64,
    /// How far the paused ones had got.
    paused: HashMap<String, u8>,
    /// Loading a cover takes long enough to do once.
    tiles: HashMap<String, GameTile>,
    sources: Vec<Source>,
    /// 0 is all of them.
    source: usize,
    shown: Vec<Item>,
    at: usize,
    menu: Option<usize>,
    /// In front: a pad speaks to the game when we aren't.
    active: bool,
    started: Timer,
    wifi: Wifi,
    /// To kalpa-wifi, which runs as long as this does; none if there is no such program.
    to_wifi: Option<ChildStdin>,
}

type Shared = Rc<RefCell<Library>>;

fn model<T: Clone + 'static>(v: Vec<T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(v))
}

impl Library {
    /// Show the source's games, the last played first; keep `keep` selected if it is there.
    fn show(&mut self, keep: Option<&str>) {
        self.sources = Source::ALL.into_iter().filter(|s| self.games.iter().any(|g| g.source == *s)).collect();
        self.source = self.source.min(self.sources.len());
        let only = self.source.checked_sub(1).map(|i| self.sources[i]);
        let played: HashMap<String, u64> = games::played().into_iter().collect();
        let mut shown: Vec<usize> = (0..self.games.len()).filter(|i| only.is_none_or(|s| self.games[*i].source == s)).collect();
        shown.sort_by_key(|i| std::cmp::Reverse(played.get(&self.games[*i].id).copied().unwrap_or(0)));
        self.shown = shown.into_iter().map(Item::Game).collect();
        // After the games, and not among one source's.
        if only.is_none() {
            self.shown.extend((0..self.apps.len()).map(Item::App));
        }
        self.at = keep.and_then(|id| self.shown.iter().position(|i| self.id(*i) == id)).unwrap_or(0);
        let tiles: Vec<GameTile> = self
            .shown
            .iter()
            .map(|i| match i {
                Item::Game(i) => {
                    let g = &self.games[*i];
                    self.tiles.entry(g.id.clone()).or_insert_with(|| games::tile(g)).clone()
                }
                Item::App(i) => {
                    let a = &self.apps[*i];
                    let g = Game { id: a.id.clone(), title: a.name.clone(), source: Source::Native, launch: Vec::new(), art: None, icon: a.icon.clone() };
                    // Its icon may only come with it.
                    let key = format!("app:{}:{}", a.id, a.icon.is_some());
                    self.tiles.entry(key).or_insert_with(|| games::tile(&g)).clone()
                }
            })
            .collect();
        self.ui.set_games(model(tiles));
        self.show_fetches();
        let mut names: Vec<SharedString> = Vec::new();
        // One source needs no choice.
        if self.sources.len() > 1 {
            names.push("All".into());
            names.extend(self.sources.iter().map(|s| SharedString::from(s.name())));
        }
        self.ui.set_sources(model(names));
        self.ui.set_source(self.source as i32);
        self.select(self.at);
    }

    fn id(&self, item: Item) -> &str {
        match item {
            Item::Game(i) => &self.games[i].id,
            Item::App(i) => &self.apps[i].id,
        }
    }

    fn select(&mut self, at: usize) {
        self.at = at;
        self.ui.set_selected(at as i32);
        let verb = match self.shown.get(at) {
            Some(Item::App(i)) => self.apps[*i].verb(),
            _ => "Play",
        };
        self.ui.set_verb(verb.into());
    }

    /// The rings, without drawing the covers again.
    fn show_fetches(&mut self) {
        let fetches = self.shown.iter().map(|i| match i {
            Item::Game(_) => Fetch::default(),
            Item::App(i) => {
                let a = &self.apps[*i];
                let state = match a.stage {
                    Stage::Installed => 0,
                    Stage::Available => 1,
                    Stage::Waiting => 2,
                    Stage::Getting(_) => 3,
                    Stage::Paused(_) => 4,
                };
                Fetch { state, percent: a.percent() as i32 }
            }
        });
        self.ui.set_fetches(model(fetches.collect()));
        self.select(self.at);
    }

    fn app(&mut self, id: &str) -> Option<&mut App> {
        self.apps.iter_mut().find(|a| a.id == id)
    }

    /// Start the next download, if none is under way.
    fn get_next(&mut self) {
        while let Some(i) = getapps::next(&self.apps) {
            let id = self.apps[i].id.clone();
            let child = Command::new("kalpa-get").args(["install", &id]).stdin(Stdio::null()).stdout(Stdio::piped()).spawn();
            match child {
                Ok(mut child) => {
                    self.runs += 1;
                    let run = self.runs;
                    let out = child.stdout.take();
                    self.apps[i].stage = Stage::Getting(self.resumed(&id));
                    self.getting = Some((id, run, child));
                    std::thread::spawn(move || {
                        for said in out.into_iter().flat_map(|o| BufReader::new(o).lines()).map_while(Result::ok).filter_map(|l| getapps::said(&l)) {
                            let end = !matches!(said, Said::Progress(_));
                            let _ = slint::invoke_from_event_loop(move || heard(run, said));
                            if end {
                                return;
                            }
                        }
                        // It ended without a word.
                        let _ = slint::invoke_from_event_loop(move || heard(run, Said::Failed(String::new())));
                    });
                }
                Err(e) => {
                    eprintln!("kalpa-library: kalpa-get: {e}");
                    self.apps[i].stage = Stage::Available;
                    self.ui.set_trouble(format!("{} can't be downloaded.", self.apps[i].name).into());
                }
            }
        }
        self.show_fetches();
    }

    /// Where a paused download's ring carries on from.
    fn resumed(&self, id: &str) -> u8 {
        self.paused.get(id).copied().unwrap_or(0)
    }

    fn stop_getting(&mut self) {
        if let Some((_, _, mut child)) = self.getting.take() {
            let _ = child.kill();
            std::thread::spawn(move || child.wait());
        }
    }

    fn menu_items(&self) -> Vec<String> {
        let mut v = vec![DESKTOP.to_string()];
        if self.wifi.bars() >= 0 {
            v.push(WIFI.into());
        }
        v.extend(self.stores.iter().map(|s| format!("Open {}", s.name)));
        v.push(LOOK_AGAIN.into());
        v
    }

    fn set_menu(&mut self, at: Option<usize>) {
        self.menu = at;
        self.ui.set_menu_items(model(self.menu_items().into_iter().map(SharedString::from).collect()));
        self.ui.set_menu_selected(at.unwrap_or(0) as i32);
        self.ui.set_menu(at.is_some());
    }

    fn set_source(&mut self, to: usize) {
        if self.sources.len() > 1 && to <= self.sources.len() {
            self.source = to;
            self.show(None);
        }
    }

    fn started(&self) {
        self.started.stop();
        self.ui.set_starting("".into());
    }

    fn open_wifi(&mut self, reason: &str) {
        let ask = self.wifi.show(reason);
        self.ask_wifi(ask);
    }

    /// Send kalpa-wifi what the screen wants, and show how it is now.
    fn ask_wifi(&mut self, lines: Vec<String>) {
        for line in lines {
            if self.to_wifi.as_mut().is_some_and(|to| writeln!(to, "{line}").is_err()) {
                self.to_wifi = None;
            }
        }
        self.show_wifi();
    }

    fn show_wifi(&self) {
        let (ui, w) = (&self.ui, &self.wifi);
        ui.set_wifi_bars(w.bars());
        ui.set_wifi_open(w.open);
        ui.set_typing(w.open && w.typing.is_some());
        if !w.open {
            // Not a trace of it stays on a screen nobody sees.
            return ui.set_password("".into());
        }
        ui.set_wifi(w.state.wifi.as_str().into());
        ui.set_wifi_scanning(w.state.scanning);
        ui.set_wifi_rows(model(
            w.state
                .networks
                .iter()
                .map(|n| WifiRow {
                    name: n.name.as_str().into(),
                    note: w.note(n).into(),
                    bars: n.bars.into(),
                    locked: n.security != "open",
                    connected: n.link == "connected",
                })
                .collect(),
        ));
        ui.set_wifi_selected(w.at as i32);
        ui.set_wifi_reason(w.reason.as_str().into());
        ui.set_wifi_trouble(w.trouble.as_str().into());
        ui.set_wifi_verb(w.verb().into());
        ui.set_wifi_can_forget(w.can_forget());
        ui.set_joining(w.joining());
        ui.set_password_ready(w.password_ready());
        let Some(t) = &w.typing else { return ui.set_password("".into()) };
        let k = &t.keyboard;
        ui.set_network(t.name.as_str().into());
        ui.set_password(if k.shown { k.text().into() } else { "•".repeat(k.text().chars().count()).into() });
        ui.set_password_shown(k.shown);
        ui.set_keys(model(k.keys().map(|c| c.to_string().into()).collect()));
        ui.set_key(k.selected() as i32);
        ui.set_shift(match k.shift {
            Shift::Off => 0,
            Shift::Once => 1,
            Shift::Lock => 2,
        });
        ui.set_symbols(k.symbols);
    }
}

/// Start kalpa-wifi, and hear what it says until it ends.
fn watch_wifi() -> Option<ChildStdin> {
    let child = Command::new("kalpa-wifi").arg("watch").stdin(Stdio::piped()).stdout(Stdio::piped()).spawn();
    let mut child = child.map_err(|e| eprintln!("kalpa-library: kalpa-wifi: {e}")).ok()?;
    let (to, from) = (child.stdin.take()?, child.stdout.take()?);
    std::thread::spawn(move || {
        for said in BufReader::new(from).lines().map_while(Result::ok).filter_map(|l| wifi::said(&l)) {
            let _ = slint::invoke_from_event_loop(move || {
                let Some(lib) = library() else { return };
                let mut l = lib.borrow_mut();
                l.wifi.hear(said);
                l.show_wifi();
            });
        }
        let _ = child.wait();
        // Nothing it said last holds any more.
        let _ = slint::invoke_from_event_loop(|| {
            if let Some(lib) = library() {
                let mut l = lib.borrow_mut();
                (l.to_wifi, l.wifi) = (None, Wifi::default());
                l.show_wifi();
            }
        });
    });
    Some(to)
}

/// What the download numbered `run` said. One that was paused has no more to say.
fn heard(run: u64, said: Said) {
    let Some(lib) = library() else { return };
    let mut l = lib.borrow_mut();
    let Some(id) = l.getting.as_ref().filter(|g| g.1 == run).map(|g| g.0.clone()) else { return };
    let (Some(app), end) = (l.app(&id), !matches!(said, Said::Progress(_))) else { return };
    let mut trouble = String::new();
    match &said {
        Said::Progress(n) => app.progress(*n),
        Said::Done => {
            app.stage = Stage::Installed;
            l.paused.remove(&id);
        }
        Said::Failed(why) => {
            app.pause();
            trouble = if why.is_empty() { format!("{} didn't download. Press A to try again.", app.name) } else { format!("{} didn't download: {why}", app.name) };
            let percent = app.percent();
            l.paused.insert(id.clone(), percent);
        }
    }
    if !end {
        return l.show_fetches();
    }
    if let Some((_, _, mut child)) = l.getting.take() {
        std::thread::spawn(move || child.wait());
    }
    if !trouble.is_empty() {
        l.ui.set_trouble(trouble.into());
    }
    l.get_next();
    drop(l);
    // It is in the menu now, with its own icon.
    if said == Said::Done {
        scan(&lib);
    }
}

fn press_app(lib: &Shared, i: usize) {
    let mut l = lib.borrow_mut();
    l.ui.set_trouble("".into());
    let app = l.apps[i].clone();
    match app.press() {
        Press::Open => {
            drop(l);
            let launch = ["flatpak", "run", app.id.as_str()].map(String::from).to_vec();
            launch_it(lib, &app.id, &app.name, &launch);
        }
        // It couldn't come. Once there is a network, the same press downloads it.
        Press::Get if l.wifi.needed() => l.open_wifi(&format!("Join a network to download {}.", app.name)),
        Press::Get => {
            l.apps[i].stage = Stage::Waiting;
            l.get_next();
        }
        Press::Pause => {
            l.apps[i].pause();
            if l.getting.as_ref().is_some_and(|g| g.0 == app.id) {
                l.paused.insert(app.id.clone(), app.percent());
                l.stop_getting();
            } else if let Some(n) = l.paused.get(&app.id).copied() {
                // It was paused before it joined the queue.
                l.apps[i].stage = Stage::Paused(n);
            }
            l.get_next();
        }
    }
}

fn play(lib: &Shared) {
    let l = lib.borrow();
    let Some(item) = l.shown.get(l.at).copied() else { return };
    match item {
        Item::App(i) => {
            drop(l);
            press_app(lib, i);
        }
        Item::Game(i) => {
            let g = l.games[i].clone();
            drop(l);
            launch_it(lib, &g.id, &g.title, &g.launch);
        }
    }
}

fn launch_it(lib: &Shared, id: &str, title: &str, launch: &[String]) {
    let mut l = lib.borrow_mut();
    // So that its window is known for this game, and gets its settings.
    gamectl::send(&format!("starting {id}"));
    if !games::start(launch) {
        return l.ui.set_trouble(format!("{title} didn't start.").into());
    }
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    if let Err(e) = games::mark_played(id, now) {
        eprintln!("kalpa-library: {e}");
    }
    l.ui.set_trouble("".into());
    l.ui.set_starting(title.into());
    let weak = Rc::downgrade(lib);
    l.started.start(TimerMode::SingleShot, STARTING, move || {
        if let Some(l) = weak.upgrade() {
            l.borrow().started();
        }
    });
    l.show(Some(id));
}

fn run_menu(lib: &Shared, item: usize) {
    let mut l = lib.borrow_mut();
    l.set_menu(None);
    match l.menu_items().get(item).map(String::as_str) {
        Some(DESKTOP) => {
            // It is no use on the desktop. Not before the switch, though: the
            // compositor would open it again.
            let done = std::process::Command::new("kalpa-compositor").args(["--ctl", "mode desktop"]).status();
            if done.is_ok_and(|s| s.success()) {
                // What it has is kept, and the next press carries on.
                l.stop_getting();
                let _ = slint::quit_event_loop();
            } else {
                l.ui.set_trouble("Couldn't switch to the desktop.".into());
            }
        }
        Some(WIFI) => l.open_wifi(""),
        Some(LOOK_AGAIN) => {
            drop(l);
            scan(lib);
        }
        Some(name) => {
            if let Some(s) = l.stores.iter().find(|s| name.strip_prefix("Open ") == Some(s.name.as_str())) {
                games::start(&["sh".into(), "-c".into(), s.command.clone()]);
            }
        }
        None => {}
    }
}

fn nav(lib: &Shared, n: Nav) {
    let mut l = lib.borrow_mut();
    if l.wifi.open {
        let ask = l.wifi.nav(n);
        return l.ask_wifi(ask);
    }
    // One press starts one game.
    if l.started.running() {
        if n == Nav::Back {
            l.started();
        }
        return;
    }
    if let Some(at) = l.menu {
        match n {
            Nav::Up => l.set_menu(Some(at.saturating_sub(1))),
            Nav::Down => {
                let last = l.menu_items().len() - 1;
                l.set_menu(Some((at + 1).min(last)));
            }
            Nav::Back | Nav::Menu => l.set_menu(None),
            Nav::Accept => {
                drop(l);
                run_menu(lib, at);
            }
            _ => {}
        }
        return;
    }
    match n {
        Nav::Accept => {
            drop(l);
            play(lib);
        }
        Nav::Menu => l.set_menu(Some(0)),
        Nav::Prev => {
            let to = l.source.saturating_sub(1);
            l.set_source(to);
        }
        Nav::Next => {
            let to = l.source + 1;
            l.set_source(to);
        }
        // The library is where Back ends.
        Nav::Back => {}
        _ => {
            let to = step(l.at, l.shown.len(), n);
            l.select(to);
            l.ui.set_trouble("".into());
        }
    }
}

thread_local! {
    static LIBRARY: RefCell<Option<Shared>> = const { RefCell::new(None) };
}

fn library() -> Option<Shared> {
    LIBRARY.with(|l| l.borrow().clone())
}

fn scan(lib: &Shared) {
    lib.borrow().ui.set_loading(true);
    std::thread::spawn(|| {
        let (games, stores) = games::installed();
        // Not there on an image without Flatpak: then there is nothing to offer.
        let apps = Command::new("kalpa-get").arg("list").stdin(Stdio::null()).output().ok();
        let apps = apps.map_or_else(Vec::new, |o| getapps::list(&String::from_utf8_lossy(&o.stdout)));
        let _ = slint::invoke_from_event_loop(move || {
            let Some(lib) = library() else { return };
            let mut l = lib.borrow_mut();
            let keep = l.shown.get(l.at).map(|i| l.id(*i).to_string());
            l.apps = getapps::merge(&l.apps, apps);
            (l.games, l.stores) = (games, stores);
            l.ui.set_loading(false);
            l.show(keep.as_deref());
        });
    });
}

/// Percent, and whether it charges. A controller's battery says scope "Device".
fn battery() -> Option<(i32, bool)> {
    std::fs::read_dir("/sys/class/power_supply").ok()?.flatten().find_map(|e| {
        let read = |f: &str| std::fs::read_to_string(e.path().join(f)).map(|s| s.trim().to_string()).unwrap_or_default();
        if read("type") != "Battery" || read("scope") == "Device" {
            return None;
        }
        Some((read("capacity").parse().ok()?, matches!(read("status").as_str(), "Charging" | "Full")))
    })
}

fn status(ui: &LibraryWindow) {
    ui.set_clock(chrono::Local::now().format("%H:%M").to_string().into());
    let (percent, charging) = battery().unwrap_or((-1, false));
    ui.set_battery(percent);
    ui.set_charging(charging);
}

fn main() {
    if std::env::args().any(|a| a == "--version") {
        println!("kalpa-library {}", env!("CARGO_PKG_VERSION"));
        return;
    }
    if let Err(e) = run() {
        eprintln!("kalpa-library: {e}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let ui = LibraryWindow::new()?;
    // kalpa-compositor knows the library by this.
    slint::set_xdg_app_id("org.kalpa.library")?;
    ui.set_columns(COLUMNS as i32);
    ui.window().set_fullscreen(true);
    let lib: Shared = Rc::new(RefCell::new(Library {
        ui: ui.clone_strong(),
        games: Vec::new(),
        stores: Vec::new(),
        apps: Vec::new(),
        getting: None,
        runs: 0,
        paused: HashMap::new(),
        tiles: HashMap::new(),
        sources: Vec::new(),
        source: 0,
        shown: Vec::new(),
        at: 0,
        menu: None,
        active: false,
        started: Timer::default(),
        wifi: Wifi::default(),
        to_wifi: None,
    }));
    LIBRARY.with(|l| *l.borrow_mut() = Some(lib.clone()));
    lib.borrow_mut().to_wifi = watch_wifi();
    scan(&lib);
    let looks = Timer::default();
    looks.start(TimerMode::Repeated, SCAN, || {
        // Looking slows the network down: only while the list is in front.
        if let Some(lib) = library().filter(|l| l.borrow().active && l.borrow().wifi.open && l.borrow().wifi.typing.is_none()) {
            let mut l = lib.borrow_mut();
            let ask = l.wifi.look();
            l.ask_wifi(ask);
        }
    });

    status(&ui);
    let tick = Timer::default();
    let weak = ui.as_weak();
    tick.start(TimerMode::Repeated, Duration::from_secs(10), move || {
        if let Some(ui) = weak.upgrade() {
            status(&ui);
        }
    });

    ui.on_nav(|name| {
        let n = match name.as_str() {
            "up" => Nav::Up,
            "down" => Nav::Down,
            "left" => Nav::Left,
            "right" => Nav::Right,
            "accept" => Nav::Accept,
            "back" => Nav::Back,
            "menu" => Nav::Menu,
            "x" => Nav::X,
            "y" => Nav::Y,
            "prev" => Nav::Prev,
            _ => Nav::Next,
        };
        if let Some(lib) = library() {
            nav(&lib, n);
        }
    });
    ui.on_pick(|i| {
        let Some(lib) = library() else { return };
        lib.borrow_mut().select(i as usize);
        nav(&lib, Nav::Accept);
    });
    ui.on_pick_source(|i| {
        if let Some(lib) = library() {
            lib.borrow_mut().set_source(i as usize);
        }
    });
    ui.on_pick_menu(|i| {
        if let Some(lib) = library() {
            run_menu(&lib, i as usize);
        }
    });

    ui.on_pick_network(|i| {
        let Some(lib) = library() else { return };
        lib.borrow_mut().wifi.select(i as usize);
        nav(&lib, Nav::Accept);
    });
    ui.on_touch_key(|i| {
        let Some(lib) = library() else { return };
        let mut l = lib.borrow_mut();
        let ask = l.wifi.touch(i as usize);
        l.ask_wifi(ask);
    });
    ui.on_type(|text| {
        let Some(lib) = library() else { return };
        let mut l = lib.borrow_mut();
        l.wifi.type_text(&text);
        l.show_wifi();
    });

    ui.window().on_winit_window_event(|_, event| {
        if let (WindowEvent::Focused(on), Some(lib)) = (event, library()) {
            let mut l = lib.borrow_mut();
            l.active = *on;
            // The game is in front now.
            if !on {
                l.started();
            }
        }
        EventResult::Propagate
    });
    pad::watch(|n| {
        let _ = slint::invoke_from_event_loop(move || {
            if let Some(lib) = library().filter(|l| l.borrow().active) {
                nav(&lib, n);
            }
        });
    });
    ui.run()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_stay_on_the_tiles() {
        // Two rows of six, and two more
        let go = |at, n| step(at, 14, n);
        assert_eq!((go(0, Nav::Left), go(0, Nav::Up), go(13, Nav::Right), go(13, Nav::Down)), (0, 0, 13, 13));
        assert_eq!((go(5, Nav::Right), go(6, Nav::Left)), (6, 5));
        assert_eq!((go(1, Nav::Down), go(7, Nav::Up)), (7, 1));
        assert_eq!(go(10, Nav::Down), 13, "the last row is shorter");
        assert_eq!(step(0, 0, Nav::Down), 0);
        assert_eq!(step(2, 3, Nav::Down), 2);
    }
}
