//! Clock's saved world clocks and alarms (~/.config/kalpa/clock.json), the
//! check the shell runs to ring alarms when Clock is closed, and the chime.

use chrono::{Datelike, Local, Timelike};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Alarm {
    pub id: u64,
    pub hour: u32,
    pub minute: u32,
    pub label: String,
    /// Monday first. None set: rings once, then turns itself off.
    pub days: [bool; 7],
    pub enabled: bool,
    /// "2026-12-15T07:30": the minute it last rang, so it rings once.
    #[serde(default)]
    pub rang: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ClockData {
    /// IANA zone names ("Asia/Tokyo").
    pub cities: Vec<String>,
    pub alarms: Vec<Alarm>,
}

pub fn path() -> PathBuf {
    crate::store::config_dir().join("clock.json")
}

pub fn load() -> ClockData {
    crate::store::load(&path())
}

pub fn save(d: &ClockData) {
    let _ = crate::store::save(&path(), d);
}

/// Alarms due this minute that haven't rung yet; marks them rung (and turns
/// one-off alarms off) and saves. The shell calls this every few seconds.
pub fn take_due() -> Vec<Alarm> {
    let now = Local::now();
    let key = now.format("%Y-%m-%dT%H:%M").to_string();
    let wd = now.weekday().num_days_from_monday() as usize;
    let mut d = load();
    let mut due = Vec::new();
    for a in &mut d.alarms {
        let today = a.days.iter().all(|x| !x) || a.days[wd];
        if a.enabled && today && a.hour == now.hour() && a.minute == now.minute() && a.rang != key {
            a.rang = key.clone();
            if a.days.iter().all(|x| !x) {
                a.enabled = false;
            }
            due.push(a.clone());
        }
    }
    if !due.is_empty() {
        save(&d);
    }
    due
}

/// "7:30 AM".
pub fn hm12(h: u32, m: u32) -> String {
    let (h12, ap) = match h {
        0 => (12, "AM"),
        1..=11 => (h, "AM"),
        12 => (12, "PM"),
        _ => (h - 12, "PM"),
    };
    format!("{h12}:{m:02} {ap}")
}

/// "Every day", "Weekdays", "Mon, Wed", "Once".
pub fn days_text(days: &[bool; 7]) -> String {
    const N: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
    match days {
        [false, false, false, false, false, false, false] => "Once".into(),
        [true, true, true, true, true, true, true] => "Every day".into(),
        [true, true, true, true, true, false, false] => "Weekdays".into(),
        [false, false, false, false, false, true, true] => "Weekends".into(),
        _ => days.iter().zip(N).filter(|(on, _)| **on).map(|(_, n)| n).collect::<Vec<_>>().join(", "),
    }
}

/// Writes Kalpa's chime (two soft bells) as a WAV, once, and returns its path.
pub fn chime() -> PathBuf {
    let p = std::env::temp_dir().join("kalpa-chime.wav");
    if p.exists() {
        return p;
    }
    let rate = 48_000u32;
    let n = rate as usize * 2;
    let mut pcm = Vec::with_capacity(n * 2);
    for i in 0..n {
        let t = i as f64 / rate as f64;
        let bell = |f: f64, start: f64| {
            if t < start {
                return 0.0;
            }
            let u = t - start;
            (2.0 * std::f64::consts::PI * f * u).sin() * (-u * 3.2).exp() + 0.3 * (2.0 * std::f64::consts::PI * f * 2.0 * u).sin() * (-u * 5.0).exp()
        };
        let s = 0.32 * (bell(784.0, 0.0) + bell(1046.5, 0.32));
        pcm.extend_from_slice(&((s.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes());
    }
    let mut w = Vec::with_capacity(44 + pcm.len());
    w.extend_from_slice(b"RIFF");
    w.extend_from_slice(&(36 + pcm.len() as u32).to_le_bytes());
    w.extend_from_slice(b"WAVEfmt ");
    w.extend_from_slice(&16u32.to_le_bytes());
    w.extend_from_slice(&1u16.to_le_bytes());
    w.extend_from_slice(&1u16.to_le_bytes());
    w.extend_from_slice(&rate.to_le_bytes());
    w.extend_from_slice(&(rate * 2).to_le_bytes());
    w.extend_from_slice(&2u16.to_le_bytes());
    w.extend_from_slice(&16u16.to_le_bytes());
    w.extend_from_slice(b"data");
    w.extend_from_slice(&(pcm.len() as u32).to_le_bytes());
    w.extend_from_slice(&pcm);
    let _ = std::fs::write(&p, w);
    p
}

/// Plays the chime once, without waiting.
pub fn ring_once() {
    let p = chime();
    let q = crate::platform::quote(&p.to_string_lossy());
    crate::platform::spawn(&format!("sh -c {}", crate::platform::quote(&format!("pw-play {q} 2>/dev/null || aplay -q {q}"))));
}

/// Cities for the world clock: name, country, zone.
pub const CITIES: &[(&str, &str, &str)] = &[
    ("Abu Dhabi", "UAE", "Asia/Dubai"),
    ("Accra", "Ghana", "Africa/Accra"),
    ("Addis Ababa", "Ethiopia", "Africa/Addis_Ababa"),
    ("Ahmedabad", "India", "Asia/Kolkata"),
    ("Amsterdam", "Netherlands", "Europe/Amsterdam"),
    ("Anchorage", "USA", "America/Anchorage"),
    ("Athens", "Greece", "Europe/Athens"),
    ("Auckland", "New Zealand", "Pacific/Auckland"),
    ("Bangkok", "Thailand", "Asia/Bangkok"),
    ("Beijing", "China", "Asia/Shanghai"),
    ("Bengaluru", "India", "Asia/Kolkata"),
    ("Berlin", "Germany", "Europe/Berlin"),
    ("Bogotá", "Colombia", "America/Bogota"),
    ("Buenos Aires", "Argentina", "America/Argentina/Buenos_Aires"),
    ("Cairo", "Egypt", "Africa/Cairo"),
    ("Cape Town", "South Africa", "Africa/Johannesburg"),
    ("Chennai", "India", "Asia/Kolkata"),
    ("Chicago", "USA", "America/Chicago"),
    ("Colombo", "Sri Lanka", "Asia/Colombo"),
    ("Delhi", "India", "Asia/Kolkata"),
    ("Denver", "USA", "America/Denver"),
    ("Dhaka", "Bangladesh", "Asia/Dhaka"),
    ("Doha", "Qatar", "Asia/Qatar"),
    ("Dubai", "UAE", "Asia/Dubai"),
    ("Dublin", "Ireland", "Europe/Dublin"),
    ("Hanoi", "Vietnam", "Asia/Ho_Chi_Minh"),
    ("Helsinki", "Finland", "Europe/Helsinki"),
    ("Hong Kong", "China", "Asia/Hong_Kong"),
    ("Honolulu", "USA", "Pacific/Honolulu"),
    ("Hyderabad", "India", "Asia/Kolkata"),
    ("Istanbul", "Türkiye", "Europe/Istanbul"),
    ("Jakarta", "Indonesia", "Asia/Jakarta"),
    ("Johannesburg", "South Africa", "Africa/Johannesburg"),
    ("Kabul", "Afghanistan", "Asia/Kabul"),
    ("Karachi", "Pakistan", "Asia/Karachi"),
    ("Kathmandu", "Nepal", "Asia/Kathmandu"),
    ("Kolkata", "India", "Asia/Kolkata"),
    ("Kuala Lumpur", "Malaysia", "Asia/Kuala_Lumpur"),
    ("Lagos", "Nigeria", "Africa/Lagos"),
    ("Lima", "Peru", "America/Lima"),
    ("Lisbon", "Portugal", "Europe/Lisbon"),
    ("London", "UK", "Europe/London"),
    ("Los Angeles", "USA", "America/Los_Angeles"),
    ("Madrid", "Spain", "Europe/Madrid"),
    ("Manila", "Philippines", "Asia/Manila"),
    ("Melbourne", "Australia", "Australia/Melbourne"),
    ("Mexico City", "Mexico", "America/Mexico_City"),
    ("Moscow", "Russia", "Europe/Moscow"),
    ("Mumbai", "India", "Asia/Kolkata"),
    ("Nairobi", "Kenya", "Africa/Nairobi"),
    ("New York", "USA", "America/New_York"),
    ("Oslo", "Norway", "Europe/Oslo"),
    ("Paris", "France", "Europe/Paris"),
    ("Perth", "Australia", "Australia/Perth"),
    ("Prague", "Czechia", "Europe/Prague"),
    ("Pune", "India", "Asia/Kolkata"),
    ("Reykjavík", "Iceland", "Atlantic/Reykjavik"),
    ("Riyadh", "Saudi Arabia", "Asia/Riyadh"),
    ("Rome", "Italy", "Europe/Rome"),
    ("San Francisco", "USA", "America/Los_Angeles"),
    ("Santiago", "Chile", "America/Santiago"),
    ("São Paulo", "Brazil", "America/Sao_Paulo"),
    ("Seattle", "USA", "America/Los_Angeles"),
    ("Seoul", "South Korea", "Asia/Seoul"),
    ("Shanghai", "China", "Asia/Shanghai"),
    ("Singapore", "Singapore", "Asia/Singapore"),
    ("Stockholm", "Sweden", "Europe/Stockholm"),
    ("Sydney", "Australia", "Australia/Sydney"),
    ("Taipei", "Taiwan", "Asia/Taipei"),
    ("Tehran", "Iran", "Asia/Tehran"),
    ("Tokyo", "Japan", "Asia/Tokyo"),
    ("Toronto", "Canada", "America/Toronto"),
    ("Vancouver", "Canada", "America/Vancouver"),
    ("Vienna", "Austria", "Europe/Vienna"),
    ("Warsaw", "Poland", "Europe/Warsaw"),
    ("Washington", "USA", "America/New_York"),
    ("Zürich", "Switzerland", "Europe/Zurich"),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn day_names() {
        assert_eq!(days_text(&[true; 7]), "Every day");
        assert_eq!(days_text(&[true, true, true, true, true, false, false]), "Weekdays");
        assert_eq!(days_text(&[true, false, true, false, false, false, false]), "Mon, Wed");
        assert_eq!(days_text(&[false; 7]), "Once");
    }

    #[test]
    fn twelve_hour() {
        assert_eq!(hm12(0, 5), "12:05 AM");
        assert_eq!(hm12(12, 0), "12:00 PM");
        assert_eq!(hm12(19, 30), "7:30 PM");
    }

    #[test]
    fn every_city_has_a_real_zone() {
        for (c, _, z) in CITIES {
            assert!(z.parse::<chrono_tz::Tz>().is_ok(), "{c}: {z}");
        }
    }
}
