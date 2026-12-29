//! Game Mode (docs/adr/0036-game-mode.md): the same session, showing one app
//! at a time, full screen, with the menu bar and the dock out of the way.
//! It is a switch in the running compositor, not a session of its own, so
//! "Switch to Desktop" keeps the game running.
//!
//! The Quick Access overlay and scripts drive it through a datagram socket,
//! `$XDG_RUNTIME_DIR/kalpa-game-$WAYLAND_DISPLAY`, one command per message:
//! `mode game|desktop|toggle`, `library`, `quick`, `fps N` (0: no limit),
//! `hud 0|1|2` (off, the frame rate, everything), `starting ID` (the library is
//! about to start that game), `refresh HZ` (0: to suit the limit), `height LINES`
//! (what the game draws; 0: the screen's), `filter smooth|sharp|pixel`,
//! `hdr on|off` (for games that have it, on screens that do), `status`.
//! A sender with an address of its own gets a reply: `mode= fps= rate= hz= …
//! game=`, and the game's title on a second line. `kalpa-compositor --ctl` sends one.

use crate::{
    limiter::Limiter,
    state::{is_fullscreen, win_data, Kalpa},
    upscale::{self, Filter, View},
    win,
};
use smithay::{
    desktop::Window,
    output::Output,
    reexports::calloop::{
        generic::Generic,
        timer::{TimeoutAction, Timer},
        Interest, Mode, PostAction,
    },
    utils::{Logical, Point, Rectangle},
    wayland::compositor::SurfaceAttributes,
};
use std::{
    collections::HashMap,
    os::unix::net::UnixDatagram,
    path::PathBuf,
    time::{Duration, Instant},
};

/// How long the library may take to show a window, before trying again.
const STARTING: Duration = Duration::from_secs(10);
/// A library that needs starting this often is broken: go to the desktop.
const TRIES: usize = 3;
const TRIES_WITHIN: Duration = Duration::from_secs(60);
/// The library's window
const LIBRARY_ID: &str = "org.kalpa.library";
/// The daemons for handhelds' controls and hardware, where they are installed
const PAD: &str = "/usr/bin/kalpa-pad";
const HW: &str = "/usr/bin/kalpa-hw";
/// The Quick Access overlay's layer surface, and the performance overlay's
pub const QUICK: &str = "kalpa-quick";
const HUD: &str = "kalpa-hud";
/// A game's window comes within this long of being started, or isn't its.
const WINDOW_WITHIN: Duration = Duration::from_secs(90);
/// The front window must stay this long to count: alt-tabbing past isn't playing.
const SETTLE: Duration = Duration::from_millis(300);
/// A change of mode may blink: wait until the player has stopped choosing.
const REFRESH_AFTER: Duration = Duration::from_millis(600);
/// Below this a screen flickers, or moves the pointer in jumps.
const SLOWEST: i32 = 39_000;

/// The refresh rate for a frame limit, all in mHz but `fps`: the slowest that
/// shows every frame for the same time, else the fastest.
fn rate_for(rates: &[i32], fps: u32) -> Option<i32> {
    let even = |r: i32| {
        let n = r as f64 / (fps as f64 * 1000.0);
        n > 0.98 && (n - n.round()).abs() < 0.015 * n.round()
    };
    let mut ok = rates.iter().copied().filter(|r| *r >= SLOWEST);
    ok.find(|r| even(*r)).or_else(|| rates.iter().copied().max())
}

/// Counts the frames the game in front really draws.
#[derive(Default)]
pub struct Meter {
    since: Option<Instant>,
    /// By surface: a game may draw into a child of its window.
    counts: HashMap<u32, u32>,
    rate: f64,
}

impl Meter {
    pub fn frame(&mut self, surface: u32, now: Instant) {
        let since = *self.since.get_or_insert(now);
        let past = now.duration_since(since);
        if past >= Duration::from_secs(1) {
            let most = self.counts.values().max().copied().unwrap_or(0);
            self.rate = most as f64 / past.as_secs_f64();
            self.counts.clear();
            self.since = Some(now);
        }
        *self.counts.entry(surface).or_default() += 1;
    }

    /// Frames per second over the last full second; 0 if it has stopped.
    pub fn rate(&self, now: Instant) -> f64 {
        match self.since {
            Some(t) if now.duration_since(t) < Duration::from_millis(2500) => self.rate,
            _ => 0.0,
        }
    }
}

/// An id that is safe in a command line and in a settings file.
fn clean(id: &str) -> String {
    id.chars().take(128).map(|c| if c.is_ascii_alphanumeric() || "._:-".contains(c) { c } else { '_' }).collect()
}

/// Which game a window is: Proton says so itself, else the library did when
/// it started it, else it goes by the app's name.
fn game_id(app_id: &str, started_as: Option<&str>) -> String {
    match (app_id.strip_prefix("steam_app_"), started_as) {
        (Some(n), _) => clean(&format!("steam:{n}")),
        (None, Some(id)) => id.into(),
        (None, None) if app_id.is_empty() => String::new(),
        (None, None) => clean(&format!("app:{app_id}")),
    }
}

#[derive(Default)]
pub struct Game {
    pub on: bool,
    pub limiter: Limiter,
    /// What was in front when we went to the desktop.
    last: Option<Window>,
    /// When the library was last started.
    starts: Vec<Instant>,
    /// Tell kalpa-pad and kalpa-hw what goes on: a session on the machine's
    /// own screen does.
    pub tells_pad: bool,
    pub meter: Meter,
    /// The performance overlay: 0 off, 1 the frame rate, 2 everything
    hud: u8,
    /// What the library is starting, and since when
    starting: Option<(String, Instant)>,
    /// The game the daemons know of, and whether a look at that is due
    told: Option<String>,
    looking: bool,
    /// The refresh rate the player chose; 0 is to suit the frame limit
    refresh: u32,
    /// The rates the screen has, in mHz, slowest first
    pub rates: Vec<i32>,
    refreshing: bool,
    /// Lines the game draws; 0 is the screen's
    height: u32,
    pub filter: Filter,
    /// The player wants no HDR
    pub no_hdr: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    Game,
    Desktop,
    Toggle,
    Library,
    Quick,
    Fps(u32),
    Hud(u8),
    Refresh(u32),
    Height(u32),
    Filter(Filter),
    Hdr(bool),
    Starting(String),
    Status,
}

pub fn parse(s: &str) -> Result<Command, String> {
    match s.split_whitespace().collect::<Vec<_>>()[..] {
        ["mode", "game"] => Ok(Command::Game),
        ["mode", "desktop"] => Ok(Command::Desktop),
        ["mode", "toggle"] => Ok(Command::Toggle),
        ["library"] => Ok(Command::Library),
        ["quick"] => Ok(Command::Quick),
        ["hud", n @ ("0" | "1" | "2")] => Ok(Command::Hud(n.as_bytes()[0] - b'0')),
        ["refresh", n] => match n.parse() {
            Ok(n) if n == 0 || (24..=1000).contains(&n) => Ok(Command::Refresh(n)),
            _ => Err(format!("refresh is 0 (to suit the limit) or a rate in Hz, not {n}")),
        },
        ["height", n] => match n.parse() {
            Ok(n) if n == 0 || (200..=8640).contains(&n) => Ok(Command::Height(n)),
            _ => Err(format!("height is 0 (the screen's) or 200 to 8640 lines, not {n}")),
        },
        ["filter", f] => Filter::parse(f).map(Command::Filter).ok_or_else(|| format!("filter is smooth, sharp or pixel, not {f}")),
        ["hdr", s @ ("on" | "off")] => Ok(Command::Hdr(s == "on")),
        // The id may have spaces in it.
        ["starting", _, ..] => Ok(Command::Starting(clean(s.trim()["starting".len()..].trim()))),
        ["status"] => Ok(Command::Status),
        ["fps", n] => match n.parse() {
            Ok(n) if n == 0 || (10..=500).contains(&n) => Ok(Command::Fps(n)),
            _ => Err(format!("fps is 0 (no limit) or 10 to 500, not {n}")),
        },
        _ => Err(format!("unknown command {s:?}")),
    }
}

fn socket(display: &str) -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR")?).join(format!("kalpa-game-{display}")))
}

/// `kalpa-compositor --ctl COMMAND`: ask the running compositor, print its answer.
pub fn send(command: &str) -> Result<String, String> {
    let display = std::env::var("WAYLAND_DISPLAY").map_err(|_| "WAYLAND_DISPLAY isn't set: run this inside Kalpa")?;
    let to = socket(&display).ok_or("XDG_RUNTIME_DIR isn't set")?;
    let me = to.with_file_name(format!("kalpa-game-ctl-{}", std::process::id()));
    let _ = std::fs::remove_file(&me);
    let sock = UnixDatagram::bind(&me).map_err(|e| format!("{}: {e}", me.display()))?;
    let answer = sock
        .set_read_timeout(Some(Duration::from_secs(2)))
        .and_then(|()| sock.send_to(command.as_bytes(), &to))
        .and_then(|_| {
            let mut buf = [0; 1024];
            sock.recv(&mut buf).map(|n| String::from_utf8_lossy(&buf[..n]).into_owned())
        })
        .map_err(|e| format!("{}: {e}", to.display()));
    let _ = std::fs::remove_file(&me);
    let answer = answer?;
    match answer.strip_prefix("error: ") {
        Some(e) => Err(e.to_string()),
        None => Ok(answer),
    }
}

/// An app's main window, not a menu or a dialog of another's.
fn is_main(w: &Window) -> bool {
    if let Some(x) = w.x11_surface() {
        return !x.is_override_redirect() && x.is_transient_for().is_none();
    }
    w.toplevel().is_some_and(|t| t.parent().is_none())
}

/// Is any part of the window waiting for a frame callback?
fn wants_frame(w: &Window) -> bool {
    let mut wants = false;
    w.with_surfaces(|_, states| {
        wants |= !states.cached_state.get::<SurfaceAttributes>().current().frame_callbacks.is_empty();
        wants |= crate::pacing::has_barrier(states);
    });
    wants
}

fn window_game(w: &Window) -> String {
    game_id(&win::app_id(w), win_data(w, |d| d.game.clone()).as_deref())
}

impl Kalpa {
    /// Listen for commands. Without the socket Game Mode still works from the keyboard.
    pub fn start_game_socket(&mut self) {
        let Some(path) = socket(&self.socket) else { return };
        // Left by a compositor that crashed: the display name is ours now.
        let _ = std::fs::remove_file(&path);
        let sock = match UnixDatagram::bind(&path).and_then(|s| s.set_nonblocking(true).map(|()| s)) {
            Ok(s) => s,
            Err(e) => return tracing::warn!("game socket {}: {e}", path.display()),
        };
        let added = self.lh.insert_source(Generic::new(sock, Interest::READ, Mode::Level), |_, sock, state| {
            let mut buf = [0; 1024];
            while let Ok((n, from)) = sock.recv_from(&mut buf) {
                let answer = match parse(&String::from_utf8_lossy(&buf[..n])) {
                    Ok(c) => state.game_command(c),
                    Err(e) => format!("error: {e}"),
                };
                if let Some(p) = from.as_pathname() {
                    let _ = sock.send_to(answer.as_bytes(), p);
                }
            }
            Ok(PostAction::Continue)
        });
        if let Err(e) = added {
            tracing::warn!("game socket: {e}");
        }
    }

    fn game_command(&mut self, c: Command) -> String {
        match c {
            Command::Game => self.set_game_mode(true),
            Command::Desktop => self.set_game_mode(false),
            Command::Toggle => self.set_game_mode(!self.game.on),
            Command::Library => self.toggle_library(),
            Command::Quick => self.toggle_quick(),
            Command::Hud(n) => self.set_hud(n),
            Command::Starting(id) => {
                // Now, so that its first window opens at its own size.
                self.tell_game_is(id.clone());
                self.game.starting = Some((id, Instant::now()));
                // It may never come: then the library's settings are back.
                let _ = self.lh.insert_source(Timer::from_duration(WINDOW_WITHIN), |_, _, state| {
                    state.game_changed();
                    TimeoutAction::Drop
                });
            }
            Command::Refresh(n) => {
                self.game.refresh = n;
                self.refresh_soon();
            }
            Command::Height(n) => {
                self.game.height = n;
                self.resize_game();
            }
            Command::Filter(f) => {
                self.game.filter = f;
                self.resize_game();
            }
            Command::Hdr(on) => {
                self.game.no_hdr = !on;
                self.colour_changed();
                self.queue_redraw();
            }
            Command::Fps(n) => {
                self.game.limiter.set(n);
                tracing::info!("frame limit: {n}");
                self.refresh_soon();
                self.queue_redraw();
            }
            Command::Status => {}
        }
        self.status()
    }

    fn status(&self) -> String {
        let front = self.front_app().filter(|w| win::app_id(w) != LIBRARY_ID);
        let hz = self.space.outputs().next().and_then(|o| o.current_mode()).map_or(0, |m| (m.refresh + 500) / 1000);
        let lines = self.space.outputs().next().and_then(|o| o.current_mode()).map_or(0, |m| m.size.h);
        let rates: Vec<String> = self.game.rates.iter().map(|r| ((r + 500) / 1000).to_string()).collect();
        let title: String = front.as_ref().map(win::title).unwrap_or_default().chars().filter(|c| !c.is_control()).take(120).collect();
        // Whether the screen has it, the player wants it, and a game shows it.
        let hdr = match (&self.colour.shown, self.colour.screens.is_empty(), self.game.no_hdr) {
            (_, true, _) => "none",
            (Some(_), ..) => "on",
            (_, _, true) => "off",
            _ => "ready",
        };
        format!(
            "mode={} fps={} rate={:.1} hz={hz} hud={} refresh={} rates={} height={} filter={} hdr={hdr} lines={lines} game={}\n{title}",
            if self.game.on { "game" } else { "desktop" },
            self.game.limiter.fps(),
            if front.is_some() { self.game.meter.rate(Instant::now()) } else { 0.0 },
            self.game.hud,
            self.game.refresh,
            rates.join(","),
            self.game.height,
            self.game.filter.name(),
            front.as_ref().map(window_game).unwrap_or_default(),
        )
    }

    /// The app in front, though an overlay may have the keyboard.
    pub fn front_app(&self) -> Option<Window> {
        self.space.elements().rev().find(|w| is_main(w)).cloned()
    }

    /// The Quick Access button.
    pub fn toggle_quick(&mut self) {
        if !self.lock.is_locked() && !self.close_layers(QUICK) {
            let cmd = self.config.quick_access.clone();
            self.spawn(&cmd);
        }
    }

    fn set_hud(&mut self, level: u8) {
        self.game.hud = level;
        self.show_hud();
    }

    /// The performance overlay is there in Game Mode alone. It reads its
    /// level, and that it is over, from `status`.
    fn show_hud(&mut self) {
        let wanted = self.game.on && self.game.hud > 0;
        let there = self
            .space
            .outputs()
            .any(|o| smithay::desktop::layer_map_for_output(o).layers().any(|l| l.namespace() == HUD));
        if wanted && !there {
            let cmd = format!("{} --hud", self.config.quick_access);
            self.spawn(&cmd);
        } else if !wanted {
            self.close_layers(HUD);
        }
    }

    /// Something else may be in front: once that settles, tell the daemons,
    /// so that the game gets its own power, frame limit and buttons.
    pub fn game_changed(&mut self) {
        self.refresh_soon();
        if !self.game.tells_pad || self.game.looking {
            return;
        }
        let timer = Timer::from_duration(SETTLE);
        self.game.looking = self
            .lh
            .insert_source(timer, |_, _, state| {
                state.game.looking = false;
                state.tell_game();
                TimeoutAction::Drop
            })
            .is_ok();
    }

    fn tell_game(&mut self) {
        let front = self.front_app().filter(|w| self.game.on && win::app_id(w) != LIBRARY_ID);
        self.tell_game_is(front.as_ref().map(window_game).unwrap_or_default());
    }

    fn tell_game_is(&mut self, id: String) {
        if !self.game.tells_pad || self.game.told.as_ref() == Some(&id) {
            return;
        }
        // `id` is clean(): nothing in it means anything to a shell.
        for daemon in [HW, PAD].into_iter().filter(|d| std::path::Path::new(d).exists()) {
            self.spawn(&format!("{daemon} game \"{id}\""));
        }
        self.game.told = Some(id);
    }

    /// The game in front: neither the library nor a window on the desktop.
    fn front_game(&self) -> Option<Window> {
        self.front_app().filter(|w| self.game.on && win::app_id(w) != LIBRARY_ID)
    }

    /// Which of the screen's rates (mHz, slowest first) suits what is in front.
    pub fn wanted_rate(&self, rates: &[i32], usual: i32) -> i32 {
        if self.front_game().is_none() {
            return usual;
        }
        match (self.game.refresh, self.game.limiter.fps()) {
            (0, 0) => usual,
            (0, fps) => rate_for(rates, fps).unwrap_or(usual),
            (hz, _) => rates.iter().copied().find(|r| (r - hz as i32 * 1000).abs() < 1000).unwrap_or(usual),
        }
    }

    fn refresh_soon(&mut self) {
        // A window (nested) has no modes, and most screens have one rate.
        if self.game.refreshing || self.game.rates.len() < 2 {
            return;
        }
        self.game.refreshing = self
            .lh
            .insert_source(Timer::from_duration(REFRESH_AFTER), |_, _, state| {
                state.game.refreshing = false;
                state.scan_connectors();
                TimeoutAction::Drop
            })
            .is_ok();
    }

    /// The size a window gets on the screen `geo`: a game may be asked to draw less.
    pub fn game_rect(&self, w: &Window, geo: Rectangle<i32, Logical>) -> Rectangle<i32, Logical> {
        if !self.game.on || !is_main(w) || win::app_id(w) == LIBRARY_ID {
            return geo;
        }
        Rectangle::new(geo.loc, upscale::window_size(geo.size, self.scale, self.game.height).unwrap_or(geo.size))
    }

    fn resize_game(&mut self) {
        let Some(w) = self.front_game().filter(is_fullscreen) else { return };
        let Some(geo) = self.space.outputs_for_element(&w).first().and_then(|o| self.space.output_geometry(o)) else { return };
        win::set_fullscreen(&w, true, self.game_rect(&w, geo));
        self.queue_redraw();
    }

    /// How `w` is drawn in Game Mode, and its screen's corner; None: as it
    /// is. The view is None for a window that covers the screen, though its
    /// picture may still be smaller. X11 menus go with the game they are over.
    pub fn scaling(&self, w: &Window) -> Option<(Option<View>, Point<i32, Logical>)> {
        if !self.game.on {
            return None;
        }
        let front = self.front_app().filter(|f| is_fullscreen(f) && (f == w || win::is_override_redirect(w)))?;
        let screen = self.space.outputs_for_element(&front).first().and_then(|o| self.space.output_geometry(o))?;
        let view = View::new(screen.size, front.geometry().size, self.game.filter);
        (view.is_some() || self.game.filter != Filter::Smooth).then_some((view, screen.loc))
    }

    /// A point on the screen as `w` sees it.
    pub fn in_window(&self, w: &Window, pos: Point<f64, Logical>) -> Point<f64, Logical> {
        match self.scaling(w) {
            Some((Some(v), corner)) => v.to_window(pos - corner.to_f64()) + corner.to_f64(),
            _ => pos,
        }
    }

    /// And back.
    pub fn from_window(&self, w: &Window, pos: Point<f64, Logical>) -> Point<f64, Logical> {
        match self.scaling(w) {
            Some((Some(v), corner)) => v.from_window(pos - corner.to_f64()) + corner.to_f64(),
            _ => pos,
        }
    }

    pub fn set_game_mode(&mut self, on: bool) {
        if on == self.game.on || self.lock.is_locked() {
            return;
        }
        tracing::info!("{}", if on { "game mode" } else { "desktop" });
        self.tell_pad(on);
        if on {
            // The game left behind may be minimised, or on another space.
            let last = self.game.last.take().filter(|w| {
                self.space.elements().chain(self.minimized.iter()).chain(self.hidden.iter().map(|(h, _)| h)).any(|x| x == w)
            });
            if let Some(w) = &last {
                self.show_space_of(w);
            }
            // From here on windows go full screen and stay so.
            self.game.on = true;
            self.game.starts.clear();
            let front = last.or_else(|| self.focused_window()).filter(is_main);
            for w in self.main_windows() {
                win_data(&w, |d| d.peek = None);
                self.set_fullscreen(&w, true);
            }
            match front {
                Some(w) => {
                    self.activate(&w);
                    self.set_fullscreen(&w, true);
                }
                None => self.focus_top(),
            }
            self.keep_library();
        } else {
            let front = self.focused_window().or_else(|| self.front_app());
            // First, so that set_fullscreen lets windows out.
            self.game.on = false;
            for w in self.main_windows() {
                self.set_fullscreen(&w, false);
            }
            if let Some(w) = &front {
                self.focus_window(w, smithay::utils::SERIAL_COUNTER.next_serial());
            }
            self.game.last = front.filter(is_main);
        }
        self.show_hud();
        self.game_changed();
        self.colour_changed();
        self.queue_redraw();
    }

    /// A handheld's controls are a gamepad in Game Mode and a mouse on the
    /// desktop (kalpa-pad, ADR-0038).
    pub fn tell_pad(&self, game: bool) {
        if self.game.tells_pad && std::path::Path::new(PAD).exists() {
            self.spawn(&format!("{PAD} mode {}", if game { "game" } else { "desktop" }));
        }
    }

    /// The button that opens the library: a second press goes back to the game.
    pub fn toggle_library(&mut self) {
        if self.lock.is_locked() {
            return;
        }
        if !self.game.on {
            // With an app open, what was in front comes back; else the library opens.
            return self.set_game_mode(true);
        }
        let is_library = |w: &Window| win::app_id(w) == LIBRARY_ID;
        let front = self.front_app();
        let to = if front.as_ref().is_some_and(is_library) {
            self.main_windows().into_iter().rev().find(|w| !is_library(w))
        } else {
            let open = self.main_windows().into_iter().find(is_library);
            if open.is_none() && !self.game.starts.last().is_some_and(|t| t.elapsed() < STARTING) {
                self.start_library();
            }
            open
        };
        if let Some(w) = to {
            self.close_layers(QUICK);
            self.activate(&w);
            self.queue_redraw();
        }
    }

    fn start_library(&mut self) {
        self.game.starts.push(Instant::now());
        let cmd = self.config.game_library.clone();
        self.spawn(&cmd);
    }

    fn main_windows(&self) -> Vec<Window> {
        self.space.elements().filter(|w| is_main(w)).cloned().collect()
    }

    /// In Game Mode a new app's window opens full screen, asked for or not.
    pub fn game_new_window(&mut self, w: &Window) {
        if self.game.on && is_main(w) {
            let app_id = win::app_id(w);
            // Steam's own windows come before the game's.
            let its = |id: &str| app_id != LIBRARY_ID && !(id.starts_with("steam:") && app_id.eq_ignore_ascii_case("steam"));
            let id = self.game.starting.take_if(|(id, t)| t.elapsed() > WINDOW_WITHIN || its(id));
            win_data(w, |d| {
                d.fullscreen.get_or_insert_default();
                d.game = id.filter(|(_, t)| t.elapsed() <= WINDOW_WITHIN).map(|(id, _)| id);
            });
        }
    }

    /// Nothing left to show in Game Mode: open the library.
    pub fn keep_library(&mut self) {
        if !self.game.on || self.space.elements().chain(self.unmapped.iter()).any(is_main) {
            return;
        }
        // Started, and not on screen yet: the timer below looks again.
        if self.game.starts.last().is_some_and(|t| t.elapsed() < STARTING) {
            return;
        }
        self.game.starts.retain(|t| t.elapsed() < TRIES_WITHIN);
        if self.game.starts.len() >= TRIES {
            tracing::warn!("the game library keeps closing: back to the desktop");
            self.set_game_mode(false);
            return;
        }
        self.start_library();
        let _ = self.lh.insert_source(Timer::from_duration(STARTING), |_, _, state| {
            state.keep_library();
            TimeoutAction::Drop
        });
    }

    /// Whether `w` must wait for its frame callback or barrier, to keep to the limit.
    /// If so, a redraw is set for when it is due.
    pub fn hold_frame(&mut self, w: &Window, output: &Output) -> bool {
        // The limit is the game's, not the library's or the desktop's.
        if self.game.limiter.fps() == 0 || !self.game.on || win::app_id(w) == LIBRARY_ID || !wants_frame(w) {
            return false;
        }
        let refresh = output.current_mode().filter(|m| m.refresh > 0).map(|m| Duration::from_secs_f64(1000.0 / m.refresh as f64));
        let now = Duration::from(self.clock.now());
        let Err(wait) = self.game.limiter.ask(&output.name(), now, refresh.unwrap_or_default()) else { return false };
        if !self.game.limiter.waiting {
            let timer = Timer::from_duration(wait);
            self.game.limiter.waiting = self
                .lh
                .insert_source(timer, |_, _, state| {
                    state.game.limiter.waiting = false;
                    state.queue_redraw();
                    TimeoutAction::Drop
                })
                .is_ok();
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands() {
        assert_eq!(parse("mode game"), Ok(Command::Game));
        assert_eq!(parse(" mode  toggle\n"), Ok(Command::Toggle));
        assert_eq!(parse("library"), Ok(Command::Library));
        assert_eq!(parse("fps 40"), Ok(Command::Fps(40)));
        assert_eq!(parse("fps 0"), Ok(Command::Fps(0)));
        for bad in ["", "fps", "fps 5", "fps -1", "fps 40 60", "mode", "mode tv", "status now", "hud", "hud 3", "starting"] {
            assert!(parse(bad).is_err(), "{bad:?}");
        }
        assert_eq!(parse("hud 2"), Ok(Command::Hud(2)));
        assert_eq!(parse("quick"), Ok(Command::Quick));
        assert_eq!(parse("starting desktop:My Game"), Ok(Command::Starting("desktop:My_Game".into())));
    }

    #[test]
    fn screens_and_pictures() {
        assert_eq!(parse("refresh 60"), Ok(Command::Refresh(60)));
        assert_eq!(parse("height 720"), Ok(Command::Height(720)));
        assert_eq!(parse("hdr off"), Ok(Command::Hdr(false)));
        assert_eq!(parse("filter sharp"), Ok(Command::Filter(Filter::Sharp)));
        for bad in ["refresh", "refresh 5", "height 10", "height x", "hdr", "hdr 1", "filter", "filter fsr"] {
            assert!(parse(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn a_rate_that_suits_the_limit() {
        let ally = [60_000, 120_000];
        assert_eq!(rate_for(&ally, 60), Some(60_000));
        assert_eq!(rate_for(&ally, 40), Some(120_000));
        assert_eq!(rate_for(&ally, 30), Some(60_000));
        assert_eq!(rate_for(&ally, 45), Some(120_000), "neither divides: the shortest wait");
        assert_eq!(rate_for(&[40_000, 60_000, 120_000], 40), Some(40_000));
        assert_eq!(rate_for(&[30_000, 60_000], 30), Some(60_000), "30 Hz is too slow to look at");
        assert_eq!(rate_for(&[59_940, 143_990], 60), Some(59_940));
        assert_eq!(rate_for(&[60_000, 144_000], 72), Some(144_000));
        assert_eq!(rate_for(&[48_000], 60), Some(48_000));
        assert_eq!(rate_for(&[], 60), None);
    }

    #[test]
    fn which_game_a_window_is() {
        assert_eq!(game_id("steam_app_620", Some("steam:1")), "steam:620");
        assert_eq!(game_id("hl2_linux", Some("steam:620")), "steam:620");
        assert_eq!(game_id("org.foo.Bar", None), "app:org.foo.Bar");
        assert_eq!(game_id("a\"; rm -rf $(x)", None), "app:a___rm_-rf___x_");
        assert_eq!(game_id("", None), "");
    }

    #[test]
    fn the_meter_counts_the_surface_that_draws() {
        let (mut m, t) = (Meter::default(), Instant::now());
        let at = |ms: u64| t + Duration::from_millis(ms);
        assert_eq!(m.rate(t), 0.0);
        for i in 0..60 {
            m.frame(1, at(i * 25));
            if i % 10 == 0 {
                m.frame(2, at(i * 25));
            }
        }
        assert!((m.rate(at(1500)) - 40.0).abs() < 0.5, "{}", m.rate(at(1500)));
        assert_eq!(m.rate(at(9000)), 0.0, "it stopped");
    }
}
