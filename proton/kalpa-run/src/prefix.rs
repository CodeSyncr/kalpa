//! A game's prefix: its own C: drive and registry, in ~/.kalpa/pfx/<id>/.

use std::{
    fs::{self, File, OpenOptions},
    io::{self, Write},
    os::unix::{ffi::OsStrExt, fs::DirBuilderExt},
    path::{Component, Path, PathBuf},
};

pub struct Prefix {
    pub id: String,
    pub dir: PathBuf,
}

pub fn valid(id: &str) -> bool {
    !id.is_empty() && id.len() <= 100 && !id.starts_with(['.', '-']) && id.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
}

/// The same program gets the same prefix each time: a readable name, and a
/// hash of where it is, since every other game has a "game.exe".
fn id_for(exe: &Path) -> String {
    let hash = exe.as_os_str().as_bytes().iter().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ u64::from(*b)).wrapping_mul(0x100_0000_01b3));
    let stem = exe.file_stem().map(|s| s.to_string_lossy().to_lowercase()).unwrap_or_default();
    let name: String = stem.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).take(40).collect();
    let name = name.trim_matches('-');
    format!("{}-{:08x}", if name.is_empty() { "program" } else { name }, (hash >> 32) as u32 ^ hash as u32)
}

impl Prefix {
    /// `exe` is absolute, with no links in it. A program that was installed
    /// into a prefix runs in that one.
    pub fn choose(home: &Path, exe: &Path, asked: Option<&str>) -> Result<Prefix, String> {
        let all = home.join(".kalpa/pfx");
        let inside = exe.strip_prefix(&all).ok().and_then(|p| p.components().next()).and_then(|c| match c {
            Component::Normal(n) => n.to_str().map(String::from),
            _ => None,
        });
        let id = match (asked, inside) {
            (Some(a), _) if !valid(a) => return Err(format!("\"{a}\" can't be a prefix's name: letters, numbers, dots, dashes and underscores only")),
            (Some(a), Some(i)) if a != i => return Err(format!("this program is installed in the prefix {i}, so it can't run in {a}")),
            (Some(a), _) => a.into(),
            (None, Some(i)) if valid(&i) => i,
            (None, _) => id_for(exe),
        };
        Ok(Prefix { dir: all.join(&id), id })
    }

    /// The name a program has in Kalpa: its settings in Game Mode go by it, and
    /// shell/src/gamelib.rs must give the same one. A prefix is one program's,
    /// unless an installer put more into it.
    pub fn game(&self, exe: &Path) -> String {
        match exe.strip_prefix(&self.dir).ok().and_then(|_| exe.file_stem()) {
            Some(stem) => format!("kalpa:{}:{}", self.id, stem.to_string_lossy().to_lowercase()),
            None => format!("kalpa:{}", self.id),
        }
    }

    /// Which program this prefix was made for. One inside it needs no note: the
    /// Start menu there has it.
    pub fn remember(&self, exe: &Path) -> io::Result<()> {
        let at = self.dir.join("kalpa.program");
        if exe.starts_with(&self.dir) || fs::read(&at).is_ok_and(|was| was == exe.as_os_str().as_bytes()) {
            return Ok(());
        }
        let new = self.dir.join("kalpa.program.new");
        fs::write(&new, exe.as_os_str().as_bytes())?;
        fs::rename(new, at)
    }

    /// Make the folder, only for its owner, and keep others out while it is
    /// set up. The lock goes when the file is dropped.
    pub fn lock(&self) -> io::Result<File> {
        fs::DirBuilder::new().recursive(true).mode(0o700).create(&self.dir)?;
        let f = OpenOptions::new().create(true).truncate(false).write(true).open(self.dir.join("kalpa.lock"))?;
        f.lock()?;
        Ok(f)
    }

    fn stamp(&self) -> PathBuf {
        self.dir.join("kalpa.version")
    }

    /// Set up by this very runtime?
    pub fn ready(&self, version: &str) -> bool {
        fs::read_to_string(self.stamp()).is_ok_and(|v| v.trim() == version)
    }

    /// Said only once Wine has finished: a stop halfway is set up again.
    pub fn set_ready(&self, version: &str) -> io::Result<()> {
        let new = self.dir.join("kalpa.version.new");
        let mut f = File::create(&new)?;
        writeln!(f, "{version}")?;
        f.sync_all()?;
        fs::rename(new, self.stamp())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_program_keeps_its_prefix_and_shares_it_with_none() {
        let h = Path::new("/home/k");
        let id = |p: &str| Prefix::choose(h, Path::new(p), None).unwrap().id;
        assert_eq!(id("/home/k/Games/A/game.exe"), id("/home/k/Games/A/game.exe"));
        assert_ne!(id("/home/k/Games/A/game.exe"), id("/home/k/Games/B/game.exe"));
        assert!(id("/home/k/My Game (v2).exe").starts_with("my-game--v2-"));
        assert!(id("/home/k/गेम.exe").starts_with("program-"));
        for p in ["/home/k/a.exe", "/x/..exe", "/x/-rf.exe"] {
            assert!(valid(&id(p)), "{}", id(p));
        }
    }

    #[test]
    fn an_installed_program_runs_where_it_was_installed() {
        let h = Path::new("/home/k");
        let exe = Path::new("/home/k/.kalpa/pfx/setup-1/drive_c/Games/g.exe");
        let p = Prefix::choose(h, exe, None).unwrap();
        assert_eq!((p.id.as_str(), p.dir.as_path()), ("setup-1", Path::new("/home/k/.kalpa/pfx/setup-1")));
        assert!(Prefix::choose(h, exe, Some("other")).is_err());
        assert!(Prefix::choose(h, Path::new("/g.exe"), Some("../x")).is_err());
        assert!(Prefix::choose(h, Path::new("/g.exe"), Some("")).is_err());
    }

    #[test]
    fn a_prefix_remembers_its_program_and_names_those_inside_it() {
        let dir = std::env::temp_dir().join(format!("kalpa-run-remember-{}", std::process::id()));
        let p = Prefix { id: "a".into(), dir: dir.clone() };
        let _lock = p.lock().unwrap();
        let inside = dir.join("drive_c/Games/River.exe");
        assert_eq!((p.game(Path::new("/g/Game.exe")), p.game(&inside)), ("kalpa:a".into(), "kalpa:a:river".into()));
        p.remember(Path::new("/g/setup.exe")).unwrap();
        p.remember(&inside).unwrap();
        assert_eq!(fs::read(dir.join("kalpa.program")).unwrap(), b"/g/setup.exe");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn it_is_ready_only_for_the_runtime_that_set_it_up() {
        let dir = std::env::temp_dir().join(format!("kalpa-run-ready-{}", std::process::id()));
        let p = Prefix { id: "a".into(), dir: dir.clone() };
        let lock = p.lock().unwrap();
        assert!(!p.ready("1"));
        p.set_ready("1").unwrap();
        assert!(p.ready("1") && !p.ready("2"));
        drop(lock);
        fs::remove_dir_all(dir).unwrap();
    }
}
