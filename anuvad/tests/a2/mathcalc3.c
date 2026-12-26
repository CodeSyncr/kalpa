// mathcalc3: libSystem's math functions, for mathacc.py to measure: those
// A2 step 2 added, and the ones from LLVM's libc that A1 did. Reads 64-byte records from stdin: the function's
// number in byte 0, an int n at 4 (jn and yn's order), double arguments at
// 8 and 16 (a float function's argument is a double that is exactly a
// float), and on Intel long double arguments at 32 and 48 (the x87's 10
// bytes). Writes each result as 16 bytes: a double's 8 (a float result
// converts to a double exactly), or a long double's 10.
// Built with -fno-builtin, so each function is called rather than folded.
#include <math.h>
#include <stdio.h>
#include <string.h>

typedef double (*d1)(double);
typedef float (*f1)(float);
static const d1 D1[] = {acos, asin, atan, tan, expm1, log1p, sqrt, cbrt, acosh, asinh, atanh, /* 0-10 */
			cosh, sinh, tanh, erf, erfc, lgamma, tgamma, j0, j1, y0, y1,         /* 11-21 */
			__exp10, __sinpi, __cospi, __tanpi};                                 /* 22-25 */
static const f1 F1[] = {erff, erfcf, lgammaf, tgammaf, __exp10f, __sinpif, __cospif, __tanpif}; /* 30-37 */
static const d1 D1B[] = {exp, exp2, log, log2, log10, sin, cos};                     /* 80-86 */
static const f1 F1B[] = {acosf, asinf, atanf, tanf, acoshf, asinhf, atanhf, coshf, sinhf, tanhf, /* 90-99 */
			 expf, exp2f, expm1f, logf, log2f, log10f, log1pf, sinf, cosf, cbrtf}; /* 100-109 */
typedef float (*f2)(float, float);
static const f2 F2[] = {atan2f, powf, hypotf};                                       /* 110-112 */
#if defined(__x86_64__)
typedef long double (*l1)(long double);
typedef long double (*l2)(long double, long double);
static const l1 L1[] = {acosl, asinl, atanl, tanl, acoshl, asinhl, atanhl, coshl, sinhl, tanhl, /* 50-59 */
			expm1l, log1pl, cbrtl, erfl, erfcl, lgammal, tgammal, sqrtl};      /* 60-67 */
static const l2 L2[] = {atan2l, powl, hypotl};                                       /* 70-72 */
static const l1 L1B[] = {expl, exp2l, logl, log2l, log10l, sinl, cosl};             /* 73-79 */
#endif

int main(void)
{
	unsigned char in[64], out[16];
	while (fread(in, sizeof in, 1, stdin) == 1) {
		int fn = in[0], n;
		double a, b, r = 0;
		memcpy(&n, in + 4, 4);
		memcpy(&a, in + 8, 8);
		memcpy(&b, in + 16, 8);
		memset(out, 0, sizeof out);
		if (fn < 26) r = D1[fn](a);
		else if (fn >= 30 && fn < 38) r = F1[fn - 30]((float)a);
		else if (fn == 40) r = atan2(a, b);
		else if (fn == 41) r = pow(a, b);
		else if (fn == 42) r = hypot(a, b);
		else if (fn == 43) r = jn(n, a);
		else if (fn == 44) r = yn(n, a);
		else if (fn >= 80 && fn < 87) r = D1B[fn - 80](a);
		else if (fn >= 90 && fn < 110) r = F1B[fn - 90]((float)a);
		else if (fn >= 110 && fn < 113) r = F2[fn - 110]((float)a, (float)b);
#if defined(__x86_64__)
		else if (fn >= 50 && fn < 80) {
			long double la, lb, rl;
			memcpy(&la, in + 32, 16);
			memcpy(&lb, in + 48, 16);
			rl = fn < 68 ? L1[fn - 50](la) : fn < 73 ? L2[fn - 70](la, lb) : L1B[fn - 73](la);
			memcpy(out, &rl, 10);
			fwrite(out, sizeof out, 1, stdout);
			continue;
		}
#endif
		memcpy(out, &r, 8);
		fwrite(out, sizeof out, 1, stdout);
	}
	return 0;
}
