//! Apps the library offers before they are installed (ADR-0045): Steam has a
//! tile from the first start, and downloads when it is pressed. `kalpa-get`
//! does the work; this is what it says, and what a press on the tile does.
//!
//!   kalpa-get list          a line per app: id, name, "installed" or
//!                           "available", and an icon's path, with tabs between
//!   kalpa-get install ID    "progress N" lines, then "done" or "failed WHY"
//!
//! Stopping `kalpa-get install` keeps what it has downloaded.

use std::path::PathBuf;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Stage {
    Available,
    /// Behind another download.
    Waiting,
    Getting(u8),
    Paused(u8),
    Installed,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct App {
    pub id: String,
    pub name: String,
    pub icon: Option<PathBuf>,
    pub stage: Stage,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Said {
    Progress(u8),
    Done,
    Failed(String),
}

/// An app's id goes on a command line, so nothing but an app id will do.
fn valid(id: &str) -> bool {
    id.contains('.') && !id.starts_with(['-', '.']) && id.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
}

pub fn list(text: &str) -> Vec<App> {
    text.lines()
        .filter_map(|l| {
            let mut f = l.split('\t');
            let (id, name, state) = (f.next()?, f.next()?, f.next()?);
            let stage = match state {
                "installed" => Stage::Installed,
                "available" => Stage::Available,
                _ => return None,
            };
            let icon = f.next().filter(|p| !p.is_empty()).map(PathBuf::from);
            (valid(id) && !name.is_empty()).then(|| App { id: id.into(), name: name.into(), icon, stage })
        })
        .collect()
}

pub fn said(line: &str) -> Option<Said> {
    let (word, rest) = line.trim().split_once(' ').unwrap_or((line.trim(), ""));
    match word {
        "progress" => rest.trim().parse::<u32>().ok().map(|n| Said::Progress(n.min(100) as u8)),
        "done" => Some(Said::Done),
        "failed" => Some(Said::Failed(rest.trim().into())),
        _ => None,
    }
}

/// What a press on the tile does.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Press {
    Open,
    Get,
    Pause,
}

impl App {
    pub fn press(&self) -> Press {
        match self.stage {
            Stage::Installed => Press::Open,
            Stage::Available | Stage::Paused(_) => Press::Get,
            Stage::Waiting | Stage::Getting(_) => Press::Pause,
        }
    }

    /// The word for the A button.
    pub fn verb(&self) -> &'static str {
        match self.stage {
            Stage::Installed => "Open",
            Stage::Available => "Download",
            Stage::Paused(_) => "Resume",
            Stage::Waiting | Stage::Getting(_) => "Pause",
        }
    }

    pub fn percent(&self) -> u8 {
        match self.stage {
            Stage::Getting(n) | Stage::Paused(n) => n,
            _ => 0,
        }
    }

    pub fn pause(&mut self) {
        self.stage = match self.stage {
            Stage::Getting(n) => Stage::Paused(n),
            Stage::Waiting => Stage::Available,
            other => other,
        };
    }

    /// The ring never goes back: a resumed download counts from the start again
    /// for a moment.
    pub fn progress(&mut self, n: u8) {
        if let Stage::Getting(was) = self.stage {
            self.stage = Stage::Getting(was.max(n));
        }
    }
}

/// The next to download: one at a time.
pub fn next(apps: &[App]) -> Option<usize> {
    if apps.iter().any(|a| matches!(a.stage, Stage::Getting(_))) {
        return None;
    }
    apps.iter().position(|a| a.stage == Stage::Waiting)
}

/// A fresh list, keeping the downloads the old one knew about.
pub fn merge(old: &[App], mut new: Vec<App>) -> Vec<App> {
    for a in &mut new {
        if let (Stage::Available, Some(was)) = (a.stage, old.iter().find(|o| o.id == a.id)) {
            if was.stage != Stage::Installed {
                a.stage = was.stage;
            }
        }
    }
    new
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(id: &str, stage: Stage) -> App {
        App { id: id.into(), name: id.into(), icon: None, stage }
    }

    #[test]
    fn reads_the_list_and_nothing_unsafe() {
        let got = list("com.valvesoftware.Steam\tSteam\tavailable\t/i/steam.png\na.b\tB\tinstalled\n--user.x\tX\tavailable\nx;y.z\tX\tavailable\nc.d\tC\tbroken\nshort\n");
        assert_eq!(got.len(), 2);
        assert_eq!((got[0].name.as_str(), got[0].stage, got[0].icon.clone()), ("Steam", Stage::Available, Some("/i/steam.png".into())));
        assert_eq!((got[1].stage, got[1].icon.clone()), (Stage::Installed, None));
    }

    #[test]
    fn reads_what_the_download_says() {
        assert_eq!(said("progress 45\n"), Some(Said::Progress(45)));
        assert_eq!(said("progress 400"), Some(Said::Progress(100)));
        assert_eq!(said("done"), Some(Said::Done));
        assert_eq!(said("failed No internet connection"), Some(Said::Failed("No internet connection".into())));
        assert_eq!((said("progress x"), said("noise"), said("")), (None, None, None));
    }

    #[test]
    fn a_press_downloads_then_pauses_then_resumes_then_opens() {
        let mut a = app("a.b", Stage::Available);
        assert_eq!((a.press(), a.verb()), (Press::Get, "Download"));
        a.stage = Stage::Getting(0);
        a.progress(40);
        a.progress(10);
        assert_eq!((a.press(), a.percent()), (Press::Pause, 40));
        a.pause();
        assert_eq!((a.stage, a.press(), a.verb()), (Stage::Paused(40), Press::Get, "Resume"));
        // Said after it was paused
        a.progress(60);
        assert_eq!(a.stage, Stage::Paused(40));
        a.stage = Stage::Installed;
        assert_eq!(a.press(), Press::Open);
    }

    #[test]
    fn one_download_at_a_time() {
        let mut v = vec![app("a.a", Stage::Getting(5)), app("b.b", Stage::Waiting)];
        assert_eq!(next(&v), None);
        v[0].pause();
        assert_eq!(next(&v), Some(1));
        v[1].pause();
        assert_eq!((v[1].stage, next(&v)), (Stage::Available, None));
    }

    #[test]
    fn looking_again_keeps_a_download() {
        let old = [app("a.a", Stage::Getting(5)), app("b.b", Stage::Installed), app("c.c", Stage::Getting(99))];
        let new = merge(&old, vec![app("a.a", Stage::Available), app("b.b", Stage::Available), app("c.c", Stage::Installed)]);
        assert_eq!(new.iter().map(|a| a.stage).collect::<Vec<_>>(), [Stage::Getting(5), Stage::Available, Stage::Installed]);
    }
}
