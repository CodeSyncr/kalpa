# ADR-0046: Kalpa Proton, our own build of the Windows layer

- Status: Accepted
- Date: 2026-12-27
- Phase: 6 (Run everything), used by 6B (Game Mode)
- Builds on: ADR-0001 (glibc), ADR-0036 (one compositor), ADR-0043 (HDR), ADR-0045 (Steam)
- The whole design: `docs/kalpa-proton.md`

## Context

PHASES.md plans Windows games through umu-launcher and Valve's prebuilt Proton. We want a layer Kalpa
builds itself, that runs a program with one command and gives the same result on every Kalpa image.

## Decision

1. **Build Proton's parts, don't rewrite them.** Wine, DXVK and VKD3D-Proton at the commits Valve
   tested together for Proton 11, plus a small set of our own patches.
2. **`kalpa-run`** starts a program: its own prefix in `~/.kalpa/pfx/<id>/`, a clean environment, and a
   container with an empty home. It is written in Rust (CLAUDE.md §3).
3. **The container holds pinned Kalpa packages**: glibc, the Vulkan drivers, the codecs. It is published
   as an OCI image and started with Bubblewrap, so Kalpa needs no container service.
4. **Thread sync uses the kernel's `ntsync`**, not eventfd. Proton 11 dropped its eventfd code from
   Wine's ntdll: it uses `/dev/ntsync`, and falls back to futexes. Kalpa's PC kernel turns it on.
5. **kalpa-compositor does gamescope's part.** ADR-0036 keeps other compositors out of Kalpa.
6. **A game doesn't see the user's home.** `C:\users\…\Documents` is a folder in the prefix. Linking
   it to the real Documents is a choice made for one program.
7. **x86_64 first.** 32-bit programs run on the 64-bit libraries (Wine's new WoW64). Arm comes later,
   with FEX.

## Consequences

- We take on Wine's security updates, and a long build.
- Kalpa needs a compiler for Windows code (mingw-w64), which it doesn't package.
- Steam still brings its own Proton. This one is for programs started outside Steam.
- "Proton" is Valve's name. Before anything is published under "Kalpa Proton", the name needs checking.
