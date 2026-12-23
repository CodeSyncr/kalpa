# ADR-A002: Phase A0 is one crate; it splits when dyld arrives

- Status: Accepted (Phase A0 gate, 2026-12-22)
- Date: 2026-12-22
- Changes: ANUVAD.md §4 (the layout), for Phase A0 only

## Context

ANUVAD.md §4 plans `anuvad/dmg/` for disk images and packages, and `anuvad/tools/` for the
`anuvad` command, including `anuvad missing`. In Phase A0 the command is the only user of either,
and the Mach-O reader that `missing` needs will be the start of `dyld/` in Phase A1.

## Decision

Phase A0 is a single crate at `anuvad/`, a library plus the `anuvad` program:

| Module | Planned home | What it is |
| --- | --- | --- |
| `dev`, `compress` | `dmg/` | byte sources and caches; zlib, bzip2, LZFSE, LZVN, LZMA/XZ, ADC |
| `udif`, `part`, `image` | `dmg/` | `.dmg` (UDIF) images; GPT, APM and MBR partition maps |
| `hfs`, `apfs`, `vfs` | `dmg/` | HFS+/HFSX and APFS, read-only, behind one `Volume` interface |
| `mount` | `dmg/` | FUSE mounts, `anuvad open` and `eject` (Linux; ADR-0031) |
| `xar`, `pbzx`, `cpio` | `dmg/` | `.pkg` and `.xip` |
| `macho` | `dyld/` | Mach-O: fat slices, load commands, chained-fixup imports, the export trie |
| `missing` | `tools/` | the `anuvad missing` report |
| `main.rs` | `tools/` | the `anuvad` command |

Everything is Rust (CLAUDE.md), with no C dependencies. The package builds with Kalpa's `cargo`
recipe driver (`recipes/compat/anuvad`).

When Phase A1 starts `dyld/`, the crate becomes a workspace:

- `dmg/` keeps the formats;
- `macho` moves into `dyld/`;
- `tools/` keeps the command.

The modules already depend on each other the way that split needs. `macho` uses only the byte-order
helpers in `dev`, which go with it. `missing` uses only `macho`, and only `main.rs` uses everything.

## Consequences

- One `Cargo.toml` and one lock file until A1. Splitting later moves files; nothing changes
  behaviour.
