//! How full the conversation is, how long Anthropic keeps it at hand, and what is left of the plan. All of it
//! comes from the `claude` program, and asking for it costs nothing.
use super::*;

#[derive(Clone, Default)]
pub struct Figures { /// What takes up room, and how many tokens of it.
    pub parts: Vec<(String, u64)>, total: u64, max: u64, /// Where the program compacts the conversation by itself.
    pub limit: u64, pub cache: Option<Cached> }
/// The prompt cache: what was read last is cheap and quick to read again until then.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Cached { pub until: SystemTime, pub keeps: Duration, pub tokens: u64 }
impl Cached { pub fn left(&self) -> Duration { self.until.duration_since(SystemTime::now()).unwrap_or_default() } }

/// The figures of a conversation in which nothing was said yet, the room each model has, and what is left of the plan.
static BASE: Mutex<Option<Figures>> = Mutex::new(None);
static ROOM: Mutex<Vec<(String, u64)>> = Mutex::new(vec![]);
static USAGE: Mutex<Option<Value>> = Mutex::new(None);
pub(super) fn base() -> Figures { BASE.lock().unwrap().clone().unwrap_or_default() }
/// How much of each limit of the plan is used, and when it starts anew.
pub fn usage() -> Vec<(&'static str, u64, Option<SystemTime>)> {
    let u = USAGE.lock().unwrap();
    let l = |k: &str| u.as_ref().map(|u| &u["rate_limits"][k]).filter(|v| v["utilization"].is_number());
    [("five_hour", "5-hour limit"), ("seven_day", "Weekly limit"), ("seven_day_opus", "Weekly, Opus"), ("seven_day_sonnet", "Weekly, Sonnet")].iter()
        .filter_map(|(k, n)| l(k).map(|v| (*n, v["utilization"].as_f64().unwrap_or(0.).round() as u64, v["resets_at"].as_str().and_then(when)))).collect()
}
/// `950`, `34K` or `1.2M`.
pub fn short(n: u64) -> String { match n { 0..1000 => n.to_string(), 1000..999_500 => format!("{}K", (n + 500) / 1000), _ => { let m = format!("{:.1}", n as f64 / 1e6); format!("{}M", m.strip_suffix(".0").unwrap_or(&m)) } } }
/// A time as the program writes it, like `2026-12-31T12:40:00.123Z`.
pub(super) fn when(s: &str) -> Option<SystemTime> {
    let n = |r: std::ops::Range<usize>| s.get(r)?.parse::<i64>().ok();
    let (y, m, d, h, min, sec) = (n(0..4)?, n(5..7)?, n(8..10)?, n(11..13)?, n(14..16)?, n(17..19)?);
    let off = match s.get(s.len().checked_sub(6)?..) { Some(z) if z.starts_with(['+', '-']) => { let v = z[1..3].parse::<i64>().ok()? * 3600 + z[4..6].parse::<i64>().ok()? * 60; if z.starts_with('-') { -v } else { v } } _ => 0 };
    // Days since 1970, with years that begin in March, so that the leap day comes last.
    let (y, m) = if m > 2 { (y, m - 3) } else { (y - 1, m + 9) };
    let days = y.div_euclid(400) * 146_097 + { let e = y.rem_euclid(400); e * 365 + e / 4 - e / 100 } + (153 * m + 2) / 5 + d - 1 - 719_468;
    SystemTime::UNIX_EPOCH.checked_add(Duration::from_secs(u64::try_from(days * 86400 + h * 3600 + min * 60 + sec - off).ok()?))
}

impl Claude {
    /// How many tokens the conversation takes, and how many there is room for. The room is 0 while nobody has said.
    pub fn room(&self) -> (u64, u64) {
        let max = if self.used.1 > 0 { self.used.1 } else if self.figures.max > 0 { self.figures.max } else { ROOM.lock().unwrap().iter().find(|r| r.0 == self.model).map_or(0, |r| r.1) };
        (if self.used.0 > 0 { self.used.0 } else { self.figures.total }, max)
    }
    /// Once the panel shows, the program says which models there are and how much room.
    pub fn look_once(&mut self, cx: &mut Context<Self>) {
        if self.installed != Some(true) || std::mem::replace(&mut self.looked, true) { return; }
        if self.session.is_none() && self.figures.max == 0 { self.figures = base(); }
        self.know(cx);
    }
    /// Asks the program how full it is.
    pub(super) fn count(&self) { self.tell(json!({"type":"control_request","request_id":"room","request":{"subtype":"get_context_usage","detail":"summary"}})); }
    /// Gets all the figures anew, for which the program has to run.
    pub(super) fn look_up(&mut self, cx: &mut Context<Self>) {
        if let Some(p) = self.leader(cx) { return p.update(cx, |p, cx| p.look_up(cx)); }
        if self.proc.is_none() {
            if let Err(e) = self.start(cx) { return cx.emit(Out::Say(e.to_string())); }
            self.rest_in(Duration::from_secs(60), cx);
        } else { self.count(); }
        self.tell(json!({"type":"control_request","request_id":"plan","request":{"subtype":"get_usage"}}));
    }
    /// An answer to one of these questions. Says whether it was one.
    pub(super) fn figure(&mut self, r: &Value) -> bool {
        let v = &r["response"];
        match r["request_id"].as_str() {
            Some("room") => {
                let Some(max) = v["maxTokens"].as_u64() else { return true };
                let f = &mut self.figures;
                f.parts = v["categories"].as_array().into_iter().flatten().filter(|c| c["kind"] == "used").filter_map(|c| Some((c["name"].as_str()?.to_string(), c["tokens"].as_u64()?))).filter(|c| c.1 > 0).collect();
                (f.total, f.max) = (v["totalTokens"].as_u64().unwrap_or(0), max);
                let spare: u64 = v["categories"].as_array().into_iter().flatten().filter(|c| c["kind"] == "buffer").filter_map(|c| c["tokens"].as_u64()).sum();
                f.limit = if spare > 0 { max.saturating_sub(spare) } else { 0 };
                self.used.1 = max;
                if let Some(m) = v["model"].as_str() { let mut r = ROOM.lock().unwrap(); r.retain(|x| x.0 != m); r.push((m.into(), max)); if self.model.is_empty() { self.model = m.into(); } }
                if self.session.is_none() && self.want.is_empty() { *BASE.lock().unwrap() = Some(Figures { cache: None, ..self.figures.clone() }); }
                true
            }
            Some("plan") => { if v.is_object() { *USAGE.lock().unwrap() = Some(v.clone()); } true }
            _ => false,
        }
    }
    /// Another model has other room, and hasn't read any of this yet.
    pub(super) fn new_model(&mut self, cx: &mut Context<Self>) {
        self.model.clear();
        (self.used.1, self.figures.max, self.figures.limit, self.figures.cache, self._cache) = (0, 0, 0, None, None);
        if !self.busy { self.look_up(cx); }
    }
    pub(super) fn compacted(&mut self, cx: &mut Context<Self>) {
        (self.used.0, self.figures.cache, self._cache) = (0, None, None);
        self.push(Msg::Note("Claude compacted the conversation up to here".into(), false));
        cx.notify();
    }
    /// What a reply of a saved conversation used.
    pub(super) fn was_used(&mut self, u: &Value, at: Option<SystemTime>, cx: &mut Context<Self>) {
        let n: u64 = ["input_tokens", "cache_read_input_tokens", "cache_creation_input_tokens", "output_tokens"].iter().filter_map(|k| u[*k].as_u64()).sum();
        if n > 0 { self.used.0 = n; }
        if let Some(t) = at { self.cached(u, t, cx); }
    }
    /// Every reply that read or wrote the cache makes it last that long again.
    pub(super) fn cached(&mut self, u: &Value, at: SystemTime, cx: &mut Context<Self>) {
        let was = self.figures.cache.map(|c| c.keeps);
        if let Some(c) = cache_of(u, at, was) { self.figures.cache = Some(c); self.watch_cache(cx); }
    }
    pub(super) fn take_figures(&mut self, f: Figures, cx: &mut Context<Self>) {
        let same = f.cache == self.figures.cache;
        self.figures = f;
        if !same { self.watch_cache(cx); }
    }
    /// Shows the time that is left anew each minute, and each second of the last one.
    fn watch_cache(&mut self, cx: &mut Context<Self>) {
        let Some(c) = self.figures.cache.filter(|c| !c.left().is_zero()) else { self._cache = None; return };
        self._cache = Some(cx.spawn(async move |this, cx| loop {
            let left = c.left();
            if this.update(cx, |_, cx| cx.notify()).is_err() || left.is_zero() { return; }
            cx.background_executor().timer(next_look(left)).await;
        }));
    }
}
fn cache_of(u: &Value, at: SystemTime, was: Option<Duration>) -> Option<Cached> {
    let n = |k: &str| u[k].as_u64().unwrap_or(0);
    let kept = n("cache_read_input_tokens") + n("cache_creation_input_tokens");
    if kept == 0 { return None; }
    let made = |k: &str| u["cache_creation"][k].as_u64().unwrap_or(0) > 0;
    let keeps = if made("ephemeral_1h_input_tokens") { Duration::from_secs(3600) } else if made("ephemeral_5m_input_tokens") { Duration::from_secs(300) } else { was.unwrap_or(Duration::from_secs(300)) };
    Some(Cached { until: at + keeps, keeps, tokens: kept + n("input_tokens") })
}
/// `58m`, and `42s` in the last minute.
pub fn left_name(d: Duration) -> String { let s = d.as_millis().div_ceil(1000) as u64; if s > 60 { format!("{}m", s.div_ceil(60)) } else { format!("{s}s") } }
/// When what `left_name` says changes.
fn next_look(d: Duration) -> Duration { let ms = d.as_millis() as u64; let step = if ms > 60_000 { 60_000 } else { 1000 }; Duration::from_millis(match ms % step { 0 => step, r => r } + 5) }

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;
    #[test]
    fn numbers_read_well() {
        assert_eq!([0, 950, 34_386, 999_499, 999_500, 1_000_000, 1_240_000].map(short), ["0", "950", "34K", "999K", "1M", "1M", "1.2M"]);
        assert_eq!([(0, 100), (1, 1_000_000), (999, 1000), (1000, 1000), (5, 0)].map(|(a, b)| percent(a, b)), [0, 1, 99, 100, 0]);
        assert_eq!([3600_000, 3540_001, 60_001, 60_000, 41_200, 0].map(|m| left_name(Duration::from_millis(m))), ["60m", "60m", "2m", "60s", "42s", "0s"]);
        // Looked at again as often as needed, and not more.
        let (mut d, mut n) = (Duration::from_secs(300), 0);
        while !d.is_zero() { d = d.saturating_sub(next_look(d)); n += 1; }
        assert!((60..=66).contains(&n), "{n}");
    }
    #[test]
    fn times_are_read() {
        let s = |t: &str| when(t).map(|t| t.duration_since(SystemTime::UNIX_EPOCH).unwrap().as_secs());
        assert_eq!([s("1970-01-01T00:00:00Z"), s("2024-02-29T12:00:00.500Z"), s("2026-12-31T12:40:00+00:00"), s("2026-12-31T18:10:00+05:30")], [Some(0), Some(1_709_208_000), Some(1_798_720_800), Some(1_798_720_800)]);
        assert_eq!([s(""), s("soon"), s("2026-12-31")], [None, None, None]);
    }
    #[test]
    fn the_cache_lasts_as_long_as_it_was_made_for() {
        let t = SystemTime::now();
        let c = |v, was: Option<u64>| cache_of(&v, t, was.map(Duration::from_secs)).map(|c| (c.keeps.as_secs(), c.tokens));
        assert_eq!(c(json!({"input_tokens":2,"cache_read_input_tokens":10,"cache_creation_input_tokens":5,"cache_creation":{"ephemeral_1h_input_tokens":5,"ephemeral_5m_input_tokens":0}}), None), Some((3600, 17)));
        assert_eq!(c(json!({"cache_creation_input_tokens":5,"cache_creation":{"ephemeral_5m_input_tokens":5}}), Some(3600)), Some((300, 5)));
        // Only read, so for as long as before.
        assert_eq!(c(json!({"cache_read_input_tokens":9}), Some(3600)), Some((3600, 9)));
        assert_eq!(c(json!({"input_tokens":9}), Some(3600)), None);
    }
}
