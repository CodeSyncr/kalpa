//! Language tools the app can fetch by itself: native programs, never Node. The version and checksum of each are fixed here.
use crate::config;
use sha2::{Digest, Sha256};
use std::{io::Cursor, path::{Path, PathBuf}, sync::atomic::{AtomicUsize, Ordering}};

/// A download and its SHA-256.
type Pkg = (&'static str, &'static str);
pub struct Tool { pub name: &'static str, pub about: &'static str, pub mb: u32, version: &'static str, arm: Pkg, intel: Pkg, /// Where the program is in the archive.
    bin: (&'static str, &'static str) }

pub const TOOLS: &[Tool] = &[
    Tool { name: "typescript", about: "TypeScript and JavaScript", mb: 11, version: "7.1.2",
        arm: ("https://registry.npmjs.org/@typescript/typescript-darwin-arm64/-/typescript-darwin-arm64-7.1.2.tgz", "2b7fe05be9042551561fe37c9e5e9056d2dd44682593e236246a99c45698e673"),
        intel: ("https://registry.npmjs.org/@typescript/typescript-darwin-x64/-/typescript-darwin-x64-7.1.2.tgz", "d1765962e9176fda231636bcf6e7b42ac0db538dcf52f01c93786a6cd27a1c60"),
        bin: ("package/lib/tsc", "package/lib/tsc") },
    Tool { name: "ty", about: "Python: suggestions, errors and navigation", mb: 15, version: "1.5.0",
        arm: ("https://github.com/astral-sh/ty/releases/download/1.5.0/ty-aarch64-apple-darwin.tar.gz", "96d7d389ffea673a1e5e2c4123a47eb59ea5726af0ffa120f9f7e3925afc2d0b"),
        intel: ("https://github.com/astral-sh/ty/releases/download/1.5.0/ty-x86_64-apple-darwin.tar.gz", "64919a4531c11e0af258d966fd0f87cb8e9db60d708885be50be695f2dce80ca"),
        bin: ("ty-aarch64-apple-darwin/ty", "ty-x86_64-apple-darwin/ty") },
    Tool { name: "ruff", about: "Python: formatting and style checks", mb: 10, version: "0.17.8",
        arm: ("https://github.com/astral-sh/ruff/releases/download/0.17.8/ruff-aarch64-apple-darwin.tar.gz", "4a03725c823daa642e533db3a50b8d76b11149626ec39b0bcc1ad4b356704f5b"),
        intel: ("https://github.com/astral-sh/ruff/releases/download/0.17.8/ruff-x86_64-apple-darwin.tar.gz", "5e195932481573e33ff329a081bf115d0f6aa551d81375810e6a23dcdedf6fb4"),
        bin: ("ruff-aarch64-apple-darwin/ruff", "ruff-x86_64-apple-darwin/ruff") },
    Tool { name: "superhtml", about: "HTML", mb: 1, version: "0.7.1",
        arm: ("https://github.com/kristoff-it/superhtml/releases/download/v0.7.1/aarch64-macos.zip", "0e8a0ecf349ffcb079c336f566817a1a86c8d513331a997c70206b2f583c2086"),
        intel: ("https://github.com/kristoff-it/superhtml/releases/download/v0.7.1/x86_64-macos.zip", "de43ce87da44283cb269165c21562dbc1abb1785c9a60577cbd2033cee65c9ae"),
        bin: ("superhtml", "superhtml") },
    Tool { name: "dlv", about: "Go: debugging", mb: 11, version: "1.28.0",
        arm: ("https://github.com/go-delve/delve/releases/download/v1.28.0/dlv_1.28.0_darwin_arm64.tar.gz", "3c9ce93f1d0d265251a20da0e6ecb9f5a36c62e0866d2957ed835f1e08565c6f"),
        intel: ("https://github.com/go-delve/delve/releases/download/v1.28.0/dlv_1.28.0_darwin_amd64.tar.gz", "a3add32045c66384ae174107d6e07127bb2f1a314ed91f1543c183f1339235ec"),
        bin: ("dlv", "dlv") },
    // Runs on the Mac's own Python; this is the kind without compiled parts, which works with every version.
    Tool { name: "debugpy", about: "Python: debugging", mb: 3, version: "1.8.23",
        arm: ("https://files.pythonhosted.org/packages/04/90/727107de3bd0293183e511ef2dd89b2997b115593dfb8b0f58307f2ef11c/debugpy-1.8.23-py2.py3-none-any.whl", "3de923cdca73124a59f380cef34fbfd7c04d1b9640128247551959f85a9c9813"),
        intel: ("https://files.pythonhosted.org/packages/04/90/727107de3bd0293183e511ef2dd89b2997b115593dfb8b0f58307f2ef11c/debugpy-1.8.23-py2.py3-none-any.whl", "3de923cdca73124a59f380cef34fbfd7c04d1b9640128247551959f85a9c9813"),
        bin: ("debugpy/adapter/__main__.py", "debugpy/adapter/__main__.py") },
];

const ARM: bool = cfg!(target_arch = "aarch64");
impl Tool {
    #[allow(clippy::too_many_arguments)]
    pub const fn new(name: &'static str, about: &'static str, mb: u32, version: &'static str, arm: Pkg, intel: Pkg, bin: (&'static str, &'static str)) -> Tool { Tool { name, about, mb, version, arm, intel, bin } }
    /// Where it is, if it was fetched.
    pub fn here(&self) -> Option<PathBuf> { Some(self.own()).filter(|p| p.is_file()) }
    fn dir(&self) -> PathBuf { config::data_dir().join("tools").join(format!("{}-{}", self.name, self.version)) }
    fn own(&self) -> PathBuf { self.dir().join(if ARM { self.bin.0 } else { self.bin.1 }) }
}

/// The program for a language server: one the Mac already has, or else the app's own.
pub fn find(name: &str) -> Option<PathBuf> {
    // A Delve built for Intel can't debug on Apple silicon, so there the app's own comes first.
    if name == "dlv" && ARM && let Some(p) = TOOLS.iter().find(|t| t.name == name).map(Tool::own).filter(|p| p.is_file()) { return Some(p); }
    if let Some(p) = crate::kit::find(name) { return Some(p); }
    // `tsc` on the PATH may be an old TypeScript that runs on Node, so only the app's own will do.
    let there = if matches!(name, "typescript" | "debugpy") { None } else { config::which(name) };
    there.or_else(|| TOOLS.iter().find(|t| t.name == name).map(Tool::own).filter(|p| p.is_file()))
}
/// The tools a language could use that aren't here.
pub fn missing(lang: &str) -> Vec<&'static Tool> {
    if !cfg!(target_os = "macos") { return vec![]; }
    crate::lsp::servers_for(lang).iter().filter(|s| find(s.0).is_none()).filter_map(|s| TOOLS.iter().find(|t| t.name == s.0).or_else(|| crate::kit::fetched().into_iter().find(|t| t.name == s.0))).collect()
}

/// Downloads a tool, checks it, and puts it in place in one step.
pub fn install(t: &Tool, got: &AtomicUsize) -> anyhow::Result<()> {
    anyhow::ensure!(cfg!(target_os = "macos"), "Kalpa Code has no download of {} for this system yet. Install it yourself, and it is found on the PATH", t.name);
    let (url, sum) = if ARM { t.arm } else { t.intel };
    let bytes = crate::extensions::fetch_with(url, 100 << 20, |n| { got.fetch_add(n, Ordering::Relaxed); })?;
    check(&bytes, sum)?;
    let dir = t.dir();
    let part = format!(".{}-part-", t.name);
    let tmp = dir.with_file_name(format!("{part}{}", std::process::id()));
    // What an install that was cut short left behind.
    for f in dir.parent().and_then(|d| std::fs::read_dir(d).ok()).into_iter().flatten().flatten() { if f.file_name().to_string_lossy().starts_with(&part) { let _ = std::fs::remove_dir_all(f.path()); } }
    std::fs::create_dir_all(&tmp)?;
    let done = (|| {
        unpack(&bytes, url, t.name, &tmp)?;
        let bin = tmp.join(if ARM { t.bin.0 } else { t.bin.1 });
        anyhow::ensure!(bin.is_file(), "the download has no {}", t.name);
        #[cfg(unix)]
        std::fs::set_permissions(&bin, std::os::unix::fs::PermissionsExt::from_mode(0o755))?;
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::rename(&tmp, &dir)?;
        anyhow::Ok(())
    })();
    if done.is_err() { let _ = std::fs::remove_dir_all(&tmp); }
    done
}
fn check(bytes: &[u8], sum: &str) -> anyhow::Result<()> {
    let got: String = Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect();
    anyhow::ensure!(got == sum, "the download isn't the file that was expected");
    Ok(())
}
/// Archives refuse entries that would land outside `to`. Anything else is the program itself, packed or not.
fn unpack(bytes: &[u8], url: &str, name: &str, to: &Path) -> anyhow::Result<()> {
    let is = |ends: &[&str]| ends.iter().any(|e| url.ends_with(e));
    let gz = flate2::read::GzDecoder::new(bytes);
    if is(&[".zip", ".whl"]) { zip::ZipArchive::new(Cursor::new(bytes))?.extract(to)?; }
    else if is(&[".tar.gz", ".tgz"]) { tar::Archive::new(gz).unpack(to)?; }
    else { let mut f = std::fs::File::create(to.join(name))?; if is(&[".gz"]) { std::io::copy(&mut { gz }, &mut f)?; } else { std::io::Write::write_all(&mut f, bytes)?; } }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tools_are_pinned() {
        for t in TOOLS { for (url, sum) in [t.arm, t.intel] { assert!(url.starts_with("https://") && url.contains(t.version) && sum.len() == 64, "{}", t.name); } }
        assert!(check(b"abc", "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad").is_ok() && check(b"abd", TOOLS[0].arm.1).is_err());
    }
}
