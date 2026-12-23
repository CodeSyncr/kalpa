//! Chess for the Games app (kalpa-games): every rule (castling, en passant,
//! promotion, check, mate, stalemate, the fifty-move rule, repetition, too
//! little material to mate), standard notation (SAN, FEN, UCI), and Kalpa as
//! an opponent: an alpha-beta search at five strengths. No dependencies.
//!
//! Squares are 0..64: a1 = 0, b1 = 1, … h1 = 7, a2 = 8, … h8 = 63.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Color {
    White,
    Black,
}

impl Color {
    pub fn other(self) -> Color {
        match self {
            Color::White => Color::Black,
            Color::Black => Color::White,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Kind {
    Pawn,
    Knight,
    Bishop,
    Rook,
    Queen,
    King,
}

impl Kind {
    /// In centipawns; the king has none (it can't be traded).
    pub fn value(self) -> i32 {
        [100, 320, 330, 500, 900, 0][self as usize]
    }

    pub fn letter(self) -> char {
        ['P', 'N', 'B', 'R', 'Q', 'K'][self as usize]
    }

    fn from_letter(c: char) -> Option<Kind> {
        Some(match c.to_ascii_uppercase() {
            'P' => Kind::Pawn,
            'N' => Kind::Knight,
            'B' => Kind::Bishop,
            'R' => Kind::Rook,
            'Q' => Kind::Queen,
            'K' => Kind::King,
            _ => return None,
        })
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub struct Piece {
    pub color: Color,
    pub kind: Kind,
}

pub type Square = u8;

pub fn file(s: Square) -> i8 {
    (s % 8) as i8
}

pub fn rank(s: Square) -> i8 {
    (s / 8) as i8
}

fn at(f: i8, r: i8) -> Option<Square> {
    ((0..8).contains(&f) && (0..8).contains(&r)).then(|| (r * 8 + f) as Square)
}

pub fn square_name(s: Square) -> String {
    format!("{}{}", (b'a' + file(s) as u8) as char, rank(s) + 1)
}

pub fn parse_square(s: &str) -> Option<Square> {
    let b = s.as_bytes();
    if b.len() != 2 || !(b'a'..=b'h').contains(&b[0]) || !(b'1'..=b'8').contains(&b[1]) {
        return None;
    }
    at((b[0] - b'a') as i8, (b[1] - b'1') as i8)
}

/// Light square (a1 is dark).
pub fn is_light(s: Square) -> bool {
    (file(s) + rank(s)) % 2 == 1
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub struct Move {
    pub from: Square,
    pub to: Square,
    pub promo: Option<Kind>,
}

impl Move {
    pub const NONE: Move = Move { from: 0, to: 0, promo: None };

    pub fn new(from: Square, to: Square) -> Move {
        Move { from, to, promo: None }
    }

    /// "e2e4", "e7e8q".
    pub fn uci(&self) -> String {
        let mut s = square_name(self.from) + &square_name(self.to);
        if let Some(k) = self.promo {
            s.push(k.letter().to_ascii_lowercase());
        }
        s
    }
}

/// Moves of one position, kept on the stack.
pub struct MoveList {
    moves: [Move; 256],
    len: usize,
}

impl MoveList {
    pub fn new() -> MoveList {
        MoveList { moves: [Move::NONE; 256], len: 0 }
    }

    fn push(&mut self, m: Move) {
        self.moves[self.len] = m;
        self.len += 1;
    }

    pub fn as_slice(&self) -> &[Move] {
        &self.moves[..self.len]
    }

    fn as_mut_slice(&mut self) -> &mut [Move] {
        &mut self.moves[..self.len]
    }
}

impl Default for MoveList {
    fn default() -> Self {
        Self::new()
    }
}

const WK: u8 = 1;
const WQ: u8 = 2;
const BK: u8 = 4;
const BQ: u8 = 8;

/// The castling rights a move from or to a square leaves.
const fn rights_mask() -> [u8; 64] {
    let mut m = [15u8; 64];
    m[0] = 15 & !WQ;
    m[7] = 15 & !WK;
    m[4] = 15 & !(WK | WQ);
    m[56] = 15 & !BQ;
    m[63] = 15 & !BK;
    m[60] = 15 & !(BK | BQ);
    m
}
static RIGHTS: [u8; 64] = rights_mask();

const KNIGHT: [(i8, i8); 8] = [(1, 2), (2, 1), (2, -1), (1, -2), (-1, -2), (-2, -1), (-2, 1), (-1, 2)];
const KING: [(i8, i8); 8] = [(1, 0), (1, 1), (0, 1), (-1, 1), (-1, 0), (-1, -1), (0, -1), (1, -1)];
const ROOK_DIRS: [(i8, i8); 4] = [(1, 0), (-1, 0), (0, 1), (0, -1)];
const BISHOP_DIRS: [(i8, i8); 4] = [(1, 1), (1, -1), (-1, 1), (-1, -1)];

/// Zobrist keys: 12 × 64 pieces, the side to move, 16 castling states, 8 en
/// passant files.
const fn zobrist() -> [u64; 793] {
    let mut t = [0u64; 793];
    let mut x: u64 = 0x9E37_79B9_7F4A_7C15;
    let mut i = 0;
    while i < t.len() {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        t[i] = x;
        i += 1;
    }
    t
}
static Z: [u64; 793] = zobrist();

pub const START: &str = "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Position {
    pub board: [Option<Piece>; 64],
    pub turn: Color,
    /// WK | WQ | BK | BQ.
    pub castling: u8,
    /// Where a pawn that just moved two squares can be taken en passant
    /// (only set when an enemy pawn is there to take it).
    pub ep: Option<Square>,
    pub halfmove: u16,
    pub fullmove: u16,
}

/// How a game ended.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Outcome {
    /// The winner.
    Checkmate(Color),
    Stalemate,
    FiftyMoves,
    Repetition,
    /// Neither side can mate (king against king and a minor piece, …).
    Material,
}

impl Position {
    pub fn start() -> Position {
        Position::from_fen(START).expect("the start position")
    }

    pub fn from_fen(fen: &str) -> Option<Position> {
        let mut parts = fen.split_whitespace();
        let rows = parts.next()?;
        let mut board = [None; 64];
        let mut r: i8 = 7;
        for row in rows.split('/') {
            let mut f: i8 = 0;
            for c in row.chars() {
                if let Some(n) = c.to_digit(10) {
                    f += n as i8;
                } else {
                    let kind = Kind::from_letter(c)?;
                    let color = if c.is_ascii_uppercase() { Color::White } else { Color::Black };
                    board[at(f, r)? as usize] = Some(Piece { color, kind });
                    f += 1;
                }
            }
            if f != 8 {
                return None;
            }
            r -= 1;
        }
        if r != -1 {
            return None;
        }
        let turn = match parts.next().unwrap_or("w") {
            "w" => Color::White,
            "b" => Color::Black,
            _ => return None,
        };
        let mut castling = 0;
        for c in parts.next().unwrap_or("-").chars() {
            castling |= match c {
                'K' => WK,
                'Q' => WQ,
                'k' => BK,
                'q' => BQ,
                _ => 0,
            };
        }
        let ep = match parts.next().unwrap_or("-") {
            "-" => None,
            s => Some(parse_square(s)?),
        };
        let halfmove = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
        let fullmove = parts.next().and_then(|s| s.parse().ok()).unwrap_or(1);
        let p = Position { board, turn, castling, ep, halfmove, fullmove };
        // One king each.
        for c in [Color::White, Color::Black] {
            if p.board.iter().filter(|x| **x == Some(Piece { color: c, kind: Kind::King })).count() != 1 {
                return None;
            }
        }
        Some(p)
    }

    pub fn fen(&self) -> String {
        let mut s = String::new();
        for r in (0..8).rev() {
            let mut empty = 0;
            for f in 0..8 {
                match self.board[(r * 8 + f) as usize] {
                    None => empty += 1,
                    Some(p) => {
                        if empty > 0 {
                            s.push_str(&empty.to_string());
                            empty = 0;
                        }
                        let c = p.kind.letter();
                        s.push(if p.color == Color::White { c } else { c.to_ascii_lowercase() });
                    }
                }
            }
            if empty > 0 {
                s.push_str(&empty.to_string());
            }
            if r > 0 {
                s.push('/');
            }
        }
        s.push_str(if self.turn == Color::White { " w " } else { " b " });
        if self.castling == 0 {
            s.push('-');
        }
        for (bit, c) in [(WK, 'K'), (WQ, 'Q'), (BK, 'k'), (BQ, 'q')] {
            if self.castling & bit != 0 {
                s.push(c);
            }
        }
        s.push(' ');
        s.push_str(&self.ep.map(square_name).unwrap_or_else(|| "-".into()));
        s.push_str(&format!(" {} {}", self.halfmove, self.fullmove));
        s
    }

    /// The position's Zobrist key (the same position, the same key).
    pub fn hash(&self) -> u64 {
        let mut h = 0;
        for (s, p) in self.board.iter().enumerate() {
            if let Some(p) = p {
                h ^= Z[(p.color as usize * 6 + p.kind as usize) * 64 + s];
            }
        }
        if self.turn == Color::Black {
            h ^= Z[768];
        }
        h ^= Z[769 + self.castling as usize];
        if let Some(e) = self.ep {
            h ^= Z[785 + file(e) as usize];
        }
        h
    }

    pub fn king(&self, c: Color) -> Square {
        self.board.iter().position(|p| *p == Some(Piece { color: c, kind: Kind::King })).map(|s| s as Square).unwrap_or(0)
    }

    fn is(&self, s: Option<Square>, color: Color, kind: Kind) -> bool {
        s.is_some_and(|s| self.board[s as usize] == Some(Piece { color, kind }))
    }

    /// Whether `by` attacks square `s`.
    pub fn attacked(&self, s: Square, by: Color) -> bool {
        let (f, r) = (file(s), rank(s));
        // A pawn of `by` one rank behind, from its side.
        let pr = if by == Color::White { r - 1 } else { r + 1 };
        if self.is(at(f - 1, pr), by, Kind::Pawn) || self.is(at(f + 1, pr), by, Kind::Pawn) {
            return true;
        }
        if KNIGHT.iter().any(|(df, dr)| self.is(at(f + df, r + dr), by, Kind::Knight)) {
            return true;
        }
        if KING.iter().any(|(df, dr)| self.is(at(f + df, r + dr), by, Kind::King)) {
            return true;
        }
        for (dirs, slider) in [(&ROOK_DIRS, Kind::Rook), (&BISHOP_DIRS, Kind::Bishop)] {
            for (df, dr) in dirs.iter() {
                let (mut x, mut y) = (f + df, r + dr);
                while let Some(t) = at(x, y) {
                    if let Some(p) = self.board[t as usize] {
                        if p.color == by && (p.kind == slider || p.kind == Kind::Queen) {
                            return true;
                        }
                        break;
                    }
                    x += df;
                    y += dr;
                }
            }
        }
        false
    }

    pub fn in_check(&self) -> bool {
        self.attacked(self.king(self.turn), self.turn.other())
    }

    fn push_pawn(&self, list: &mut MoveList, from: Square, to: Square) {
        if rank(to) == 0 || rank(to) == 7 {
            for k in [Kind::Queen, Kind::Rook, Kind::Bishop, Kind::Knight] {
                list.push(Move { from, to, promo: Some(k) });
            }
        } else {
            list.push(Move::new(from, to));
        }
    }

    /// Every move by the side to move, some of which may leave its own king
    /// in check.
    pub fn pseudo_moves(&self, list: &mut MoveList) {
        let us = self.turn;
        for s in 0..64u8 {
            let Some(p) = self.board[s as usize] else { continue };
            if p.color != us {
                continue;
            }
            let (f, r) = (file(s), rank(s));
            let free_or_theirs = |t: Square| self.board[t as usize].is_none_or(|q| q.color != us);
            match p.kind {
                Kind::Pawn => {
                    let (dir, home) = if us == Color::White { (1, 1) } else { (-1, 6) };
                    if let Some(one) = at(f, r + dir) {
                        if self.board[one as usize].is_none() {
                            self.push_pawn(list, s, one);
                            if r == home {
                                if let Some(two) = at(f, r + 2 * dir) {
                                    if self.board[two as usize].is_none() {
                                        list.push(Move::new(s, two));
                                    }
                                }
                            }
                        }
                    }
                    for df in [-1, 1] {
                        if let Some(t) = at(f + df, r + dir) {
                            let theirs = self.board[t as usize].is_some_and(|q| q.color != us);
                            if theirs || self.ep == Some(t) {
                                self.push_pawn(list, s, t);
                            }
                        }
                    }
                }
                Kind::Knight | Kind::King => {
                    let steps = if p.kind == Kind::Knight { &KNIGHT } else { &KING };
                    for (df, dr) in steps.iter() {
                        if let Some(t) = at(f + df, r + dr) {
                            if free_or_theirs(t) {
                                list.push(Move::new(s, t));
                            }
                        }
                    }
                    if p.kind == Kind::King {
                        self.castles(list, s);
                    }
                }
                Kind::Bishop | Kind::Rook | Kind::Queen => {
                    let dirs: &[(i8, i8)] = match p.kind {
                        Kind::Bishop => &BISHOP_DIRS,
                        Kind::Rook => &ROOK_DIRS,
                        _ => &KING,
                    };
                    for (df, dr) in dirs {
                        let (mut x, mut y) = (f + df, r + dr);
                        while let Some(t) = at(x, y) {
                            match self.board[t as usize] {
                                None => list.push(Move::new(s, t)),
                                Some(q) => {
                                    if q.color != us {
                                        list.push(Move::new(s, t));
                                    }
                                    break;
                                }
                            }
                            x += df;
                            y += dr;
                        }
                    }
                }
            }
        }
    }

    fn castles(&self, list: &mut MoveList, s: Square) {
        let us = self.turn;
        let them = us.other();
        let (home, k, q) = if us == Color::White { (4, WK, WQ) } else { (60, BK, BQ) };
        if s != home || self.castling & (k | q) == 0 || self.attacked(home, them) {
            return;
        }
        let empty = |t: Square| self.board[t as usize].is_none();
        let rook = |t: Square| self.board[t as usize] == Some(Piece { color: us, kind: Kind::Rook });
        if self.castling & k != 0 && empty(home + 1) && empty(home + 2) && rook(home + 3) && !self.attacked(home + 1, them) && !self.attacked(home + 2, them) {
            list.push(Move::new(home, home + 2));
        }
        if self.castling & q != 0
            && empty(home - 1)
            && empty(home - 2)
            && empty(home - 3)
            && rook(home - 4)
            && !self.attacked(home - 1, them)
            && !self.attacked(home - 2, them)
        {
            list.push(Move::new(home, home - 2));
        }
    }

    /// The position after `m` (which must be one of its moves).
    pub fn make(&self, m: Move) -> Position {
        let mut p = *self;
        let Some(piece) = p.board[m.from as usize].take() else { return p };
        let captured = self.board[m.to as usize];
        if piece.kind == Kind::Pawn && Some(m.to) == self.ep && captured.is_none() && file(m.from) != file(m.to) {
            if let Some(taken) = at(file(m.to), rank(m.from)) {
                p.board[taken as usize] = None;
            }
        }
        if piece.kind == Kind::King && (file(m.to) - file(m.from)).abs() == 2 {
            let (rf, rt) = if file(m.to) == 6 { (m.to + 1, m.to - 1) } else { (m.to - 2, m.to + 1) };
            p.board[rt as usize] = p.board[rf as usize].take();
        }
        p.board[m.to as usize] = Some(match m.promo {
            Some(kind) => Piece { color: piece.color, kind },
            None => piece,
        });
        p.castling &= RIGHTS[m.from as usize] & RIGHTS[m.to as usize];
        p.ep = None;
        if piece.kind == Kind::Pawn && (rank(m.to) - rank(m.from)).abs() == 2 {
            let enemy = Piece { color: piece.color.other(), kind: Kind::Pawn };
            let beside = [at(file(m.to) - 1, rank(m.to)), at(file(m.to) + 1, rank(m.to))];
            if beside.iter().flatten().any(|s| p.board[*s as usize] == Some(enemy)) {
                p.ep = Some((m.from + m.to) / 2);
            }
        }
        p.halfmove = if piece.kind == Kind::Pawn || captured.is_some() { 0 } else { self.halfmove.saturating_add(1) };
        if self.turn == Color::Black {
            p.fullmove = p.fullmove.saturating_add(1);
        }
        p.turn = self.turn.other();
        p
    }

    /// Whether `m` (a pseudo move) leaves the mover's king safe; the
    /// position after it if so.
    fn try_move(&self, m: Move) -> Option<Position> {
        let next = self.make(m);
        (!next.attacked(next.king(self.turn), next.turn)).then_some(next)
    }

    pub fn legal_moves(&self) -> Vec<Move> {
        let mut list = MoveList::new();
        self.pseudo_moves(&mut list);
        list.as_slice().iter().copied().filter(|m| self.try_move(*m).is_some()).collect()
    }

    /// The legal move "e2e4" / "e7e8q" names.
    pub fn parse_uci(&self, s: &str) -> Option<Move> {
        let from = parse_square(s.get(0..2)?)?;
        let to = parse_square(s.get(2..4)?)?;
        let promo = s.get(4..5).and_then(|c| Kind::from_letter(c.chars().next()?));
        self.legal_moves().into_iter().find(|m| m.from == from && m.to == to && m.promo == promo)
    }

    pub fn is_capture(&self, m: Move) -> bool {
        self.board[m.to as usize].is_some() || (self.board[m.from as usize].is_some_and(|p| p.kind == Kind::Pawn) && file(m.from) != file(m.to))
    }

    /// Standard algebraic notation: "Nf3", "exd5", "O-O", "e8=Q+", "Qh5#".
    pub fn san(&self, m: Move) -> String {
        let Some(piece) = self.board[m.from as usize] else { return m.uci() };
        let mut s = String::new();
        if piece.kind == Kind::King && (file(m.to) - file(m.from)).abs() == 2 {
            s.push_str(if file(m.to) == 6 { "O-O" } else { "O-O-O" });
        } else {
            let capture = self.is_capture(m);
            if piece.kind == Kind::Pawn {
                if capture {
                    s.push((b'a' + file(m.from) as u8) as char);
                }
            } else {
                s.push(piece.kind.letter());
                let rivals: Vec<Move> = self
                    .legal_moves()
                    .into_iter()
                    .filter(|o| o.to == m.to && o.from != m.from && self.board[o.from as usize] == Some(piece))
                    .collect();
                if !rivals.is_empty() {
                    let same_file = rivals.iter().any(|o| file(o.from) == file(m.from));
                    let same_rank = rivals.iter().any(|o| rank(o.from) == rank(m.from));
                    let name = square_name(m.from);
                    if !same_file {
                        s.push_str(&name[..1]);
                    } else if !same_rank {
                        s.push_str(&name[1..]);
                    } else {
                        s.push_str(&name);
                    }
                }
            }
            if capture {
                s.push('x');
            }
            s.push_str(&square_name(m.to));
            if let Some(k) = m.promo {
                s.push('=');
                s.push(k.letter());
            }
        }
        let after = self.make(m);
        if after.in_check() {
            s.push(if after.legal_moves().is_empty() { '#' } else { '+' });
        }
        s
    }

    /// Neither side has enough to mate: kings with at most one minor piece,
    /// or only bishops, all on squares of one colour.
    pub fn too_little(&self) -> bool {
        let mut minors = 0;
        let mut bishops = [false; 2];
        let mut knights = 0;
        for (s, p) in self.board.iter().enumerate() {
            let Some(p) = p else { continue };
            match p.kind {
                Kind::King => {}
                Kind::Pawn | Kind::Rook | Kind::Queen => return false,
                Kind::Knight => {
                    minors += 1;
                    knights += 1;
                }
                Kind::Bishop => {
                    minors += 1;
                    bishops[is_light(s as Square) as usize] = true;
                }
            }
        }
        minors <= 1 || (knights == 0 && !(bishops[0] && bishops[1]))
    }

    /// Whether the game is over here. `history` holds the key of every
    /// position of the game so far, this one included.
    pub fn outcome(&self, history: &[u64]) -> Option<Outcome> {
        if self.legal_moves().is_empty() {
            return Some(if self.in_check() { Outcome::Checkmate(self.turn.other()) } else { Outcome::Stalemate });
        }
        if self.too_little() {
            return Some(Outcome::Material);
        }
        if self.halfmove >= 100 {
            return Some(Outcome::FiftyMoves);
        }
        let h = self.hash();
        if history.iter().filter(|x| **x == h).count() >= 3 {
            return Some(Outcome::Repetition);
        }
        None
    }

    /// Material and placement, in centipawns, for the side to move.
    pub fn evaluate(&self) -> i32 {
        let mut score = [0i32; 2];
        let mut king_mg = [0i32; 2];
        let mut king_eg = [0i32; 2];
        let mut material = [0i32; 2];
        let mut bishops = [0; 2];
        let mut phase = 0;
        for (s, p) in self.board.iter().enumerate() {
            let Some(p) = p else { continue };
            let c = p.color as usize;
            // The tables are drawn from White's side, rank 8 first.
            let i = if p.color == Color::White { (7 - s / 8) * 8 + s % 8 } else { s };
            match p.kind {
                Kind::King => {
                    king_mg[c] = KING_MG[i];
                    king_eg[c] = KING_EG[i];
                }
                k => {
                    score[c] += k.value() + PST[k as usize][i];
                    if k != Kind::Pawn {
                        material[c] += k.value();
                    }
                    phase += [0, 1, 1, 2, 4, 0][k as usize];
                    if k == Kind::Bishop {
                        bishops[c] += 1;
                    }
                }
            }
        }
        let phase = phase.min(24);
        for c in 0..2 {
            score[c] += (king_mg[c] * phase + king_eg[c] * (24 - phase)) / 24;
            if bishops[c] >= 2 {
                score[c] += 30;
            }
        }
        let mut white = score[0] - score[1];
        // Late, and ahead: drive the other king to the edge and walk
        // ours to it, so the win gets finished.
        if phase <= 8 && (white.abs() >= 300) {
            let strong = if white > 0 { Color::White } else { Color::Black };
            let (ours, theirs) = (self.king(strong), self.king(strong.other()));
            let edge = |s: Square| (2 * file(s) as i32 - 7).abs().max((2 * rank(s) as i32 - 7).abs());
            let apart = (file(ours) - file(theirs)).abs() as i32 + (rank(ours) - rank(theirs)).abs() as i32;
            let bonus = 10 * edge(theirs) + 4 * (14 - apart);
            white += if strong == Color::White { bonus } else { -bonus };
        }
        let _ = material;
        if self.turn == Color::White {
            white
        } else {
            -white
        }
    }
}

// Placement tables (the "simplified evaluation function"), rank 8 first.
#[rustfmt::skip]
static PST: [[i32; 64]; 5] = [
    [ 0,  0,  0,  0,  0,  0,  0,  0,
     50, 50, 50, 50, 50, 50, 50, 50,
     10, 10, 20, 30, 30, 20, 10, 10,
      5,  5, 10, 25, 25, 10,  5,  5,
      0,  0,  0, 20, 20,  0,  0,  0,
      5, -5,-10,  0,  0,-10, -5,  5,
      5, 10, 10,-20,-20, 10, 10,  5,
      0,  0,  0,  0,  0,  0,  0,  0],
    [-50,-40,-30,-30,-30,-30,-40,-50,
     -40,-20,  0,  0,  0,  0,-20,-40,
     -30,  0, 10, 15, 15, 10,  0,-30,
     -30,  5, 15, 20, 20, 15,  5,-30,
     -30,  0, 15, 20, 20, 15,  0,-30,
     -30,  5, 10, 15, 15, 10,  5,-30,
     -40,-20,  0,  5,  5,  0,-20,-40,
     -50,-40,-30,-30,-30,-30,-40,-50],
    [-20,-10,-10,-10,-10,-10,-10,-20,
     -10,  0,  0,  0,  0,  0,  0,-10,
     -10,  0,  5, 10, 10,  5,  0,-10,
     -10,  5,  5, 10, 10,  5,  5,-10,
     -10,  0, 10, 10, 10, 10,  0,-10,
     -10, 10, 10, 10, 10, 10, 10,-10,
     -10,  5,  0,  0,  0,  0,  5,-10,
     -20,-10,-10,-10,-10,-10,-10,-20],
    [ 0,  0,  0,  0,  0,  0,  0,  0,
      5, 10, 10, 10, 10, 10, 10,  5,
     -5,  0,  0,  0,  0,  0,  0, -5,
     -5,  0,  0,  0,  0,  0,  0, -5,
     -5,  0,  0,  0,  0,  0,  0, -5,
     -5,  0,  0,  0,  0,  0,  0, -5,
     -5,  0,  0,  0,  0,  0,  0, -5,
      0,  0,  0,  5,  5,  0,  0,  0],
    [-20,-10,-10, -5, -5,-10,-10,-20,
     -10,  0,  0,  0,  0,  0,  0,-10,
     -10,  0,  5,  5,  5,  5,  0,-10,
      -5,  0,  5,  5,  5,  5,  0, -5,
       0,  0,  5,  5,  5,  5,  0, -5,
     -10,  5,  5,  5,  5,  5,  0,-10,
     -10,  0,  5,  0,  0,  0,  0,-10,
     -20,-10,-10, -5, -5,-10,-10,-20],
];

#[rustfmt::skip]
static KING_MG: [i32; 64] = [
    -30,-40,-40,-50,-50,-40,-40,-30,
    -30,-40,-40,-50,-50,-40,-40,-30,
    -30,-40,-40,-50,-50,-40,-40,-30,
    -30,-40,-40,-50,-50,-40,-40,-30,
    -20,-30,-30,-40,-40,-30,-30,-20,
    -10,-20,-20,-20,-20,-20,-20,-10,
     20, 20,  0,  0,  0,  0, 20, 20,
     20, 30, 10,  0,  0, 10, 30, 20];

#[rustfmt::skip]
static KING_EG: [i32; 64] = [
    -50,-40,-30,-20,-20,-30,-40,-50,
    -30,-20,-10,  0,  0,-10,-20,-30,
    -30,-10, 20, 30, 30, 20,-10,-30,
    -30,-10, 30, 40, 40, 30,-10,-30,
    -30,-10, 30, 40, 40, 30,-10,-30,
    -30,-10, 20, 30, 30, 20,-10,-30,
    -30,-30,  0,  0,  0,  0,-30,-30,
    -50,-30,-30,-30,-30,-30,-30,-50];

// ------------------------------------------------------------- Kalpa plays

/// How strongly Kalpa plays.
#[derive(Clone, Copy, Debug)]
pub struct Level {
    pub name: &'static str,
    /// Search depth (plies), at most.
    pub depth: i32,
    /// Time to think, at most.
    pub time: Duration,
    /// Random centipawns added to each first move's score: mistakes.
    pub noise: i32,
}

pub const LEVELS: [Level; 5] = [
    Level { name: "Beginner", depth: 1, time: Duration::from_millis(300), noise: 220 },
    Level { name: "Casual", depth: 2, time: Duration::from_millis(500), noise: 90 },
    Level { name: "Club", depth: 3, time: Duration::from_millis(700), noise: 25 },
    Level { name: "Strong", depth: 64, time: Duration::from_millis(1300), noise: 0 },
    Level { name: "Master", depth: 64, time: Duration::from_millis(3500), noise: 0 },
];

const MATE: i32 = 30_000;
const INF: i32 = 32_000;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Bound {
    Exact,
    Lower,
    Upper,
}

#[derive(Clone, Copy)]
struct Entry {
    key: u64,
    depth: i32,
    score: i32,
    bound: Bound,
    mv: Move,
}

const TT_SIZE: usize = 1 << 18;

struct Search<'a> {
    stop: &'a AtomicBool,
    deadline: Instant,
    nodes: u64,
    aborted: bool,
    tt: Vec<Option<Entry>>,
    killers: [[Move; 2]; 128],
    /// Keys of the positions before this one: the game's, then the line's.
    path: Vec<u64>,
}

/// A small, quick random number source (for mistakes at the low levels).
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Rng {
        Rng(seed | 1)
    }

    pub fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    /// In -n..=n.
    pub fn spread(&mut self, n: i32) -> i32 {
        if n <= 0 {
            return 0;
        }
        (self.next() % (2 * n as u64 + 1)) as i32 - n
    }
}

/// What Kalpa found: its move, and the score for its side.
#[derive(Clone, Copy, Debug)]
pub struct Thought {
    pub mv: Move,
    pub score: i32,
    pub depth: i32,
}

impl Thought {
    /// Mate in how many moves (negative: Kalpa gets mated).
    pub fn mate_in(&self) -> Option<i32> {
        (self.score.abs() > MATE - 500).then(|| {
            let plies = MATE - self.score.abs();
            ((plies + 1) / 2) * self.score.signum()
        })
    }
}

/// Kalpa's move in `pos` at `level`. `history` holds the keys of the game's
/// positions before this one. Returns early (with its best so far) when
/// `stop` is set; None if there is no move.
pub fn think(pos: &Position, history: &[u64], level: Level, stop: &AtomicBool, seed: u64) -> Option<Thought> {
    let moves = pos.legal_moves();
    if moves.is_empty() {
        return None;
    }
    let mut s = Search {
        stop,
        deadline: Instant::now() + level.time,
        nodes: 0,
        aborted: false,
        tt: vec![None; TT_SIZE],
        killers: [[Move::NONE; 2]; 128],
        path: history.to_vec(),
    };
    let mut rng = Rng::new(seed);
    if moves.len() == 1 {
        return Some(Thought { mv: moves[0], score: 0, depth: 0 });
    }
    // Every first move gets its own score at the lower levels, so noise can
    // turn the choice; above, an ordinary search, deeper as time allows.
    let mut best: Option<Thought> = None;
    let mut order = moves.clone();
    s.path.push(pos.hash());
    for depth in 1..=level.depth {
        let mut round: Option<Thought> = None;
        let mut alpha = -INF;
        let mut scored: Vec<(Move, i32)> = Vec::new();
        for m in order.iter().copied() {
            let next = pos.make(m);
            let window = if level.noise > 0 { -INF } else { alpha };
            let mut score = -s.negamax(&next, depth - 1, 1, -INF, -window);
            if s.aborted {
                break;
            }
            scored.push((m, score));
            if level.noise > 0 && score.abs() < MATE - 500 {
                score += rng.spread(level.noise);
            }
            if round.is_none_or(|r| score > r.score) {
                round = Some(Thought { mv: m, score, depth });
            }
            alpha = alpha.max(score);
        }
        if s.aborted {
            // A finished first move that beats the last round's best counts.
            if let (Some(r), Some(b)) = (round, best) {
                if r.mv != b.mv && r.score > b.score && scored.iter().any(|(m, _)| *m == b.mv) {
                    best = Some(r);
                }
            }
            break;
        }
        best = round;
        // Best first next round.
        scored.sort_by_key(|(_, sc)| -sc);
        order = scored.iter().map(|(m, _)| *m).collect();
        if best.is_some_and(|b| b.score.abs() > MATE - 500) && level.noise == 0 {
            break;
        }
        if Instant::now() >= s.deadline {
            break;
        }
    }
    best.or(Some(Thought { mv: moves[0], score: 0, depth: 0 }))
}

impl Search<'_> {
    fn out_of_time(&mut self) -> bool {
        self.stop.load(Ordering::Relaxed) || Instant::now() >= self.deadline
    }

    fn repeats(&self, key: u64, halfmove: u16) -> bool {
        // Only positions since the last capture or pawn move can repeat.
        self.path.iter().rev().take(halfmove as usize).any(|k| *k == key)
    }

    fn order(&self, pos: &Position, moves: &mut [Move], first: Move, ply: usize) {
        let killers = self.killers.get(ply).copied().unwrap_or([Move::NONE; 2]);
        moves.sort_by_cached_key(|m| {
            -if *m == first {
                1_000_000
            } else if let Some(victim) = pos.board[m.to as usize] {
                let attacker = pos.board[m.from as usize].map_or(0, |p| p.kind.value());
                100_000 + 10 * victim.kind.value() - attacker / 10
            } else if m.promo == Some(Kind::Queen) {
                95_000
            } else if pos.is_capture(*m) {
                100_000 + 1000
            } else if killers.contains(m) {
                80_000
            } else {
                0
            }
        });
    }

    fn negamax(&mut self, pos: &Position, depth: i32, ply: i32, mut alpha: i32, beta: i32) -> i32 {
        self.nodes += 1;
        if self.nodes & 2047 == 0 && self.out_of_time() {
            self.aborted = true;
        }
        if self.aborted {
            return 0;
        }
        let key = pos.hash();
        if pos.halfmove >= 100 || self.repeats(key, pos.halfmove) || pos.too_little() {
            return 0;
        }
        let in_check = pos.in_check();
        let depth = if in_check { depth + 1 } else { depth };
        if depth <= 0 {
            return self.quiesce(pos, ply, alpha, beta);
        }
        let slot = (key as usize) & (TT_SIZE - 1);
        let mut first = Move::NONE;
        if let Some(e) = self.tt[slot].filter(|e| e.key == key) {
            first = e.mv;
            if e.depth >= depth {
                let score = from_tt(e.score, ply);
                match e.bound {
                    Bound::Exact => return score,
                    Bound::Lower if score >= beta => return score,
                    Bound::Upper if score <= alpha => return score,
                    _ => {}
                }
            }
        }
        let mut list = MoveList::new();
        pos.pseudo_moves(&mut list);
        self.order(pos, list.as_mut_slice(), first, ply as usize);
        let alpha0 = alpha;
        let mut best = -INF;
        let mut best_move = Move::NONE;
        let mut legal = 0;
        self.path.push(key);
        for m in list.as_slice().iter().copied() {
            let Some(next) = pos.try_move(m) else { continue };
            legal += 1;
            let score = -self.negamax(&next, depth - 1, ply + 1, -beta, -alpha);
            if self.aborted {
                self.path.pop();
                return 0;
            }
            if score > best {
                best = score;
                best_move = m;
            }
            if score > alpha {
                alpha = score;
            }
            if alpha >= beta {
                if !pos.is_capture(m) {
                    if let Some(k) = self.killers.get_mut(ply as usize) {
                        if k[0] != m {
                            k[1] = k[0];
                            k[0] = m;
                        }
                    }
                }
                break;
            }
        }
        self.path.pop();
        if legal == 0 {
            return if in_check { -MATE + ply } else { 0 };
        }
        let bound = if best <= alpha0 {
            Bound::Upper
        } else if best >= beta {
            Bound::Lower
        } else {
            Bound::Exact
        };
        self.tt[slot] = Some(Entry { key, depth, score: to_tt(best, ply), bound, mv: best_move });
        best
    }

    /// Captures until things are quiet, so the score isn't taken in the
    /// middle of a trade.
    fn quiesce(&mut self, pos: &Position, ply: i32, mut alpha: i32, beta: i32) -> i32 {
        self.nodes += 1;
        if self.nodes & 2047 == 0 && self.out_of_time() {
            self.aborted = true;
        }
        if self.aborted {
            return 0;
        }
        let stand = pos.evaluate();
        if stand >= beta {
            return stand;
        }
        alpha = alpha.max(stand);
        if ply > 60 {
            return stand;
        }
        let mut list = MoveList::new();
        pos.pseudo_moves(&mut list);
        let mut loud: Vec<Move> = list.as_slice().iter().copied().filter(|m| pos.is_capture(*m) || m.promo == Some(Kind::Queen)).collect();
        self.order(pos, &mut loud, Move::NONE, usize::MAX);
        for m in loud {
            let Some(next) = pos.try_move(m) else { continue };
            let score = -self.quiesce(&next, ply + 1, -beta, -alpha);
            if self.aborted {
                return 0;
            }
            if score >= beta {
                return score;
            }
            alpha = alpha.max(score);
        }
        alpha
    }
}

// Mate scores count from the root; the table keeps them from the node.
fn to_tt(score: i32, ply: i32) -> i32 {
    if score > MATE - 500 {
        score + ply
    } else if score < -MATE + 500 {
        score - ply
    } else {
        score
    }
}

fn from_tt(score: i32, ply: i32) -> i32 {
    if score > MATE - 500 {
        score - ply
    } else if score < -MATE + 500 {
        score + ply
    } else {
        score
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn perft(p: &Position, depth: u32) -> u64 {
        if depth == 0 {
            return 1;
        }
        let mut list = MoveList::new();
        p.pseudo_moves(&mut list);
        list.as_slice().iter().filter_map(|m| p.try_move(*m)).map(|n| perft(&n, depth - 1)).sum()
    }

    fn pos(fen: &str) -> Position {
        Position::from_fen(fen).unwrap()
    }

    // The standard move-generation counts (chessprogramming.org "Perft
    // Results"): every rule, castling through check, en passant pins,
    // promotions.
    #[test]
    fn every_legal_move_and_no_other() {
        let cases: &[(&str, &[u64])] = &[
            (START, &[20, 400, 8902, 197_281]),
            ("r3k2r/p1ppqpb1/bn2pnp1/3PN3/1p2P3/2N2Q1p/PPPBBPPP/R3K2R w KQkq - 0 1", &[48, 2039, 97_862]),
            ("8/2p5/3p4/KP5r/1R3p1k/8/4P1P1/8 w - - 0 1", &[14, 191, 2812, 43_238]),
            ("r3k2r/Pppp1ppp/1b3nbN/nP6/BBP1P3/q4N2/Pp1P2PP/R2Q1RK1 w kq - 0 1", &[6, 264, 9467]),
            ("rnbq1k1r/pp1Pbppp/2p5/8/2B5/8/PPP1NnPP/RNBQK2R w KQ - 1 8", &[44, 1486, 62_379]),
        ];
        for (fen, counts) in cases {
            let p = pos(fen);
            for (d, want) in counts.iter().enumerate() {
                assert_eq!(perft(&p, d as u32 + 1), *want, "{fen} at depth {}", d + 1);
            }
        }
    }

    #[test]
    fn fen_round_trips() {
        assert_eq!(Position::start().fen(), START);
        let k = "r3k2r/p1ppqpb1/bn2pnp1/3PN3/1p2P3/2N2Q1p/PPPBBPPP/R3K2R w KQkq - 0 1";
        assert_eq!(pos(k).fen(), k);
        assert!(Position::from_fen("8/8/8/8/8/8/8/8 w - - 0 1").is_none(), "no kings");
        assert!(Position::from_fen("rnbqkbnr/ppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1").is_none(), "a short rank");
    }

    #[test]
    fn notation() {
        let mut p = Position::start();
        let mut sans = Vec::new();
        for u in ["e2e4", "e7e5", "g1f3", "b8c6", "f1c4", "g8f6", "e1g1", "f6e4"] {
            let m = p.parse_uci(u).unwrap();
            sans.push(p.san(m));
            p = p.make(m);
        }
        assert_eq!(sans, ["e4", "e5", "Nf3", "Nc6", "Bc4", "Nf6", "O-O", "Nxe4"]);
        // Two knights can reach d2: which one says so.
        let p = pos("4k3/8/8/8/8/8/8/1N2KN2 w - - 0 1");
        assert_eq!(p.san(p.parse_uci("b1d2").unwrap()), "Nbd2");
        let p = pos("4k3/8/8/N7/8/8/8/N3K3 w - - 0 1");
        assert_eq!(p.san(p.parse_uci("a1b3").unwrap()), "N1b3");
        // Promotion with check; en passant; queenside castling; mate.
        let p = pos("8/4P1k1/8/8/8/8/8/4K3 w - - 0 1");
        assert_eq!(p.san(p.parse_uci("e7e8q").unwrap()), "e8=Q");
        let p = pos("3k4/4P3/8/8/8/8/8/4K3 w - - 0 1");
        assert_eq!(p.san(p.parse_uci("e7e8r").unwrap()), "e8=R+");
        let p = pos("4k3/8/8/3pP3/8/8/8/4K3 w - d6 0 2");
        assert_eq!(p.san(p.parse_uci("e5d6").unwrap()), "exd6");
        let p = pos("4k3/8/8/8/8/8/8/R3K3 w Q - 0 1");
        assert_eq!(p.san(p.parse_uci("e1c1").unwrap()), "O-O-O");
        let p = pos("6k1/5ppp/8/8/8/8/5PPP/3R2K1 w - - 0 1");
        assert_eq!(p.san(p.parse_uci("d1d8").unwrap()), "Rd8#");
    }

    #[test]
    fn en_passant_is_offered_only_when_it_can_happen() {
        let p = Position::start().make(Position::start().parse_uci("e2e4").unwrap());
        assert_eq!(p.ep, None, "no black pawn beside e4");
        let p = pos("4k3/8/8/8/3p4/8/4P3/4K3 w - - 0 1");
        let p = p.make(p.parse_uci("e2e4").unwrap());
        assert_eq!(p.ep, parse_square("e3"));
        assert!(p.parse_uci("d4e3").is_some());
        // Taking it removes the pawn that passed.
        let after = p.make(p.parse_uci("d4e3").unwrap());
        assert_eq!(after.board[parse_square("e4").unwrap() as usize], None);
    }

    #[test]
    fn castling_rules() {
        // Not out of, through or into check; the rook moves too.
        let p = pos("4k3/8/8/8/8/8/8/R3K2R w KQ - 0 1");
        let castles = |p: &Position| p.legal_moves().into_iter().filter(|m| m.from == 4 && (file(m.to) - 4).abs() == 2).count();
        assert_eq!(castles(&p), 2);
        assert_eq!(castles(&pos("4k3/8/8/8/8/8/8/R3K2R w - - 0 1")), 0, "no rights");
        assert_eq!(castles(&pos("4r1k1/8/8/8/8/8/8/R3K2R w KQ - 0 1")), 0, "in check");
        assert_eq!(castles(&pos("5rk1/8/8/8/8/8/8/R3K2R w KQ - 0 1")), 1, "f1 attacked");
        assert_eq!(castles(&pos("1r4k1/8/8/8/8/8/8/R3K2R w KQ - 0 1")), 2, "b1 may be attacked");
        let after = p.make(p.parse_uci("e1g1").unwrap());
        assert_eq!(after.board[5], Some(Piece { color: Color::White, kind: Kind::Rook }));
        assert_eq!(after.castling, 0);
        // Moving a rook, or losing it, loses that side.
        let p = pos("r3k2r/8/8/8/8/8/6b1/R3K2R b KQkq - 0 1");
        assert_eq!(p.make(p.parse_uci("g2h1").unwrap()).castling, WQ | BK | BQ);
    }

    #[test]
    fn how_games_end() {
        // Fool's mate.
        let mut p = Position::start();
        for u in ["f2f3", "e7e5", "g2g4", "d8h4"] {
            p = p.make(p.parse_uci(u).unwrap());
        }
        assert_eq!(p.outcome(&[p.hash()]), Some(Outcome::Checkmate(Color::Black)));
        assert_eq!(pos("7k/5Q2/6K1/8/8/8/8/8 b - - 0 1").outcome(&[]), Some(Outcome::Stalemate));
        assert_eq!(pos("8/8/4k3/8/8/2B5/4K3/8 w - - 0 1").outcome(&[]), Some(Outcome::Material));
        assert_eq!(pos("8/8/4k3/8/8/2N5/4K3/8 w - - 0 1").outcome(&[]), Some(Outcome::Material));
        assert_eq!(pos("8/8/2b1k3/8/8/2B5/4K3/8 w - - 0 1").outcome(&[]), None, "bishops on both colours");
        assert_eq!(pos("8/8/4k3/8/8/2N5/4K3/8 w - - 100 80").outcome(&[]), Some(Outcome::Material));
        assert_eq!(pos("8/8/4k3/8/8/2R5/4K3/8 w - - 100 80").outcome(&[]), Some(Outcome::FiftyMoves));
        // The knights go out and back twice: the start, a third time.
        let mut p = Position::start();
        let mut seen = vec![p.hash()];
        for u in ["g1f3", "g8f6", "f3g1", "f6g8", "g1f3", "g8f6", "f3g1", "f6g8"] {
            assert_eq!(p.outcome(&seen), None);
            p = p.make(p.parse_uci(u).unwrap());
            seen.push(p.hash());
        }
        assert_eq!(p.outcome(&seen), Some(Outcome::Repetition));
    }

    fn best(fen: &str, level: usize) -> Thought {
        let stop = AtomicBool::new(false);
        let p = pos(fen);
        think(&p, &[], LEVELS[level], &stop, 7).unwrap()
    }

    #[test]
    fn kalpa_mates_and_takes() {
        // Mate in one, at every level from Club up.
        for level in 2..5 {
            assert_eq!(best("6k1/5ppp/8/8/8/8/5PPP/3R2K1 w - - 0 1", level).mv.uci(), "d1d8", "level {level}");
        }
        // A queen left hanging is taken.
        assert_eq!(best("4k3/8/8/3q4/8/8/3Q4/4K3 w - - 0 1", 3).mv.uci(), "d2d5");
        // Mate in two: the rook sacrifice.
        let t = best("kbK5/pp6/1P6/8/8/8/8/R7 w - - 0 1", 3);
        assert_eq!((t.mv.uci().as_str(), t.mate_in()), ("a1a6", Some(2)));
        // It sees it's being mated whatever it does (and still moves).
        let t = best("8/6r1/8/8/8/8/P4k2/7K w - - 0 1", 3);
        assert!(t.mate_in().is_some_and(|n| n < 0), "{t:?}");
    }

    #[test]
    fn kalpa_finishes_a_won_ending() {
        // King and queen against king: mated well within the fifty moves.
        let stop = AtomicBool::new(false);
        let mut p = pos("8/8/8/4k3/8/8/8/3QK3 w - - 0 1");
        let mut seen = vec![p.hash()];
        for _ in 0..60 {
            if p.outcome(&seen).is_some() {
                break;
            }
            let t = think(&p, &seen, LEVELS[3], &stop, 3).unwrap();
            p = p.make(t.mv);
            seen.push(p.hash());
        }
        assert_eq!(p.outcome(&seen), Some(Outcome::Checkmate(Color::White)), "{}", p.fen());
    }

    #[test]
    fn kalpa_keeps_to_time_and_stops_when_told() {
        let stop = AtomicBool::new(false);
        let t0 = Instant::now();
        think(&Position::start(), &[], LEVELS[4], &stop, 1).unwrap();
        assert!(t0.elapsed() < LEVELS[4].time + Duration::from_millis(400), "{:?}", t0.elapsed());
        let stop = AtomicBool::new(true);
        let t0 = Instant::now();
        assert!(think(&Position::start(), &[], LEVELS[4], &stop, 1).is_some());
        assert!(t0.elapsed() < Duration::from_millis(300));
    }

    #[test]
    fn levels_play_legal_games() {
        // Two low levels play each other for a while: only legal moves.
        let stop = AtomicBool::new(false);
        let mut p = Position::start();
        let mut seen = vec![p.hash()];
        for i in 0..40 {
            if p.outcome(&seen).is_some() {
                break;
            }
            let t = think(&p, &seen, LEVELS[i % 2], &stop, i as u64 + 11).unwrap();
            assert!(p.legal_moves().contains(&t.mv));
            p = p.make(t.mv);
            seen.push(p.hash());
        }
    }
}
