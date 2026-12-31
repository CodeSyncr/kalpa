//! The conditions in the manifests of extensions, such as `view == tree && viewItem =~ /file/`.
use regex::Regex;
use serde_json::Value;
use std::{cell::RefCell, collections::HashMap};

/// Whether a condition holds. One that can't be read doesn't.
pub fn holds(s: &str, get: &dyn Fn(&str) -> Value) -> bool { if s.trim().is_empty() { return true; } let mut p = Read { s, get }; p.any(true).filter(|_| p.s.trim_start().is_empty()).unwrap_or(false) }

struct Read<'a> { s: &'a str, get: &'a dyn Fn(&str) -> Value }
fn truth(v: &Value) -> bool { match v { Value::Null => false, Value::Bool(b) => *b, Value::Number(n) => n.as_f64() != Some(0.), Value::String(s) => !s.is_empty(), _ => true } }
fn text(v: &Value) -> String { match v { Value::String(s) => s.clone(), Value::Null => String::new(), v => v.to_string() } }

impl Read<'_> {
    fn eat(&mut self, t: &str) -> bool { let s = self.s.trim_start(); match s.strip_prefix(t) { Some(r) => { self.s = r; true } None => false } }
    /// Everything is read to the end. `on` says whether it still matters.
    fn any(&mut self, on: bool) -> Option<bool> { let mut v = self.all(on)?; while self.eat("||") { v |= self.all(on && !v)?; } Some(v) }
    fn all(&mut self, on: bool) -> Option<bool> { let mut v = self.one(on)?; while self.eat("&&") { v &= self.one(on && v)?; } Some(v) }
    fn one(&mut self, on: bool) -> Option<bool> {
        if self.eat("!") { return Some(!self.one(on)?); }
        if self.eat("(") { let v = self.any(on)?; return self.eat(")").then_some(v); }
        let key = self.word()?;
        let had = if on { match key.as_str() { "true" => Value::Bool(true), "false" => Value::Bool(false), k => (self.get)(k) } } else { Value::Null };
        if self.eat("=~") { let re = self.pattern()?; return Some(on && fits(&re, &text(&had))); }
        // `a == true` asks whether a is anything at all.
        let same = |w: String| match w.as_str() { "true" => truth(&had), "false" => !truth(&had), w => !had.is_null() && text(&had) == w };
        if self.eat("===") || self.eat("==") { return Some(same(self.word()?)); }
        if self.eat("!==") || self.eat("!=") { return Some(!same(self.word()?)); }
        for (t, f) in [("<=", (|a, b| a <= b) as fn(f64, f64) -> bool), (">=", |a, b| a >= b), ("<", |a, b| a < b), (">", |a, b| a > b)] {
            if self.eat(t) { let b = self.word()?; return Some(text(&had).parse().ok().zip(b.parse().ok()).is_some_and(|(a, b)| f(a, b))); }
        }
        let not = self.eat("not ");
        if self.eat("in ") {
            let list = self.word()?;
            let l = if on { (self.get)(&list) } else { Value::Null };
            let is = match &l { Value::Array(v) => v.contains(&had), Value::Object(m) => m.contains_key(&text(&had)), _ => false };
            return Some(is != not);
        }
        (!not).then(|| truth(&had))
    }
    fn word(&mut self) -> Option<String> {
        let s = self.s.trim_start();
        if let Some(r) = s.strip_prefix('\'') { let n = r.find('\'')?; self.s = &r[n + 1..]; return Some(r[..n].into()); }
        let n = s.find(|c: char| c.is_whitespace() || "=!<>&|()'".contains(c)).unwrap_or(s.len());
        self.s = &s[n..];
        (n > 0).then(|| s[..n].into())
    }
    fn pattern(&mut self) -> Option<String> {
        let s = self.s.trim_start().strip_prefix('/')?;
        let (mut off, mut set) = (false, false);
        let n = s.find(|c| { let end = c == '/' && !off && !set; if !off { match c { '[' => set = true, ']' => set = false, _ => {} } } off = c == '\\' && !off; end })?;
        let k = s[n + 1..].find(|c: char| !c.is_ascii_alphabetic()).map_or(s.len(), |k| n + 1 + k);
        self.s = &s[k..];
        let how: String = s[n + 1..k].chars().filter(|c| "ims".contains(*c)).collect();
        let re = s[..n].replace("\\/", "/");
        Some(if how.is_empty() { re } else { format!("(?{how}){re}") })
    }
}
/// These are asked again with every picture of the window, so each pattern is made once.
fn fits(re: &str, s: &str) -> bool {
    thread_local!(static MADE: RefCell<HashMap<String, Option<Regex>>> = Default::default());
    MADE.with_borrow_mut(|m| m.entry(re.into()).or_insert_with(|| Regex::new(re).ok()).as_ref().is_some_and(|r| r.is_match(s)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn conditions_are_read_as_vs_code_does() {
        let get = |k: &str| match k { "view" => json!("todo-tree-view"), "on" => json!(true), "off" => json!(false), "n" => json!(3), "mode" => json!("open files"), "viewItem" => json!("file"), "kinds" => json!(["file", "folder"]), _ => Value::Null };
        for yes in ["", "on", "!off", "!none", "view =~ /todo-tree/ && off == false", "view =~/tree/", "none == false", "none != 'x'", "mode == 'open files'", "mode != 'workspace only' && n > 2", "off && none || on", "!(off || none)", "view =~ /^TODO/i", "viewItem in kinds", "view not in kinds", "n == 3", "view =~ /[/x]|tree/", "viewItem == file"] { assert!(holds(yes, &get), "{yes}"); }
        for no in ["off", "none", "on && off", "none == 'x'", "none == true", "mode == 'open'", "on || ", "(on", "on on", "view =~ /(/", "n < 3", "none > 1", "&&", "view =~ x", "on && (off || none)"] { assert!(!holds(no, &get), "{no}"); }
    }
}
