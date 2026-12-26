/*
 * The C math functions (ADR-A006), from LLVM libc's header-only
 * shared/math.h, compiled into libSystem as a Mac's libsystem_m is
 * re-exported from its libSystem.
 *
 * The real functions of a Mac's libsystem_m: double and float on both CPUs,
 * and long double, which on arm64 is double and on Intel the x87's 80-bit
 * format. Those LLVM's libc doesn't have are musl's (build.sh, ADR-A006 and
 * its amendment): the double hyperbolic functions, erf, erfc, lgamma, the
 * Bessel functions and pow (LLVM's is inaccurate) on both CPUs,
 * and on Intel most of the 80-bit ones. Not here yet: the complex functions, <simd/math.h>'s vector
 * ones, and Intel's pre-10.5 names (__isnan(long double) and the like).
 *
 * shared/libc_common.h makes LLVM's code raise exceptions and read the
 * rounding mode through the C functions, which are libSystem's own
 * (fenv.cpp). Like Apple's, these functions never set errno
 * (LIBC_MATH_NO_ERRNO; math_errhandling is MATH_ERREXCEPT on a Mac).
 */
#include "shared/math.h"
#include <fenv.h>
#include <math.h>

namespace m = LIBC_NAMESPACE::shared;
#define API extern "C" __attribute__((visibility("default")))

#define F1(name, T) API T name(T x) { return m::name(x); }
#define F2(name, T) API T name(T x, T y) { return m::name(x, y); }
#define F3(name, T) API T name(T x, T y, T z) { return m::name(x, y, z); }

/* LLVM's cbrt, cbrtf and hypot clear the inexact flag when their answer is
 * exact, even if the program had raised it before; C says a function
 * mustn't clear its caller's flags. */
#define KEEP_INEXACT(call) \
	int had = fetestexcept(FE_INEXACT); \
	auto r = call; \
	if (had) \
		feraiseexcept(FE_INEXACT);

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

#define REMQUO(name, T) API T name(T x, T y, int *q) { \
	if ((y == 0 || __builtin_isinf(x)) && !__builtin_isnan(x) && !__builtin_isnan(y)) \
		feraiseexcept(FE_INVALID); \
	return m::name(x, y, q); }

/* Swift's Darwin overlay: its tgmath.swift gives Float these (Double's come
 * straight from C, when a program calls them). */
/* For a subnormal x, LLVM's asinhf, atanhf, sinhf, tanhf and (without an
 * FMA) expm1f work out x's answer in double, where it isn't tiny, and convert
 * it to float exactly: they raise inexact without underflow. The answer is
 * tiny and inexact, so IEEE 754 wants both, as the Mac's Intel library raises
 * for most of them. */
#define TINYF(name) API float name(float x) { \
	float r = m::name(x); \
	if (x != 0 && __builtin_fabsf(x) < 0x1p-126f) \
		feraiseexcept(FE_UNDERFLOW | FE_INEXACT); \
	return r; }
F1(asinf, float) F1(atanf, float)
F1(acoshf, float) TINYF(asinhf) TINYF(atanhf)
F1(coshf, float) TINYF(sinhf) TINYF(tanhf) F1(tanf, float)
API float cbrtf(float x) { KEEP_INEXACT(m::cbrtf(x)) return r; }
F1(erff, float) TINYF(expm1f)
F2(nextafterf, float)
API float nanf(const char *tag) { return m::nanf(tag); }
REMQUO(remquof, float)

/* Where LLVM's raise an exception that C (Annex F) and IEEE 754 don't, and
 * a Mac's doesn't (anuvad/tests/a2/mathtest). */
API float acosf(float x) { return x == 1.0f ? 0.0f : m::acosf(x); } /* exact: no inexact */
API float logbf(float x) { return __builtin_isinf(x) ? __builtin_inff() : m::logbf(x); } /* no divide-by-zero */
API float hypotf(float x, float y) /* hypot(inf, y) is inf, NaN or not, with no invalid */
{
	if (__builtin_isinf(x) || __builtin_isinf(y))
		return __builtin_inff();
	KEEP_INEXACT(m::hypotf(x, y))
	return r;
}
API float powf(float x, float y) /* every float this big is an even integer: exactly 1 */
{
	return x == -1.0f && __builtin_fabsf(y) >= 0x1p24f ? 1.0f : m::powf(x, y);
}
/* LLVM's don't raise underflow when they return a subnormal number, which
 * from these is never exact. */
static float tiny(float r)
{
	if (r != 0 && __builtin_fabsf(r) < 0x1p-126f)
		feraiseexcept(FE_UNDERFLOW);
	return r;
}
API float log1pf(float x) { return tiny(m::log1pf(x)); }
API float atan2f(float y, float x) { return tiny(m::atan2f(y, x)); }
API float fdimf(float x, float y) /* LLVM's raises inexact when it returns an exact +0 */
{
	/* Or clang may subtract first and pick the answer after, raising it anyway. */
#pragma STDC FENV_ACCESS ON
	if (__builtin_isnan(x) || __builtin_isnan(y))
		return x + y;
	return x > y ? x - y : 0.0f;
}

/* And Double's, which Swift programs call through Darwin (anuvad/tests/a2). */
API double cbrt(double x) { KEEP_INEXACT(m::cbrt(x)) return r; }
F2(copysignf, float)
API double nan(const char *tag) { return m::nan(tag); }
REMQUO(remquo, double)

/* Intel's Swift runtime calls these; on arm64 they're instructions. */
F3(fma, double) F3(fmaf, float)

/* musl's sinl and cosl reduce huge arguments with these. */
F1(floor, double)
API double scalbn(double x, int n) { return m::scalbn(x, n); }

/* ---- The rest of libsystem_m's double and float functions (ADR-A006's
 * amendment), with the fixes above made for double too. ---- */
#undef isinf
#undef isnan
/* LLVM's acos(-1) returns pi without raising inexact. (Raised by hand: an
 * expression like pi_hi + pi_lo is folded when this file is compiled.) */
API double acos(double x)
{
	if (x == 1.0)
		return 0.0;
	if (x == -1.0) {
		feraiseexcept(FE_INEXACT);
		return 0x1.921fb54442d18p+1;
	}
	return m::acos(x);
}
F1(asin, double) F1(atan, double) F1(tan, double)
F1(sqrt, double) F1(sqrtf, float)
API double logb(double x) { return __builtin_isinf(x) ? __builtin_inf() : m::logb(x); }
static double tinyd(double r)
{
	if (r != 0 && __builtin_fabs(r) < 0x1p-1022)
		feraiseexcept(FE_UNDERFLOW);
	return r;
}
API double log1p(double x) { return tinyd(m::log1p(x)); }
API double expm1(double x) /* expm1 of a large negative x is -1, inexactly */
{
	double r = m::expm1(x);
	if (r == -1.0 && x != -__builtin_inf())
		feraiseexcept(FE_INEXACT);
	return tinyd(r);
}
/* LLVM's atan2 can raise overflow, and underflow for a result that isn't
 * tiny, from its own steps; neither is the answer's. */
API double atan2(double y, double x)
{
	fexcept_t before;
	fegetexceptflag(&before, FE_OVERFLOW | FE_UNDERFLOW);
	double r = m::atan2(y, x);
	fesetexceptflag(&before, FE_OVERFLOW | FE_UNDERFLOW);
	if (r == 0 && y != 0) { /* y/x underflowed (x > 0): LLVM's gives +0 for a negative y */
		feraiseexcept(FE_UNDERFLOW | FE_INEXACT);
		return __builtin_copysign(0.0, y);
	}
	return tinyd(r);
}
API double hypot(double x, double y)
{
	if (__builtin_isinf(x) || __builtin_isinf(y))
		return __builtin_inf();
	if (x == 0 || y == 0) /* exact, where LLVM's raises inexact */
		return __builtin_fabs(x) + __builtin_fabs(y);
	fexcept_t under;
	fegetexceptflag(&under, FE_UNDERFLOW);
	KEEP_INEXACT(m::hypot(x, y))
	if (r >= 0x1p-1022) /* not tiny: any underflow was LLVM's own */
		fesetexceptflag(&under, FE_UNDERFLOW);
	return r;
}
/* pow is musl's (build.sh): LLVM's (23.1.6) is up to 60 units off when x is
 * near 1 and |y| is large, and gives -inf for pow(1.5, 1e300). */
API double fdim(double x, double y)
{
#pragma STDC FENV_ACCESS ON
	if (__builtin_isnan(x) || __builtin_isnan(y))
		return x + y;
	return x > y ? x - y : 0.0;
}

/* Rounding to an integer. nearbyint mustn't raise inexact (as nearbyintl). */
F1(ceil, double) F1(ceilf, float) F1(floorf, float)
F1(trunc, double) F1(truncf, float) F1(round, double) F1(roundf, float)
F1(rint, double) F1(rintf, float)
#define NEARBY(name, T) API T name(T x) { \
	fexcept_t inexact; \
	fegetexceptflag(&inexact, FE_INEXACT); \
	T r = m::name(x); \
	fesetexceptflag(&inexact, FE_INEXACT); \
	return r; }
NEARBY(nearbyint, double) NEARBY(nearbyintf, float)
API long lrint(double x) { return m::lrint(x); }
API long lrintf(float x) { return m::lrintf(x); }
API long long llrint(double x) { return m::llrint(x); }
API long long llrintf(float x) { return m::llrintf(x); }
API long lround(double x) { return m::lround(x); }
API long lroundf(float x) { return m::lroundf(x); }
API long long llround(double x) { return m::llround(x); }
API long long llroundf(float x) { return m::llroundf(x); }

/* Sign, size and the parts of a number. */
F1(fabs, double) F1(fabsf, float) F2(copysign, double)
F2(fmax, double) F2(fmaxf, float) F2(fmin, double) F2(fminf, float)
F2(nextafter, double)
API double nexttoward(double x, long double y) { return m::nexttoward(x, y); }
API float nexttowardf(float x, long double y) { return m::nexttowardf(x, y); }
API double frexp(double x, int *e) { return m::frexp(x, e); }
API float frexpf(float x, int *e) { return m::frexpf(x, e); }
API double ldexp(double x, int e) { return m::ldexp(x, e); }
API float ldexpf(float x, int e) { return m::ldexpf(x, e); }
API double modf(double x, double *i) { return m::modf(x, i); }
API float modff(float x, float *i) { return m::modff(x, i); }
API int ilogb(double x) { return m::ilogb(x); }
API int ilogbf(float x) { return m::ilogbf(x); }
API float scalbnf(float x, int n) { return m::scalbnf(x, n); }
API double scalbln(double x, long n) { return m::scalbln(x, n); }
API float scalblnf(float x, long n) { return m::scalblnf(x, n); }

/* musl's (build.sh), which the names below are built on. */
#define HIDDEN __attribute__((visibility("hidden")))
extern "C" {
double erf(double);
double erfc(double);
HIDDEN double __lgamma_r(double, int *);
HIDDEN extern int __signgam;
HIDDEN double __anuvad_musl_j1(double);
HIDDEN double __anuvad_musl_asinh(double);
HIDDEN double __anuvad_musl_atanh(double);
double acosh(double);
double cosh(double);
double sinh(double);
double tanh(double);
}

/* musl's asinh of a subnormal raises inexact without underflow, and its atanh
 * of a tiny number (|x| < 2^-32) raises no inexact: both answers are inexact,
 * and the first tiny. A Mac's raise them, as IEEE 754 wants. */
API double asinh(double x)
{
	double r = __anuvad_musl_asinh(x);
	if (x != 0 && __builtin_fabs(x) < 0x1p-1022)
		feraiseexcept(FE_UNDERFLOW | FE_INEXACT);
	return r;
}
API double atanh(double x)
{
	double r = __anuvad_musl_atanh(x);
	if (x != 0 && __builtin_fabs(x) < 0x1p-26)
		feraiseexcept(FE_INEXACT);
	return r;
}

/* tgamma is Anuvad's: musl's is up to 6 units off, and LLVM's libc has no
 * double one (mathacc.py). With j the integer nearest x and t = x - j
 * (exact, |t| <= 1/2), Γ(x) is a product of the recurrence's factors t + k
 * (each exact) over R(t) = 1/Γ(1+t). R has no poles, so its Taylor series
 * to t^24 is within 2^-77 (the coefficients are mpmath's, as double-double
 * pairs); the products are double-double too, so the answer is within a
 * hair of correctly rounded, next to the poles as well. */
namespace {
struct dd {
	double hi, lo;
};
inline dd fast_sum(double a, double b) /* |a| >= |b| */
{
	double s = a + b;
	return {s, b - (s - a)};
}
inline dd mul_d(dd a, double b)
{
	double p = a.hi * b;
	return fast_sum(p, __builtin_fma(a.hi, b, -p) + a.lo * b);
}
inline dd add_dd(dd a, dd b)
{
	double s = a.hi + b.hi, v = s - a.hi;
	double e = (a.hi - (s - v)) + (b.hi - v);
	return fast_sum(s, e + a.lo + b.lo);
}
inline double div_dd(dd a, dd b) /* a / b, rounded once */
{
	double q = a.hi / b.hi;
	double r = __builtin_fma(-q, b.hi, a.hi) + a.lo - q * b.lo;
	return q + r / b.hi;
}
const dd RGAMMA[25] = { /* 1/Γ(1+t) = sum of RGAMMA[k] t^k */
	{0x1.0000000000000p+0, 0x0.0p+0}, /* 0 */
	{0x1.2788cfc6fb619p-1, -0x1.6cb90701fbfabp-58}, /* 1 */
	{-0x1.4fcf4026afa2ep-1, 0x1.8a3db7a90c42ap-56}, /* 2 */
	{-0x1.5815e8fa27048p-5, 0x1.b85ea59bc3638p-60}, /* 3 */
	{0x1.5512320b43fbep-3, 0x1.77e9bfd84d0f8p-57}, /* 4 */
	{-0x1.59af103c34092p-5, -0x1.ef8da0241c465p-59}, /* 5 */
	{-0x1.3b4af28483e21p-7, -0x1.38dbcf40c139bp-61}, /* 6 */
	{0x1.d919c527f60b2p-8, -0x1.a91714b11611fp-62}, /* 7 */
	{-0x1.317112ce3a2a8p-10, 0x1.0b48922be53b9p-64}, /* 8 */
	{-0x1.c364fe6f1563dp-13, 0x1.6707f71f86f2ep-69}, /* 9 */
	{0x1.0c8a78cd9f9d2p-13, -0x1.6193e5e682992p-67}, /* 10 */
	{-0x1.51ce8af47eabep-16, 0x1.26de8c501cb48p-75}, /* 11 */
	{-0x1.4fad41fc34fbbp-20, -0x1.01776ab160dc8p-75}, /* 12 */
	{0x1.302509dbc0de3p-20, -0x1.bf09003481b1ap-75}, /* 13 */
	{-0x1.b9986666c225dp-23, -0x1.d12e45de59d01p-79}, /* 14 */
	{0x1.a44b7ba22d629p-28, -0x1.4d6f19c81365fp-82}, /* 15 */
	{0x1.57bc3fc384334p-28, -0x1.30a82205f48c5p-86}, /* 16 */
	{-0x1.44b4cedca388fp-30, -0x1.f1c4c0ce1c9c5p-84}, /* 17 */
	{0x1.cae7675c18607p-34, -0x1.d04082c7c66aap-89}, /* 18 */
	{0x1.11d065bfaf067p-37, 0x1.16b58cf85bbf4p-91}, /* 19 */
	{-0x1.0423bac8ca3fbp-38, 0x1.56e661d0c83b0p-92}, /* 20 */
	{0x1.1f20151323cd0p-41, 0x1.c8f6862a8bddcp-96}, /* 21 */
	{-0x1.72cb88ea5ae6ep-46, -0x1.de95486d20bfdp-100}, /* 22 */
	{-0x1.815f72a05f16fp-48, -0x1.a4cb318673048p-103}, /* 23 */
	{0x1.6198491a83bcdp-50, -0x1.07669bbb14734p-104}, /* 24 */
};
dd rgamma1(double t) /* 1/Γ(1+t), |t| <= 1/2 */
{
	dd s = RGAMMA[24];
	for (int k = 23; k >= 0; k--)
		s = add_dd(mul_d(s, t), RGAMMA[k]);
	return s;
}
} // namespace
API double tgamma(double x)
{
	if (__builtin_isnan(x))
		return x + x;
	if (__builtin_isinf(x))
		return x > 0 ? x : x - x; /* -inf: NaN, invalid */
	if (x == 0)
		return 1 / x; /* ±inf, divide-by-zero */
	double f = __builtin_floor(x);
	if (x == f && x < 0)
		return (x - x) / (x - x); /* a pole: NaN, invalid */
	if (x > 171.625) { /* overflows */
		volatile double big = 0x1p1023;
		return big * 2;
	}
	if (__builtin_fabs(x) < 0x1p-56)
		return 1 / x - 0x1.2788cfc6fb619p-1; /* 1/x - Euler's γ */
	if (x < -190) { /* underflows, with Γ's sign: negative where floor(x) is odd */
		volatile double tiny = 0x1p-1000;
		return (__builtin_fmod(f, 2.0) != 0 ? -tiny : tiny) * tiny;
	}
	double j = 0, t = x;
	if (__builtin_fabs(x) > 0.5) {
		t = x - f; /* exact: x and f are within a factor of 2 */
		j = f;
		if (t > 0.5) {
			t -= 1;
			j += 1;
		}
	}
	dd r = rgamma1(t);
	if (j >= 1) { /* Γ(x) = (1+t)(2+t)...(j-1+t) Γ(1+t) */
		dd p = {1, 0};
		for (double k = 1; k < j; k++)
			p = mul_d(p, t + k);
		return div_dd(p, r);
	}
	/* Γ(x) = Γ(1+t) / (t (t-1) ... (t+j)), the last factor being x; scaled
	 * by 2^-e on the way, as it can pass the largest double. */
	int e = 0;
	dd p = r;
	for (double m = 0; m <= -j; m++) {
		p = mul_d(p, t - m);
		if (__builtin_fabs(p.hi) > 0x1p500) {
			p.hi *= 0x1p-500;
			p.lo *= 0x1p-500;
			e += 500;
		}
	}
	double q = div_dd({1, 0}, p);
	return e ? __builtin_ldexp(q, -e) : q;
}
API float tgammaf(float x) { return (float)tgamma(x); }

/* scalb, the old BSD function: x times 2 to a power given as a double. A
 * Mac's (on both CPUs) takes the power's integer part, without BSD's
 * checks: scalb(1, 2.7) is 4, and scalb(0, inf) is 0. */
API double scalb(double x, double n)
{
	#pragma STDC FENV_ACCESS ON /* no speculated conversions: they raise invalid */
	if (__builtin_isnan(x) || __builtin_isnan(n))
		return x + n;
	/* Clamped as a double: the compiler may convert n to an integer before
	 * testing its range, and converting an infinite n raises invalid, which
	 * a Mac's doesn't. Converting 2.5 raises inexact, as a Mac's does. */
	double c = __builtin_fmin(__builtin_fmax(n, -0x1p20), 0x1p20);
	return m::scalbln(x, (long)c);
}

/* lgamma's sign: a Mac's leaves it (signgam, or *sign) as it was for 0, the
 * infinities and NaN, where musl's sets it. */
API double lgamma_r(double x, int *sign)
{
	int s;
	double r = __lgamma_r(x, &s);
	if (x != 0 && __builtin_isfinite(x))
		*sign = s;
	return r;
}
API double lgamma(double x) { return lgamma_r(x, &__signgam); }
/* float's through double, which is closer: musl's own lgammaf is 8 units
 * off at -2.5, near a zero of lgamma. */
API float lgammaf_r(float x, int *sign) { return (float)lgamma_r(x, sign); }
API float lgammaf(float x) { return (float)lgamma_r(x, &__signgam); }
/* erfcf too: musl's float erfcf is up to 2 units off, its double erfc
 * rounded to float within one (mathacc.py). */
API float erfcf(float x) { return (float)erfc(x); }
/* j1 is odd, so a Mac's j1(-inf) is -0; musl's is +0. */
API double j1(double x) { return x == -__builtin_inf() ? -0.0 : __anuvad_musl_j1(x); }

/* ---- Apple's extensions, on both CPUs ---- */
/* LLVM's exp10 reduces x as k log10(2)/2^12 + x, which it counts exact: it
 * is with an FMA, or while k fits 21 bits (|x| < 154). Intel's libSystem is
 * built without one (not every Intel PC has it), and there LLVM's is up to
 * 600 units off above that (mathacc.py); musl's pow is within one. */
#if defined(__x86_64__) && !defined(__FMA__)
API double __exp10(double x) { return __builtin_fabs(x) < 128 ? m::exp10(x) : pow(10.0, x); }
#else
API double __exp10(double x) { return m::exp10(x); }
#endif
API float __exp10f(float x) { return m::exp10f(x); }
API struct __double2 __sincos_stret(double x)
{
	struct __double2 r;
	m::sincos(x, &r.__sinval, &r.__cosval);
	return r;
}
API struct __float2 __sincosf_stret(float x)
{
	struct __float2 r;
	m::sincosf(x, &r.__sinval, &r.__cosval);
	return r;
}
API float __sinpif(float x) { return m::sinpif(x); }
API float __cospif(float x) { return m::cospif(x); }
/* At an integer n, tanpi is +0 for even n and -0 for odd n, times x's sign
 * (IEEE 754, and a Mac's); LLVM's tanpif gives -0 for odd negative n. */
API float __tanpif(float x)
{
	#pragma STDC FENV_ACCESS ON /* no speculated conversions: they raise invalid */
	if (__builtin_isfinite(x) && __builtin_truncf(x) == x) {
		/* fmodf rather than a conversion to an integer: the compiler may
		 * convert before the range test, and a huge x would raise invalid. */
		bool odd = __builtin_fmodf(x, 2.0f) != 0;
		return odd ? -__builtin_copysignf(0.0f, x) : __builtin_copysignf(0.0f, x);
	}
	return m::tanpif(x);
}
API struct __float2 __sincospif_stret(float x) { return { m::sinpif(x), m::cospif(x) }; }

/* The double pi functions, which LLVM's libc has only for float: x is
 * reduced exactly to r in [-1/4, 1/4] and a number q of half turns, and pi r
 * is carried in two parts. Zeros and poles are signed as a Mac's are. */
static const double PI_HI = 0x1.921fb54442d18p+1, PI_LO = 0x1.1a62633145c07p-53;
static double reduce(double x, int *q) /* x finite */
{
	#pragma STDC FENV_ACCESS ON /* no speculated conversions: they raise invalid */
	double a = __builtin_fabs(x);
	long long n;
	if (a >= 0x1p53) /* an even integer */
		n = 0;
	else if (a >= 0x1p51) /* 2x is an integer */
		n = (long long)(2 * x);
	else /* rounding 2x without raising inexact, so exact results stay exact */
		n = (long long)__builtin_nearbyint(2 * x);
	*q = (int)(n & 3);
	return a >= 0x1p53 ? 0.0 : x - (double)n * 0.5;
}
static void pi_times(double r, double *hi, double *lo)
{
	*hi = PI_HI * r;
	*lo = __builtin_fma(PI_HI, r, -*hi) + PI_LO * r;
}
static double sin_pi(double r) { double h, l; pi_times(r, &h, &l); return m::sin(h) + m::cos(h) * l; }
static double cos_pi(double r) { double h, l; pi_times(r, &h, &l); return m::cos(h) - m::sin(h) * l; }
API double __sinpi(double x)
{
	if (!__builtin_isfinite(x))
		return x - x;
	int q;
	double r = reduce(x, &q);
	double v = q == 0 ? sin_pi(r) : q == 1 ? cos_pi(r) : q == 2 ? -sin_pi(r) : -cos_pi(r);
	return v == 0 ? __builtin_copysign(0.0, x) : v;
}
API double __cospi(double x)
{
	if (!__builtin_isfinite(x))
		return x - x;
	int q;
	double r = reduce(x, &q);
	double v = q == 0 ? cos_pi(r) : q == 1 ? -sin_pi(r) : q == 2 ? -cos_pi(r) : sin_pi(r);
	return v == 0 ? 0.0 : v;
}
API double __tanpi(double x)
{
	if (!__builtin_isfinite(x))
		return x - x;
	int q;
	double r = reduce(x, &q);
	if (r == 0) {
		if (q & 1) { /* a pole: +inf at 1/2, -inf at 3/2 */
			volatile double zero = 0.0;
			return (q == 1 ? 1.0 : -1.0) / zero;
		}
		return q == 0 ? __builtin_copysign(0.0, x) : -__builtin_copysign(0.0, x);
	}
	if (__builtin_fabs(r) == 0.25) /* exactly 1 or -1 */
		return (q & 1) ? -__builtin_copysign(1.0, r) : __builtin_copysign(1.0, r);
	double h, l;
	pi_times(r, &h, &l);
	double t = m::tan(h);
	double tl = l * (1 + t * t); /* tan(h + l) is t + tl */
	if (!(q & 1))
		return t + tl;
	double c = -1 / t; /* -cot(pi r) = -1/(t + tl) */
	return c + c * c * tl;
}
API struct __double2 __sincospi_stret(double x) { return { __sinpi(x), __cospi(x) }; }
/* The same as functions, for programs built for macOS before 10.9; a Mac's
 * <math.h> now inlines them (the SDK's does too, so they're named here by
 * their symbols). */
API void sincos_fn(double x, double *s, double *c) __asm__("___sincos");
API void sincos_fn(double x, double *s, double *c) { m::sincos(x, s, c); }
API void sincosf_fn(float x, float *s, float *c) __asm__("___sincosf");
API void sincosf_fn(float x, float *s, float *c) { m::sincosf(x, s, c); }
API void sincospi_fn(double x, double *s, double *c) __asm__("___sincospi");
API void sincospi_fn(double x, double *s, double *c) { *s = __sinpi(x); *c = __cospi(x); }
API void sincospif_fn(float x, float *s, float *c) __asm__("___sincospif");
API void sincospif_fn(float x, float *s, float *c) { *s = m::sinpif(x); *c = m::cospif(x); }

/* Classification, as functions, with a Mac's FP_ values. The __inline_
 * names are what a Mac's <math.h> inlines; its libsystem_m exports them
 * too. */
#define CLASSIFY(sfx, T) \
	API int __fpclassify##sfx(T x) { return fpclassify(x); } \
	API int __isfinite##sfx(T x) { return __builtin_isfinite(x); } \
	API int __isinf##sfx(T x) { return __builtin_isinf(x); } \
	API int __isnan##sfx(T x) { return __builtin_isnan(x); } \
	API int __isnormal##sfx(T x) { return __builtin_isnormal(x); } \
	API int __signbit##sfx(T x) { return __builtin_signbit(x) != 0; } \
	API int __inline_isfinite##sfx(T x) { return __builtin_isfinite(x); } \
	API int __inline_isinf##sfx(T x) { return __builtin_isinf(x); } \
	API int __inline_isnan##sfx(T x) { return __builtin_isnan(x); } \
	API int __inline_isnormal##sfx(T x) { return __builtin_isnormal(x); } \
	API int __inline_signbit##sfx(T x) { return __builtin_signbit(x) != 0; }
CLASSIFY(f, float)
CLASSIFY(d, double)
CLASSIFY(l, long double)
API int __math_errhandling(void) { return MATH_ERREXCEPT; }
API int __fegetfltrounds(void) /* FLT_ROUNDS */
{
	switch (fegetround()) {
	case FE_TOWARDZERO: return 0;
	case FE_UPWARD: return 2;
	case FE_DOWNWARD: return 3;
	default: return 1;
	}
}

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
API long double logbl(long double x) { return __builtin_isinf(x) ? __builtin_infl() : m::logbl(x); } /* as logbf */
API long double scalbnl(long double x, int n) { return m::scalbnl(x, n); }
API int ilogbl(long double x) { return m::ilogbl(x); }
API long double frexpl(long double x, int *e) { return m::frexpl(x, e); }
F2(nextafterl, long double)
F2(copysignl, long double)

/* The rest of the 80-bit functions LLVM's libc has (the others are musl's). */
F1(sqrtl, long double) F1(fabsl, long double) F2(fminl, long double)
API long double fdiml(long double x, long double y) /* as fdimf */
{
#pragma STDC FENV_ACCESS ON
	if (__builtin_isnan(x) || __builtin_isnan(y))
		return x + y;
	return x > y ? x - y : 0.0L;
}
API long double ldexpl(long double x, int e) { return m::ldexpl(x, e); }
API long double scalblnl(long double x, long n) { return m::scalblnl(x, n); }
API long double modfl(long double x, long double *i) { return m::modfl(x, i); }
API long double nexttowardl(long double x, long double y) { return m::nexttowardl(x, y); }
API long double nanl(const char *tag) { return m::nanl(tag); }
REMQUO(remquol, long double)
API long lrintl(long double x) { return m::lrintl(x); }
API long long llrintl(long double x) { return m::llrintl(x); }
API long lroundl(long double x) { return m::lroundl(x); }
API long long llroundl(long double x) { return m::llroundl(x); }

/* lgammal, with lgamma's sign rules (above). */
extern "C" HIDDEN long double __lgammal_r(long double, int *);
API long double lgammal_r(long double x, int *sign)
{
	int s;
	long double r = __lgammal_r(x, &s);
	if (x != 0 && __builtin_isfinite(x))
		*sign = s;
	return r;
}
API long double lgammal(long double x) { return lgammal_r(x, &__signgam); }

/* expm1l: musl's (x87) multiplies x by log2(e) to 64 bits only, so for
 * large x it is thousands of units off (mathacc.py); musl's expl keeps the
 * product exact. For x >= 1, e^x - 1 is expl(x) - 1, where the subtraction
 * is exact: within expl's error. sinhl and tanhl call this one. */
extern "C" HIDDEN long double __anuvad_musl_expm1l(long double);
API long double expm1l(long double x) { return x >= 1 ? expl(x) - 1 : __anuvad_musl_expm1l(x); }

/* tgammal: for x < -13 musl's takes the sign of Γ after rounding
 * p = floor(|x|) up when the fraction is over a half, so the sign is wrong
 * where floor(|x|) is even (Cephes, where it comes from, takes it first).
 * Γ(x) for x < 0, not a whole number, is negative where floor(x) is odd. */
extern "C" HIDDEN long double __anuvad_musl_tgammal(long double);
API long double tgammal(long double x)
{
	long double r = __anuvad_musl_tgammal(x);
	if (x < -13 && __builtin_floorl(x) != x)
		r = __builtin_copysignl(r, __builtin_fmodl(__builtin_floorl(x), 2) != 0 ? -1.0L : 1.0L);
	return r;
}

/* The old BSD names a Mac has on Intel only. gamma is tgamma, as a Mac's
 * is (BSD's was lgamma). */
API double drem(double x, double y) { return remainder(x, y); }
API int finite(double x) { return __builtin_isfinite(x); }
API double gamma(double x) { return tgamma(x); }
API double significand(double x) { return scalb(x, -(double)ilogb(x)); }
#else
/* arm64's long double is double: each long double function is its double
 * one, as on a Mac. */
#define L1(name) API long double name##l(long double x) { return name(x); }
#define L2(name) API long double name##l(long double x, long double y) { return name(x, y); }
L1(acos) L1(asin) L1(atan) L2(atan2) L1(cos) L1(sin) L1(tan)
L1(acosh) L1(asinh) L1(atanh) L1(cosh) L1(sinh) L1(tanh)
L1(exp) L1(exp2) L1(expm1) L1(log) L1(log10) L1(log2) L1(log1p) L1(logb)
L1(fabs) L1(cbrt) L2(hypot) L2(pow) L1(sqrt) L1(erf) L1(erfc) L1(lgamma) L1(tgamma)
L1(ceil) L1(floor) L1(nearbyint) L1(rint) L1(round) L1(trunc)
L2(fmod) L2(remainder) L2(copysign) L2(nextafter) L2(fdim) L2(fmax) L2(fmin)
API long double fmal(long double x, long double y, long double z) { return fma(x, y, z); }
API long double remquol(long double x, long double y, int *q) { return remquo(x, y, q); }
API long double nanl(const char *tag) { return nan(tag); }
API long double nexttowardl(long double x, long double y) { return nextafter(x, y); }
API long double frexpl(long double x, int *e) { return frexp(x, e); }
API long double ldexpl(long double x, int e) { return ldexp(x, e); }
API long double modfl(long double x, long double *i)
{
	double d;
	long double r = modf(x, &d);
	*i = d;
	return r;
}
API int ilogbl(long double x) { return ilogb(x); }
API long double scalbnl(long double x, int n) { return scalbn(x, n); }
API long double scalblnl(long double x, long n) { return scalbln(x, n); }
API long lrintl(long double x) { return lrint(x); }
API long long llrintl(long double x) { return llrint(x); }
API long lroundl(long double x) { return lround(x); }
API long long llroundl(long double x) { return llround(x); }
API long double lgammal_r(long double x, int *sign) { return lgamma_r(x, sign); }
#endif
