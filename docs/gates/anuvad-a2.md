# Anuvad A2 progress: Foundation and friends

- Status: **in progress**: step 1 of 7 (libdispatch) is done; step 2 runs on arm64 in containers.
- Gate (ANUVAD.md, A2, made exact in ADR-A007):
  - The two gate tools (`anuvad/tests/a2/fetchjson.swift` and `fetchjson.m`), built on a Mac for
    arm64 and x86_64, fetch JSON from a web server inside the Kalpa VM and print exactly what they
    print on the Mac.
  - swift-corelibs-foundation's test suite, built on the Mac, passes on Kalpa for at least 90% of
    the tests that pass on the Mac.
- Mac: Apple M1, macOS 26.3.1, Xcode 26.2. The test programs target macOS 13.0. There is no Intel
  Mac; the Intel programs' expected output is what they print on this Mac under Rosetta 2.
- Decision: ADR-A007 (accepted 2026-12-23; its amendment for step 2 accepted 2026-12-24), and ADR-A006's
  amendment (musl for the math functions LLVM's libc lacks, accepted 2026-12-24).

## Steps

| Step | State |
|---|---|
| 1. libdispatch, in libSystem | **Done**: passes in Linux containers and on Kalpa VMs, both CPUs. Its Swift overlay (`libswiftDispatch`) comes with step 2 |
| 2. Swift Concurrency and the overlays | **In progress**: arm64 passes in Linux containers, and the math library on both CPUs. Next: the recipes, Intel's Swift, and the Kalpa VM runs |
| 3. CoreFoundation | Not started |
| 4. Foundation's core classes and swift-foundation | Not started |
| 5. CFNetwork (the gate tools should run here) | Not started |
| 6. The test suite, up to 90% | Not started |
| 7. machd | Not started |

## Step 1: libdispatch

Apple's libdispatch 1542.100.32 is built into `libSystem.B.dylib` for a Mac target, as Apple builds
it, with the changes in `anuvad/libsystem/dispatch/` (see `prelude.h` and `libdispatch.patch`):

- **No kernel workqueues or Mach ports.** It runs its own worker threads and its Linux event code
  (epoll, eventfd, timerfd, signalfd), through hidden `__anuvad_linux_*` calls in libSystem
  (`src/linuxev.c`).
- **Dispatch objects are Objective-C objects**, as on a Mac. libSystem links `libobjc.A.dylib`
  upward, and libdispatch's initializer starts the Objective-C runtime in every program.
- **Source types the epoll code has no events for** (process, file, memory pressure, Mach ports
  and the rest) exist, so programs that name them load, but creating one returns NULL, as a bad
  request does on a Mac (`dispatch/sources.c`). Process and file sources come later, on pidfd and
  inotify.
- **Not built:** Mach channels (`dispatch_mach_*`, for XPC: A7 and machd) and firehose logging.

libSystem gained what libdispatch needs and was missing: signals with Mac numbering and
`ucontext` translation (`src/signal.c`), `fcntl`, `getsockopt`/`setsockopt`, `sysctl` and
`sysctlbyname`, `rand`, Mach semaphores, thread ports, work intervals and libpthread's private
calls for libdispatch.

Problems found on the way, all fixed:

- **The function tables.** libdispatch finds a dispatch object's functions just past its
  Objective-C class, where Apple's linker order file puts them. Without it every object called
  whatever data followed its class. The build now uses the order file and checks all 19 tables'
  places after linking.
- **Swift's cooperative queues had no thread pool** in libdispatch's own-threads mode, which Apple
  never builds, so the first use of a global queue crashed. They are now concurrent queues on the
  global ones, libdispatch's fallback on a Mac without the kernel's cooperative pool.
- **Signal sources missed signals.** Linux libdispatch sends a caught signal to the thread that
  installed the source, but the event loop only sees signals pending on its own thread. The
  signal now goes to the event loop's thread.
- **`DISPATCH_QUEUE_CONCURRENT` wasn't exported.** ld64.lld gives an alias its target's
  visibility; the target is now exported.
- **ld64.lld can't link a library upward**: it ignores `-upward-l`. `dispatch/upward.sh` turns the
  libobjc link into an upward one after linking.
- **`os_unfair_lock` didn't match Apple's encoding.** objc4 takes its locks with Apple's inline
  code, which writes the thread's Mach port into the lock word and calls libSystem only under
  contention. libSystem's own lock code wrote the thread id instead. The two agreed until this
  step changed thread ports to the Mac's form, after which a contended lock in the Objective-C
  runtime aborted about once in 40 runs. libSystem now stores the port and marks waiters as a
  Mac does (bit 0 cleared), and `locktest` checks the mix.
- **Exceptions:** the client callouts are built without C++ exceptions, as Apple's are, so
  libSystem doesn't need libc++abi.
- **Test harness:** QEMU's user-mode emulator put Intel programs' memory above 2^47, where the
  Objective-C runtime's pointer flags break. Now that every program starts that runtime, the
  floating-point test runs under QEMU with an unlimited stack, which keeps memory below.

### Tests

Three new test programs, built on the Mac (`anuvad/tests/a2/build-on-mac.sh`):

- `dispatchtest.c`: 21 checks: serial order, groups, global queues, barriers, `dispatch_apply`,
  semaphores and their timeouts, `dispatch_once`, `dispatch_after`, timers, read, signal and
  data-add sources, queue-specific data through a target queue, `dispatch_data`, `dispatch_io`,
  suspend and resume, work-item blocks, and the main queue from `dispatch_main`.
- `dispatchtest-objc.m`, under ARC: the dispatch classes' names, `isKindOfClass:`, ARC's retains
  through properties and blocks, weak references, objects captured by blocks being freed, and
  work-item autorelease pools.
- `locktest.c`: 8 threads sharing one `os_unfair_lock`, half the time through Apple's inline
  fast path and half through libSystem's calls.

| Check | arm64 | x86_64 |
|---|---|---|
| `dispatchtest`, identical to the Mac (Linux containers; Intel under Rosetta) | **Pass** | **Pass** |
| `dispatchtest-objc`, identical to the Mac | **Pass** | **Pass** |
| `locktest`, identical to the Mac | **Pass** | **Pass** |
| All three, 20 more times each | **Pass**, 60 of 60 runs | **Pass**, 60 of 60 runs |
| A1's 17 programs again, on the new libSystem (containers) | **Pass** | **Pass** |
| The three and A1's 17 once more, on the packaged `anuvad-libsystem` 0.2.0-4 (containers) | **Pass** | **Pass** |
| On Kalpa itself: A1's 17 programs and these 3 (`kalpa anuvadrun`, 22 checks) | **Pass** in 2m57s (QEMU on the Mac's CPU) | **Pass** in 8m5s (QEMU emulating a PC) |

## Step 2: Swift Concurrency and the overlays

Built from source for arm64 (Linux containers, 2026-12-24):
- `libswift_Concurrency`, from Swift 6.3.3 with `libswiftCore` (`anuvad/swift/build.sh`).
- `libswiftDarwin`, `libswiftObjectiveC`, `libswiftDispatch`, and the four macOS 26 names
  that re-export Darwin (`anuvad/swift/overlays.sh`; sources in ADR-A007's amendment).
- In libSystem: libclosure's block classes (`HAVE_OBJC=1`), named semaphores (`sem_open` and the
  rest, as XNU's), the Mac's terminal `ioctl`s on Linux's `termios2`, `memset_s`, and the rest of
  the `float` math functions the overlays use, from LLVM's libc.

### Tests

Five new test programs, built on the Mac (`anuvad/tests/a2/build-on-mac.sh`):
- `concurrencytest.swift`: `async let`, task groups (with errors and cancellation), actors,
  checked and unsafe continuations, async streams, `Task.sleep` and clocks, cancellation, task
  locals, the main actor, priorities, 10,000 child tasks, and detached tasks.
- `dispatchtest-swift.swift`: the Dispatch overlay: serial order, barriers, groups, semaphores,
  `concurrentPerform`, `asyncAfter`, work items and their cancellation, queue-specific data,
  `dispatchPrecondition`, labels and QoS, timer, signal and read sources, `DispatchData`, and the
  main queue.
- `darwintest.swift`: the Darwin overlay: `errno`, files, `stat`, math (with the tuple-returning
  functions), `vsnprintf`, `qsort` with a Swift closure, clocks, and pthreads.
- `semtest.c`, `ioctltest.c`, `mathtest.c`: named semaphores, terminal settings on a pty, and the
  `float` math the overlays use, with its flags.

| Check (arm64, Linux containers) | Result |
|---|---|
| `concurrencytest`, identical to the Mac | **Pass** (20 lines) |
| `dispatchtest-swift`, identical to the Mac | **Pass** (19 lines) |
| `darwintest`, identical to the Mac | **Pass** (29 lines; it had stopped at `lgamma_r` before musl's functions) |
| `mathtest2`: every `libsystem_m` function at edge inputs, with flags | **Pass**: 57 lines differ, all reviewed (`known/README`) |
| `mathacc.py`: 69 functions, 2,000 inputs each, against exact values (mpmath) | **Pass** (ADR-A006's amendment has the numbers) |
| `semtest`, `ioctltest`, identical to the Mac | **Pass** |
| `mathtest`, identical apart from 13 reviewed lines (`known/mathtest-arm64.diff`) | **Pass** |
| `mathcheck.py SET=a2`: 24 functions, 20,000 inputs each, within one unit of the Mac | **Pass** |
| Step 1's three tests and A1's 17 programs again, on the new libSystem | **Pass** |

| Check (Intel, Linux containers; the math tests under QEMU, whose x87 is exact) | Result |
|---|---|
| `mathtest2`, Intel's 80-bit functions too | **Pass**: 66 lines differ, all reviewed (`known/README`) |
| `mathacc.py`: 97 functions (28 of them 80-bit), 194,000 inputs | **Pass** (ADR-A006, "Built, Intel") |
| `mathtest`, identical apart from 8 reviewed lines | **Pass** |
| `semtest`, `ioctltest`, step 1's three tests, and A1's 17 programs | **Pass** |

The Swift tests wait for the Intel Swift runtime and overlays (the long Rosetta build).

Bugs found and fixed on the way (details in ADR-A007's amendment):
- Swift retains blocks with `objc_retain`, so blocks need their Objective-C classes: the first
  `DispatchQueue.async` crashed without them.
- Swift's dispatch executor hard-codes arm64 Macs' Mach timebase, so `Task.sleep` ended 42 times
  early on Anuvad's nanosecond clock.
- Three in libdispatch: user-initiated work ran on the background queues (an upstream bug), the
  cooperative queues Swift uses were freed while in use (upstream's count of 0; my first fix,
  making them static objects, was wrong, as `_dispatch_lane_push` retains without that check),
  and signal sources saw only the first signal.
- LLVM's libc raised the wrong flags in seven `float` edge cases (ADR-A006's amendment).
- LLVM's `pow` is up to 60 units off for x near 1 and large y; musl's replaces it
  (approved 2026-12-26). `cbrt`, `cbrtf` and `hypot` cleared the caller's inexact flag, and `atan2`
  raised false overflow and lost the sign of an underflowed zero (ADR-A006's amendment).
- musl's `tgamma` is up to 6 units off, so `tgamma` is Anuvad's own, within 0.7 units.
- On Intel: LLVM's `__exp10` without an FMA was up to 600 units off for |x| > 154; musl's
  `tgammal` had the wrong sign for x < -13 with an even integer part and a fraction over a half;
  musl's `expm1l`, and so `sinhl` and `tanhl`, were thousands of units off for large x
  (ADR-A006, "Built, Intel").
- Tiny answers: LLVM's `asinhf`, `atanhf`, `sinhf`, `tanhf` and `expm1f`, and musl's `asinh`,
  didn't raise underflow for subnormal x, and musl's `atanh` no inexact for tiny x.
- `check.sh` now runs each program under an init process: as a container's process 1 it had no
  parent, which darwintest noticed.
- Anuvad's crash report now prints the registers, as a Mac's does; that is how the freed
  cooperative queue was found.

