# ADR-A005: The Swift runtime, and the Swift compiler that builds it

- Status: Accepted (2026-12-22); amended 2026-12-23 (the compiler is built twice; x86_64 is built under Rosetta)
- Date: 2026-12-22

## Context

A1's gate includes a Swift hello world built on a Mac. Such a program links
`/usr/lib/swift/libswiftCore.dylib`, the Swift standard library and runtime. Anuvad has to supply
it, as a Mach-O library for the CPU's macOS target, built from Swift's open-source releases (A001
allows `swift`).

Most of the standard library is written in Swift. It can only be compiled by a Swift compiler of
the same release, since it uses compiler-internal features that change between releases. Kalpa
has no Swift compiler, and Xcode's can't be used: it isn't ours to ship (A001), and Kalpa builds
from source.

Since Swift 5.9, part of the compiler is itself written in Swift. Swift's build documentation
therefore asks for a prebuilt Swift release toolchain on Linux. That is the same chicken-and-egg
problem Rust's stage 0 solves in ADR-0014.

## Decision

**A `swift` package for Kalpa** (`recipes/core/devel/swift`): the Swift compiler (`swift-frontend`,
`swiftc`) and its Linux standard library.
- It is built from `swiftlang` release tags, starting at `swift-6.3.3-RELEASE`, with the sibling
  repositories that release pins and the compiler needs:
  - `llvm-project` at Swift's own branch, not upstream LLVM;
  - `cmark`;
  - `swift-syntax`;
  - `swift-experimental-string-processing`.
- Swift Package Manager, SourceKit-LSP, Foundation and the rest of the toolchain come later, as
  separate packages if they're wanted.

**Stage 0 is swift.org's prebuilt toolchain** for the same release, the Ubuntu 24.04 build for
the CPU. It is fetched as a `[[source.extra]]` with a pinned sha256, used only inside the build,
and never shipped. This is the same trust step as Rust's stage 0 (ADR-0014). A later Swift
release can bootstrap from Kalpa's own previous `swift` package instead.

**`anuvad-swift`: the runtime as Mach-O.** It is built with that compiler and the Anuvad SDK
(A004), through Swift's standalone runtime build (`Runtimes/Core`), for `arm64-apple-macos` or
`x86_64-apple-macos`. It is installed under the Anuvad root at `usr/lib/swift/libswiftCore.dylib`,
the path Mac programs name.
- On Darwin targets it is built with Objective-C interoperability, as Apple builds it. It links
  Anuvad's `libobjc`, `libSystem` and `libc++`.
- Concurrency, `Darwin` and the other Swift libraries follow when programs need them. A2's
  Foundation work needs several of them.

**One architecture at a time.** This Mac builds the aarch64 packages, natively in the Docker
builder. The x86_64 packages wait for an x86_64 builder, as LLVM's x86_64 build already does:
building a compiler under emulation would take days.

## Consequences

- Kalpa gets a native Swift compiler as a side effect, which Swift developers on Kalpa can use.
- The cost is large, and paid once per Swift release:
  - about 3.5 GB of sources;
  - 30–60 GB of build space, on the EVILRATT drive;
  - several hours of build time on this Mac;
  - 8 GB of memory or more while it links.
- Swift's ABI has been stable since Swift 5.0, so a runtime from 6.3.3 runs programs built by
  older Xcodes. A program built by a newer Xcode may call runtime functions added after 6.3.3;
  those show up in `anuvad missing` and mean moving `swift` to a newer release.
- The Ubuntu stage 0 needs a few Ubuntu-built libraries to run in the build root (glibc,
  libstdc++, zlib, ncurses). Where Kalpa's differ, the build supplies them.

## Amendment (2026-12-23): the compiler is built twice

The first build of `swift` shipped code that stage 0 compiled: the parts of the compiler written in
Swift (its optimizer passes, and swift-syntax's libraries for macros and the new parser). Stage 0
itself wasn't shipped, but its output was. Kalpa's Rust package avoids that by shipping stage 2
(ADR-0014), and `swift` now does the same, at the user's request.

- **Stage 1** is built as before, with stage 0 as the host compiler, and installed only inside the
  build (`$BUILD/stage1`).
- **Stage 2** runs Swift's build again with stage 1 as the host compiler. LLVM's build is kept and
  only the Swift build starts afresh, so stage 2 costs about 50 minutes on this Mac (47 in the
  first run, with a Kalpa VM open beside it), not the several hours of a whole build.
- Stage 2 is what's packaged, so nothing that stage 0 compiled ships.
- Stage 1 has no `swift-driver` (it isn't built yet), so stage 2 is driven by Swift's legacy
  driver. It warns that it's deprecated on every run, and works.
- The recipe records each stage when it finishes, so a failed build resumed with `--resume`
  carries on from the stage it was in.

The first clean package build with both stages took 2 hours (4 jobs, LLVM included). The Mac
runtime (`anuvad-swift`) built with its stage-2 compiler is byte-for-byte the one built earlier
with a stage-1 compiler (payload `332fc787…`), so the two stages compile the same code the same
way.

## Amendment (2026-12-23): x86_64 is built under Rosetta on this Mac

A1's gate needs the Intel packages, and there is no x86_64 build machine. The user chose to build
them on this Mac rather than wait for one. Kalpa already builds its x86_64 packages natively under
Rosetta (ADR-0005), so nothing new is needed in the build system: the x86_64 `llvm`, `swift` (both
stages) and Anuvad packages are built the same way as the other x86_64 packages.

- It is slow. First build, 4 jobs on a 16 GB M-series Mac (2026-12-23):

  | Package | Time under Rosetta | Native aarch64, for comparison |
  |---|---|---|
  | `llvm` | 1 h 58 min | — |
  | `swift` (both stages, its own LLVM included) | about 5 h 5 min (30 min, stopped, then 4 h 34 min resumed) | 2 h |
  | `anuvad-swift` | 4 min 26 s | — |
  | Anuvad's C and Objective-C packages, the SDK, `lld`, Go | 2–6 min each | — |

- The Mac stays awake (`caffeinate`) and a watchdog stops the build if the Mac's own disk gets
  below 3 GB free, or if the Mac is on battery below 25%; the build is then resumed with
  `--resume`, which continues in the kept work folder. The first build was interrupted three times
  (a crash at 2% battery, the Mac going on battery, the external drive being unplugged) and each
  time resumed without losing finished work.
- Stage 0 for x86_64 is swift.org's x86_64 Ubuntu toolchain, checked against its SHA-256 like the
  aarch64 one, and is not shipped.
