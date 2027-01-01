//! Tidying a file: by an extension that knows its language, or else by a language server.
use crate::{config::Settings, editor::Editor, host, plugins::{edits, name_by}, theme, workspace::{Workspace, name_of}};
use futures::{channel::oneshot, future::{Either, select}};
use gpui::*;
use serde_json::{Value, json};
use std::{ops::Range, rc::Rc, time::Duration};

/// The first use reads a lot of code, on a slow Mac too.
const PATIENCE: Duration = Duration::from_secs(12);

/// Whether a file of a language is formatted when it is saved.
pub fn on_save(set: &Settings, lang: &str) -> bool { set.of(lang, "editor.formatOnSave").and_then(Value::as_bool).unwrap_or(false) }

impl Workspace {
    /// Tidies a file, or only what is selected in it. If it was asked for by hand, it says so when nothing can.
    pub fn format(&mut self, e: &Entity<Editor>, part: bool, by_hand: bool, cx: &mut Context<Self>) -> Task<()> {
        let r = e.read(cx);
        if r.read_only { return Task::ready(()); }
        let (buf, tab, spaces) = (r.buf.clone(), r.tab, r.spaces);
        let at = part.then(|| r.chosen_lines());
        let (version, lang, small, file) = { let b = buf.borrow(); (b.version, theme::lang_id(&b.lang).to_string(), b.rope.len_bytes() <= host::LARGEST, b.path.as_deref().map(name_of)) };
        let by = Settings::get(cx).of(&lang, "editor.defaultFormatter").and_then(Value::as_str).map(String::from);
        let mut asked: Vec<oneshot::Receiver<Value>> = vec![];
        if small { for free in [false, true] {
            let b = buf.borrow();
            let at = at.as_ref().map(|r| [b.rope.char_to_utf16_cu(r.start), b.rope.char_to_utf16_cu(r.end)]);
            asked.extend(self.plugins.ask_format(free, &b, Rc::as_ptr(&buf) as usize, json!({"at":at,"by":by,"tab":tab,"spaces":spaces})));
        } }
        let e = e.clone();
        cx.spawn(async move |this, cx| {
            for r in asked {
                let Either::Left((Ok(m), _)) = select(r, cx.background_executor().timer(PATIENCE)).await else { continue };
                // It has no formatter for this file.
                if m["fits"] != true { continue; }
                let _ = this.update(cx, |w, cx| match m["error"].as_str() {
                    Some(why) => w.toast(format!("{} couldn't format the file: {why}", name_by(m["id"].as_str().unwrap_or(""), cx)), true, cx),
                    None => e.update(cx, |e, cx| {
                        // It was made for the text as it was then.
                        if e.buf.borrow().version != version { return; }
                        let new = { let b = e.buf.borrow(); edits(&b.rope, &m["edits"]).map(|v| changed(&b.rope, v)) };
                        if let Some(t) = new { e.become_text(&t, cx); }
                    }),
                });
                return;
            }
            let server = e.update(cx, |e, cx| e.format(at.clone(), cx));
            match server {
                Some(t) => t.await,
                None if by_hand => { let _ = this.update(cx, |w, cx| w.toast(format!("Nothing here can format {}{}", if part { "a part of " } else { "" }, file.unwrap_or("this file".into())), false, cx)); }
                None => {}
            }
        })
    }
}
/// A text with some of it replaced. The changes are in order.
fn changed(t: &ropey::Rope, v: Vec<(Range<usize>, String)>) -> String {
    let (mut s, mut at) = (String::with_capacity(t.len_bytes()), 0);
    for (r, new) in v { s.extend(t.slice(at..r.start).chunks()); s += &new; at = r.end; }
    s.extend(t.slice(at..).chunks());
    s
}

#[cfg(test)]
mod tests {
    use super::{Settings, Value, changed, edits, json, on_save};
    #[test]
    fn a_language_has_its_own_settings() {
        let Value::Object(map) = json!({"editor.formatOnSave":true,"editor.defaultFormatter":"a.b","[css]":{"editor.formatOnSave":false},"[javascript][typescript]":{"editor.defaultFormatter":"c.d"}}) else { panic!() };
        let s = Settings { map };
        assert_eq!((on_save(&s, "css"), on_save(&s, "html"), on_save(&s, "java")), (false, true, true));
        assert_eq!(["css", "typescript", "java"].map(|l| s.of(l, "editor.defaultFormatter").unwrap().as_str().unwrap()), ["a.b", "c.d", "a.b"]);
    }
    #[test]
    fn changes_go_where_they_belong() {
        let t = ropey::Rope::from_str("a😀b=1\nc");
        let v = edits(&t, &json!([[4, 5, " = "], [0, 1, "x"]])).unwrap();
        assert_eq!(changed(&t, v), "x😀b = 1\nc");
    }
}
