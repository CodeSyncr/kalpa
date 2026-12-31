//! Finding and replacing text, in one file or in all of them, the way VS Code does it: a match stays within its line,
//! unless the pattern speaks of line ends itself.
use regex::{Captures, Regex, RegexBuilder};
use std::ops::Range;

pub struct Want { re: Regex, /// Whether a match may go over the end of a line.
    over: bool, /// Whether `$1` and the like mean something in what takes its place.
    regex: bool }

impl Want {
    pub fn new(q: &str, case: bool, word: bool, regex: bool) -> Result<Want, regex::Error> {
        let mut p = if regex { q.to_string() } else { regex::escape(q) };
        if word { p = format!(r"\b(?:{p})\b"); }
        let re = RegexBuilder::new(&p).case_insensitive(!case).multi_line(true).crlf(true).size_limit(1 << 22).build()?;
        let mut c = q.chars();
        let mut over = q.contains('\n');
        while regex && let Some(x) = c.next() { if x == '\\' { over |= matches!(c.next(), Some('n' | 'r' | 'W')); } }
        Ok(Want { re, over, regex })
    }
    /// The part of a text that a match at this place may lie in.
    fn room(&self, t: &str, at: usize) -> Range<usize> {
        if self.over { return 0..t.len(); }
        let a = t[..at].rfind('\n').map_or(0, |i| i + 1);
        let l = t[a..].split('\n').next().unwrap_or("");
        a..a + l.strip_suffix('\r').unwrap_or(l).len()
    }
    /// Every match in a text, first to last.
    pub fn each<'a>(&'a self, t: &'a str) -> impl Iterator<Item = Range<usize>> + 'a {
        let mut at = 0;
        // From one match to the next, so that lines without any cost nothing.
        std::iter::from_fn(move || {
            let m = if at <= t.len() { self.re.find_at(t, at) } else { None }?;
            let r = self.room(t, m.start());
            at = if self.over { t.len() + 1 } else { t[r.end..].find('\n').map_or(t.len(), |i| r.end + i) + 1 };
            Some(self.re.find_iter(&t[r.clone()]).filter(|m| !m.is_empty()).map(move |m| r.start + m.start()..r.start + m.end()))
        }).flatten()
    }
    /// What takes the place of the match that begins here.
    pub fn put(&self, t: &str, at: usize, with: &str) -> String {
        if !self.regex { return with.into(); }
        let r = self.room(t, at);
        self.re.captures_at(&t[r.clone()], at - r.start).map_or_else(|| with.into(), |c| expand(with, &c))
    }
    /// The text with every match replaced, and how many there were.
    pub fn swap(&self, t: &str, with: &str) -> (String, usize) {
        let (mut out, mut done, mut n) = (String::with_capacity(t.len()), 0, 0);
        let crlf = t.find('\n').is_some_and(|i| t[..i].ends_with('\r'));
        for m in self.each(t) {
            out.push_str(&t[done..m.start]);
            let s = self.put(t, m.start, with);
            out.push_str(&if crlf && s.contains('\n') { s.replace("\r\n", "\n").replace('\n', "\r\n") } else { s });
            (done, n) = (m.end, n + 1);
        }
        out.push_str(&t[done..]);
        (out, n)
    }
}
/// Fills in a replacement: `$1` to `$99` and `$&` for what was matched, `\n`, `\t`, and `\u`, `\l`, `\U` and `\L` for
/// the case of the group after them.
fn expand(with: &str, c: &Captures) -> String {
    let (mut out, mut ops, mut it) = (String::new(), vec![], with.chars().peekable());
    let digit = |c: Option<&char>| c.and_then(|c| c.to_digit(10)).map(|d| d as usize);
    while let Some(x) = it.next() {
        let y = it.peek().copied();
        let mut n = match (x, y) {
            ('\\', Some(y @ ('n' | 't' | '\\'))) => { out.push(match y { 'n' => '\n', 't' => '\t', y => y }); it.next(); continue; }
            ('\\', Some(y @ ('u' | 'l' | 'U' | 'L'))) => { ops.push(y); it.next(); continue; }
            ('$', Some('$')) => { out.push('$'); it.next(); continue; }
            ('$', Some('&')) => { it.next(); 0 }
            ('$', Some('0'..='9')) => { let n = digit(it.next().as_ref()).unwrap_or(0); if n > 0 && let Some(d) = digit(it.peek()) { it.next(); n * 10 + d } else { n } }
            _ => { out.push(x); continue; }
        };
        // `$12` is the first group and a 2 if there are fewer than twelve.
        let mut rest = String::new();
        while n >= c.len() { rest.insert_str(0, &(n % 10).to_string()); n /= 10; if n == 0 { break; } }
        if n == 0 && !rest.is_empty() { out.push('$'); out.push_str(&rest); continue; }
        let (s, mut k) = (c.get(n).map_or("", |m| m.as_str()), 0);
        for x in s.chars() {
            match ops.get(k) { Some('U') => out.extend(x.to_uppercase()), Some('L') => out.extend(x.to_lowercase()), Some('u') => { out.extend(x.to_uppercase()); k += 1; } Some(_) => { out.extend(x.to_lowercase()); k += 1; } None => out.push(x) }
        }
        ops.clear();
        out.push_str(&rest);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    fn re(q: &str) -> Want { Want::new(q, true, false, true).unwrap() }
    #[test]
    fn stays_within_a_line() {
        let t = "a  \r\n\r\n  b\t\r\nc \r\n";
        assert_eq!(re(r"\s+$").each(t).collect::<Vec<_>>(), [1..3, 10..11, 14..15]);
        assert_eq!(re(r"\s+$").swap(t, "").0, "a\r\n\r\n  b\r\nc\r\n");
        assert_eq!((re("^").swap("a\nb", "x"), re("x*").swap("a xx\n\nx", "-")), (("a\nb".into(), 0), ("a -\n\n-".into(), 2)));
        assert_eq!(re(".*").swap("one\ntwo\n", "[$&]").0, "[one]\n[two]\n");
        // Those that name a line end go over it.
        assert_eq!((re(r"a\n+b").swap("a\n\nb a\nb", "ab").0, re(r"[^a]+").swap("xa\nb", "-").0), ("ab ab".into(), "-a\n-".into()));
        assert_eq!(re("(b)c").swap("abc\r\nbc\r\n", r"$1\nd").0, "ab\r\nd\r\nb\r\nd\r\n");
        assert_eq!((re("é").swap("é né", "e"), Want::new("a.$1", false, true, false).unwrap().swap("A.$1 xa.$1 a.$1b", "$1")), (("e ne".into(), 2), ("$1 xa.$1 a.$1b".into(), 1)));
    }
    #[test]
    fn fills_in_what_was_matched() {
        let say = |q: &str, t: &str, with: &str| re(q).swap(t, with).0;
        assert_eq!(say(r"(\w+)=(\d+)", "size=12", r"$2x $1_new $& $0 $$1 $12 $3 $45 ${1} $"), "12x size_new size=12 size=12 $1 size2 $3 $45 ${1} $");
        assert_eq!(say(r"(\w+) (\w+)", "hello WORLD", r"\u$1 \u\l$2 \U$1 \L$2 \\n\t."), "Hello WoRLD HELLO world \\n\t.");
        assert_eq!(say(r"(a)|(b)", "ab", "<$1|$2>"), "<a|><|b>");
    }
}
