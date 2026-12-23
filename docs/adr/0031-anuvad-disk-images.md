# ADR-0031: Mac disk images open in Files, through Anuvad and FUSE

- Status: Accepted (Phase A0 gate, 2026-12-22)
- Date: 2026-12-22
- Changes: the PC kernel config (FUSE as a module); a new setuid program (`fusermount3`)

## Context

Mac apps arrive as disk images (`.dmg`), installer packages (`.pkg`) and, for Xcode, `.xip`
archives. Phase A0 of ANUVAD.md has Kalpa open them: double-clicking a `.dmg` mounts it in Files,
as the Finder does. Kalpa has no reader for any of these formats. Linux's own `hfsplus` driver is
read-write, has no APFS, reads no compressed files and can't read a `.dmg` without first
converting it.

Anuvad reads all of them itself (anuvad/src: UDIF, HFS+, HFSX, APFS, xar, pbzx, cpio). What
remains is how a user, not root, gets a volume mounted.

## Decision

**FUSE, read-only.** `anuvad mount` serves the volume as a FUSE file system, with Rust's `fuser`
crate (default features off: it talks to `/dev/fuse` itself and needs no libfuse at run time).
Mounts are always read-only, `nosuid` and `nodev`.

**Like the Finder, ownership is ignored.** Every file belongs to whoever mounted the image, and
keeps its own permission bits. The ids stored on the image belong to the Mac that built it. Set-id
bits are dropped.

**Names are found as macOS finds them.** HFS+ stores names decomposed ("e" and a combining
accent), and Linux programs type them composed. macOS treats both forms as one name, on HFS+ and
APFS alike, and so does a lookup in a mount. On a case-insensitive volume, case is ignored too.
Listings show each name as it is stored.

**Extended attributes keep their Mac names, under `user.`.** For example
`user.com.apple.FinderInfo`, `user.com.apple.ResourceFork`, and the `com.apple.cs.*` code
signatures of non-program files. Each file system's own bookkeeping isn't listed: compression
headers, link targets, and the FinderInfo fields macOS hides.

**`fusermount3` is setuid root.** Only root may call `mount(2)`. libfuse's `fusermount3` is the
standard way for a user to mount a FUSE file system:

- it mounts only on a folder the user owns;
- it always adds `nosuid` and `nodev`;
- it unmounts only the user's own mounts.

`recipes/core/system/fuse3` builds libfuse 3.18.3 with `-Duseroot=false` and sets the bit itself,
as linux-pam does for `unix_chkpwd` (ADR-0028). `allow_other` stays off (`/etc/fuse.conf` as
shipped), so only the user who mounted an image can read it.

**The kernel.** arm64's defconfig already builds FUSE as a module (`fuse.ko`). x86_64's doesn't,
so `kernel/pc.config` adds `CONFIG_FUSE_FS=m`. The kernel loads the module when `/dev/fuse` is
first opened.

**Where mounts go: `$XDG_RUNTIME_DIR/anuvad/<volume name>`.** That folder is private to the user
and is cleared at log-out. A second volume with the same name gets "<name> 2". `anuvad open`
mounts an image there and opens Files on it. Opening an image that's already mounted shows the
existing mount. `anuvad eject` unmounts it and removes the folder. The server runs detached from
whatever started it, with `auto_unmount`, so the mount goes away if the server dies. Its log is
`$XDG_RUNTIME_DIR/anuvad/.<name>.log`.

**Files.** `.dmg` and `.cdr` files show as "Disk image". Opening one runs `anuvad open`, and an
image Anuvad can't open (an encrypted one, say) explains why in the window. Mounted images are
listed under Locations, above Trash.

## Not yet

- **"Run with Anuvad (experimental)"** waits for Phase A1, when a Mac program can run at all.
- **Offering the Linux or Flatpak version of the same app first** waits for Kalpa's app store.
- **Encrypted images** (`encrcdsa`) are refused with a message. Unlocking them needs a password
  sheet and AES-XTS. **Sparse bundles** (`.sparsebundle`, a folder of bands) and **sparse
  images** (`.sparseimage`) are refused too. Apps aren't distributed in either.
- **Writing.** Mac images that apps come in are read-only by design (UDZO, ULFO, ...).
- `.pkg` and `.xip` aren't mounted; `anuvad pkg extract` and `anuvad xip expand` unpack them.
  Files doesn't offer that yet.

## Consequences

- A setuid-root program is added to the system. libfuse's `fusermount3` is small and widely
  audited, and it is what every desktop Linux uses for FUSE. Kalpa's Files, Flatpak's document
  portal and AppImages will need it too.
- The PC kernel recipe moves to release 5. Every kernel/ file is hashed into the build, so the
  aarch64 kernel is rebuilt once as well, with an unchanged config.
- `anuvad` is a new package (recipes/compat/anuvad) that depends on `fuse3` at run time.
