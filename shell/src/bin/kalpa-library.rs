//! kalpa-library: Game Mode's library, made for a controller (ADR-0038). It
//! lists the games the Games app does, and stays open behind the game; the
//! compositor starts it, and brings it back with the library button.

use kalpa_shell::{
    gamectl,
    gamelib::{Entry, Game, Source},
    games,
    pad::{self, Nav},
    GameTile, LibraryWindow,
};
use slint::{
    winit_030::{winit::event::WindowEvent, EventResult, WinitWindowAccessor},
    ComponentHandle, ModelRc, SharedString, Timer, TimerMode, VecModel,
};
use std::{
    cell::RefCell,
    collections::HashMap,
    rc::Rc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

const COLUMNS: usize = 6;
/// A game that shows no window in this long isn't going to.
const STARTING: Duration = Duration::from_secs(20);
const DESKTOP: &str = "Switch to desktop";
const LOOK_AGAIN: &str = "Look for new games";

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

struct Library {
    ui: LibraryWindow,
    games: Vec<Game>,
    stores: Vec<Entry>,
    /// Loading a cover takes long enough to do once.
    tiles: HashMap<String, GameTile>,
    sources: Vec<Source>,
    /// 0 is all of them.
    source: usize,
    shown: Vec<usize>,
    at: usize,
    menu: Option<usize>,
    /// In front: a pad speaks to the game when we aren't.
    active: bool,
    started: Timer,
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
        self.shown = (0..self.games.len()).filter(|i| only.is_none_or(|s| self.games[*i].source == s)).collect();
        self.shown.sort_by_key(|i| std::cmp::Reverse(played.get(&self.games[*i].id).copied().unwrap_or(0)));
        self.at = keep.and_then(|id| self.shown.iter().position(|i| self.games[*i].id == id)).unwrap_or(0);
        let tiles = self.shown.iter().map(|i| {
            let g = &self.games[*i];
            self.tiles.entry(g.id.clone()).or_insert_with(|| games::tile(g)).clone()
        });
        self.ui.set_games(model(tiles.collect()));
        let mut names: Vec<SharedString> = Vec::new();
        // One source needs no choice.
        if self.sources.len() > 1 {
            names.push("All".into());
            names.extend(self.sources.iter().map(|s| SharedString::from(s.name())));
        }
        self.ui.set_sources(model(names));
        self.ui.set_source(self.source as i32);
        self.ui.set_selected(self.at as i32);
    }

    fn menu_items(&self) -> Vec<String> {
        let mut v = vec![DESKTOP.to_string()];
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
}

fn play(lib: &Shared) {
    let mut l = lib.borrow_mut();
    let Some(game) = l.shown.get(l.at).map(|i| l.games[*i].clone()) else { return };
    // So that its window is known for this game, and gets its settings.
    gamectl::send(&format!("starting {}", game.id));
    if !games::start(&game.launch) {
        return l.ui.set_trouble(format!("{} didn't start.", game.title).into());
    }
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    if let Err(e) = games::mark_played(&game.id, now) {
        eprintln!("kalpa-library: {e}");
    }
    l.ui.set_trouble("".into());
    l.ui.set_starting(game.title.as_str().into());
    let weak = Rc::downgrade(lib);
    l.started.start(TimerMode::SingleShot, STARTING, move || {
        if let Some(l) = weak.upgrade() {
            l.borrow().started();
        }
    });
    l.show(Some(&game.id));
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
                let _ = slint::quit_event_loop();
            } else {
                l.ui.set_trouble("Couldn't switch to the desktop.".into());
            }
        }
        Some(LOOK_AGAIN) => {
            drop(l);
            scan(lib);
        }
        Some(_) => {
            let command = l.stores[item - 1].command.clone();
            games::start(&["sh".into(), "-c".into(), command]);
        }
        None => {}
    }
}

fn nav(lib: &Shared, n: Nav) {
    let mut l = lib.borrow_mut();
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
            l.at = step(l.at, l.shown.len(), n);
            l.ui.set_selected(l.at as i32);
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
        let _ = slint::invoke_from_event_loop(move || {
            let Some(lib) = library() else { return };
            let mut l = lib.borrow_mut();
            let keep = l.shown.get(l.at).map(|i| l.games[*i].id.clone());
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
        tiles: HashMap::new(),
        sources: Vec::new(),
        source: 0,
        shown: Vec::new(),
        at: 0,
        menu: None,
        active: false,
        started: Timer::default(),
    }));
    LIBRARY.with(|l| *l.borrow_mut() = Some(lib.clone()));
    scan(&lib);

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
            "prev" => Nav::Prev,
            _ => Nav::Next,
        };
        if let Some(lib) = library() {
            nav(&lib, n);
        }
    });
    ui.on_pick(|i| {
        let Some(lib) = library() else { return };
        lib.borrow_mut().at = i as usize;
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
