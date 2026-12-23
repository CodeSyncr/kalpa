# Anuvad A1 gate evidence: Mac programs run on Kalpa

- Date: 2026-12-23
- Result: **PASS**, accepted ("go") on 2026-12-23. The runs on real hardware stay open below.
- Gate (ANUVAD.md, A1): C, Objective-C and Swift hello-world binaries built **on a Mac** run on
  Kalpa (x86_64 PC, plus arm64 on RK3588).
- Mac: Apple M1, macOS 26.3.1, Xcode 26.2 (macOS SDK 26.2). The C and Objective-C programs target
  macOS 26.0, the Swift ones macOS 13.0. There is no Intel Mac. The Intel programs' expected output
  is what they print on this Mac under Rosetta 2.
- Harness: `kalpa anuvadrun IMAGE DIR` (`tools/kalpa/cmd/kalpa/anuvadrun.go`). One command:
  - It composes a test image with Anuvad's packages: `anuvad`, `anuvad-dyld`, `anuvad-libsystem`,
    `anuvad-cxx`, `anuvad-libobjc` and `anuvad-swift`. The aarch64 image is the whole desktop; the
    PC image is the console system (`@core`), as its desktop isn't built for x86_64.
  - It boots the image and copies in DIR: each Mac program, with what it printed on the Mac.
  - It checks that `anuvad-dyld` is registered for Mach-O programs (binfmt_misc).
  - It runs each program as a plain `./NAME` and compares standard output, standard error and the
    exit code with the Mac's, then runs one of them again through `anuvad run`.
- Where each ran:
  - aarch64: QEMU on the Mac's own CPU (`hvf`).
  - x86_64: QEMU emulating a whole PC (TCG) in the build container. There is no Intel PC yet.
- Decisions: ADR-A003 (how Mac programs run; accepted with this gate), A004 (Darwin headers), A005 (the
  Swift runtime and the Swift compiler that builds it, with its amendments), A006 (the math library).

## Checklist

| Check | arm64 | x86_64 (PC) |
|---|---|---|
| C hello world built on a Mac runs on Kalpa | **Pass** in QEMU | **Pass** in QEMU |
| Objective-C hello world (objc4's runtime, a class and a message send) | **Pass** in QEMU | **Pass** in QEMU |
| Swift hello world (Swift 6.3.3's runtime, built from source) | **Pass** in QEMU | **Pass** in QEMU |
| 14 more programs: printf, threads, C++ exceptions, unwinding, number parsing, locales, character tables, memory, one-time initialisation, deep stacks, sleeping through a pause, floating-point flags, long-double printf | **Pass**, identical apart from `fenvtest`'s 7 reviewed lines | **Pass**, identical apart from `fenvtest`'s 13 reviewed lines |
| Real hardware | **Open**: RK3588 board | **Open**: an Intel PC |
| Total | **PASS**, 19 of 19 checks in 2m1s | **PASS**, 19 of 19 checks in 4m55s |

```
==== Mac programs on kalpa-qemu-aarch64: PASS in 2m1s
  PASS  anuvad-dyld installed and registered for Mach-O programs (binfmt_misc)
  PASS  ./bigstack: output identical to the Mac's (2 lines), nothing on standard error
  PASS  ./ctype-dump: output identical to the Mac's (277 lines), nothing on standard error
  PASS  ./cxxtest: output identical to the Mac's (40 lines), standard error identical too
  PASS  ./fenvtest: output the Mac's apart from 7 reviewed lines (108 lines), nothing on standard error
  PASS  ./hello-c: output identical to the Mac's (1 lines), nothing on standard error
  PASS  ./hello-c-args: output identical to the Mac's (1 lines), nothing on standard error
  PASS  ./hello-objc: output identical to the Mac's (1 lines), nothing on standard error
  PASS  ./hello-swift: output identical to the Mac's (1 lines), nothing on standard error
  PASS  ./ldprintf: output identical to the Mac's (12619 lines), nothing on standard error
  PASS  ./locale-names: output identical to the Mac's (299 lines), nothing on standard error
  PASS  ./mstress: output identical to the Mac's (1 lines), nothing on standard error
  PASS  ./numparse: output identical to the Mac's (71038 lines), nothing on standard error
  PASS  ./oncetest: output identical to the Mac's (1 lines), nothing on standard error
  PASS  ./pausesleep: output identical to the Mac's (4 lines), nothing on standard error
  PASS  ./printf-test: output identical to the Mac's (1745 lines), standard error identical too
  PASS  ./threads: output identical to the Mac's (14 lines), nothing on standard error
  PASS  ./unwind: output identical to the Mac's (5 lines), nothing on standard error
  PASS  anuvad run ./bigstack: the same output
```

Image: `kalpa-qemu-aarch64.raw`, sha256 `54de3f5b…93f91e`, 157 packages.

```
==== Mac programs on kalpa-pc: PASS in 4m55s
  PASS  anuvad-dyld installed and registered for Mach-O programs (binfmt_misc)
  PASS  ./bigstack: output identical to the Mac's (2 lines), nothing on standard error
  PASS  ./ctype-dump: output identical to the Mac's (277 lines), nothing on standard error
  PASS  ./cxxtest: output identical to the Mac's (40 lines), standard error identical too
  PASS  ./fenvtest: output the Mac's apart from 13 reviewed lines (144 lines), nothing on standard error
  PASS  ./hello-c: output identical to the Mac's (1 lines), nothing on standard error
  PASS  ./hello-c-args: output identical to the Mac's (1 lines), nothing on standard error
  PASS  ./hello-objc: output identical to the Mac's (1 lines), nothing on standard error
  PASS  ./hello-swift: output identical to the Mac's (1 lines), nothing on standard error
  PASS  ./ldprintf: output identical to the Mac's (12619 lines), nothing on standard error
  PASS  ./locale-names: output identical to the Mac's (299 lines), nothing on standard error
  PASS  ./mstress: output identical to the Mac's (1 lines), nothing on standard error
  PASS  ./numparse: output identical to the Mac's (71038 lines), nothing on standard error
  PASS  ./oncetest: output identical to the Mac's (1 lines), nothing on standard error
  PASS  ./pausesleep: output identical to the Mac's (4 lines), nothing on standard error
  PASS  ./printf-test: output identical to the Mac's (1745 lines), standard error identical too
  PASS  ./threads: output identical to the Mac's (14 lines), nothing on standard error
  PASS  ./unwind: output identical to the Mac's (5 lines), nothing on standard error
  PASS  anuvad run ./bigstack: the same output
```

Image: `kalpa-pc.raw`, sha256 `267fae14…03328e9`, 62 packages.

The three hello worlds print, on the Mac and on Kalpa:

```
Hello from C, built on a Mac (0 arguments)
Hello from Objective-C, built on a Mac (class Greeter)
Hello from Swift, built on a Mac
```

## The reviewed differences

`fenvtest` prints the floating-point exception flags each of about 100 math calls raises. A run
passes only if its difference from the Mac's output is exactly the reviewed one, line for line. Every
reviewed line is a flag, never a result, except the last one in the Intel list:

- **Both CPUs:**
  - `fmod(1, 0)`, `fmod(inf, 1)` and `fmodf(1, 0)`: IEEE 754 requires "invalid". LLVM's library
    raises it; Apple's doesn't.
  - `exp2(3) = 8` (and on Intel `exp2(-1074)`): LLVM raises "inexact" for these exact results. C
    leaves "inexact" from library functions unspecified (C17 F.10).
  - `log10f(100) = 2`: Apple raises "inexact" for this exact result; LLVM doesn't.
- **arm64 only:** `exp2(-1075) = 0` and `sinf(0x1p-140)` are tiny and inexact, so IEEE requires
  "underflow". LLVM raises it; Apple's arm64 library doesn't.
- **Intel only:**
  - "denormal" is Intel's flag for a subnormal operand, which isn't part of C. Apple's code works on
    subnormal inputs with SSE and x87 instructions and sets it; LLVM's and musl's read the bits and
    don't.
  - `exp(-0x1.74910d52d3051p+9) = 0x1p-1074`: Apple's Intel library raises "underflow"; LLVM's
    doesn't.
  - `sinl` and `cosl` of `0xd.1ba8323fe558c61p+13284`: Anuvad's (musl's) are within 0.06 units of
    the true value. The Mac's, through Rosetta, are wrong in every digit.

## Also checked

| Check | Result |
|---|---|
| All 17 programs on both CPUs, in Linux containers, against Anuvad's development build | **34 of 34** the same as the Mac |
| The 17 Intel programs on the **packaged** x86_64 libraries, in Linux containers | **17 of 17** the same as the Mac |
| `anuvad-swift` built by the stage-2 compiler compared with the one built by stage 1 (aarch64) | Byte-identical (payload `332fc787…`) |
| The packaged `swiftc` compiles, links and runs a Swift program on Linux (aarch64) | Passes once `gcc` is installed (see the open items) |

## What Mac apps still need

`anuvad missing`, run again with A1's libraries (`anuvad/docs/compat.md`):

- **Xcode 26.2 (arm64):** 35,858 → 31,716 missing system symbols; Anuvad provides 11.6%.
  libswiftCore went from 3,096 missing to 87, libobjc from 179 to 0, libc++ from 504 to 103 and
  libSystem from 1,913 to 1,375.
- **The 12 test apps:** Anuvad provides 25–41% of each one's system imports. None loads yet: each
  links frameworks (AppKit, Foundation, CoreFoundation and others), which come in A2 and later.

## Packages

Built from source for both CPUs: aarch64 natively, x86_64 under Rosetta (ADR-0005, ADR-A005).

| Package | Version | What it is |
|---|---|---|
| `anuvad` | 0.1.0-2 | The `anuvad` command (mount, missing, run) |
| `anuvad-dyld` | 0.1.0-2 | Anuvad's Mach-O loader (Rust), registered with binfmt_misc |
| `anuvad-sdk` | 0.1.0-2 | The headers and stubs Anuvad's libraries build against (ADR-A004); not shipped |
| `anuvad-libsystem` | 0.2.0-3 | libSystem: Darwin's C library on Linux, with LLVM's libc and musl's 80-bit math (ADR-A006) |
| `anuvad-cxx` | 23.1.6-1 | LLVM's libc++, libc++abi and libunwind as Mac libraries |
| `anuvad-libobjc` | 951.7-2 | Apple's Objective-C runtime (objc4) |
| `anuvad-swift` | 6.3.3-1 | The Swift runtime (`libswiftCore`) as a Mac library |
| `swift` | 6.3.3-1 | Kalpa's Swift compiler, built twice; the second build ships (ADR-A005) |

The x86_64 `swift` took about 5 h 5 min under Rosetta, against 2 h natively (ADR-A005).

## Open

- **Real hardware.** The gate names an Intel PC and the RK3588 board. Both CPUs pass in QEMU; neither
  has run on hardware.
- **The aarch64 `swift` package needs a rebuild** (about 2 h). The recipe now lists `gcc` at run
  time, which the compiler needs to link programs. Nothing in this gate uses that package. The
  rebuild waits for more free space on the Mac's internal disk.
- **The test programs aren't in the repository yet.** Their sources, the Mac-built binaries and the
  scripts live in the build output (`out/anuvad-test/a1`).
- **No `swift-driver`.** Kalpa's compiler uses Swift's deprecated built-in driver and warns on every
  run.
- **Upstream bugs.** Testing found two bugs in LLVM's libc and one in musl's `fmal`. Anuvad works
  around them; they aren't reported yet.
