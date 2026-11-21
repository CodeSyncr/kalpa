# ADR-0013: Three-way merge of /etc

- Status: Accepted
- Date: 2026-11-21

**Decision:** `/etc` is a plain directory on the btrfs root. Package defaults ship in `/usr/share/factory/etc`.
On every boot, before `/sysroot` is switched to (in the initrd), `kalpad etc-merge` compares three versions of
each file:

- **base:** the defaults it last applied (`/var/lib/kalpa/etc-base/`)
- **new:** the defaults in the `/usr` being booted
- **local:** what is in `/etc` now

| Case | Result |
|---|---|
| local missing, never applied | install new |
| local missing, applied before | the user deleted it: leave it deleted |
| local = base | replace with new (the user never changed it) |
| local ≠ base, new = base | keep local (only the user changed it) |
| local ≠ base, new ≠ base | keep local, write `<file>.kalpa-new`, log a warning |
| dropped from new, local = base | remove |
| dropped from new, local ≠ base | keep |

Then base := new. When the factory tree hasn't changed since the last merge (a stamp of its hash), the merge is
skipped, so normal boots cost nothing. The merge replaces the `C` lines `kalpa compose` generated for `/etc`
in Phase 1. `/var` defaults stay with tmpfiles (copy if missing).

**Why a merge, not an overlay mount:** CLAUDE.md §5.2 calls `/etc` "a 3-way-merged overlay". An overlayfs on
`/etc` has to be mounted before anything reads `/etc`, makes deletions into whiteout files, and hides which
version a file came from. A merge leaves ordinary files, works for every early-boot reader, and rolls back
cleanly: booting the previous release merges back towards its defaults by the same rules.
