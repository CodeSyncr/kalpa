# ADR-0001: Foundations

- Status: Accepted
- Date: 2026-11-18

## Context

Kalpa OS is built from source and must run Proton, Steam, Flatpak, Waydroid and ordinary Linux binaries
on day one, while having its own compositor, shell and system services. A few base choices affect every
later phase, so they are fixed here and only change through a new ADR.

## Decision

| Area | Choice | Why |
|---|---|---|
| C library | **glibc** | Proton, Steam and most prebuilt Linux binaries need it. musl would break "run everything". |
| Init and session | **systemd** | logind, xdg-desktop-portal, Flatpak and Waydroid depend on it. Our own units, presets and policy sit on top. |
| Display | **Wayland only**, Xwayland for X11 apps | One modern protocol; X11 apps still work. |
| Compositor | **Our own, in Rust, on Smithay** | Smithay is a set of Wayland building blocks, not a compositor. No wlroots, KWin, Mutter or Hyprland code. |
| Shell UI | **Slint** | Rust, GPU-accelerated, declarative, and also runs on ESP32-P4, so Megh OS shares the design system. |
| System code | **Rust** | Compositor, shell, daemons (kalpad, aid, setu, kalpa-hw). |
| Tooling and servers | **Go** | Build tool, image composer, update server, store backend. |
| Base system | **Read-only signed image** | `/usr` is immutable (EROFS + dm-verity). Apps come from Flatpak, our store, Bottles or Waydroid. |
| Upstream | **Built from source** | Kernel, glibc, GCC/LLVM, Mesa, systemd, PipeWire and the rest come from upstream tarballs through our recipes. We never rebase on another distribution's packages. |

## Consequences

- Recipes must cover the full glibc + systemd stack, which is large but well understood.
- We carry the cost of our own compositor; Smithay keeps that to window management, effects and protocols.
- Anything that needs a mutable base (classic package managers, `/usr` edits) is out of scope by design.
