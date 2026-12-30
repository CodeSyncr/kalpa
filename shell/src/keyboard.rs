//! An on-screen keyboard for a controller (ADR-0052): which keys there are,
//! where the selection goes, and what has been typed. ui/keyboard.slint draws it.

use crate::pad::Nav;

pub const COLUMNS: usize = 10;
const LETTERS: [&str; 4] = ["1234567890", "qwertyuiop", "asdfghjkl-", "zxcvbnm_.@"];
/// With the letters, everything a Wi-Fi password may have
const SYMBOLS: [&str; 4] = ["1234567890", "!\"#$%&'()*", "+,/:;<=>?[", "\\]^`{|}~-_"];
/// How Slint says F1, Home and the like
const SPECIAL: std::ops::RangeInclusive<char> = '\u{F700}'..='\u{F8FF}';
/// The last row, two columns each
const ACTIONS: [Key; 5] = [Key::Shift, Key::Symbols, Key::Space, Key::Delete, Key::Done];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Char(char),
    Shift,
    Symbols,
    Space,
    Delete,
    Done,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Shift {
    #[default]
    Off,
    /// The next letter only
    Once,
    Lock,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Did {
    /// The selection moved, or the text changed.
    Moved,
    Done,
    /// B: leave it.
    Back,
}

#[derive(Clone, Default)]
pub struct Keyboard {
    text: String,
    pub shift: Shift,
    pub symbols: bool,
    /// Whether the text shows
    pub shown: bool,
    row: usize,
    column: usize,
    /// The longest it may be; 0 is no limit
    most: usize,
}

/// Not what was typed: it may be a password.
impl std::fmt::Debug for Keyboard {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.debug_struct("Keyboard").field("shift", &self.shift).field("symbols", &self.symbols).field("at", &self.selected()).finish_non_exhaustive()
    }
}

impl Keyboard {
    /// Starts on q, in the middle of things.
    pub fn new(most: usize) -> Keyboard {
        Keyboard { row: 1, most, ..Keyboard::default() }
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    /// The four rows of characters, as they would be typed now.
    pub fn keys(&self) -> impl Iterator<Item = char> + '_ {
        let rows = if self.symbols { SYMBOLS } else { LETTERS };
        rows.into_iter().flat_map(str::chars).map(|c| if self.shift == Shift::Off { c } else { c.to_ascii_uppercase() })
    }

    /// The selected key: the characters' indexes, then the actions'
    pub fn selected(&self) -> usize {
        if self.row < LETTERS.len() { self.row * COLUMNS + self.column } else { LETTERS.len() * COLUMNS + self.column / 2 }
    }

    /// A key touched, by the same index
    pub fn touch(&mut self, at: usize) -> Did {
        let characters = LETTERS.len() * COLUMNS;
        (self.row, self.column) = if at < characters { (at / COLUMNS, at % COLUMNS) } else { (LETTERS.len(), (at - characters).min(ACTIONS.len() - 1) * 2) };
        self.nav(Nav::Accept)
    }

    fn key(&self) -> Key {
        if self.row < LETTERS.len() {
            Key::Char(self.keys().nth(self.selected()).unwrap_or(' '))
        } else {
            ACTIONS[self.column / 2]
        }
    }

    /// Typed here, or on a real keyboard
    pub fn type_text(&mut self, text: &str) {
        for c in text.chars().filter(|c| !c.is_control() && !SPECIAL.contains(c)) {
            if self.most == 0 || self.text.chars().count() < self.most {
                self.text.push(c);
            }
        }
        if self.shift == Shift::Once {
            self.shift = Shift::Off;
        }
    }

    pub fn delete(&mut self) {
        self.text.pop();
    }

    fn press(&mut self) -> Did {
        match self.key() {
            Key::Char(c) => self.type_text(c.encode_utf8(&mut [0; 4])),
            Key::Space => self.type_text(" "),
            Key::Shift => {
                self.shift = match self.shift {
                    Shift::Off => Shift::Once,
                    Shift::Once => Shift::Lock,
                    Shift::Lock => Shift::Off,
                }
            }
            Key::Symbols => self.symbols = !self.symbols,
            Key::Delete => self.delete(),
            Key::Done => return Did::Done,
        }
        Did::Moved
    }

    pub fn nav(&mut self, n: Nav) -> Did {
        let last_row = LETTERS.len();
        // An action is as wide as two characters.
        let wide = if self.row == last_row { 2 } else { 1 };
        match n {
            // Round the edges: a password is a long way otherwise.
            Nav::Left => self.column = (self.column / wide * wide + COLUMNS - wide) % COLUMNS,
            Nav::Right => self.column = (self.column / wide * wide + wide) % COLUMNS,
            Nav::Up => self.row = (self.row + last_row) % (last_row + 1),
            Nav::Down => self.row = (self.row + 1) % (last_row + 1),
            Nav::Accept => return self.press(),
            Nav::X => self.delete(),
            Nav::Y => self.shown = !self.shown,
            Nav::Prev => {
                self.shift = if self.shift == Shift::Off { Shift::Once } else { Shift::Off };
            }
            Nav::Next => self.symbols = !self.symbols,
            Nav::Menu => return Did::Done,
            Nav::Back => return Did::Back,
        }
        Did::Moved
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn everything_a_password_may_have_can_be_typed() {
        let mut all = BTreeSet::from([' ']);
        for symbols in [false, true] {
            for shift in [Shift::Off, Shift::Lock] {
                let k = Keyboard { symbols, shift, ..Keyboard::new(0) };
                assert_eq!(k.keys().count(), 4 * COLUMNS);
                all.extend(k.keys());
            }
        }
        assert_eq!(all, (' '..='~').collect());
    }

    #[test]
    fn typing_with_a_controller() {
        let mut k = Keyboard::new(0);
        let go = |k: &mut Keyboard, steps: &[Nav]| steps.iter().map(|n| k.nav(*n)).last().unwrap();
        // One capital, then small letters again
        go(&mut k, &[Nav::Prev, Nav::Accept, Nav::Accept, Nav::Right, Nav::Accept]);
        assert_eq!(k.text(), "Qqw");
        go(&mut k, &[Nav::X, Nav::Next, Nav::Accept]);
        assert_eq!(k.text(), "Qq\"");
        // Down to the last row, whose keys are two wide, and along it to Done
        go(&mut k, &[Nav::Down, Nav::Down, Nav::Down]);
        assert_eq!(k.selected(), 40);
        go(&mut k, &[Nav::Right, Nav::Right]);
        assert_eq!((k.selected(), go(&mut k, &[Nav::Accept])), (42, Did::Moved));
        assert_eq!(k.text(), "Qq\" ");
        assert_eq!(go(&mut k, &[Nav::Right, Nav::Right, Nav::Accept]), Did::Done);
        assert_eq!((go(&mut k, &[Nav::Menu]), go(&mut k, &[Nav::Back])), (Did::Done, Did::Back));
    }

    #[test]
    fn the_edges_lead_round() {
        let mut k = Keyboard::new(0);
        k.nav(Nav::Left);
        assert_eq!(k.selected(), 19);
        k.nav(Nav::Right);
        assert_eq!(k.selected(), 10);
        k.nav(Nav::Up);
        k.nav(Nav::Up);
        assert_eq!(k.selected(), 40);
        k.nav(Nav::Left);
        assert_eq!(k.selected(), 44);
        k.nav(Nav::Down);
        assert_eq!(k.selected(), 8, "above Done");
    }

    #[test]
    fn shift_twice_stays() {
        let mut k = Keyboard::new(0);
        k.touch(40);
        k.touch(40);
        k.touch(10);
        k.touch(11);
        assert_eq!((k.text(), k.shift), ("QW", Shift::Lock));
        k.touch(40);
        k.touch(12);
        assert_eq!(k.text(), "QWe");
    }

    #[test]
    fn no_longer_than_it_may_be_and_never_in_a_log() {
        let mut k = Keyboard::new(4);
        k.type_text("se\n\u{F704}cret");
        assert_eq!(k.text(), "secr");
        assert!(!format!("{k:?}").contains("secr"));
    }
}
