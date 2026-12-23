/*
 * The C math functions (ADR-A006), from LLVM libc's header-only
 * shared/math.h, compiled into libSystem as a Mac's libsystem_m is
 * re-exported from its libSystem.
 *
 * Only the functions Mac programs have needed so far are here; the rest of
 * libsystem_m comes as programs need it. Intel's 80-bit sinl, cosl, expl,
 * exp2l, logl, log2l, log10l and fmal, which LLVM's libc doesn't have, are
 * musl's (build.sh).
 *
 * shared/libc_common.h makes LLVM's code raise exceptions and read the
 * rounding mode through the C functions, which are libSystem's own
 * (fenv.cpp). Like Apple's, these functions never set errno
 * (LIBC_MATH_NO_ERRNO; math_errhandling is MATH_ERREXCEPT on a Mac).
 */
#include "shared/math.h"
#include <fenv.h>

namespace m = LIBC_NAMESPACE::shared;
#define API extern "C" __attribute__((visibility("default")))

#define F1(name, T) API T name(T x) { return m::name(x); }
#define F2(name, T) API T name(T x, T y) { return m::name(x, y); }
#define F3(name, T) API T name(T x, T y, T z) { return m::name(x, y, z); }

/* LLVM's remainder returns NaN for remainder(x, 0) and remainder(inf, y)
 * without raising the invalid exception that IEEE 754 asks for, and a
 * Mac's raises (its fputil::remquo, in LLVM 23.1). */
#define REM(name, T) API T name(T x, T y) { \
	if ((y == 0 || __builtin_isinf(x)) && !__builtin_isnan(x) && !__builtin_isnan(y)) \
		feraiseexcept(FE_INVALID); \
	return m::name(x, y); }

/* The Swift runtime's (libswiftCore's imports on both CPUs). */
F1(sin, double) F1(sinf, float)
F1(cos, double) F1(cosf, float)
F1(exp, double) F1(expf, float)
F1(exp2, double) F1(exp2f, float)
F1(log, double) F1(logf, float)
F1(log2, double) F1(log2f, float)
F1(log10, double) F1(log10f, float)
F2(fmod, double) F2(fmodf, float)
REM(remainder, double) REM(remainderf, float)

/* Intel's Swift runtime calls these; on arm64 they're instructions. */
F3(fma, double) F3(fmaf, float)

/* musl's sinl and cosl reduce huge arguments with these. */
F1(floor, double)
API double scalbn(double x, int n) { return m::scalbn(x, n); }

#if defined(__x86_64__)
/* Swift's Float80, which is the x87's 80-bit long double. */
F2(fmodl, long double)
REM(remainderl, long double)
F1(ceill, long double)
F1(floorl, long double)
F1(roundl, long double)
F1(truncl, long double)
F1(rintl, long double)
/* LLVM's nearbyintl is its rintl, which raises inexact when it rounds;
 * nearbyint mustn't (C 7.12.9.3), so the flag is put back as it was. */
API long double nearbyintl(long double x)
{
	fexcept_t inexact;
	fegetexceptflag(&inexact, FE_INEXACT);
	long double r = m::nearbyintl(x);
	fesetexceptflag(&inexact, FE_INEXACT);
	return r;
}

/* compiler-rt's long double complex multiply and divide (__mulxc3,
 * __divxc3) call fmaxl, logbl and scalbnl; musl's fmal calls scalbnl and
 * the rest. */
F2(fmaxl, long double)
F1(logbl, long double)
API long double scalbnl(long double x, int n) { return m::scalbnl(x, n); }
API int ilogbl(long double x) { return m::ilogbl(x); }
API long double frexpl(long double x, int *e) { return m::frexpl(x, e); }
F2(nextafterl, long double)
F2(copysignl, long double)
#endif
