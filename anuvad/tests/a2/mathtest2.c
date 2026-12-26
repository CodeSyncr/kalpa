/*
 * mathtest2: the rest of libsystem_m (ADR-A006's amendment), each function
 * printed exactly (%a) over ordinary, edge and special inputs, with the
 * floating-point exceptions each raised: double and float, Apple's
 * extensions, and long double (arm64's is double; Intel's is the x87's,
 * printed in full). Built on a Mac (build-on-mac.sh); on Kalpa its output
 * is compared line by line with the Mac's.
 */
#include <fenv.h>
#include <math.h>
#include <stdio.h>

extern double lgamma_r(double, int *);
extern float lgammaf_r(float, int *);
#if defined(__x86_64__)
extern double gamma(double);
extern double significand(double);
#endif

static const double din[] = {
	0.0, -0.0, 0x1p-1074, 0x1p-1022, 0.1, 0.5, 1.0, -1.0, 1.5, 2.0, -2.5, 3.0, 10.0, -7.25,
	27.0, 100.5, 709.8, -745.2, 1e10, 1e300, 0x1.fffffffffffffp1023, INFINITY, -INFINITY, NAN,
};
static const float fin[] = {
	0.0f, -0.0f, 0x1p-149f, 0x1p-126f, 0.1f, 0.5f, 1.0f, -1.0f, 1.5f, 2.0f, -2.5f, 3.0f,
	10.0f, -7.25f, 88.7f, -103.9f, 1e10f, 0x1.fffffep127f, INFINITY, -INFINITY, NAN,
};
#define N(a) (int)(sizeof(a) / sizeof((a)[0]))

static void flags(void) {
	int e = fetestexcept(FE_ALL_EXCEPT);
	printf(" [%s%s%s%s%s]", e & FE_INVALID ? "i" : "", e & FE_DIVBYZERO ? "z" : "",
	       e & FE_OVERFLOW ? "o" : "", e & FE_UNDERFLOW ? "u" : "", e & FE_INEXACT ? "x" : "");
}

#define D1(f) do { printf("%s:", #f); for (int i = 0; i < N(din); i++) { \
	feclearexcept(FE_ALL_EXCEPT); volatile double r = f(din[i]); printf(" %a", r); flags(); } \
	printf("\n"); } while (0)
#define F1(f) do { printf("%s:", #f); for (int i = 0; i < N(fin); i++) { \
	feclearexcept(FE_ALL_EXCEPT); volatile float r = f(fin[i]); printf(" %a", (double)r); flags(); } \
	printf("\n"); } while (0)
#define D2(f) do { printf("%s:", #f); for (int i = 0; i < N(din); i += 2) for (int j = 1; j < N(din); j += 3) { \
	feclearexcept(FE_ALL_EXCEPT); volatile double r = f(din[i], din[j]); printf(" %a", r); flags(); } \
	printf("\n"); } while (0)
#define F2(f) do { printf("%s:", #f); for (int i = 0; i < N(fin); i += 2) for (int j = 1; j < N(fin); j += 3) { \
	feclearexcept(FE_ALL_EXCEPT); volatile float r = f(fin[i], fin[j]); printf(" %a", (double)r); flags(); } \
	printf("\n"); } while (0)
/* An integer result; NaN and out of range give unspecified values, so only
 * the flags are printed for them. */
#define DI(f, T, fmt) do { printf("%s:", #f); for (int i = 0; i < N(din); i++) { \
	feclearexcept(FE_ALL_EXCEPT); volatile T r = f(din[i]); \
	if (fabs(din[i]) < 1e18) printf(" " fmt, r); else printf(" -"); flags(); } \
	printf("\n"); } while (0)
#define FI(f, T, fmt) do { printf("%s:", #f); for (int i = 0; i < N(fin); i++) { \
	feclearexcept(FE_ALL_EXCEPT); volatile T r = f(fin[i]); \
	if (fabsf(fin[i]) < 1e18f) printf(" " fmt, r); else printf(" -"); flags(); } \
	printf("\n"); } while (0)

#if defined(__x86_64__)
static void pl(long double r) { printf(" %La", r); }
#else
static void pl(long double r) { printf(" %a", (double)r); }
#endif
#define L1(f) do { printf("%s:", #f); for (int i = 0; i < N(din); i++) { \
	feclearexcept(FE_ALL_EXCEPT); volatile long double r = f((long double)din[i] * 1.0000001L); pl(r); flags(); } \
	printf("\n"); } while (0)
#define L2(f) do { printf("%s:", #f); for (int i = 0; i < N(din); i += 2) for (int j = 1; j < N(din); j += 3) { \
	feclearexcept(FE_ALL_EXCEPT); volatile long double r = f((long double)din[i], (long double)din[j]); pl(r); flags(); } \
	printf("\n"); } while (0)

int main(void) {
	/* From LLVM's libc. */
	D1(acos); D1(asin); D1(atan); D1(tan); D1(expm1); D1(log1p); D1(sqrt); F1(sqrtf); D1(logb);
	D2(atan2); D2(pow); D2(hypot); D2(fdim); D2(fmax); D2(fmin); D2(copysign); D2(nextafter);
	F2(fmaxf); F2(fminf);
	D1(ceil); F1(ceilf); F1(floorf); D1(trunc); F1(truncf); D1(round); F1(roundf);
	D1(rint); F1(rintf); D1(nearbyint); F1(nearbyintf); D1(fabs); F1(fabsf);
	DI(lrint, long, "%ld"); FI(lrintf, long, "%ld"); DI(llrint, long long, "%lld"); FI(llrintf, long long, "%lld");
	DI(lround, long, "%ld"); FI(lroundf, long, "%ld"); DI(llround, long long, "%lld"); FI(llroundf, long long, "%lld");
	DI(ilogb, int, "%d"); FI(ilogbf, int, "%d");

	printf("frexp/modf/ldexp/scalbln/nexttoward:");
	for (int i = 0; i < N(din); i++) {
		int e = 0;
		double ip = 0;
		feclearexcept(FE_ALL_EXCEPT);
		volatile double a = frexp(din[i], &e);
		printf(" %a/%d", a, isfinite(din[i]) ? e : 0);
		volatile double b = modf(din[i], &ip);
		printf(" %a/%a", b, ip);
		printf(" %a %a %a %a", ldexp(din[i], 3), ldexp(din[i], -1080), scalbln(din[i], 2000), scalbln(din[i], -5));
		printf(" %a", nexttoward(din[i], 0.0L));
		flags();
	}
	printf("\n");
	printf("frexpf/modff/ldexpf/scalbnf/nexttowardf:");
	for (int i = 0; i < N(fin); i++) {
		int e = 0;
		float ip = 0;
		feclearexcept(FE_ALL_EXCEPT);
		volatile float a = frexpf(fin[i], &e);
		printf(" %a/%d", (double)a, isfinite(fin[i]) ? e : 0);
		volatile float b = modff(fin[i], &ip);
		printf(" %a/%a", (double)b, (double)ip);
		printf(" %a %a %a %a", (double)ldexpf(fin[i], 3), (double)scalbnf(fin[i], -140),
		       (double)scalblnf(fin[i], 300), (double)nexttowardf(fin[i], 1.0L));
		flags();
	}
	printf("\n");

	/* From musl. */
	D1(acosh); D1(asinh); D1(atanh); D1(cosh); D1(sinh); D1(tanh);
	D1(erf); D1(erfc); F1(erfcf); D1(lgamma); F1(lgammaf); D1(tgamma); F1(tgammaf);
	D1(j0); D1(j1); D1(y0); D1(y1);
	printf("lgamma_r/lgammaf_r/signgam:");
	for (int i = 0; i < N(din); i++) {
		int s = 0, sf = 0;
		volatile double a = lgamma_r(din[i], &s);
		volatile float b = lgammaf_r((float)din[i], &sf);
		volatile double c = lgamma(din[i]);
		printf(" %a/%d %a/%d %a/%d", a, s, (double)b, sf, c, signgam);
	}
	printf("\n");
	printf("jn/yn:");
	for (int n = -3; n <= 40; n += 7)
		for (int i = 0; i < N(din); i += 2) {
			feclearexcept(FE_ALL_EXCEPT);
			volatile double a = jn(n, din[i]), b = yn(n, din[i]);
			printf(" %a %a", a, b);
			flags();
		}
	printf("\n");
	printf("scalb:");
	for (int i = 0; i < N(din); i += 2) {
		const double ns[] = {0, 3, -3, 2.5, 1e6, -1e6, INFINITY, -INFINITY, NAN};
		for (int j = 0; j < N(ns); j++) {
			feclearexcept(FE_ALL_EXCEPT);
			volatile double r = scalb(din[i], ns[j]);
			printf(" %a", r);
			flags();
		}
	}
	printf("\n");
#if defined(__x86_64__)
	D1(gamma); D1(significand); D2(drem);
	printf("finite:");
	for (int i = 0; i < N(din); i++) printf(" %d", finite(din[i]));
	printf("\n");
#endif

	/* Apple's extensions. */
	D1(__exp10); F1(__exp10f); D1(__sinpi); D1(__cospi); D1(__tanpi); F1(__sinpif); F1(__cospif); F1(__tanpif);
	printf("__sincos/__sincospi:");
	for (int i = 0; i < N(din); i++) {
		double s, c, sp, cp;
		float sf, cf;
		__sincos(din[i], &s, &c);
		__sincospi(din[i], &sp, &cp);
		__sincosf((float)din[i], &sf, &cf);
		printf(" %a,%a %a,%a %a,%a", s, c, sp, cp, (double)sf, (double)cf);
	}
	printf("\n");
	printf("classify:");
	for (int i = 0; i < N(din); i++)
		printf(" %d%d%d%d%d%d", fpclassify(din[i]), fpclassify((float)din[i]), fpclassify((long double)din[i]),
		       isnan(din[i]) != 0, isinf(din[i]) != 0, signbit(din[i]) != 0);
	printf("\n");

	/* long double. */
	L1(acosl); L1(asinl); L1(atanl); L1(tanl); L1(acoshl); L1(asinhl); L1(atanhl); L1(coshl); L1(sinhl); L1(tanhl);
	L1(expm1l); L1(log1pl); L1(cbrtl); L1(sqrtl); L1(fabsl); L1(erfl); L1(erfcl); L1(lgammal); L1(tgammal);
	L2(atan2l); L2(powl); L2(hypotl); L2(fdiml); L2(fminl);
	printf("ldexpl/modfl/scalblnl/nexttowardl/remquol:");
	for (int i = 0; i < N(din); i++) {
		long double ip = 0;
		int q = 0;
		feclearexcept(FE_ALL_EXCEPT);
		pl(ldexpl(din[i], 5));
		pl(modfl(din[i] * 1.25L, &ip));
		pl(ip);
		pl(scalblnl(din[i], -3));
		pl(nexttowardl(din[i], 1.0L));
		volatile long double r = remquol(din[i], 0.75L, &q);
		pl(r);
		printf("/%d", r == r ? (q < 0 ? -(-q & 7) : q & 7) : 0);
		flags();
	}
	printf("\n");
	printf("lrintl/llroundl:");
	for (int i = 0; i < N(din); i++)
		if (fabs(din[i]) < 1e18) printf(" %ld %lld %ld %lld", lrintl(din[i]), llrintl(din[i]), lroundl(din[i]), llroundl(din[i]));
	printf("\n");
	return 0;
}
