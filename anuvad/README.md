# anuvad

Kalpa's macOS compatibility layer. The plan is `ANUVAD.md` at the repository root; decisions are in
`docs/adr/` here (A-numbered) and in Kalpa's own `docs/adr/` (ADR-0031: disk images in Files).

Phase A0 is what a Mac app arrives in, and what it needs from macOS:

```
anuvad info IMAGE                    the image's format, compression and volumes
anuvad ls IMAGE [PATH] [-R]          list a folder (-R: and everything under it)
anuvad cat IMAGE PATH                write a file to standard output
anuvad extract IMAGE DEST [PATH]     copy everything (or PATH) out to DEST
anuvad mount IMAGE DIR [-f]          mount it, read-only (Linux)
anuvad open IMAGE                    mount it in your session and show it in Files (Linux)
anuvad eject IMAGE|DIR               unmount it (Linux)
anuvad pkg ls PKG [--files]          the packages inside a .pkg, and their files
anuvad pkg extract PKG DEST          unpack every package's payload and scripts
anuvad xip expand XIP DEST           unpack a .xip (Xcode) into DEST
anuvad missing APP|BINARY [--arch A] [--root DIR] [--tsv FILE] [--top N]
```

What it reads:

- **Disk images:** UDIF (`.dmg`), with zlib, bzip2, LZFSE, LZMA and ADC chunks, and raw images
  (`.cdr`, `.iso`, `.img`).
- **Partition maps:** GPT, Apple Partition Map and MBR.
- **File systems:** HFS+, HFSX and APFS, read-only. This includes:
  - hard links and symbolic links;
  - resource forks and extended attributes;
  - transparently compressed files (decmpfs: zlib, LZVN, LZFSE, uncompressed);
  - APFS sparse files.
- **Packages:** `.pkg` (xar, with gzip, bzip2, pbzx or XZ payloads in odc or newc cpio) and `.xip`
  (xar holding a pbzx stream).
- **Mach-O:** fat and thin binaries, load commands, chained-fixup and classic imports, the export
  trie, and platforms (macOS, Mac Catalyst, iOS...).

It doesn't read encrypted or sparse images yet (it says so), and it never writes to an image.

Build and test on a Mac or Linux with `cargo build --release` and `cargo test`. Mounting needs Linux.
Kalpa builds it as the `anuvad` package (recipes/compat/anuvad).

## Running Mac programs (phase A1)

How it works is ADR-A003: Mach-O all the way down, with one Linux program at the bottom. C,
Objective-C and Swift programs built on a Mac run unchanged on Kalpa, on arm64 and x86_64 (the A1
gate: `docs/gates/anuvad-a1.md` at the repository root).

- **`dyld/`** is `anuvad-dyld`, a static `no_std` Rust program. It loads a Mac program and its
  libraries from the Anuvad root (`/usr/lib/anuvad/root`, or `$ANUVAD_ROOT`), applies chained
  fixups, binds imports through export tries, runs initializers and calls `main`. Kalpa installs
  it as `/usr/lib/anuvad/dyld` and registers it with binfmt_misc, so `./program` just works.
  `anuvad run APP|PROGRAM` does the same by hand.
- **`sdk/`** assembles the headers and stubs Anuvad's libraries build against, from Apple's open
  source (ADR-A004). It is used only while building and isn't shipped.
- **`libsystem/`** is Anuvad's `libSystem.B.dylib`: C, built as Mach-O for macOS targets by clang
  and `ld64.lld`, without the macOS SDK. It makes Linux system calls itself. It has startup,
  errno (macOS's numbers), `malloc`, strings, stdio with macOS's own `FILE` layout, a `printf`
  family that matches macOS's output byte for byte, files, time, threads, locales, Mach error
  messages, Blocks, and math from LLVM's libc plus musl's Intel 80-bit functions (ADR-A006).
  Apple's libdispatch is built in, as on a Mac (ADR-A007; `libsystem/dispatch/`).
- **`cxx/`** builds LLVM's libc++, libc++abi and libunwind as Mac libraries.
- **`objc/`** builds Apple's Objective-C runtime (objc4) for Anuvad.
- **`swift/`** builds the Swift runtime (`libswiftCore`) as a Mac library, with Kalpa's own Swift
  compiler (ADR-A005).

What runs today: Mac programs that use only libSystem (with Grand Central Dispatch), libc++, the
Objective-C runtime and the Swift standard library. Mac apps also need Apple's frameworks
(Foundation, AppKit and the rest).

## Foundation and friends (phase A2, in progress)

ADR-A007 decides how: Objective-C classes on CoreFoundation, as Apple's are, with Apple's
swift-foundation as the Swift half, and `NSURLSession` on curl. Progress and evidence:
`docs/gates/anuvad-a2.md` at the repository root. The test programs are in `tests/a2/`, built on a
Mac by `tests/a2/build-on-mac.sh`.

## Building

Build `dyld` with `cargo build --release --target aarch64-unknown-linux-gnu` (or x86_64). Build
`libsystem` with `libsystem/build.sh arm64|x86_64 OUTDIR`; it needs clang, with `ld64.lld` and
`llvm-nm` on PATH. Kalpa builds the packages `anuvad-dyld`, `anuvad-sdk`, `anuvad-libsystem`,
`anuvad-cxx`, `anuvad-libobjc`, `anuvad-swift`, `swift` and `lld`. `kalpa anuvadrun` runs Mac
programs on Kalpa in QEMU and compares their output with the Mac's.

Tested apps and what each still needs: `docs/compat.md`.
