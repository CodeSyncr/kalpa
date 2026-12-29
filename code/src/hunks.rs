//! An edit in parts: taking some of its changes and leaving others, and working back to what a file was.
use serde_json::{Value, json};
use similar::{DiffTag, TextDiff};

pub type Lines = Vec<(char, String)>;
const NEAR: usize = 2;

/// Each separate change between two texts, with a little of what is around it.
pub fn parts(old: &str, new: &str) -> Vec<Lines> {
    let d = TextDiff::from_lines(old, new);
    let (a, b) = (d.old_slices(), d.new_slices());
    let line = |s: &str| s.trim_end_matches(['\n', '\r']).to_string();
    d.ops().iter().filter(|o| o.tag() != DiffTag::Equal).map(|o| {
        let (x, y) = (o.old_range(), o.new_range());
        let mut v: Lines = a[x.start.saturating_sub(NEAR)..x.start].iter().map(|s| (' ', line(s))).collect();
        v.extend(a[x.clone()].iter().map(|s| ('-', line(s))));
        v.extend(b[y].iter().map(|s| ('+', line(s))));
        v.extend(a[x.end..(x.end + NEAR).min(a.len())].iter().map(|s| (' ', line(s))));
        v
    }).collect()
}
/// `new`, but as `old` has it wherever `keep` says no.
pub fn merge(old: &str, new: &str, keep: impl Fn(usize) -> bool) -> String {
    let d = TextDiff::from_lines(old, new);
    let mut n = 0;
    d.ops().iter().map(|o| if o.tag() == DiffTag::Equal || { n += 1; keep(n - 1) } { d.new_slices()[o.new_range()].concat() } else { d.old_slices()[o.old_range()].concat() }).collect()
}
/// Lines that came and lines that went.
pub fn count(old: &str, new: &str) -> (usize, usize) {
    TextDiff::configure().timeout(std::time::Duration::from_millis(500)).diff_lines(old, new).ops().iter().filter(|o| o.tag() != DiffTag::Equal).fold((0, 0), |(a, d), o| (a + o.new_range().len(), d + o.old_range().len()))
}

/// The texts a tool would replace, and with what. `disk` is what the file holds now.
pub fn pairs(tool: &str, i: &Value, disk: Option<&str>) -> Vec<(String, String)> {
    let one = |e: &Value| (e["old_string"].as_str().unwrap_or("").to_string(), e["new_string"].as_str().unwrap_or("").to_string());
    match tool {
        "Edit" => vec![one(i)],
        "MultiEdit" => i["edits"].as_array().into_iter().flatten().map(one).collect(),
        "Write" => vec![(disk.unwrap_or("").into(), i["content"].as_str().unwrap_or("").into())],
        _ => vec![],
    }
}
/// The tool's input with only the parts marked in `keep`.
pub fn choose(tool: &str, i: &Value, pairs: &[(String, String)], keep: &[bool]) -> Value {
    let mut out = i.clone();
    let mut from = 0;
    let news: Vec<String> = pairs.iter().map(|(o, n)| { let base = from; from += parts(o, n).len(); merge(o, n, |k| keep.get(base + k).copied().unwrap_or(true)) }).collect();
    match tool {
        "Edit" => out["new_string"] = json!(news[0]),
        "Write" => out["content"] = json!(news[0]),
        "MultiEdit" => {
            for (e, n) in out["edits"].as_array_mut().into_iter().flatten().zip(news) { e["new_string"] = json!(n); }
            // An edit with nothing left to do would be refused.
            if let Some(v) = out["edits"].as_array_mut() { v.retain(|e| e["old_string"] != e["new_string"]); }
        }
        _ => {}
    }
    out
}

/// Takes a patch back out of a text it was put into. Nothing if the text has moved on since.
pub fn unpatch(text: &str, patch: &Value) -> Option<String> {
    let ends = text.ends_with('\n');
    let mut v: Vec<&str> = text.lines().collect();
    let hunks = patch.as_array()?;
    if hunks.is_empty() { return None; }
    for h in hunks.iter().rev() {
        let at = (h["newStart"].as_u64()? as usize).saturating_sub(1);
        let lines: Vec<&str> = h["lines"].as_array()?.iter().filter_map(Value::as_str).filter(|l| !l.starts_with('\\')).collect();
        let now: Vec<&str> = lines.iter().filter(|l| !l.starts_with('-')).map(|l| l.get(1..).unwrap_or("")).collect();
        let was: Vec<&str> = lines.iter().filter(|l| !l.starts_with('+')).map(|l| l.get(1..).unwrap_or("")).collect();
        if v.get(at..at + now.len())? != now.as_slice() { return None; }
        v.splice(at..at + now.len(), was);
    }
    let mut s = v.join(if text.contains("\r\n") { "\r\n" } else { "\n" });
    if ends && !s.is_empty() { s.push('\n'); }
    Some(s)
}

#[cfg(test)]
mod tests {
    use super::{choose, count, merge, pairs, parts, unpatch};
    use serde_json::json;
    const OLD: &str = "a\nb\nc\nd\ne\nf\ng\n";
    const NEW: &str = "A\nb\nc\nd\ne\nnew\nf\n";
    #[test]
    fn keeps_what_is_chosen() {
        assert_eq!(parts(OLD, NEW).len(), 3);
        assert_eq!(merge(OLD, NEW, |_| true), NEW);
        assert_eq!(merge(OLD, NEW, |_| false), OLD);
        assert_eq!(merge(OLD, NEW, |k| k == 1), "a\nb\nc\nd\ne\nnew\nf\ng\n");
        assert_eq!(parts("", "x\n"), [vec![('+', "x".to_string())]]);
        assert_eq!(count(OLD, NEW), (2, 2));
        // The end of a file without a line break stays that way.
        assert_eq!(merge("x", "x\ny", |_| false), "x");
    }
    #[test]
    fn only_the_chosen_goes_to_the_tool() {
        let i = json!({"file_path": "f", "old_string": OLD, "new_string": NEW});
        assert_eq!(choose("Edit", &i, &pairs("Edit", &i, None), &[true, false, false]), json!({"file_path": "f", "old_string": OLD, "new_string": "A\nb\nc\nd\ne\nf\ng\n"}));
        let i = json!({"content": NEW});
        assert_eq!(choose("Write", &i, &pairs("Write", &i, Some(OLD)), &[false, false, true])["content"], "a\nb\nc\nd\ne\nf\n");
        let i = json!({"edits": [{"old_string": "a", "new_string": "b"}, {"old_string": "c", "new_string": "d"}]});
        assert_eq!(choose("MultiEdit", &i, &pairs("MultiEdit", &i, None), &[false, true])["edits"], json!([{"old_string": "c", "new_string": "d"}]));
    }
    #[test]
    fn works_back() {
        let p = json!([{"oldStart": 1, "oldLines": 2, "newStart": 1, "newLines": 2, "lines": ["-a", "+A", " b"]}, {"oldStart": 5, "oldLines": 3, "newStart": 5, "newLines": 3, "lines": [" e", "+new", " f", "-g"]}]);
        assert_eq!(unpatch(NEW, &p).as_deref(), Some(OLD));
        assert_eq!(unpatch("something else\n", &p), None);
    }
}
