# ADR-A007: Foundation, CoreFoundation and libdispatch for Mac programs (Phase A2)

- Status: Accepted (2026-12-23); amendment accepted 2026-12-24
- Date: 2026-12-23
- Builds on: ANUVAD.md §3 and Phase A2, ADR-A001 (legal ground rules; amended here), A003 (how a Mac
  program runs), A004 (Darwin headers), A005 (the Swift runtime)

## Context

A2's gate is a Mac-built Swift tool that uses `URLSession` and `JSONDecoder`, and Apple's
open-source CoreFoundation and Foundation test suites at 90% or better.

Two gate tools are now built on the Mac with Xcode 26.2 (`anuvad/tests/a2`), each for arm64 and
x86_64 with macOS 13 as the minimum. Both fetch a JSON list over HTTP and print it sorted: one in
Swift (`URLSession`, `JSONDecoder`, `Date`, `async`/`await`), one in Objective-C (`NSURLSession`,
`NSJSONSerialization`). `anuvad missing` against A1's libraries shows what Apple's binaries
actually ask for:

| Swift tool needs | From |
|---|---|
| `JSONDecoder`, `URL`, `Date`, `Date.ISO8601FormatStyle` as Swift symbols (`$s10Foundation…`), and `String` ↔ `NSString` bridging | `Foundation.framework` |
| `NSURLSession.data(from:delegate:)`, a Swift `async` extension on the Objective-C class | `Foundation.framework` |
| The classes `NSURLSession`, `NSHTTPURLResponse` | `CFNetwork.framework` |
| The task and executor entry points (`swift_task_create` and 10 more) | `libswift_Concurrency.dylib` |

| Objective-C tool needs | From |
|---|---|
| The classes `NSString`, `NSJSONSerialization`, `NSSortDescriptor`, `NSURLSession` | `Foundation.framework` |
| The classes `NSArray`, `NSURL`; constant strings (`__CFConstantStringClassReference`) | `CoreFoundation.framework` |
| `dispatch_semaphore_create`, `_signal`, `_wait` | `libSystem` (libdispatch) |

On a Mac, as these imports show:

- Foundation is **both** Objective-C classes and Swift code, in one framework.
- Swift's `URLSession` *is* the Objective-C `NSURLSession`.
- Many basic classes (`NSArray`, `NSURL`) now live in CoreFoundation.
- CoreFoundation's types are the same objects as Foundation's (toll-free bridging).

Because of two-level namespace (A003), each symbol has to come from the same framework Apple puts
it in.

What Apple publishes, and what it covers:

- **swift-foundation** (Apache-2.0) is the Swift half of Apple's own `Foundation.framework` since
  macOS 15: `JSONDecoder`, `Data`, `Date`, `URL`, `Calendar`, `Locale`, the format styles, and
  `String` ↔ `NSString` bridging.
  - It has Apple's framework build mode (`FOUNDATION_FRAMEWORK`, used in 150 files), in which Swift
    classes such as `_NSSwiftURL`, `_NSSwiftTimeZone` and `_NSSwiftLocale` subclass the Objective-C
    `NSURL`, `NSTimeZone` and `NSLocale`.
  - In that mode it imports Apple's private modules: `_ForSwiftFoundation`, `Foundation_Private`,
    `CoreFoundation_Private` and `DarwinPrivate`. They aren't published.
  - Its internationalisation needs ICU: **swift-foundation-icu** (Apache-2.0, ICU's Unicode
    licence).
- **CoreFoundation**, inside **swift-corelibs-foundation** (Apache-2.0), is Apple's CF.
  - It keeps every place CF hands an Objective-C object to its class (`CF_OBJC_FUNCDISPATCHV`, 173
    of them; `CF_IS_OBJC`, 91), but the macros are empty for Linux.
  - Defining them makes CF toll-free bridged again, as on a Mac.
- **swift-corelibs-foundation** (Apache-2.0) is a whole Foundation in Swift for Linux, with
  `URLSession` over libcurl (FoundationNetworking). It is built without Objective-C (Apple lists its
  Mac version as "macOS 99"), so its classes can't be Apple's Objective-C classes. Its code is
  still a useful reference, and a source of algorithms.
  - Its test suite, `Tests/Foundation`, has **2,043 XCTest tests**. It also builds against Apple's
    own Foundation on a Mac: its `Imports.swift` has that path.
- **libdispatch** (Apache-2.0; swift-corelibs-libdispatch is the same source) builds for Mac or
  Linux. On a Mac, dispatch objects are Objective-C objects (`OS_OBJECT_USE_OBJC`).
- **The Objective-C half of Foundation is closed**: `NSString`, `NSArray`, `NSDictionary`,
  `NSJSONSerialization`, `NSRunLoop` and the rest, and all of CFNetwork. So are Foundation's
  headers, which decide the Swift names of these classes and so the Swift symbols apps import.
- **GNUstep base and Darling's Foundation** are Objective-C Foundations (LGPL-2.1). They target
  their own runtime and CoreFoundation, not Apple's binary interface, and A001 keeps them out unless
  an ADR lets them in.

## Decision

Build Anuvad's Foundation the way Apple's is built: Objective-C classes on CoreFoundation, with
swift-foundation as the Swift half.

1. **libdispatch** is Apple's libdispatch, built as Mach-O into `libSystem` (where a Mac has it),
   with dispatch objects as Objective-C objects as on a Mac.
   - Inside, it uses its Linux event code (epoll, eventfd, timerfd) through Anuvad's system calls,
     so it needs no Mach ports.
   - Its Swift overlay `libswiftDispatch` comes from the same source.
2. **More of the Swift runtime**, from Swift 6.3.3 like `libswiftCore` (A005): `libswift_Concurrency`
   and the platform overlays `libswiftDarwin`, `libswiftObjectiveC` and `libswiftCoreFoundation`.
   - The Mac-only overlays apps link weakly (`libswiftXPC`, `libswiftIOKit`) wait for their phases;
     a missing weak library is allowed.
3. **CoreFoundation.framework** is Apple's CF from swift-corelibs-foundation, built as Mach-O, with
   Anuvad's definitions of the Objective-C dispatch macros, so CF objects are Foundation objects.
   - The classes a Mac has moved into CoreFoundation (`NSArray`, `NSURL` and others) are exported
     from it.
4. **Foundation.framework** has two halves:
   - **Objective-C classes written for Anuvad**, on CoreFoundation, as Apple's are: `NSString` and
     the other class clusters over CF, the collections, `NSNumber`, `NSData`, `NSError`, `NSDate`,
     `NSJSONSerialization`, `NSRunLoop`, `NSThread`, `NSNotificationCenter`, `NSOperationQueue`,
     `NSFileManager`, `NSUserDefaults`, `NSBundle` and so on. `anuvad missing` and the test suite
     decide the order.
     - swift-corelibs-foundation's Swift code is a reference and a source of algorithms (Apache-2.0).
       GNUstep and Darling are not used.
   - **swift-foundation's Swift code** in Apple's framework mode, built by Kalpa's Swift compiler.
     - Anuvad writes the private modules it imports (`_ForSwiftFoundation`, `Foundation_Private`,
       `CoreFoundation_Private`, `DarwinPrivate`), declaring only what swift-foundation uses.
     - Anuvad also writes the few Swift pieces of Apple's overlay that aren't in swift-foundation,
       such as `URLSession`'s `async` methods.
     - swift-foundation-icu is built in for `Locale`, `Calendar` and the format styles.
5. **Anuvad writes Foundation's Objective-C headers.** They are never shipped to apps, but they
   matter for the Swift half: they decide each class's and method's Swift name, and so the Swift
   symbols apps import.
   - A check on the build Mac compares the Swift symbols they produce with the symbol lists in the
     Mac's SDK (its `.tbd` files). It reads names only, as `anuvad missing` reads apps, and nothing
     from the SDK is copied or shipped.
   - The same check catches a symbol exported from the wrong framework.
6. **CFNetwork.framework**: `NSURLSession` and its classes, written for Anuvad on **libcurl**,
   following swift-corelibs-foundation's FoundationNetworking.
   - Kalpa gets a new `curl` package, built from source.
   - TLS comes from Kalpa's OpenSSL, and certificates from Kalpa's store.
7. **anuvad-machd**, ANUVAD.md's userspace Mach server, comes last in A2. It is scoped to what the
   test suite needs: ports and rights, `mach_msg` with out-of-line memory over memfd, bootstrap
   lookup, task and thread self ports, and `CFMachPort`/`NSMachPort`.
   - Neither gate tool uses Mach messaging: libdispatch and the run loop wake through Linux
     primitives inside.
   - Messages between processes (XPC) stay in A7.

### The gate, made exact

- **The tools:** both gate tools, Swift and Objective-C, built on the Mac for arm64 and x86_64. They
  fetch from a web server inside the Kalpa VM and print exactly what they print on the Mac.
- **The test suite:** swift-corelibs-foundation's `Tests/Foundation` at the Swift 6.3.3 tag.
  - It is built on the Mac against Apple's Foundation.
  - XCTest is compiled from swift-corelibs-xctest and linked into the test program, so the program
    needs no XCTest framework of Apple's.
  - First it runs on the Mac. The tests that pass there are the baseline, and 90% of the baseline
    must pass on Kalpa.
  - swift-foundation's own tests (1,640, swift-testing) need `@testable` access to Foundation's
    internals, which Apple's Foundation doesn't allow. So they can't be built against it, and they
    aren't part of the gate.

### A001, amended

Added to the allowed Apple open source:

- **swift-foundation** and **swift-foundation-icu** (Apache-2.0; ICU's Unicode licence);
- **swift-collections** (Apache-2.0), which swift-foundation builds into itself.

Other new source:

- **curl** (curl licence, MIT-style), as a Kalpa package.

Not changed:

- GNUstep and Darling stay out.
- Nothing from the macOS SDK is shipped or built from. Checking symbol names against it on the
  build Mac is the only use.

## Amendment (accepted 2026-12-24): step 2, as built

Step 2 (Concurrency and the overlays) runs on arm64: A2's Concurrency, dispatch, Objective-C
dispatch, lock, semaphore and terminal tests print what a Mac prints, and A1's 17 programs still do.
Building it settled points the decision above left open, and found things to fix. **Decided:**

1. **Where each overlay comes from.** All are from sources A001 already allows:
   - `libswiftDarwin`: Swift **6.2.3**'s `stdlib/public/Platform`. It is the last release that has
     Darwin's overlay; the rest of the runtime stays 6.3.3. Its module map (`Darwin` owns every
     header `darwin.h` pulls in) and `MacTypes.h` are Anuvad's, in the SDK.
   - `libswiftObjectiveC`: objc4's `ObjectiveC/ObjectiveC.swift`.
   - `libswiftDispatch`: libdispatch's `src/swift`, without `Schedulers+DispatchQueue.swift`, which
     makes queues Combine schedulers; it waits for Combine (A7).
   - `libswift_Builtin_float` and `libswift_DarwinFoundation1`, `2` and `3`: the names macOS 26
     splits Darwin's overlay into, which a program built for macOS 26 links. Each is a stub that
     re-exports `libswiftDarwin`.
2. **`libswiftCoreFoundation` moves to step 3**, with CoreFoundation itself.
3. **Blocks are Objective-C objects**, as on a Mac. libclosure is built with `HAVE_OBJC=1`, with its
   `data.m` classes (`__NSStackBlock__`, `__NSMallocBlock__` and the rest), linked upward to libobjc
   as libdispatch's classes are. Swift retains a block with `objc_retain`, which sends it `-retain`;
   without the classes the first `DispatchQueue.async` crashed. CoreFoundation will make `NSBlock`
   their parent (step 3), as on a Mac.
4. **Swift's dispatch executor uses nanoseconds.** It converts deadlines to Mach ticks itself, with
   arm64 Macs' fixed timebase of 125/3, but Anuvad's Mach clock counts nanoseconds on both CPUs
   (`mach_timebase_info` is 1/1), so `Task.sleep` ended 42 times early. Anuvad's Swift runtime takes
   the branch Swift uses for Intel. The alternative, Mac-like 24 MHz ticks on arm64, would change
   every clock in libSystem and libdispatch; programs that ask `mach_timebase_info` work either way.

Fixed in libdispatch for Anuvad (`libdispatch.patch`); the first two are upstream bugs, to report:
- Without kernel QoS support, `dispatch_get_global_queue` compared a `dispatch_qos_t` with
  `qos_class_t` constants: `QOS_CLASS_MAINTENANCE` is 5, `DISPATCH_QOS_USER_INITIATED`, so
  user-initiated work went to the background queues. Each class now has its own queues, as on a Mac.
- Swift's cooperative queues, which a Mac's kernel provides, are concurrent queues here. Upstream
  leaves their reference count at 0, but objects count from 1, so the first retain was taken for a
  resurrection. They now hold one reference that is never released.
- The Mac's `<sys/event.h>` gives signal sources `EV_DISPATCH`, which made their `signalfd`
  one-shot, so a signal source saw only the first signal. They stay level-triggered, as on Linux.

Also found: a counter in A2's Objective-C dispatch test was a plain `int` incremented from several
threads at once, so a busy Mac could print "FAILED". It's atomic now, and waits up to 5 seconds.

Still to do in step 2: the six math functions above (ADR-A006's amendment), Intel, the recipes, and
the Kalpa VM runs.

## Consequences

- Apps get Apple's real Swift Foundation code, so its behaviour and `Data`'s inlined layout match.
  Swift code compiled into apps depends on that layout.
- The Objective-C half is the large, open-ended part. Foundation's public classes number in the
  hundreds. They are written as apps need them, and `anuvad missing` tracks the remainder
  (`docs/compat.md`).
- Writing Foundation's headers is a large job in its own right. The `.tbd` check keeps them honest.
- Each new swift-foundation release may need Anuvad's private modules updated.
- Kalpa gains `curl`.
- A2's order:
  1. libdispatch;
  2. Concurrency and the overlays;
  3. CoreFoundation;
  4. Foundation's core classes and swift-foundation;
  5. CFNetwork (the gate tools run here);
  6. the test suite, up to 90%;
  7. machd.
