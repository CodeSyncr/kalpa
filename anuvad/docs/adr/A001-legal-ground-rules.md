# ADR-A001: Legal ground rules

- Status: Accepted (ANUVAD.md §2)
- Date: 2026-12-22

## Decision

- Anuvad is a **reimplementation**, which is legal to build and ship, as Wine and Darling are.
- **Apple binaries are never shipped**: no frameworks, dylibs, SDKs, Xcode or macOS images.
  Users supply their own Xcode.
- Apple's open-source components may be used under their licences: CF-Lite, `objc4`,
  `libdispatch`, `swift`, `swift-corelibs-foundation`, `swift-corelibs-xctest`, `ld64`, `dyld` (as
  reference), and `xnu` headers (APSL / Apache-2.0). ADR-A004 adds `Libc`, `libpthread`,
  `libplatform`, `libmalloc` and `libclosure` (APSL 2.0), and LLVM's libc++, libc++abi, libunwind
  and compiler-rt (Apache-2.0 with the LLVM exception). ADR-A006 adds LLVM's libc (Apache-2.0
  with the LLVM exception) and musl's math code (`src/math`, MIT, with the permissive notices its
  files carry) for Intel's 80-bit math functions; its 2026-12-24 amendment widens musl to the math
  functions LLVM's libc lacks, on both CPUs. ADR-A007 adds `swift-foundation`,
  `swift-foundation-icu` (Apache-2.0; ICU's Unicode licence) and `swift-collections`
  (Apache-2.0), and curl (curl licence) as a Kalpa package. The macOS SDK's symbol lists may be read
  on the build Mac to check Anuvad's exports; nothing from the SDK is copied or shipped.
- GNUstep (LGPL) and Darling (GPLv3) may be reused only by a further ADR. That ADR must record the
  licence impact on Kalpa first.
- Users are told, in the first-run sheet, that Apple's Xcode and macOS SDK licence agreement limits
  use to Apple-branded hardware. Running them on Kalpa is the user's own decision. Anuvad doesn't
  bypass any licence check or DRM.

## How Phase A0 keeps to it

- The disk image, package and archive readers are written from the published formats and from
  inspecting images made on a Mac. No Apple code is used.
- The tests use apps' own distributed images and images made with `hdiutil`, kept outside the
  repository. Reports such as `anuvad missing` list symbol names, which are interface facts, and
  ship no Apple code or data.
- LZFSE and LZVN come from `lzfse_rust`, an independent Rust implementation (MIT/Apache-2.0).
  Apple's own `lzfse` (BSD-3-Clause) would also have been allowed.
