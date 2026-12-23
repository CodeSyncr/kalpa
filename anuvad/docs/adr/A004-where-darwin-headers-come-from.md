# ADR-A004: Where the Darwin headers and runtimes come from

- Status: Accepted (2026-12-22)
- Date: 2026-12-22
- Builds on: ADR-A001 (legal ground rules), ADR-A003 (Mach-O all the way down)
- Changes: ADR-A001's list of Apple open-source components

## Context

ADR-A003 builds Anuvad's libraries as Mach-O, for macOS targets, without the macOS SDK. The SDK
can't be used: it comes with Xcode, under Apple's Xcode licence, and A001 forbids shipping it.

libSystem so far needs only clang's own freestanding headers. Anuvad declares the rest itself
from published interfaces, as Wine does for Windows. For example, `FILE` has macOS's layout
because compiled programs reach into it.

The next layer is different. objc4 (the Objective-C runtime, A1's Objective-C gate),
libdispatch, CoreFoundation and the Swift runtime include a large share of the SDK. objc4 alone
includes:

- the C library and POSIX headers;
- `pthread.h` and its private headers;
- `mach/*` and `mach-o/*`, including dyld's private interfaces;
- `os/lock_private.h` and other `os/*` headers;
- `malloc/malloc.h`, `Block.h`, `libunwind.h`, `dispatch/dispatch.h`;
- the C++ standard library.

All of these exist as open source:

- **Apple, APSL 2.0:** xnu, Libc, libpthread, libplatform, libmalloc, libclosure (Blocks) and
  dyld. Apple publishes each with its source releases.
- **LLVM, Apache-2.0 with the LLVM exception:** libc++, libc++abi, libunwind and compiler-rt.

A001 names CF-Lite, objc4, libdispatch, swift, swift-corelibs-foundation, swift-corelibs-xctest,
ld64, dyld (as reference) and xnu headers. It doesn't name Libc, libpthread, libplatform,
libmalloc or libclosure. They come from the same place under the same licence, but the list
reads as complete, so using them needs a decision.

## Options

1. **Write every header ourselves** from documentation and the ABI, as Wine does. This is legally
   the cleanest. But it means thousands of declarations that must match Apple's byte for byte,
   and objc4 and libdispatch use private headers that are documented only by their sources.
2. **Use Apple's open-source headers and sources under APSL 2.0** (recommended). This adds Libc,
   libpthread, libplatform, libmalloc and libclosure to A001's list, alongside the xnu headers and
   dyld it already names. LLVM's libc++, libc++abi, libunwind and compiler-rt provide C++ and
   unwinding. Anuvad writes its own headers only where no open source exists.
3. **Use Darling's SDK tree.** Darling has already assembled most of this. But it's GPLv3, and A001
   allows Darling only through an ADR that records the licence impact on Kalpa. It's also more than
   Anuvad needs.

## Decision

**Option 2.** The Darwin headers come from Apple's open-source releases of xnu, Libc, libpthread,
libplatform, libmalloc, libclosure, dyld, objc4 and libdispatch, under APSL 2.0. C++ and unwinding
come from LLVM's libc++, libc++abi, libunwind and compiler-rt. Anuvad writes its own headers only
where neither covers what's needed.

- **Which headers:** only the headers and sources that Anuvad's libraries compile against. They're
  fetched by recipe at a pinned release, with checksums, like every other source. Nothing is taken
  from Xcode or a Mac.
- **Implementations:** the implementations behind those headers remain Anuvad's (libSystem) or
  come from the same projects where they port cleanly: libclosure's Blocks runtime, and objc4
  itself.
- **Licence:** APSL 2.0 is a file-level licence. Changes to an APSL file are published under APSL,
  and Kalpa's own files keep their own licences. Every package that contains APSL files says so in
  its licence field.

## Consequences

- The objc4 port for A1's Objective-C gate can start. libdispatch, CF and the Swift runtime follow
  the same route.
- An "Anuvad SDK" folder is assembled at build time from these releases, and it's what Anuvad's
  Mach-O libraries are compiled against. It ships with the build packages only, not in images, and
  never holds anything from Xcode.
- A001's list grows by five Apple projects, all under APSL 2.0 as objc4 already is.
