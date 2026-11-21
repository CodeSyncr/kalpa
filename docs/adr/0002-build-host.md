# ADR-0002: Build host

- Status: Accepted (2026-11-21: Docker on the development Mac, data on an external SSD)
- Date: 2026-11-18

## Context

`kalpa build` runs every step under **bubblewrap**: new namespaces, no network after the fetch step,
a cleared environment and only the paths the build needs. bubblewrap needs Linux namespaces, so it
can't run on macOS.

The bench in PHASES.md assumes a Linux build machine (16+ cores, 64 GB RAM, 1 TB NVMe). The current
development machine is an Apple M1 MacBook (8 cores, 16 GB, ~5 GB free disk), which can neither
sandbox builds nor hold a toolchain bootstrap (≈40–60 GB of sources, build trees and packages for two arches).

## Decision

1. **Builds only run on Linux.** On any other OS, `kalpa build` stops with a clear error that points here.
   It never falls back to an unsandboxed build.
2. Everything else in `kalpa` (`check`, `graph`, `keygen`, `verify`, `repo index`) runs on any OS, so recipes can
   be written and checked on a Mac.
3. The build host must be an `x86_64` or `aarch64` Linux machine with bubblewrap, user namespaces enabled,
   and at least 16 cores / 32 GB RAM / 200 GB free disk for Phase 0.

## Options for the machine (to choose)

| Option | Good | Bad |
|---|---|---|
| Dedicated Linux PC (the PHASES.md bench) | Fastest, also the Phase 1 test PC, no running cost | Has to be bought or set up |
| Cloud VM (e.g. 16–32 vCPU, 64 GB, 300 GB disk), started only while building | Available today, sized to fit, `x86_64` native | Hourly cost; data has to be kept on a volume between runs |
| Linux VM or Docker on this Mac | No new machine | Not enough disk (5 GB free); x86_64 stage 1 runs under emulation, very slow; bubblewrap inside Docker needs extra privileges |

Recommendation: a cloud `x86_64` VM until a bench PC exists. `aarch64` is cross-built in stage 0;
stage 1 for `aarch64` runs natively on an ARM VM or the Raspberry Pi 5 bench later.

## Chosen for now (2026-11-21)

Docker Desktop on the M1 Mac, with its disk image on a 500 GB external SSD (APFS) and 8 CPUs / 12 GB RAM
given to the VM. `kalpa build` and `kalpa shell` on macOS cross-compile `kalpa` for Linux and run it in the
`tools/builder` image (Debian trixie + bubblewrap). Sources, work trees and packages live in the `kalpa-work`
Docker volume (ext4), never on a macOS folder, so case-sensitive file names in upstream trees survive.
bubblewrap needs `seccomp`, `apparmor` and `systempaths` unconfined on that container; it is not `--privileged`.

Phase 1 and later (full `@core`/`@graphics` builds, 150–300 GB) may outgrow this; revisit then.

## Consequences

- Gate 0 evidence comes from the build host, not from the Mac.
- A future `kalpa remote` (run a build over SSH and copy packages back) is possible but not part of Phase 0.
