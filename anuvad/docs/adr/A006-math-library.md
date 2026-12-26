# ADR-A006: The math library, from LLVM's libc

- Status: Accepted (2026-12-23); amendment accepted 2026-12-24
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

## Amendment (accepted 2026-12-24): musl for what LLVM's libc lacks, on both CPUs

A2's Swift overlays (ADR-A007) import math functions that LLVM's libc (LLVM 23.1.6) doesn't have.
Checked against the Mac SDK's `libsystem_m.tbd`, a Mac has 21 `float` and `double` functions LLVM's
libc lacks:
- the `double` hyperbolic functions: `acosh`, `asinh`, `atanh`, `cosh`, `sinh`, `tanh`;
- `erf`, `erfc`, `erfcf`, `lgamma`, `lgammaf`, `lgamma_r`, `lgammaf_r`, `tgamma`, `tgammaf`;
- the Bessel functions `j0`, `j1`, `jn`, `y0`, `y1`, `yn`.

Swift's Darwin overlay imports six of them (`erfcf`, `tgammaf`, `lgamma_r`, `lgammaf_r`, `jn`, `yn`),
so a Swift program that imports Darwin and calls one stops (A2's `darwintest` stops at `lgamma_r`).

**Decision:** these come from musl's `src/math` on both CPUs, as Intel's 80-bit ones do.
- A001's musl entry widens from Intel's 80-bit functions to the math functions LLVM's libc lacks.
- LLVM's stays first: when it gains one, Anuvad moves to LLVM's, as above.
- The old BSD names a Mac also exports (`drem`, `finite`, `gamma`, `scalb`, `significand`) are
  one-line wrappers Anuvad writes on the functions above.
- The rest of `libsystem_m` that LLVM's libc does have (about 50 functions, among them `pow`, `sqrt`,
  `atan2`, `hypot`, `acos` and the rounding functions) is added at the same time, under the decision
  above. The Swift tests didn't need them, because the compiler folds or inlines those calls.
- Tests follow the rule above: `mathcheck.py` on both CPUs, within one unit of the Mac. Where musl's
  are further off (`lgamma` near its zeros, the Bessel functions for large arguments, where every
  library loses accuracy), the worst cases measured are listed here, as for musl's x87 functions.

**Measured so far (2026-12-24)**, for the 22 `float` functions and `cbrt` and `remquo` the overlays
use, from LLVM's libc (`SET=a2`, 20,000 inputs each, arm64):
- Every one is within one unit of the Mac, and `remquo`, `remquof`, `fdimf`, `logbf`, `nextafterf`
  and `copysignf` match it bit for bit. Where Anuvad and the Mac differ, Anuvad's is the nearer
  answer every time.
- LLVM raised the wrong flags in five edge cases, now fixed in `libm.cpp`: `logbf(±inf)` raised
  divide-by-zero, `hypotf(inf, y)` invalid, `fdimf` inexact for an exact 0, `acosf(1)` and
  `powf(-1, y)` for huge `y` inexact. `log1pf` and `atan2f` didn't raise underflow for subnormal
  results.
- The flags that still differ follow IEEE 754 where the Mac doesn't, and are listed with the test
  (`out/anuvad-test/a2/known/`).

**Built (2026-12-24), arm64.** `libSystem` now has every ordinary `libsystem_m` function a Mac has
(249 names), apart from three that nothing uses (`___Libm_version`, and `_isinf` and `_isnan`, which
a Mac's `<math.h>` turns into macros). Not yet: the complex functions, the `__simd` ones, and Intel's
pre-10.5 names.
- **`pow` is musl's, not LLVM's (approved 2026-12-26).** LLVM 23.1.6's `pow` is up to 60 units off
  when x is near 1 and y is large: `pow(0.999, 300000)` is 34 units off, where the Mac's is within
  half a unit (checked with mpmath). In 1,500 such inputs, 971 were over a unit. A clamp bug also
  makes `pow(1.5, 1e300)` return -inf and `pow(0.1, 1e300)` -1.5e-257. musl's `pow` is within half a
  unit. This goes beyond the decision above (musl only where LLVM's libc lacks a function): musl
  also stands in where LLVM's is wrong, until LLVM's is fixed. The bug is to be reported to LLVM.
- **LLVM's flag bugs, fixed in `libm.cpp`:** `cbrt`, `cbrtf` and `hypot` clear the caller's inexact
  flag when their answer is exact (C forbids clearing it); `atan2` raises false overflow and
  underflow; `acos(-1)` doesn't raise inexact; `expm1` misses inexact for a -1 result.
- **The Mac's behaviour, followed where C leaves room:** `scalb` truncates a fractional power
  (`scalb(1, 2.7)` is 4) and returns 0 for `scalb(0, inf)`; `lgamma_r` leaves the sign unwritten
  at ±0, infinities and NaN; `gamma` is `tgamma`; `j1(-inf)` is -0; `tanpi` at an integer n is +0
  for even n and -0 for odd n, times x's sign (LLVM's `tanpif` gets negative odd n wrong).
- **`tgamma` is Anuvad's own.** musl's is up to 6 units off (over a unit on a third of the inputs),
  and LLVM's libc has no `double` one. With j the integer nearest x and t = x - j, Γ(x) is the
  recurrence's factors (each computed exactly) over 1/Γ(1+t), which has no poles, so a Taylor
  series to t^24 is within 2^-77 (coefficients from mpmath). The arithmetic is double-double, so the
  result is within 0.7 units, near the poles too; the Mac's is up to 482 units off there.
  `tgammaf` is it rounded.
- **`lgammaf` and `erfcf`** are musl's `double` `lgamma_r` and `erfc`, rounded: musl's `float` ones
  are up to 8 and 2 units off.
- **LLVM's `atan2`** returns +0 when y/x underflows with y negative; Anuvad's gives -0.
- **Apple's extensions** (`__sinpi`, `__cospi`, `__tanpi`, `__exp10`, `__sincos_stret` and the
  rest) are LLVM's where it has them; the `double` pi functions are Anuvad's, on LLVM's `sin`, `cos`
  and `tan` with an exact reduction.
- On arm64 `long double` is `double`, so the `l` functions are the `double` ones.
- **Tests:** `mathtest2` prints every function at edge inputs with its flags. The 57 lines that
  differ from the Mac are reviewed in `out/anuvad-test/a2/known/README`: last-bit values, and flags
  where Anuvad follows IEEE 754 and the Mac doesn't. `anuvad/tests/a2/mathacc.py` measures 69
  functions (A2's and the ones A1 took from LLVM's libc), 2,000 inputs each, on Anuvad and the Mac
  against exact values (mpmath, 256 bits):
  - LLVM's functions, `pow` and `tgamma`: within a unit of the true value, or no further than a
    unit past the Mac's, on every input; where they differ from the Mac, Anuvad's is nearer in
    almost every case. The Mac's own aren't always within a unit: its `tan` is up to 2.1 units off
    (over a unit on 5% of the inputs), `erf` 2.7, `__tanpi` 3.1.
  - musl's long tail is about as accurate as the Mac's, and is checked against bounds a little over
    its worst measured, in units: `erfc` 2 (the Mac's 4), `lgamma` 25 near its zeros (the Mac's
    7.6 billion), `j0` 6 (10), `j1` 24 (23), `y0` 12 (6), `y1` 7 (10), `jn` 8,700 (472) and `yn`
    2,600 (1,240) near the functions' zeros. Both are over a unit on about a fifth of the Bessel
    functions' inputs and half of `jn`'s and `yn`'s. `cosh`, `sinh` and `tanh` are within 1.4
    units, the Mac's within 0.6.
  - The functions A1 took from LLVM's libc (`exp`, `log`, `sin` and the rest, and the `float`
    ones) are correctly rounded on these inputs: within half a unit.
- **Flags for tiny answers (both CPUs):** for a subnormal x, LLVM's `asinhf`, `atanhf`, `sinhf`,
  `tanhf` and (without an FMA) `expm1f` work the answer out in `double`, where it isn't tiny, and
  convert it exactly, so they raise inexact without underflow; musl's `asinh` does the same, and its
  `atanh` raises no inexact for |x| < 2^-32. `libm.cpp` raises the missing flags.

**Built (2026-12-26), Intel.** The same names, and Intel's 80-bit `long double` functions (LLVM's
where it has them, otherwise musl's C and x87 code); 19 of Intel's pre-10.5 names are left out
(`___fpclassify`, `___inf`, `_matherr` and the like). The tests run under QEMU's user-mode emulator,
whose x87 is exact (Docker's Rosetta gets some x87 instructions wrong). Found and fixed:
- **LLVM's `exp10` without an FMA.** It reduces x as k·log10(2)/2^12 + x and counts that exact. It
  is with an FMA, or while k fits 21 bits (|x| < 154). Intel's libSystem is built without one
  (not every Intel PC has it), and there `__exp10` was up to 600 units off above that: 10^290 by
  378. `__exp10` now uses musl's `pow(10, x)` from |x| >= 128. To report to LLVM. The other LLVM
  functions measure the same with and without an FMA.
- **musl's `tgammal` sign.** For x < -13, it takes Γ's sign after rounding p = floor(|x|) up when
  the fraction is over a half, so the sign is wrong where floor(|x|) is even: `tgammal(-694.66)`
  was positive. Cephes, where it comes from, takes the sign first. `libm.cpp` sets the sign from
  floor(x). To report to musl.
- **musl's `expm1l`** multiplies x by log2(e) in 64 bits only, so for large x it was thousands of
  units off (8,150 at 9,702), and so were `sinhl` and `tanhl`, which use it. musl's `expl` keeps
  that product exact (it is within 1.2 units), so for x >= 1 `expm1l` is now `expl(x) - 1`, where
  the subtraction is exact: within 1.5 units, and `sinhl` within 2. The Mac's own Intel `expm1l`
  and `sinhl` have the old error: 441 units at 709.8.
- **Tests:** `mathtest2`'s 66 differing lines are reviewed with the arm64 ones. `mathacc.py`
  measures 97 functions on Intel (28 of them 80-bit), 194,000 inputs. The `double` and `float`
  functions pass by the arm64 rule. The 80-bit ones are measured against the true values alone,
  because the Mac's come through Rosetta (its `tanl` of large numbers is off in every digit).
  Where Rosetta's x87 is exact, a Mac's 80-bit answers are often musl's to the bit (`sinhl`,
  `acoshl`, `asinhl`, `log1pl`, `logl`), which suggests a Mac's Intel library has the same
  Cephes-derived code. The bounds, a little over the worst measured:
  - within 1 unit: `atanl`, `cbrtl`, `erfl`, `sqrtl`, `atan2l`, `hypotl`, `exp2l`, `logl`,
    `log2l`, `sinl` and `cosl`;
  - within 1.5 to 3: `acosl`, `asinl`, `tanl`, `expl`, `log10l`, `coshl`, `expm1l`, `acoshl`,
    `asinhl`, `sinhl`, `tanhl`, `log1pl`, `atanhl` and `erfcl`;
  - `lgammal` 100 (84 near its zero at -2.73);
  - `powl` 16,000. Its error grows with the size of the answer: within 1 unit for 99% of answers
    between 2^-16 and 2^16, a median of 1,000 beyond 2^4096 (its log2(x)·y has some 54 good bits);
  - `tgammal` 80, from `powl`, for large |x|. Below -1755.455 it is 0, as a Mac's is, though near
    its poles Γ is still a number down to about -1765.
  A better `powl` (a double-length log2) would fix both; CORE-MATH's correctly rounded binary80
  functions (MIT) are another way, but they aren't on A001's list.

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
