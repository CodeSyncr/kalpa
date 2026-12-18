//! kalpa-calendar, Calendar: a month view with events, kept as an iCalendar
//! file (~/.local/share/kalpa/calendar.ics) that other calendars can read.

use chrono::{Datelike, Duration, Local, NaiveDate, NaiveTime};
use kalpa_shell::{store, CalendarWindow, DayCell, EventChip, WeekRow};
use slint::{Color, ComponentHandle, ModelRc, VecModel};
use std::{cell::RefCell, path::PathBuf, rc::Rc};

const PALETTE: [u32; 6] = [0x2F6B4F, 0x5B8EC4, 0xB9603D, 0xD99A2B, 0x6B4E8C, 0x5F6B73];

#[derive(Clone, Copy, PartialEq, Debug, Default)]
enum Repeat {
    #[default]
    Never,
    Daily,
    Weekly,
    Monthly,
    Yearly,
}

#[derive(Clone, Debug, Default, PartialEq)]
struct Event {
    uid: String,
    title: String,
    date: NaiveDate,
    all_day: bool,
    start: NaiveTime,
    end: NaiveTime,
    paint: usize,
    repeat: Repeat,
    notes: String,
}

impl Event {
    fn on(&self, d: NaiveDate) -> bool {
        if d < self.date {
            return false;
        }
        match self.repeat {
            Repeat::Never => d == self.date,
            Repeat::Daily => true,
            Repeat::Weekly => d.weekday() == self.date.weekday(),
            Repeat::Monthly => d.day() == self.date.day(),
            Repeat::Yearly => d.day() == self.date.day() && d.month() == self.date.month(),
        }
    }

    fn time_text(&self) -> String {
        if self.all_day {
            "All day".into()
        } else {
            format!("{} – {}", self.start.format("%-I:%M %p"), self.end.format("%-I:%M %p"))
        }
    }
}

fn path() -> PathBuf {
    store::data_dir().join("calendar.ics")
}

fn esc(s: &str) -> String {
    s.replace('\\', "\\\\").replace(';', "\\;").replace(',', "\\,").replace('\n', "\\n")
}

fn unesc(s: &str) -> String {
    let mut out = String::new();
    let mut it = s.chars();
    while let Some(c) = it.next() {
        if c == '\\' {
            match it.next() {
                Some('n' | 'N') => out.push('\n'),
                Some(o) => out.push(o),
                None => {}
            }
        } else {
            out.push(c);
        }
    }
    out
}

fn to_ics(events: &[Event]) -> String {
    let mut s = String::from("BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//Kalpa//Calendar//EN\r\n");
    for e in events {
        s.push_str("BEGIN:VEVENT\r\n");
        s.push_str(&format!("UID:{}\r\n", e.uid));
        s.push_str(&format!("SUMMARY:{}\r\n", esc(&e.title)));
        if e.all_day {
            s.push_str(&format!("DTSTART;VALUE=DATE:{}\r\n", e.date.format("%Y%m%d")));
            s.push_str(&format!("DTEND;VALUE=DATE:{}\r\n", (e.date + Duration::days(1)).format("%Y%m%d")));
        } else {
            s.push_str(&format!("DTSTART:{}T{}\r\n", e.date.format("%Y%m%d"), e.start.format("%H%M%S")));
            s.push_str(&format!("DTEND:{}T{}\r\n", e.date.format("%Y%m%d"), e.end.format("%H%M%S")));
        }
        let freq = match e.repeat {
            Repeat::Never => None,
            Repeat::Daily => Some("DAILY"),
            Repeat::Weekly => Some("WEEKLY"),
            Repeat::Monthly => Some("MONTHLY"),
            Repeat::Yearly => Some("YEARLY"),
        };
        if let Some(f) = freq {
            s.push_str(&format!("RRULE:FREQ={f}\r\n"));
        }
        if !e.notes.is_empty() {
            s.push_str(&format!("DESCRIPTION:{}\r\n", esc(&e.notes)));
        }
        s.push_str(&format!("X-KALPA-COLOUR:{}\r\n", e.paint));
        s.push_str("END:VEVENT\r\n");
    }
    s.push_str("END:VCALENDAR\r\n");
    s
}

fn from_ics(text: &str) -> Vec<Event> {
    // Unfold continuation lines first (RFC 5545: a line starting with a space).
    let mut lines: Vec<String> = Vec::new();
    for l in text.lines() {
        if let Some(rest) = l.strip_prefix(' ').or_else(|| l.strip_prefix('\t')) {
            if let Some(last) = lines.last_mut() {
                last.push_str(rest);
                continue;
            }
        }
        lines.push(l.trim_end_matches('\r').to_string());
    }
    let mut out = Vec::new();
    let mut cur: Option<Event> = None;
    for l in lines {
        if l == "BEGIN:VEVENT" {
            cur = Some(Event { start: NaiveTime::from_hms_opt(9, 0, 0).unwrap(), end: NaiveTime::from_hms_opt(10, 0, 0).unwrap(), ..Default::default() });
            continue;
        }
        if l == "END:VEVENT" {
            if let Some(e) = cur.take() {
                if e.date != NaiveDate::default() {
                    out.push(e);
                }
            }
            continue;
        }
        let Some(e) = cur.as_mut() else { continue };
        let Some((key, val)) = l.split_once(':') else { continue };
        let name = key.split(';').next().unwrap_or(key);
        match name {
            "UID" => e.uid = val.into(),
            "SUMMARY" => e.title = unesc(val),
            "DESCRIPTION" => e.notes = unesc(val),
            "X-KALPA-COLOUR" => e.paint = val.parse().unwrap_or(0).min(PALETTE.len() - 1),
            "RRULE" => {
                e.repeat = match val.split(';').find_map(|p| p.strip_prefix("FREQ=")) {
                    Some("DAILY") => Repeat::Daily,
                    Some("WEEKLY") => Repeat::Weekly,
                    Some("MONTHLY") => Repeat::Monthly,
                    Some("YEARLY") => Repeat::Yearly,
                    _ => Repeat::Never,
                }
            }
            "DTSTART" | "DTEND" => {
                let v = val.trim_end_matches('Z');
                let date = NaiveDate::parse_from_str(&v[..v.len().min(8)], "%Y%m%d").ok();
                let time = v.split_once('T').and_then(|(_, t)| NaiveTime::parse_from_str(&t[..t.len().min(6)], "%H%M%S").ok());
                if name == "DTSTART" {
                    if let Some(d) = date {
                        e.date = d;
                    }
                    match time {
                        Some(t) => e.start = t,
                        None => e.all_day = true,
                    }
                } else if let Some(t) = time {
                    e.end = t;
                }
            }
            _ => {}
        }
    }
    out
}

struct State {
    events: Vec<Event>,
    month: NaiveDate,
    day: NaiveDate,
    edit: Option<usize>,
    draft: Event,
}

fn paint(i: usize) -> Color {
    Color::from_rgb_u8((PALETTE[i] >> 16) as u8, (PALETTE[i] >> 8) as u8, PALETTE[i] as u8)
}

fn chips(st: &State, d: NaiveDate) -> Vec<EventChip> {
    let mut v: Vec<(usize, &Event)> = st.events.iter().enumerate().filter(|(_, e)| e.on(d)).collect();
    v.sort_by_key(|(_, e)| (!e.all_day, e.start));
    v.into_iter()
        .map(|(i, e)| EventChip { title: e.title.clone().into(), time: e.time_text().into(), paint: paint(e.paint), index: i as i32, notes: e.notes.clone().into() })
        .collect()
}

fn refresh(ui: &CalendarWindow, st: &State) {
    let first = st.month.with_day(1).unwrap();
    ui.set_month_title(first.format("%B %Y").to_string().into());
    let start = first - Duration::days(first.weekday().num_days_from_monday() as i64);
    let today = Local::now().date_naive();
    let mut weeks = Vec::new();
    for w in 0..6 {
        let mut days = Vec::new();
        for k in 0..7 {
            let d = start + Duration::days(w * 7 + k);
            let all = chips(st, d);
            let more = all.len().saturating_sub(3) as i32;
            days.push(DayCell {
                day: d.day().to_string().into(),
                key: d.format("%Y-%m-%d").to_string().into(),
                in_month: d.month() == first.month(),
                today: d == today,
                selected: d == st.day,
                events: ModelRc::new(VecModel::from(all.into_iter().take(3).collect::<Vec<_>>())),
                more,
            });
        }
        weeks.push(WeekRow { days: ModelRc::new(VecModel::from(days)) });
    }
    ui.set_weeks(ModelRc::new(VecModel::from(weeks)));
    ui.set_day_name(if st.day == today { "Today".to_string() } else { st.day.format("%A").to_string() }.into());
    ui.set_day_date(st.day.format("%-d %B").to_string().into());
    ui.set_day_events(ModelRc::new(VecModel::from(chips(st, st.day))));
    ui.set_edit_new(st.edit.is_none());
    ui.set_edit_start(st.draft.start.format("%-I:%M %p").to_string().into());
    ui.set_edit_end(st.draft.end.format("%-I:%M %p").to_string().into());
    ui.set_edit_paint(st.draft.paint as i32);
}

fn secs(t: NaiveTime) -> i32 {
    chrono::Timelike::num_seconds_from_midnight(&t) as i32
}

/// `t` moved by `quarters` quarter-hours, around the clock.
fn step(t: NaiveTime, quarters: i32) -> NaiveTime {
    let m = (secs(t) / 60 + quarters * 15).rem_euclid(24 * 60);
    NaiveTime::from_hms_opt((m / 60) as u32, (m % 60) as u32, 0).unwrap()
}

fn main() {
    if std::env::args().any(|a| a == "--version") {
        println!("kalpa-calendar {}", env!("CARGO_PKG_VERSION"));
        return;
    }
    if let Err(e) = run() {
        eprintln!("kalpa-calendar: {e}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let ui = CalendarWindow::new()?;
    slint::set_xdg_app_id("org.kalpa.calendar")?;
    ui.set_palette(ModelRc::new(VecModel::from((0..PALETTE.len()).map(paint).collect::<Vec<_>>())));
    let today = Local::now().date_naive();
    let events = std::fs::read_to_string(path()).map(|t| from_ics(&t)).unwrap_or_default();
    let st = Rc::new(RefCell::new(State { events, month: today, day: today, edit: None, draft: Event::default() }));
    refresh(&ui, &st.borrow());

    let save = {
        let st = st.clone();
        Rc::new(move || {
            let _ = store::write_atomic(&path(), to_ics(&st.borrow().events).as_bytes());
        })
    };

    macro_rules! on {
        ($cb:ident, |$s:ident, $u:ident $(, $a:ident)*| $body:block) => {{
            let (h, st) = (ui.as_weak(), st.clone());
            ui.$cb(move |$($a),*| {
                let Some($u) = h.upgrade() else { return };
                {
                    let mut $s = st.borrow_mut();
                    $body
                }
                refresh(&$u, &st.borrow());
            });
        }};
    }
    let shift = |d: NaiveDate, months: i32| {
        let m0 = d.year() * 12 + d.month0() as i32 + months;
        NaiveDate::from_ymd_opt(m0.div_euclid(12), m0.rem_euclid(12) as u32 + 1, 1).unwrap()
    };
    on!(on_prev, |s, _u| {
        s.month = shift(s.month, -1);
    });
    on!(on_next, |s, _u| {
        s.month = shift(s.month, 1);
    });
    on!(on_today, |s, _u| {
        let t = Local::now().date_naive();
        s.month = t;
        s.day = t;
    });
    on!(on_pick, |s, _u, key| {
        if let Ok(d) = NaiveDate::parse_from_str(&key, "%Y-%m-%d") {
            s.day = d;
            if d.month() != s.month.month() || d.year() != s.month.year() {
                s.month = d;
            }
        }
    });
    on!(on_new_event, |s, u| {
        let now = Local::now().time();
        let start = step(NaiveTime::from_hms_opt(chrono::Timelike::hour(&now), 0, 0).unwrap(), 4);
        s.draft = Event { date: s.day, start, end: step(start, 4), ..Default::default() };
        s.edit = None;
        u.set_edit_title("".into());
        u.set_edit_notes("".into());
        u.set_edit_all_day(false);
        u.set_edit_repeat(0);
        u.set_editing(true);
    });
    on!(on_edit_event, |s, u, i| {
        if let Some(e) = s.events.get(i as usize).cloned() {
            u.set_edit_title(e.title.clone().into());
            u.set_edit_notes(e.notes.clone().into());
            u.set_edit_all_day(e.all_day);
            u.set_edit_repeat(e.repeat as i32);
            s.draft = e;
            s.edit = Some(i as usize);
            u.set_editing(true);
        }
    });
    on!(on_start_step, |s, _u, d| {
        let len = secs(s.draft.end) - secs(s.draft.start);
        s.draft.start = step(s.draft.start, d);
        // Moving the start moves the end with it.
        s.draft.end = step(s.draft.start, (len.max(15 * 60)) / (15 * 60));
    });
    on!(on_end_step, |s, _u, d| {
        let e = step(s.draft.end, d);
        if e > s.draft.start {
            s.draft.end = e;
        }
    });
    on!(on_paint, |s, _u, i| {
        s.draft.paint = (i as usize).min(PALETTE.len() - 1);
    });
    {
        let (h, st, save) = (ui.as_weak(), st.clone(), save.clone());
        ui.on_save(move || {
            let Some(u) = h.upgrade() else { return };
            {
                let mut s = st.borrow_mut();
                let mut e = s.draft.clone();
                e.title = u.get_edit_title().trim().to_string();
                if e.title.is_empty() {
                    e.title = "New event".into();
                }
                e.notes = u.get_edit_notes().to_string();
                e.all_day = u.get_edit_all_day();
                e.repeat = [Repeat::Never, Repeat::Daily, Repeat::Weekly, Repeat::Monthly, Repeat::Yearly][u.get_edit_repeat().clamp(0, 4) as usize];
                match s.edit {
                    Some(i) if i < s.events.len() => s.events[i] = e,
                    _ => {
                        e.uid = format!("{}@kalpa", chrono::Utc::now().timestamp_nanos_opt().unwrap_or(0));
                        s.events.push(e);
                    }
                }
            }
            save();
            u.set_editing(false);
            refresh(&u, &st.borrow());
        });
    }
    {
        let (h, st, save) = (ui.as_weak(), st.clone(), save.clone());
        ui.on_delete(move || {
            let Some(u) = h.upgrade() else { return };
            {
                let mut s = st.borrow_mut();
                if let Some(i) = s.edit.take() {
                    if i < s.events.len() {
                        s.events.remove(i);
                    }
                }
            }
            save();
            u.set_editing(false);
            refresh(&u, &st.borrow());
        });
    }
    kalpa_shell::wire_chrome!(ui);
    ui.on_win_close(|| {
        let _ = slint::quit_event_loop();
    });
    ui.run()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev() -> Event {
        Event {
            uid: "1@kalpa".into(),
            title: "Dinner, with Asha; 8pm".into(),
            date: NaiveDate::from_ymd_opt(2026, 12, 15).unwrap(),
            all_day: false,
            start: NaiveTime::from_hms_opt(20, 0, 0).unwrap(),
            end: NaiveTime::from_hms_opt(21, 30, 0).unwrap(),
            paint: 2,
            repeat: Repeat::Weekly,
            notes: "Bring\nsweets".into(),
        }
    }

    #[test]
    fn ics_round_trip() {
        let e = ev();
        let back = from_ics(&to_ics(std::slice::from_ref(&e)));
        assert_eq!(back, vec![e]);
        let mut a = ev();
        a.all_day = true;
        a.start = NaiveTime::from_hms_opt(9, 0, 0).unwrap();
        a.end = NaiveTime::from_hms_opt(10, 0, 0).unwrap();
        assert_eq!(from_ics(&to_ics(std::slice::from_ref(&a))), vec![a]);
    }

    #[test]
    fn repeats() {
        let e = ev();
        let d = |m, day| NaiveDate::from_ymd_opt(2026, m, day).unwrap();
        assert!(e.on(d(12, 15)));
        assert!(e.on(d(12, 22)), "a week later");
        assert!(!e.on(d(12, 16)));
        assert!(!e.on(d(12, 8)), "not before it starts");
    }
}
