//! kalpa-clock, Clock: world clock, alarms, stopwatch and timer.
//! `kalpa-clock --ring ID` is the ringing alarm (the shell starts it).

use chrono::{Local, Offset, Utc};
use chrono_tz::Tz;
use kalpa_shell::{
    clockdata::{self, Alarm, ClockData, CITIES},
    sysinfo, AlarmRow, CityRow, ClockWindow, LapRow, RingWindow,
};
use slint::{ComponentHandle, ModelRc, Timer, TimerMode, VecModel};
use std::{
    cell::RefCell,
    rc::Rc,
    time::{Duration, Instant},
};

#[derive(Default)]
struct Stopwatch {
    started: Option<Instant>,
    banked: Duration,
    laps: Vec<Duration>,
}

impl Stopwatch {
    fn elapsed(&self) -> Duration {
        self.banked + self.started.map(|s| s.elapsed()).unwrap_or_default()
    }
}

#[derive(Default)]
struct CountDown {
    set: [i32; 3],
    total: Duration,
    left: Duration,
    running_since: Option<Instant>,
    active: bool,
    done: bool,
    rang: bool,
}

impl CountDown {
    fn remaining(&self) -> Duration {
        self.left.saturating_sub(self.running_since.map(|s| s.elapsed()).unwrap_or_default())
    }
}

struct State {
    data: ClockData,
    matches: Vec<(String, String)>,
    edit: Option<usize>,
    draft: Alarm,
    sw: Stopwatch,
    tm: CountDown,
}

fn sw_text(d: Duration) -> String {
    let cs = d.as_millis() / 10;
    let (m, s, c) = (cs / 6000, (cs / 100) % 60, cs % 100);
    if m >= 60 {
        format!("{}:{:02}:{s:02}.{c:02}", m / 60, m % 60)
    } else {
        format!("{m:02}:{s:02}.{c:02}")
    }
}

fn hms(d: Duration) -> String {
    let s = d.as_secs() + u64::from(d.subsec_nanos() > 0);
    let (h, m, s) = (s / 3600, (s / 60) % 60, s % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m:02}:{s:02}")
    }
}

fn city_name(zone: &str) -> (String, String) {
    CITIES
        .iter()
        .find(|(_, _, z)| *z == zone)
        .map(|(n, c, _)| (n.to_string(), c.to_string()))
        .unwrap_or_else(|| (zone.rsplit('/').next().unwrap_or(zone).replace('_', " "), String::new()))
}

/// "Today, 30 min behind", "Tomorrow, 5 h 30 min ahead".
fn relative(tz: Tz) -> (String, String) {
    let now = Utc::now();
    let there = now.with_timezone(&tz);
    let here = now.with_timezone(&Local);
    let diff = there.offset().fix().local_minus_utc() - here.offset().fix().local_minus_utc();
    let day = match there.date_naive().signed_duration_since(here.date_naive()).num_days() {
        0 => "Today",
        1 => "Tomorrow",
        -1 => "Yesterday",
        _ => "",
    };
    let (h, m) = (diff.abs() / 3600, (diff.abs() / 60) % 60);
    let amount = match (h, m) {
        (0, 0) => String::new(),
        (0, m) => format!("{m} min"),
        (h, 0) => format!("{h} h"),
        (h, m) => format!("{h} h {m} min"),
    };
    let rel = if diff == 0 { "same time".into() } else { format!("{amount} {}", if diff > 0 { "ahead" } else { "behind" }) };
    let time = clockdata::hm12(chrono::Timelike::hour(&there), chrono::Timelike::minute(&there));
    (format!("{day}, {rel}"), time)
}

fn refresh(ui: &ClockWindow, st: &State) {
    let now = Local::now();
    ui.set_local_time(clockdata::hm12(chrono::Timelike::hour(&now), chrono::Timelike::minute(&now)).into());
    ui.set_local_seconds(format!("{:02}", chrono::Timelike::second(&now)).into());
    ui.set_local_date(now.format("%A, %-d %B %Y").to_string().into());
    ui.set_local_place(sysinfo::timezone_name().into());
    let rows: Vec<CityRow> = st
        .data
        .cities
        .iter()
        .filter_map(|z| {
            let tz: Tz = z.parse().ok()?;
            let (name, country) = city_name(z);
            let (rel, time) = relative(tz);
            Some(CityRow { name: name.into(), sub: format!("{rel}{}", if country.is_empty() { String::new() } else { format!(" · {country}") }).into(), time: time.into(), offset: "".into() })
        })
        .collect();
    ui.set_cities(ModelRc::new(VecModel::from(rows)));
    let m: Vec<CityRow> = st
        .matches
        .iter()
        .filter_map(|(label, z)| {
            let tz: Tz = z.parse().ok()?;
            Some(CityRow { name: label.into(), sub: "".into(), time: relative(tz).1.into(), offset: "".into() })
        })
        .collect();
    ui.set_matches(ModelRc::new(VecModel::from(m)));
    let a: Vec<AlarmRow> = st
        .data
        .alarms
        .iter()
        .enumerate()
        .map(|(i, a)| AlarmRow {
            index: i as i32,
            time: clockdata::hm12(a.hour, a.minute).into(),
            label: a.label.clone().into(),
            days: clockdata::days_text(&a.days).into(),
            enabled: a.enabled,
        })
        .collect();
    ui.set_alarms(ModelRc::new(VecModel::from(a)));
    ui.set_edit_new(st.edit.is_none());
    let (h12, ap) = match st.draft.hour {
        0 => (12, "AM"),
        h @ 1..=11 => (h, "AM"),
        12 => (12, "PM"),
        h => (h - 12, "PM"),
    };
    ui.set_edit_hour(format!("{h12} {ap}").into());
    ui.set_edit_minute(format!("{:02}", st.draft.minute).into());
    ui.set_edit_days(ModelRc::new(VecModel::from(st.draft.days.to_vec())));
    // Stopwatch
    let e = st.sw.elapsed();
    ui.set_sw_time(sw_text(e).into());
    ui.set_sw_running(st.sw.started.is_some());
    ui.set_sw_started(e > Duration::ZERO);
    let mut prev = Duration::ZERO;
    let mut laps: Vec<LapRow> = st
        .sw
        .laps
        .iter()
        .enumerate()
        .map(|(i, t)| {
            let r = LapRow { name: format!("Lap {}", i + 1).into(), split: sw_text(*t - prev).into(), total: sw_text(*t).into() };
            prev = *t;
            r
        })
        .collect();
    laps.reverse();
    ui.set_laps(ModelRc::new(VecModel::from(laps)));
    // Timer
    let tm = &st.tm;
    ui.set_tm_h(format!("{:02}", tm.set[0]).into());
    ui.set_tm_m(format!("{:02}", tm.set[1]).into());
    ui.set_tm_s(format!("{:02}", tm.set[2]).into());
    ui.set_tm_active(tm.active);
    ui.set_tm_running(tm.running_since.is_some());
    ui.set_tm_done(tm.done);
    let rem = tm.remaining();
    ui.set_tm_time(hms(rem).into());
    ui.set_tm_progress(if tm.total.is_zero() { 0.0 } else { rem.as_secs_f32() / tm.total.as_secs_f32() });
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--version") {
        println!("kalpa-clock {}", env!("CARGO_PKG_VERSION"));
        return;
    }
    let r = match args.iter().position(|a| a == "--ring") {
        Some(i) => ring(args.get(i + 1).and_then(|s| s.parse().ok()).unwrap_or(0)),
        None => run(),
    };
    if let Err(e) = r {
        eprintln!("kalpa-clock: {e}");
        std::process::exit(1);
    }
}

/// The ringing alarm: chimes every few seconds until Stop or Snooze, or two minutes.
fn ring(id: u64) -> Result<(), Box<dyn std::error::Error>> {
    let ui = RingWindow::new()?;
    slint::set_xdg_app_id("org.kalpa.clock")?;
    let alarm = clockdata::load().alarms.into_iter().find(|a| a.id == id).unwrap_or(Alarm { hour: 0, minute: 0, label: "Timer".into(), ..Default::default() });
    let now = Local::now();
    ui.set_time(clockdata::hm12(chrono::Timelike::hour(&now), chrono::Timelike::minute(&now)).into());
    ui.set_label(if alarm.label.is_empty() { "Alarm".into() } else { alarm.label.clone().into() });
    clockdata::ring_once();
    let started = Instant::now();
    let chimes = Timer::default();
    chimes.start(TimerMode::Repeated, Duration::from_secs(3), move || {
        if started.elapsed() > Duration::from_secs(120) {
            let _ = slint::quit_event_loop();
        } else {
            clockdata::ring_once();
        }
    });
    ui.on_stop(|| {
        let _ = slint::quit_event_loop();
    });
    ui.on_snooze(move || {
        // A one-off alarm nine minutes from now, with the same label.
        let mut d = clockdata::load();
        let t = Local::now() + chrono::Duration::minutes(9);
        d.alarms.push(Alarm {
            id: Utc::now().timestamp_millis() as u64,
            hour: chrono::Timelike::hour(&t),
            minute: chrono::Timelike::minute(&t),
            label: format!("{} (snoozed)", if alarm.label.is_empty() { "Alarm" } else { alarm.label.trim_end_matches(" (snoozed)") }),
            days: [false; 7],
            enabled: true,
            rang: String::new(),
        });
        clockdata::save(&d);
        let _ = slint::quit_event_loop();
    });
    ui.run()?;
    Ok(())
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let ui = ClockWindow::new()?;
    slint::set_xdg_app_id("org.kalpa.clock")?;
    let mut data = clockdata::load();
    if data.cities.is_empty() && !clockdata::path().exists() {
        data.cities = vec!["Europe/London".into(), "America/New_York".into(), "Asia/Tokyo".into()];
    }
    let st = Rc::new(RefCell::new(State {
        data,
        matches: Vec::new(),
        edit: None,
        draft: Alarm { hour: 7, minute: 0, enabled: true, ..Default::default() },
        sw: Stopwatch::default(),
        tm: CountDown { set: [0, 5, 0], ..Default::default() },
    }));
    if std::env::args().any(|a| a == "--timer") {
        ui.set_tab(3);
    }
    refresh(&ui, &st.borrow());

    let tick = Timer::default();
    {
        let (h, st) = (ui.as_weak(), st.clone());
        tick.start(TimerMode::Repeated, Duration::from_millis(40), move || {
            let Some(ui) = h.upgrade() else { return };
            let mut s = st.borrow_mut();
            if s.tm.active && !s.tm.done && s.tm.running_since.is_some() && s.tm.remaining().is_zero() {
                s.tm.done = true;
                s.tm.running_since = None;
                s.tm.left = Duration::ZERO;
            }
            if s.tm.done && !s.tm.rang {
                s.tm.rang = true;
                clockdata::ring_once();
            }
            refresh(&ui, &s);
        });
    }
    let save = {
        let st = st.clone();
        move || clockdata::save(&st.borrow().data)
    };
    let save = Rc::new(save);

    macro_rules! on {
        ($cb:ident, |$s:ident, $u:ident $(, $a:ident)*| $body:block) => {{
            let (h, st, save) = (ui.as_weak(), st.clone(), save.clone());
            ui.$cb(move |$($a),*| {
                let Some($u) = h.upgrade() else { return };
                {
                    let mut $s = st.borrow_mut();
                    $body
                }
                save();
                refresh(&$u, &st.borrow());
            });
        }};
    }

    on!(on_search, |s, _u, q| {
        let q = q.trim().to_lowercase();
        s.matches = if q.is_empty() {
            Vec::new()
        } else {
            CITIES
                .iter()
                .filter(|(n, c, _)| n.to_lowercase().contains(&q) || c.to_lowercase().starts_with(&q))
                .take(6)
                .map(|(n, c, z)| (format!("{n}, {c}"), z.to_string()))
                .collect()
        };
    });
    on!(on_add_city, |s, u, i| {
        if let Some((_, z)) = s.matches.get(i as usize).cloned() {
            if !s.data.cities.contains(&z) {
                s.data.cities.push(z);
            }
        }
        s.matches.clear();
        u.set_query("".into());
    });
    on!(on_remove_city, |s, _u, i| {
        if (i as usize) < s.data.cities.len() {
            s.data.cities.remove(i as usize);
        }
    });
    on!(on_new_alarm, |s, u| {
        s.edit = None;
        s.draft = Alarm { hour: 7, minute: 0, enabled: true, ..Default::default() };
        u.set_edit_label("".into());
        u.set_editing(true);
    });
    on!(on_edit_alarm, |s, u, i| {
        if let Some(a) = s.data.alarms.get(i as usize).cloned() {
            u.set_edit_label(a.label.clone().into());
            s.draft = a;
            s.edit = Some(i as usize);
            u.set_editing(true);
        }
    });
    on!(on_toggle_alarm, |s, _u, i, on| {
        if let Some(a) = s.data.alarms.get_mut(i as usize) {
            a.enabled = on;
        }
    });
    on!(on_hour_step, |s, _u, d| {
        s.draft.hour = ((s.draft.hour as i32 + d).rem_euclid(24)) as u32;
    });
    on!(on_minute_step, |s, _u, d| {
        s.draft.minute = ((s.draft.minute as i32 + d * 5).rem_euclid(60)) as u32;
    });
    on!(on_day_toggle, |s, _u, i| {
        if let Some(d) = s.draft.days.get_mut(i as usize) {
            *d = !*d;
        }
    });
    on!(on_save_alarm, |s, u| {
        let mut a = s.draft.clone();
        a.label = u.get_edit_label().to_string();
        a.enabled = true;
        a.rang.clear();
        match s.edit {
            Some(i) if i < s.data.alarms.len() => s.data.alarms[i] = a,
            _ => {
                a.id = Utc::now().timestamp_millis() as u64;
                s.data.alarms.push(a);
            }
        }
        s.data.alarms.sort_by_key(|a| (a.hour, a.minute));
        u.set_editing(false);
    });
    on!(on_delete_alarm, |s, u| {
        if let Some(i) = s.edit.take() {
            if i < s.data.alarms.len() {
                s.data.alarms.remove(i);
            }
        }
        u.set_editing(false);
    });
    on!(on_sw_start_stop, |s, _u| {
        match s.sw.started.take() {
            Some(t) => s.sw.banked += t.elapsed(),
            None => s.sw.started = Some(Instant::now()),
        }
    });
    on!(on_sw_lap_reset, |s, _u| {
        if s.sw.started.is_some() {
            let e = s.sw.elapsed();
            s.sw.laps.push(e);
        } else {
            s.sw = Stopwatch::default();
        }
    });
    on!(on_tm_step, |s, _u, unit, d| {
        let (max, i) = (if unit == 0 { 24 } else { 60 }, unit as usize);
        if let Some(v) = s.tm.set.get_mut(i) {
            *v = (*v + d).rem_euclid(max);
        }
    });
    on!(on_tm_preset, |s, _u, min| {
        s.tm.set = [0, min, 0];
    });
    on!(on_tm_start_pause, |s, _u| {
        let tm = &mut s.tm;
        if !tm.active {
            let secs = tm.set[0] as u64 * 3600 + tm.set[1] as u64 * 60 + tm.set[2] as u64;
            if secs > 0 {
                tm.total = Duration::from_secs(secs);
                tm.left = tm.total;
                tm.active = true;
                tm.done = false;
                tm.rang = false;
                tm.running_since = Some(Instant::now());
            }
        } else if let Some(t) = tm.running_since.take() {
            tm.left = tm.left.saturating_sub(t.elapsed());
        } else {
            tm.running_since = Some(Instant::now());
        }
    });
    on!(on_tm_cancel, |s, _u| {
        let set = s.tm.set;
        s.tm = CountDown { set, ..Default::default() };
    });
    kalpa_shell::wire_chrome!(ui);
    ui.on_win_close(|| {
        let _ = slint::quit_event_loop();
    });
    ui.run()?;
    Ok(())
}
