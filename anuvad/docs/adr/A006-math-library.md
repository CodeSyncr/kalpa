# ADR-A006: The math library, from LLVM's libc

- Status: Accepted (2026-12-23)
- Date: 2026-12-22

## Context

On a Mac, the C math functions (`sin`, `exp`, `log`, `fmod` and the rest) are in `libsystem_m`,
which `libSystem` re-exports. Every Mac program that does math links them from there, and so does
the Swift runtime: `libswiftCore.dylib` imports 18 of them (`sin`, `cos`, `exp`, `exp2`, `log`,
`log2`, `log10`, `fmod` and `remainder`, each in `double` and `float`). On Intel it imports 18 more
for Swift's `Float80`, which is the x87's 80-bit `long double`:
- the same functions as `long double` (`sinl`, `expl`, `fmodl` and the rest);
- `ceill`, `floorl`, `roundl`, `truncl`, `rintl` and `nearbyintl`;
- `fma`, `fmaf` and `fmal`.

Until Anuvad's `libSystem` has them, the Swift hello world runs only with `ANUVAD_MISSING=trap`.

Apple's math library for arm64 isn't open source, so it can't be ported as `objc4` was. The
choices are:

- **LLVM's libc** (Apache-2.0 with the LLVM exception). Its math functions come as header-only
  C++ in `libc/shared/math.h`, made for use inside other libraries. All 18 are there. It is part of
  the same `llvm-project` release Kalpa already builds from, under the same licence as the
  libc++, libunwind and compiler-rt that A001 allows.
- **musl's libm** (MIT), or **FreeBSD's msun** (BSD). Neither is in A001's list either, and both
  are less accurate than LLVM's for `float`. musl has every 80-bit function, though, which
  LLVM's libc doesn't: it lacks `sinl`, `cosl`, `expl`, `exp2l`, `logl`, `log2l`, `log10l` and
  `fmal`.
- **Writing our own.** Getting these functions accurate to the last bit is specialist work, and
  mistakes would be silent wrong answers in users' programs.

To measure the difference from a Mac, I ran LLVM's functions and Apple's side by side on this
Mac: every 61st `float` (70 million inputs per function) and 20 million `double` inputs each.

| Function | Inputs that differ | Largest difference |
| --- | --- | --- |
| `sinf`, `cosf` | 8%, 7% | 1 unit in the last place |
| `expf`, `exp2f` | 0.05% | 1 unit |
| `logf`, `log2f`, `log10f` | 235, 8, 6 inputs | 1 unit |
| `sin`, `cos` | 2% | 1 unit |
| `exp`, `exp2` | 0.07% | 1 unit |
| `log`, `log2`, `log10` | under 0.005% | 1 unit |
| `fmod`, `fmodf`, `remainder`, `remainderf` | none | exact |

Where `sinf`, `cosf`, `expf` and `logf` differ, LLVM's answer was the correctly rounded one every
time (checked against the `double` function rounded to `float`). Apple trades the last bit for
speed; LLVM's `float` functions are correctly rounded. No open library gives Apple's exact bits.

## Decision

**Anuvad's math functions come from LLVM's libc**, compiled into `libSystem` as Apple's are
re-exported from it.
- A001's list of allowed sources gains LLVM's libc (Apache-2.0 with the LLVM exception).
- Built from the `llvm-project` source `anuvad-libsystem` already uses: a C++ file in
  `anuvad/libsystem` defines each C function by calling `LIBC_NAMESPACE::shared::<name>`, in a
  namespace of Anuvad's own, so nothing else is exported.
- Built with `LIBC_MATH_NO_ERRNO`: Apple's math functions don't set `errno`
  (`math_errhandling` is `MATH_ERREXCEPT` on macOS), and programs may rely on that.
- Apple's math functions do raise floating-point exceptions (`MATH_ERREXCEPT`), and LLVM's
  raise them through `feraiseexcept`. So the `<fenv.h>` functions (`feraiseexcept`,
  `fegetround` and the rest) come from LLVM's libc too, from its per-CPU code for the arm64 FPSR
  and Intel's MXCSR and x87.
- The rest of `libsystem_m` (`pow`, `tan`, the `long double` functions on Intel and so on) comes
  from the same place as programs need it.

**Intel's 80-bit functions that LLVM's libc lacks come from musl** (MIT): `sinl`, `cosl`, `expl`,
`exp2l`, `logl`, `log2l`, `log10l` and `fmal`, with the helpers they need.
- A001's list gains musl's math code (`src/math`), for this use only. Its files are MIT, or come
  from Sun, FreeBSD contributors and Arm under permissive notices that are kept in each file.
- On x86_64, five of them are x87 instructions (musl's `src/math/x86_64`); `sinl`, `cosl` and
  `fmal` are C.
- Should LLVM's libc add them later, Anuvad moves to LLVM's.

**Tests compare with the Mac to within one unit in the last place**, not bit for bit:
- `fmod`, `remainder` and `fma` must match exactly.
- Everything else must be within one unit, and correctly rounded where LLVM says it is.
- The 80-bit functions can't be compared with this Mac: it runs Intel code only through Rosetta,
  and I can't confirm Rosetta reproduces the x87's 80-bit results. They're checked against a
  high-precision reference on Linux instead: `fmal`, `fmodl`, `remainderl` and the rounding
  functions exactly, and the rest to within one unit, except musl's five x87 functions (below).

## Building it (2026-12-23)

What the implementation found, and where it differs from the plan above:
- **`fenv` on Intel.** LLVM's libc gives Intel Macs placeholders that do nothing, and its real
  Intel code (used on Linux) saves and restores the environment in Linux's `fenv_t`, the x87's
  28-byte environment. A Mac's `fenv_t` holds the x87 control and status words and MXCSR. So
  `fegetenv` and `fesetenv` are Anuvad's own on Intel, on LLVM's x87 and MXCSR helpers; the
  exception and rounding functions are LLVM's. On arm64, LLVM's Darwin code fits as it is.
- **Matching a Mac where C leaves the choice open.** Raising overflow or underflow on Intel also
  raises inexact, as a Mac's does (LLVM's Intel code sets only the one flag), and `fesetround`
  returns the mode it was given when it doesn't know it, as a Mac's does (C only asks for
  nonzero).
- **Two LLVM bugs are worked around** in `libm.cpp`, and should be reported upstream:
  `remainder(x, 0)` and `remainder(inf, y)` return NaN without raising invalid, and `nearbyintl`
  raises inexact (it is LLVM's `rintl`; C 7.12.9.3 forbids it).
- **One musl bug is patched** (`anuvad/libsystem/musl/fmal-negative-subnormal.patch`, to report
  upstream): `fmal` reads its exponent with the sign bit included, so a negative result that
  loses exactly one bit to denormalization was a unit off.
- **musl's x87 functions can be a little over one unit off**: `expl` by up to 1.12 units and
  `log10l` by up to 1.21. They multiply by the x87's own constants (log2(e), log10(2)), which are
  rounded to 64 bits. Where `log10l` is over one unit, the Mac's is as far off in 93 of 94 cases;
  `expl` is the Mac's better. The test allows 1.25 units for these five, rather than rewriting them
  to be more accurate than a Mac's.
- **The Intel floating-point tests run under QEMU's user-mode emulator**, not Docker's Rosetta for
  Linux, which gets some flags wrong (it doesn't honour DAZ, and doesn't raise inexact when
  flushing to zero); QEMU agrees with the Mac's own Rosetta on these. The other Intel tests stay
  on Rosetta for Linux: on an arm64 host QEMU puts memory above 2^47, which no Intel Linux process
  gets, and Apple's Objective-C runtime keeps flags in those pointer bits. The reference for the
  Intel Mac's results is still the Mac through Rosetta, except for the 80-bit functions.
- **Results** (`out/anuvad-test/a1/tools/mathcheck.py`, 14,000 inputs per function, 2,000 per
  80-bit function): every `double` and `float` function on both CPUs is within one unit of the
  Mac, and `fmod`, `remainder` and `fma` match it exactly. On Intel, the Mac's `sin` and `cos` are
  up to 2.5 units from the true value for large arguments, where Anuvad's are within one. The
  80-bit functions pass as above; the Mac's `sinl` and `cosl` of huge arguments are wrong in
  every digit through Rosetta, and its `fmal` and `remainderl` weren't exact in 49 and 14 cases.
- **Flags differ from a Mac in a few edge cases** (`fenvtest`): Apple's `fmod(x, 0)` doesn't raise
  invalid and some of its tiny results don't raise underflow, as IEEE 754 requires; LLVM's
  `exp2` raises inexact for some exact results. These are listed with the test.

## Consequences

- The Swift runtime's last missing imports are filled, and C programs that do math run.
- Some results differ from a Mac in the last bit. In every case checked (`sinf`, `cosf`, `expf`,
  `logf`), Anuvad's is the correct answer and the Mac's is one off. A program
  that prints floats to all 17 digits, or compares float results bit for bit with a Mac's, can
  show the difference. Printing at normal precision doesn't.
- `libSystem` grows by the size of the functions and their tables: about 100 KB for the first
  18 (100 KB compiled for arm64, 124 KB for Intel, most of it tables).
- LLVM's libc changes with each LLVM release, so a Kalpa LLVM update can change a last bit too.
  The comparison test catches anything larger.
