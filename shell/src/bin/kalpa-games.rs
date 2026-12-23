//! kalpa-games, Games: the library of games installed on this computer
//! (gamelib.rs), and Chess against Kalpa or a friend on the same screen
//! (chess.rs). The game in progress, the last new-game choices and when each
//! game was last played are kept in ~/.local/share/kalpa/games.json.

use kalpa_shell::{
    apps,
    chess::{self, Color, Kind, Move, Outcome, Position, Square, LEVELS},
    gamelib::{self, Game, Roots},
    store, GameTile, GamesWindow, MoveRow, PieceItem, Taken, Target,
};
use slint::{ComponentHandle, Image, ModelRc, SharedString, VecModel};
use std::{
    cell::RefCell,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

#[derive(Default, serde::Serialize, serde::Deserialize)]
struct Saved {
    #[serde(default)]
    chess: Option<SavedChess>,
    /// Game id → when it was last started (seconds since 1970).
    #[serde(default)]
    played: Vec<(String, u64)>,
    #[serde(default)]
    setup: (i32, i32, i32),
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct SavedChess {
    moves: Vec<String>,
    vs_kalpa: bool,
    level: usize,
    human_white: bool,
    #[serde(default)]
    resigned: Option<bool>,
    #[serde(default)]
    flipped: bool,
}

/// One piece, followed through the game so it can slide from square to
/// square (its id is its index).
#[derive(Clone, Copy)]
struct Man {
    kind: Kind,
    color: Color,
    at: Option<Square>,
}

struct ChessGame {
    positions: Vec<Position>,
    moves: Vec<Move>,
    sans: Vec<String>,
    men: Vec<Man>,
    vs_kalpa: bool,
    level: usize,
    human: Color,
    resigned: Option<Color>,
    flipped: bool,
    selected: Option<Square>,
    /// The press landed on the piece that was already chosen: a click there
    /// lets it go.
    reselect: bool,
    promo: Option<(Square, Square)>,
    hint: Option<Move>,
    /// Kalpa (or the hint) is thinking: the flag stops it.
    thinking: Option<Arc<AtomicBool>>,
    hinting: Option<Arc<AtomicBool>>,
    /// Bumped whenever the game changes under a thought in progress, so a
    /// late answer is dropped.
    generation: u64,
    resign_armed: Option<Instant>,
}

impl ChessGame {
    fn new(vs_kalpa: bool, level: usize, human: Color) -> ChessGame {
        let start = Position::start();
        let men = (0..64u8).filter_map(|s| start.board[s as usize].map(|p| Man { kind: p.kind, color: p.color, at: Some(s) })).collect();
        ChessGame {
            positions: vec![start],
            moves: Vec::new(),
            sans: Vec::new(),
            men,
            vs_kalpa,
            level: level.min(LEVELS.len() - 1),
            human,
            resigned: None,
            flipped: vs_kalpa && human == Color::Black,
            selected: None,
            reselect: false,
            promo: None,
            hint: None,
            thinking: None,
            hinting: None,
            generation: 0,
            resign_armed: None,
        }
    }

    fn from_saved(s: &SavedChess) -> ChessGame {
        let mut g = ChessGame::new(s.vs_kalpa, s.level, if s.human_white { Color::White } else { Color::Black });
        for u in &s.moves {
            match g.now().parse_uci(u) {
                Some(m) => g.play(m),
                None => break,
            }
        }
        g.resigned = s.resigned.map(|w| if w { Color::White } else { Color::Black });
        g.flipped = s.flipped;
        g
    }

    fn saved(&self) -> SavedChess {
        SavedChess {
            moves: self.moves.iter().map(|m| m.uci()).collect(),
            vs_kalpa: self.vs_kalpa,
            level: self.level,
            human_white: self.human == Color::White,
            resigned: self.resigned.map(|c| c == Color::White),
            flipped: self.flipped,
        }
    }

    fn now(&self) -> &Position {
        self.positions.last().expect("a position")
    }

    fn history(&self) -> Vec<u64> {
        self.positions.iter().map(|p| p.hash()).collect()
    }

    fn outcome(&self) -> Option<Outcome> {
        if self.resigned.is_some() {
            return None;
        }
        self.now().outcome(&self.history())
    }

    fn over(&self) -> bool {
        self.resigned.is_some() || self.outcome().is_some()
    }

    fn humans_turn(&self) -> bool {
        !self.vs_kalpa || self.now().turn == self.human
    }

    fn kalpas_turn(&self) -> bool {
        self.vs_kalpa && !self.over() && self.now().turn != self.human
    }

    fn play(&mut self, m: Move) {
        let pos = *self.now();
        let Some(piece) = pos.board[m.from as usize] else { return };
        self.sans.push(pos.san(m));
        // The men: what was taken goes, the rook castles, a pawn promotes.
        let id_at = |men: &[Man], s: Square| men.iter().position(|x| x.at == Some(s));
        let mut taken = m.to;
        if piece.kind == Kind::Pawn && chess::file(m.from) != chess::file(m.to) && pos.board[m.to as usize].is_none() {
            taken = (chess::rank(m.from) * 8 + chess::file(m.to)) as Square;
        }
        if let Some(t) = id_at(&self.men, taken) {
            self.men[t].at = None;
        }
        if piece.kind == Kind::King && (chess::file(m.to) - chess::file(m.from)).abs() == 2 {
            let (rf, rt) = if chess::file(m.to) == 6 { (m.to + 1, m.to - 1) } else { (m.to - 2, m.to + 1) };
            if let Some(r) = id_at(&self.men, rf) {
                self.men[r].at = Some(rt);
            }
        }
        if let Some(i) = id_at(&self.men, m.from) {
            self.men[i].at = Some(m.to);
            if let Some(k) = m.promo {
                self.men[i].kind = k;
            }
        }
        self.positions.push(pos.make(m));
        self.moves.push(m);
        self.generation += 1;
    }

    /// Back to the human's last move (against Kalpa), or one move.
    fn undo(&mut self) {
        let mut back = 1;
        if self.vs_kalpa && self.now().turn == self.human && self.moves.len() >= 2 {
            back = 2;
        }
        let keep = self.moves.len().saturating_sub(back);
        let moves: Vec<Move> = self.moves[..keep].to_vec();
        let (vs, level, human, flipped) = (self.vs_kalpa, self.level, self.human, self.flipped);
        *self = ChessGame::new(vs, level, human);
        self.flipped = flipped;
        for m in moves {
            self.play(m);
        }
    }

    fn targets(&self) -> Vec<Move> {
        match self.selected {
            Some(s) => self.now().legal_moves().into_iter().filter(|m| m.from == s).collect(),
            None => Vec::new(),
        }
    }

    fn stop_thinking(&mut self) {
        for f in [self.thinking.take(), self.hinting.take()].into_iter().flatten() {
            f.store(true, Ordering::Relaxed);
        }
        self.generation += 1;
    }

    fn name(&self, c: Color) -> String {
        if self.vs_kalpa {
            if c == self.human { "You".into() } else { "Kalpa".into() }
        } else if c == Color::White {
            "White".into()
        } else {
            "Black".into()
        }
    }

    /// The other side's pieces this side has taken, biggest first, and its
    /// lead in pawns.
    fn taken_by(&self, c: Color) -> (Vec<Taken>, i32) {
        // From the moves, not by counting what's left: a pawn that became
        // a queen wasn't taken.
        let mut kinds: Vec<Kind> = Vec::new();
        for (pos, &m) in self.positions.iter().zip(&self.moves) {
            if pos.turn == c && pos.is_capture(m) {
                kinds.push(pos.board[m.to as usize].map_or(Kind::Pawn, |p| p.kind));
            }
        }
        kinds.sort_by_key(|k| -k.value());
        let out = kinds.into_iter().map(|k| Taken { kind: k as i32, white: c.other() == Color::White }).collect();
        let material = |col: Color| self.now().board.iter().flatten().filter(|p| p.color == col).map(|p| p.kind.value()).sum::<i32>();
        (out, (material(c) - material(c.other())) / 100)
    }

    fn status(&self) -> (String, bool) {
        if let Some(r) = self.resigned {
            return (if self.vs_kalpa && r == self.human { "You resigned.".into() } else { format!("{} resigned.", self.name(r)) }, false);
        }
        match self.outcome() {
            Some(Outcome::Checkmate(w)) => {
                let s = if self.vs_kalpa {
                    if w == self.human { "Checkmate. You win!".into() } else { "Checkmate. Kalpa wins.".into() }
                } else {
                    format!("Checkmate. {} wins.", self.name(w))
                };
                (s, false)
            }
            Some(Outcome::Stalemate) => ("Stalemate: a draw.".into(), false),
            Some(Outcome::Repetition) => ("A draw: the same position three times.".into(), false),
            Some(Outcome::FiftyMoves) => ("A draw: fifty moves without a capture or a pawn move.".into(), false),
            Some(Outcome::Material) => ("A draw: neither side can mate.".into(), false),
            None => {
                let check = self.now().in_check();
                let who = if self.vs_kalpa {
                    if self.humans_turn() { "Your move".to_string() } else { "Kalpa is thinking…".to_string() }
                } else {
                    format!("{} to move", self.name(self.now().turn))
                };
                if self.promo.is_some() {
                    ("Choose what the pawn becomes".into(), false)
                } else if self.resign_armed.is_some_and(|t| t.elapsed() < Duration::from_secs(4)) {
                    ("Click the flag again to resign.".into(), true)
                } else if check {
                    (format!("{who}: check!"), true)
                } else {
                    (who, false)
                }
            }
        }
    }

    fn over_words(&self) -> (String, String) {
        let full = self.moves.len().div_ceil(2);
        if let Some(r) = self.resigned {
            let winner = r.other();
            let detail = if self.vs_kalpa {
                if r == self.human { "Kalpa wins this one.".into() } else { "You win.".into() }
            } else {
                format!("{} wins.", self.name(winner))
            };
            return ("Resigned".into(), detail);
        }
        match self.outcome() {
            Some(Outcome::Checkmate(w)) => {
                let detail = if self.vs_kalpa {
                    if w == self.human {
                        format!("You beat Kalpa at {} level in {full} moves.", LEVELS[self.level].name)
                    } else {
                        format!("Kalpa ({}) won in {full} moves.", LEVELS[self.level].name)
                    }
                } else {
                    format!("{} wins in {full} moves.", self.name(w))
                };
                ("Checkmate".into(), detail)
            }
            Some(Outcome::Stalemate) => ("Stalemate".into(), "No legal move, and no check: a draw.".into()),
            Some(Outcome::Repetition) => ("Draw".into(), "The same position came up three times.".into()),
            Some(Outcome::FiftyMoves) => ("Draw".into(), "Fifty moves each without a capture or a pawn move.".into()),
            Some(Outcome::Material) => ("Draw".into(), "Neither side has enough pieces left to mate.".into()),
            None => (String::new(), String::new()),
        }
    }
}

struct App {
    ui: GamesWindow,
    saved: Saved,
    path: std::path::PathBuf,
    games: Vec<Game>,
    shown: Vec<usize>,
    launchers: Vec<gamelib::Entry>,
    source: usize,
    query: String,
    chess: ChessGame,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

fn with<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    APP.with(|a| a.borrow_mut().as_mut().map(f))
}

fn now_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn seed() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(1)
}

fn model<T: Clone + 'static>(v: Vec<T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(v))
}

// ----------------------------------------------------------------- library

const TINTS: [u32; 7] = [0x2F6B4F, 0x2E5E8C, 0x7A4E9C, 0xB9603D, 0x3B2F52, 0x6F8C6B, 0xC07A57];

fn tile(g: &Game) -> GameTile {
    let art = g.art.as_ref().and_then(|p| Image::load_from_path(p).ok());
    let icon = g.icon.as_ref().and_then(|p| Image::load_from_path(p).ok());
    let icon = icon.filter(|_| art.is_none());
    let h = g.title.bytes().fold(0u32, |h, b| h.wrapping_mul(31).wrapping_add(b as u32));
    let tint = icon_tint(&icon).unwrap_or_else(|| {
        let t = TINTS[h as usize % TINTS.len()];
        slint::Color::from_rgb_u8((t >> 16) as u8, (t >> 8) as u8, t as u8)
    });
    let initials: String = g.title.split_whitespace().filter_map(|w| w.chars().find(|c| c.is_alphanumeric())).take(2).collect();
    GameTile {
        title: g.title.as_str().into(),
        source: g.source.name().into(),
        has_art: art.is_some(),
        art: art.unwrap_or_default(),
        has_icon: icon.is_some(),
        icon: icon.unwrap_or_default(),
        tint,
        initials: initials.to_uppercase().into(),
    }
}

/// A backdrop for a game that has only an icon: the icon's own colour,
/// a shade darker so the icon stands out on it.
fn icon_tint(icon: &Option<Image>) -> Option<slint::Color> {
    let px = icon.as_ref()?.to_rgba8()?;
    let (mut r, mut g, mut b, mut n) = (0u64, 0u64, 0u64, 0u64);
    for p in px.as_slice() {
        let a = p.a as u64;
        // Skip the near-white and near-black of outlines and highlights.
        let (hi, lo) = (p.r.max(p.g).max(p.b), p.r.min(p.g).min(p.b));
        if a < 128 || hi < 30 || lo > 230 {
            continue;
        }
        r += p.r as u64 * a;
        g += p.g as u64 * a;
        b += p.b as u64 * a;
        n += a;
    }
    (n > 0).then(|| {
        let f = |c: u64| ((c / n) as f32 * 0.78) as u8;
        slint::Color::from_rgb_u8(f(r), f(g), f(b))
    })
}

fn sources(a: &App) -> Vec<gamelib::Source> {
    gamelib::Source::ALL.into_iter().filter(|s| a.games.iter().any(|g| g.source == *s)).collect()
}

fn show_library(a: &mut App) {
    let present = sources(a);
    let want = a.source.checked_sub(1).and_then(|i| present.get(i).copied());
    let q = a.query.to_lowercase();
    let played = |id: &str| a.saved.played.iter().find(|(g, _)| g == id).map(|(_, t)| *t).unwrap_or(0);
    let mut shown: Vec<usize> = (0..a.games.len())
        .filter(|i| want.is_none_or(|s| a.games[*i].source == s) && (q.is_empty() || a.games[*i].title.to_lowercase().contains(&q)))
        .collect();
    // The ones played lately first, newest first; then A to Z.
    shown.sort_by_key(|i| std::cmp::Reverse(played(&a.games[*i].id)));
    a.shown = shown;
    let ui = &a.ui;
    ui.set_games(model(a.shown.iter().map(|i| tile(&a.games[*i])).collect()));
    ui.set_game_count(a.games.len() as i32);
    let mut chips: Vec<SharedString> = vec!["All".into()];
    chips.extend(present.iter().map(|s| SharedString::from(s.name())));
    ui.set_sources(model(chips));
    ui.set_launchers(model(a.launchers.iter().map(|l| SharedString::from(l.name.as_str())).collect()));
    let g = &a.chess;
    let (blurb, button) = if !g.moves.is_empty() && !g.over() {
        let who = if g.vs_kalpa { format!("against Kalpa ({})", LEVELS[g.level].name) } else { "with a friend".into() };
        let turn = if g.vs_kalpa { if g.humans_turn() { "your move" } else { "Kalpa's move" } } else { "" };
        let n = g.moves.len() / 2 + 1;
        (format!("Your game {who} is waiting at move {n}{}{turn}.", if turn.is_empty() { "" } else { ", " }), "Continue")
    } else {
        ("Play Kalpa at five levels, from Beginner to Master, or a friend on this screen.".to_string(), "Play")
    };
    ui.set_chess_blurb(blurb.into());
    ui.set_chess_button(button.into());
}

fn desktop_entries() -> Vec<gamelib::Entry> {
    apps::load()
        .iter()
        .map(|d| gamelib::Entry { id: d.id.clone(), name: d.name.clone(), command: apps::command(d), categories: d.categories.clone(), icon: d.icon.clone() })
        .collect()
}

fn on_path(cmd: &str) -> bool {
    std::env::var_os("PATH").is_some_and(|p| std::env::split_paths(&p).any(|d| d.join(cmd).is_file()))
}

/// Reads every store's list on a thread (asking Lutris takes a moment).
fn rescan() {
    let Some(weak) = with(|a| a.ui.as_weak()) else { return };
    std::thread::spawn(move || {
        let desktop = desktop_entries();
        let lutris = on_path("lutris")
            .then(|| std::process::Command::new("lutris").args(["--list-games", "--installed", "--json"]).stderr(std::process::Stdio::null()).output().ok())
            .flatten()
            .map(|o| String::from_utf8_lossy(&o.stdout).into_owned());
        let games = gamelib::scan(&Roots::from_env(), &desktop, lutris.as_deref());
        let launchers = gamelib::launchers(&desktop);
        let _ = weak.upgrade_in_event_loop(move |_| {
            with(|a| {
                a.games = games;
                a.launchers = launchers;
                show_library(a);
            });
        });
    });
}

fn start(argv: &[String]) -> bool {
    let Some((cmd, args)) = argv.split_first() else { return false };
    match std::process::Command::new(cmd).args(args).stdin(std::process::Stdio::null()).spawn() {
        Ok(mut child) => {
            // Reaped when it ends, so finished games leave nothing behind.
            std::thread::spawn(move || child.wait());
            true
        }
        Err(e) => {
            eprintln!("kalpa-games: couldn't start {cmd}: {e}");
            false
        }
    }
}

fn save(a: &mut App) {
    a.saved.chess = Some(a.chess.saved());
    if let Err(e) = store::save(&a.path, &a.saved) {
        eprintln!("kalpa-games: couldn't save: {e}");
    }
}

// ------------------------------------------------------------------- chess

fn show_chess(a: &mut App) {
    let g = &a.chess;
    let ui = &a.ui;
    let pos = g.now();
    ui.set_pieces(model(
        g.men
            .iter()
            .enumerate()
            .map(|(i, m)| PieceItem {
                id: i as i32,
                kind: m.kind as i32,
                white: m.color == Color::White,
                file: m.at.map_or(0, |s| chess::file(s) as i32),
                rank: m.at.map_or(0, |s| chess::rank(s) as i32),
                alive: m.at.is_some(),
            })
            .collect(),
    ));
    ui.set_flipped(g.flipped);
    ui.set_selected(g.selected.map_or(-1, |s| s as i32));
    ui.set_selected_id(g.selected.and_then(|s| g.men.iter().position(|m| m.at == Some(s))).map_or(-1, |i| i as i32));
    let mut targets: Vec<Target> = Vec::new();
    for m in g.targets() {
        if !targets.iter().any(|t| t.square == m.to as i32) {
            targets.push(Target { square: m.to as i32, capture: pos.is_capture(m) });
        }
    }
    ui.set_targets(model(targets));
    let last = g.moves.last();
    ui.set_last_from(last.map_or(-1, |m| m.from as i32));
    ui.set_last_to(last.map_or(-1, |m| m.to as i32));
    ui.set_check_square(if pos.in_check() { pos.king(pos.turn) as i32 } else { -1 });
    ui.set_hint_from(g.hint.map_or(-1, |m| m.from as i32));
    ui.set_hint_to(g.hint.map_or(-1, |m| m.to as i32));
    let rows: Vec<MoveRow> = g
        .sans
        .chunks(2)
        .enumerate()
        .map(|(i, pair)| MoveRow {
            number: format!("{}.", i + 1).into(),
            white: pair[0].as_str().into(),
            black: pair.get(1).map(|s| s.as_str()).unwrap_or("").into(),
        })
        .collect();
    ui.set_moves(model(rows));
    let (status, alert) = g.status();
    ui.set_status(status.into());
    ui.set_status_alert(alert);
    ui.set_thinking(g.thinking.is_some());
    let bottom = if g.flipped { Color::Black } else { Color::White };
    let top = bottom.other();
    let detail = |c: Color| {
        if g.vs_kalpa && c != g.human {
            format!("{} level", LEVELS[g.level].name)
        } else if c == Color::White {
            "White".into()
        } else {
            "Black".into()
        }
    };
    let (top_taken, top_lead) = g.taken_by(top);
    let (bottom_taken, bottom_lead) = g.taken_by(bottom);
    ui.set_top_name(g.name(top).into());
    ui.set_top_detail(detail(top).into());
    ui.set_top_white(top == Color::White);
    ui.set_top_to_move(pos.turn == top);
    ui.set_top_taken(model(top_taken));
    ui.set_top_lead(if top_lead > 0 { format!("+{top_lead}") } else { String::new() }.into());
    ui.set_bottom_name(g.name(bottom).into());
    ui.set_bottom_detail(detail(bottom).into());
    ui.set_bottom_white(bottom == Color::White);
    ui.set_bottom_to_move(pos.turn == bottom);
    ui.set_bottom_taken(model(bottom_taken));
    ui.set_bottom_lead(if bottom_lead > 0 { format!("+{bottom_lead}") } else { String::new() }.into());
    let over = g.over();
    ui.set_can_undo(!g.moves.is_empty() && (g.humans_turn() || over || g.thinking.is_some()) && !(g.vs_kalpa && g.moves.len() == 1 && g.human == Color::Black));
    ui.set_can_hint(!over && g.humans_turn() && g.thinking.is_none() && g.hinting.is_none() && g.promo.is_none());
    ui.set_promoting(g.promo.is_some());
    ui.set_promo_square(g.promo.map_or(-1, |(_, to)| to as i32));
    ui.set_promo_white(pos.turn == Color::White);
    ui.set_over(over);
    let (t, d) = g.over_words();
    ui.set_over_title(t.into());
    ui.set_over_detail(d.into());
}

fn refresh(a: &mut App) {
    show_chess(a);
    show_library(a);
}

/// Kalpa's turn: think on a thread, then play.
fn kalpa_moves(a: &mut App) {
    let g = &mut a.chess;
    if !g.kalpas_turn() || g.thinking.is_some() {
        return;
    }
    let stop = Arc::new(AtomicBool::new(false));
    g.thinking = Some(stop.clone());
    let pos = *g.now();
    let mut history = g.history();
    history.pop();
    let level = LEVELS[g.level];
    let generation = g.generation;
    let weak = a.ui.as_weak();
    std::thread::spawn(move || {
        let started = Instant::now();
        let thought = chess::think(&pos, &history, level, &stop, seed());
        // Not instantly: a reply that lands before the eye is back on the
        // board is hard to follow.
        let least = Duration::from_millis(500);
        if let Some(rest) = least.checked_sub(started.elapsed()) {
            std::thread::sleep(rest);
        }
        let _ = weak.upgrade_in_event_loop(move |_| {
            with(|a| {
                if a.chess.generation != generation {
                    return;
                }
                a.chess.thinking = None;
                if let Some(t) = thought {
                    a.chess.play(t.mv);
                }
                save(a);
                refresh(a);
            });
        });
    });
    show_chess(a);
}

fn after_move(a: &mut App) {
    let g = &mut a.chess;
    g.selected = None;
    g.promo = None;
    g.hint = None;
    g.resign_armed = None;
    save(a);
    refresh(a);
    kalpa_moves(a);
}

fn try_move(a: &mut App, from: Square, to: Square) {
    let moves: Vec<Move> = a.chess.now().legal_moves().into_iter().filter(|m| m.from == from && m.to == to).collect();
    match moves.len() {
        0 => {}
        1 => {
            a.chess.play(moves[0]);
            after_move(a);
        }
        _ => {
            // A promotion: ask what it becomes.
            a.chess.promo = Some((from, to));
            a.chess.selected = None;
            show_chess(a);
        }
    }
}

fn press(a: &mut App, sq: i32) {
    let g = &mut a.chess;
    g.reselect = false;
    if sq < 0 || g.over() || !g.humans_turn() || g.thinking.is_some() || g.promo.is_some() {
        g.selected = None;
        show_chess(a);
        return;
    }
    let sq = sq as Square;
    if let Some(from) = g.selected {
        if g.targets().iter().any(|m| m.to == sq) {
            try_move(a, from, sq);
            return;
        }
    }
    let pos = g.now();
    if pos.board[sq as usize].is_some_and(|p| p.color == pos.turn) {
        g.reselect = g.selected == Some(sq);
        g.selected = Some(sq);
    } else {
        g.selected = None;
    }
    show_chess(a);
}

fn release(a: &mut App, sq: i32, dragged: bool) {
    let g = &mut a.chess;
    let Some(from) = g.selected else { return };
    if dragged {
        if sq >= 0 && sq as Square != from && g.targets().iter().any(|m| m.to == sq as Square) {
            try_move(a, from, sq as Square);
            return;
        }
    } else if g.reselect && sq == from as i32 {
        // A click on the chosen piece lets it go.
        g.selected = None;
    }
    g.reselect = false;
    show_chess(a);
}

fn promote(a: &mut App, kind: i32) {
    let Some((from, to)) = a.chess.promo else { return };
    let k = [Kind::Pawn, Kind::Knight, Kind::Bishop, Kind::Rook, Kind::Queen, Kind::King].get(kind as usize).copied();
    let m = a.chess.now().legal_moves().into_iter().find(|m| m.from == from && m.to == to && m.promo == k);
    a.chess.promo = None;
    match m {
        Some(m) => {
            a.chess.play(m);
            after_move(a);
        }
        None => show_chess(a),
    }
}

fn hint(a: &mut App) {
    let g = &mut a.chess;
    if g.over() || !g.humans_turn() || g.hinting.is_some() || g.thinking.is_some() {
        return;
    }
    let stop = Arc::new(AtomicBool::new(false));
    g.hinting = Some(stop.clone());
    let pos = *g.now();
    let mut history = g.history();
    history.pop();
    let generation = g.generation;
    let weak = a.ui.as_weak();
    std::thread::spawn(move || {
        let thought = chess::think(&pos, &history, LEVELS[3], &stop, seed());
        let _ = weak.upgrade_in_event_loop(move |_| {
            with(|a| {
                if a.chess.generation != generation {
                    return;
                }
                a.chess.hinting = None;
                a.chess.hint = thought.map(|t| t.mv);
                show_chess(a);
            });
        });
    });
    show_chess(a);
}

fn new_game(a: &mut App) {
    let ui = &a.ui;
    let (opponent, level, side) = (ui.get_setup_opponent(), ui.get_setup_level(), ui.get_setup_side());
    a.saved.setup = (opponent, level, side);
    a.chess.stop_thinking();
    let human = match side {
        0 => Color::White,
        2 => Color::Black,
        _ => {
            if seed() % 2 == 0 {
                Color::White
            } else {
                Color::Black
            }
        }
    };
    a.chess = ChessGame::new(opponent == 0, level.clamp(0, 4) as usize, human);
    ui.set_setup(false);
    after_move(a);
}

fn undo(a: &mut App) {
    a.chess.stop_thinking();
    a.chess.thinking = None;
    a.chess.undo();
    a.chess.selected = None;
    a.chess.promo = None;
    a.chess.hint = None;
    save(a);
    refresh(a);
    kalpa_moves(a);
}

fn resign(a: &mut App) {
    let g = &mut a.chess;
    if g.over() || g.moves.is_empty() {
        return;
    }
    // Twice, so a slip doesn't end the game.
    if !g.resign_armed.is_some_and(|t| t.elapsed() < Duration::from_secs(4)) {
        g.resign_armed = Some(Instant::now());
        show_chess(a);
        let weak = a.ui.as_weak();
        slint::Timer::single_shot(Duration::from_secs(4), move || {
            if weak.upgrade().is_some() {
                with(show_chess);
            }
        });
        return;
    }
    g.stop_thinking();
    g.resigned = Some(if g.vs_kalpa { g.human } else { g.now().turn });
    g.resign_armed = None;
    g.selected = None;
    save(a);
    refresh(a);
}

// --------------------------------------------------------------------- run

fn main() {
    if std::env::args().any(|a| a == "--version") {
        println!("kalpa-games {}", env!("CARGO_PKG_VERSION"));
        return;
    }
    if let Err(e) = run() {
        eprintln!("kalpa-games: {e}");
        std::process::exit(1);
    }
}

pub fn run() -> Result<(), Box<dyn std::error::Error>> {
    let ui = GamesWindow::new()?;
    let _ = slint::set_xdg_app_id("org.kalpa.games");
    let path = store::data_dir().join("games.json");
    let saved: Saved = store::load(&path);
    let chess = saved.chess.as_ref().map(ChessGame::from_saved).unwrap_or_else(|| ChessGame::new(true, 1, Color::White));
    ui.set_setup_opponent(saved.setup.0);
    ui.set_setup_level(if saved.chess.is_none() && saved.setup == (0, 0, 0) { 1 } else { saved.setup.1 });
    ui.set_setup_side(saved.setup.2);
    APP.with(|a| {
        *a.borrow_mut() = Some(App {
            ui: ui.clone_strong(),
            saved,
            path,
            games: Vec::new(),
            shown: Vec::new(),
            launchers: Vec::new(),
            source: 0,
            query: String::new(),
            chess,
        })
    });
    with(refresh);
    rescan();

    ui.on_search(|q| {
        with(|a| {
            a.query = q.to_string();
            show_library(a);
        });
    });
    ui.on_pick_source(|i| {
        with(|a| {
            a.source = i.max(0) as usize;
            show_library(a);
        });
    });
    ui.on_rescan(rescan);
    ui.on_launch(|i| {
        with(|a| {
            let Some(g) = a.shown.get(i as usize).map(|g| a.games[*g].clone()) else { return };
            if start(&g.launch) {
                a.saved.played.retain(|(id, _)| *id != g.id);
                a.saved.played.push((g.id.clone(), now_secs()));
                save(a);
                show_library(a);
            }
        });
    });
    ui.on_open_launcher(|i| {
        with(|a| {
            if let Some(l) = a.launchers.get(i as usize) {
                start(&["sh".into(), "-c".into(), l.command.clone()]);
            }
        });
    });
    ui.on_play_chess(|| {
        with(|a| {
            a.ui.set_tab(1);
            if a.chess.moves.is_empty() || a.chess.over() {
                a.ui.set_setup(true);
            }
            kalpa_moves(a);
        });
    });
    ui.on_board_press(|sq| {
        with(|a| press(a, sq));
    });
    ui.on_board_release(|sq, dragged| {
        with(|a| release(a, sq, dragged));
    });
    ui.on_promote(|k| {
        with(|a| promote(a, k));
    });
    ui.on_start_game(|| {
        with(new_game);
    });
    ui.on_undo(|| {
        with(undo);
    });
    ui.on_hint(|| {
        with(hint);
    });
    ui.on_flip(|| {
        with(|a| {
            a.chess.flipped = !a.chess.flipped;
            save(a);
            show_chess(a);
        });
    });
    ui.on_resign(|| {
        with(resign);
    });
    kalpa_shell::wire_chrome!(ui);
    ui.on_win_close(|| {
        with(|a| {
            a.chess.stop_thinking();
            save(a);
        });
        let _ = slint::quit_event_loop();
    });
    // A game left on Kalpa's turn carries on.
    with(kalpa_moves);
    ui.run()?;
    with(save);
    Ok(())
}
