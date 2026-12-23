# Anuvad A2 progress: Foundation and friends

- Status: **in progress**: step 1 of 7 (libdispatch) is done; step 2 is next.
- Gate (ANUVAD.md, A2, made exact in ADR-A007):
  - The two gate tools (`anuvad/tests/a2/fetchjson.swift` and `fetchjson.m`), built on a Mac for
    arm64 and x86_64, fetch JSON from a web server inside the Kalpa VM and print exactly what they
    print on the Mac.
  - swift-corelibs-foundation's test suite, built on the Mac, passes on Kalpa for at least 90% of
    the tests that pass on the Mac.
- Mac: Apple M1, macOS 26.3.1, Xcode 26.2. The test programs target macOS 13.0. There is no Intel
  Mac; the Intel programs' expected output is what they print on this Mac under Rosetta 2.
- Decision: ADR-A007 (accepted 2026-12-23).

## Steps

| Step | State |
|---|---|
| 1. libdispatch, in libSystem | **Done**: passes in Linux containers and on Kalpa VMs, both CPUs. Its Swift overlay (`libswiftDispatch`) comes with step 2 |
| 2. Swift Concurrency and the overlays | Not started |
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
