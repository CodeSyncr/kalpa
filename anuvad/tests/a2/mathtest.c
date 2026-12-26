/*
 * mathtest: the math functions Swift's Darwin overlay and the A2 tests need
 * from libSystem, each printed exactly (%a) over ordinary, edge and special
 * inputs, with the floating-point exceptions each raised. Built on a Mac
 * (build-on-mac.sh); on Kalpa its output is compared line by line with the
 * Mac's.
 */
#include <fenv.h>
#include <math.h>
#include <stdio.h>

static const float fin[] = {
	0.0f, -0.0f, 0x1p-149f, 0x1p-126f, 0.1f, 0.5f, 0.75f, 1.0f, -1.0f, 1.5f, 2.0f,
	3.14159265f, 10.0f, -7.25f, 88.7f, 1e10f, -1e10f, 0x1.fffffep127f, INFINITY, -INFINITY, NAN,
};
static const double din[] = {
	0.0, -0.0, 0x1p-1074, 0.1, 0.5, 1.0, -1.0, 2.0, 27.0, -8.0, 1e300, INFINITY, -INFINITY, NAN,
};
#define N(a) (int)(sizeof(a) / sizeof((a)[0]))

/* remquo promises the quotient's sign and its low 3 bits. */
static int low3(int q) { return q < 0 ? -(-q & 7) : q & 7; }

static void flags(void) {
	int e = fetestexcept(FE_ALL_EXCEPT);
	printf(" [%s%s%s%s%s]", e & FE_INVALID ? "i" : "", e & FE_DIVBYZERO ? "z" : "",
	       e & FE_OVERFLOW ? "o" : "", e & FE_UNDERFLOW ? "u" : "", e & FE_INEXACT ? "x" : "");
}

#define ONE(f) do { \
	printf("%s:", #f); \
	for (int i = 0; i < N(fin); i++) { \
		feclearexcept(FE_ALL_EXCEPT); \
		volatile float r = f(fin[i]); \
		printf(" %a", (double)r); \
		flags(); \
	} \
	printf("\n"); \
} while (0)

#define TWO(f) do { \
	printf("%s:", #f); \
	for (int i = 0; i < N(fin); i += 2) \
		for (int j = 1; j < N(fin); j += 3) { \
			feclearexcept(FE_ALL_EXCEPT); \
			volatile float r = f(fin[i], fin[j]); \
			printf(" %a", (double)r); \
			flags(); \
		} \
	printf("\n"); \
} while (0)

int main(void) {
	ONE(acosf); ONE(asinf); ONE(atanf); ONE(acoshf); ONE(asinhf); ONE(atanhf);
	ONE(coshf); ONE(sinhf); ONE(tanhf); ONE(tanf); ONE(cbrtf); ONE(erff);
	ONE(expm1f); ONE(log1pf); ONE(logbf);
	TWO(atan2f); TWO(fdimf); TWO(hypotf); TWO(powf); TWO(nextafterf); TWO(copysignf);

	printf("remquof:");
	for (int i = 0; i < N(fin); i += 2)
		for (int j = 1; j < N(fin); j += 3) {
			int q = 0;
			feclearexcept(FE_ALL_EXCEPT);
			volatile float r = remquof(fin[i], fin[j], &q);
			printf(" %a/%d", (double)r, r == r ? low3(q) : 0);
			flags();
		}
	printf("\n");

	printf("cbrt:");
	for (int i = 0; i < N(din); i++) {
		feclearexcept(FE_ALL_EXCEPT);
		volatile double r = cbrt(din[i]);
		printf(" %a", r);
		flags();
	}
	printf("\n");

	printf("remquo:");
	for (int i = 0; i < N(din); i++)
		for (int j = 1; j < N(din); j += 2) {
			int q = 0;
			feclearexcept(FE_ALL_EXCEPT);
			volatile double r = remquo(din[i], din[j], &q);
			printf(" %a/%d", r, r == r ? low3(q) : 0);
			flags();
		}
	printf("\n");

	const char *tags[] = { "", "0", "1", "0x7f", "junk" };
	for (int i = 0; i < 5; i++) {
		volatile float f = nanf(tags[i]);
		volatile double d = nan(tags[i]);
		union { float f; unsigned u; } uf = { f };
		union { double d; unsigned long long u; } ud = { d };
		printf("nan(\"%s\"): %#x %#llx\n", tags[i], uf.u, ud.u);
	}
	return 0;
}
