# ADR-A003: How a Mac program runs on Kalpa

- Status: Accepted (2026-12-23, with the Phase A1 gate)
- Date: 2026-12-22
- Builds on: ANUVAD.md §3 (architecture), ADR-A001 (legal ground rules)

## Context

Phase A1 runs Mac programs built on a Mac, unchanged. Its gate is C, Objective-C and Swift
hello-world programs. ANUVAD.md §3 fixes the outline:

- a dyld of our own, in Rust;
- reimplemented system libraries;
- a `libsystem_kernel` that turns Darwin system calls into Linux ones;
- no kernel module.

Within that outline, one question decides everything above it: **is the code around the program
Linux code or Mac code?**

- **Linux code:** our libSystem would be ELF, calling glibc, with an adapter for every place the
  ABIs differ. arm64 variadic calls pass their arguments differently, and the layouts of
  `struct stat`, `dirent`, `FILE`, `jmp_buf`, `pthread_t`, signal frames and more differ too.
  Every Apple open-source component (objc4, libdispatch, the Swift runtime) would have to
  straddle both worlds.
- **Mac code:** our libSystem would be Mach-O, built for the Darwin ABI. Everything above the
  kernel would speak that ABI natively, and only the bottom layer would meet Linux.

## Decision

**Mach-O all the way down to the kernel.** A Mac program's process holds only Darwin-ABI code:

- the program;
- its own libraries and frameworks;
- our libSystem, libobjc, Swift runtime and frameworks, all built as Mach-O.

The only Linux-ABI code in the process is `anuvad-dyld` itself. Our libraries come from our own
sources, and from Apple's open-source components where A001 allows. They are compiled by clang
for `arm64-apple-macos` and `x86_64-apple-macos`, and linked by LLVM's Mach-O linker (`ld64.lld`).
Targeting macOS needs no macOS SDK: only clang's own freestanding headers. Kalpa's `llvm` package
has clang but no linker, and its Rust is built without `rust-lld`. So Kalpa adds an `lld` package:
lld alone, from the `llvm` package's release, built against its libLLVM. It provides `ld64.lld`
for these libraries and `ld.lld` for `anuvad-dyld`.

**`anuvad-dyld` is a static Linux program with no C library.** It is Rust (`no_std`), makes its
own system calls, and is linked at a fixed address well away from where Mach-O images go. It
starts as an ordinary Linux process. It then:

1. maps the program's segments and each library it needs, from the Anuvad root;
2. applies fixups (chained fixups; the older rebase and bind opcodes come later);
3. binds symbols the Apple way: two-level namespace, export tries, re-exports and weak imports;
4. runs initializers, dependencies first and libSystem before anything else;
5. calls `main(argc, argv, envp, apple)`, then libSystem's `exit` with its result, as macOS
   does.

It uses no thread-local storage, so it never fights libSystem for the thread pointer. After
start-up it stays in the process: libSystem's `dlopen`, `dlsym` and the image-list calls reach
it through a table of functions that it hands to libSystem's first initializer.

**The Anuvad root** is `/usr/lib/anuvad/root` (`$ANUVAD_ROOT` to override). This is the root
`anuvad missing` already checks. It mirrors the Mac's paths:

- `usr/lib/libSystem.B.dylib`
- `usr/lib/libobjc.A.dylib`
- `usr/lib/swift/libswiftCore.dylib`
- `System/Library/Frameworks/...`

An absolute install name such as `/usr/lib/libSystem.B.dylib` is looked up there.
`@rpath`, `@loader_path` and `@executable_path` follow Apple's rules.

**`libsystem_kernel` calls Linux directly.** Its system-call layer issues Linux system calls
(`svc #0` / `syscall`) itself, converting numbers, flags, structures and errors. The rest of
libSystem (stdio, `printf`, `malloc`, threads) is ordinary Darwin-ABI C on top of it. `FILE` has
Darwin's own layout, so the `putc` and `getc` macros compiled into programs work.

**The thread pointer.** Darwin keeps a thread's private data where programs read it directly:
`%gs` on x86_64, `TPIDRRO_EL0` on arm64.

- **x86_64:** Linux lets a program set `%gs` (`arch_prctl`), so even code compiled into an app
  works unchanged.
- **arm64:** `TPIDRRO_EL0` can't be written from user space. Our own libraries therefore use the
  writable `TPIDR_EL0`. An app that reads `TPIDRRO_EL0` itself (rare; system libraries do it,
  apps don't) won't work until a trap fallback exists.

**Pages.** Apple silicon has 16 KiB pages and Kalpa's arm64 kernels have 4 KiB, but arm64 Mach-O
segments are 16 KiB-aligned, so they map either way. libSystem reports 16 KiB on arm64, as Macs
do.

**Addresses.** On arm64 macOS maps nothing at or above `MACH_VM_MAX_ADDRESS`, 0x7FFFFE000000,
and the Objective-C runtime relies on it: the class pointer in an object's `isa` has 47 bits.
Linux on arm64 gives out addresses up to 1 << 48, highest first, so a class loaded there comes
back cut short. Before it maps anything, `anuvad-dyld` therefore maps every free range from that
limit up to the stack with no access, and all later mappings (libraries, `malloc`, thread stacks)
land below it, as on a Mac. It leaves free as much room under the stack as the stack's size limit
allows it to grow, plus Linux's guard gap. The reservation costs no memory: inaccessible,
unreserved mappings. On x86_64 Linux and macOS share the same 47-bit space, and arm64 kernels
with 39-bit addresses have nothing above the limit, so neither needs it.

**The macOS version.** Programs and libraries ask which macOS they're on
(`__isPlatformVersionAtLeast`, `@available`, `os_system_version_get_current_version`) and change
course on the answer. Anuvad answers **macOS 13.0**, the version its libraries are built for, so
programs and libraries take the paths that a macOS 13 Mac would. The Swift runtime, for example,
uses a different `malloc` interface from macOS 15. Anuvad's number rises as its libraries grow to
cover a newer macOS.

A program's own minimum version isn't checked against it, unlike on a Mac. Xcode stamps a
program with its SDK's version by default (A1's C hello world says macOS 26) even when it calls
nothing newer. What Anuvad really lacks shows up as missing symbols, below.

**Missing symbols** stop the launch with every missing name and the library each was expected
in, as macOS does, unless `ANUVAD_MISSING=trap` is set. With it, each missing function is bound to
a trap that names it if it's ever called. That's for bringing programs up one symbol at a time.

**Code signatures** are not checked. They protect a Mac's own security policy and aren't licence
checks (A001).

**Running a program.** `anuvad-dyld` is installed as `/usr/lib/anuvad/dyld`; `anuvad run PROGRAM
[ARGS]` runs it by hand. Its package also installs `/usr/lib/binfmt.d/anuvad.conf`, which
systemd-binfmt registers at boot, so `./hello` runs as it would on a Mac:

- Mach-O files for this computer's CPU (the 64-bit magic followed by the CPU type);
- fat files with up to 15 slices. Java class files share the fat magic, but their next four bytes
  are a version of at least 45, so they never match.

This needs the kernel's `binfmt_misc`, which Kalpa builds in (`kernel/common.config`).

**Packages.** `anuvad-dyld` (Rust, linked by `ld.lld`) and `anuvad-libsystem` (C, by clang and
`ld64.lld`, installed under the Anuvad root). Each architecture builds its own: Anuvad runs Mac
programs for the CPU it's on and doesn't translate between them.

## Consequences

- One ABI above the kernel. Apple's open-source runtimes (objc4, libdispatch, the Swift
  runtime) can be built for their own Darwin targets, with no adapters between two worlds.
- Everything libSystem does must eventually be written or ported for Darwin. That means
  stdio, locale, `malloc`, pthreads, signals and kqueue: the A1 to A2 work list.
- `anuvad-dyld` has its own `no_std` Mach-O reader. The A0 reader (`macho`, with `std`) stays
  with the tools for reports. This changes ADR-A002's plan, in which `macho` moved into `dyld/`.
