//! Anuvad (अनुवाद, "translation"): Kalpa's macOS compatibility layer.
//! See ANUVAD.md at the repository root.
//!
//! Phase A0 is what a Mac app arrives in, and what it needs:
//! - disk images (`.dmg`): [`udif`], their partition maps ([`part`]) and
//!   file systems ([`hfs`], [`apfs`]), behind one [`vfs::Volume`] interface;
//! - installer packages (`.pkg`) and Xcode's `.xip`: [`xar`], [`pbzx`],
//!   [`cpio`];
//! - Mach-O binaries ([`macho`]) and the report of what they import that
//!   Anuvad doesn't provide yet ([`missing`]).

pub mod apfs;
pub mod compress;
pub mod cpio;
pub mod dev;
pub mod hfs;
pub mod image;
pub mod macho;
pub mod missing;
pub mod part;
pub mod pbzx;
pub mod udif;
pub mod vfs;
pub mod xar;

#[cfg(target_os = "linux")]
pub mod mount;
