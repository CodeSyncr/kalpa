/* Text to floating point: strtod, strtof, strtold and their wide and _l
 * forms, correctly rounded (to nearest, ties to even) for any input.
 *
 * Decimal input is held exactly as a decimal number (up to MAX_DIGITS
 * significant digits, then a flag that more nonzero ones followed) and
 * scaled by powers of two until its binary exponent is known; the
 * significand's bits are then read off and rounded. Long double is the
 * x87's 80-bit format on Intel and the same as double on arm64. */
#include "internal.h"
#include <float.h>
#include <inttypes.h>
#include <wchar.h>
#include <xlocale.h>

/* Enough digits to tell every halfway point apart: 767 for a double, but
 * about 11,500 for the x87's 80-bit long double (at 2^-16445), which only
 * Intel has. */
#if defined(__x86_64__)
#define MAX_DIGITS 11800
#else
#define MAX_DIGITS 800
#endif

struct decimal {
	unsigned char d[MAX_DIGITS + 32]; /* digit values, most significant first */
	int nd;                           /* digits held */
	int dp;                           /* the decimal point is before d[dp] */
	int trunc;                        /* nonzero digits were dropped after d[nd - 1] */
	int cap;                          /* digits kept while scaling: 800 does for a double */
};

static void trim(struct decimal *a)
{
	while (a->nd > 0 && a->d[a->nd - 1] == 0)
		a->nd--;
	if (a->nd == 0)
		a->dp = 0;
}

/* a /= 2^k, k <= 60. */
static void shift_right(struct decimal *a, int k)
{
	int r = 0, w = 0;
	uint64_t n = 0;
	for (; r < a->nd && (n >> k) == 0; r++)
		n = n * 10 + a->d[r];
	if (n == 0)
		return;
	while ((n >> k) == 0) {
		n *= 10;
		r++;
	}
	a->dp -= r - 1;
	uint64_t mask = ((uint64_t)1 << k) - 1;
	for (; r < a->nd; r++) {
		unsigned c = a->d[r];
		a->d[w++] = (unsigned char)(n >> k);
		n = (n & mask) * 10 + c;
	}
	while (n > 0) {
		unsigned dig = (unsigned)(n >> k);
		n &= mask;
		if (w < a->cap)
			a->d[w++] = (unsigned char)dig;
		else if (dig > 0)
			a->trunc = 1;
		n *= 10;
	}
	a->nd = w;
	trim(a);
}

/* a *= 2^k, k <= 60. */
static void shift_left(struct decimal *a, int k)
{
	unsigned char out[MAX_DIGITS + 32];
	int n = 0;
	uint64_t carry = 0;
	/* Digits come out least significant first. */
	for (int r = a->nd - 1; r >= 0; r--) {
		uint64_t v = ((uint64_t)a->d[r] << k) + carry;
		out[n++] = (unsigned char)(v % 10);
		carry = v / 10;
	}
	int added = 0;
	while (carry) {
		out[n++] = (unsigned char)(carry % 10);
		carry /= 10;
		added++;
	}
	a->dp += added;
	int keep = n < a->cap ? n : a->cap;
	for (int i = 0; i < n - keep; i++)
		if (out[i])
			a->trunc = 1;
	for (int i = 0; i < keep; i++)
		a->d[i] = out[n - 1 - i];
	a->nd = keep;
	trim(a);
}

static void shift(struct decimal *a, int k)
{
	while (k > 60) {
		shift_left(a, 60);
		k -= 60;
	}
	while (k < -60) {
		shift_right(a, 60);
		k += 60;
	}
	if (k > 0)
		shift_left(a, k);
	else if (k < 0)
		shift_right(a, -k);
}

/* The integer part, rounded to nearest with ties to even. */
static unsigned __int128 rounded_integer(const struct decimal *a)
{
	if (a->dp > 38)
		return ~(unsigned __int128)0;
	unsigned __int128 n = 0;
	int i = 0;
	for (; i < a->dp && i < a->nd; i++)
		n = n * 10 + a->d[i];
	for (; i < a->dp; i++)
		n *= 10;
	int up = 0;
	if (a->dp >= 0 && a->dp < a->nd) {
		unsigned next = a->d[a->dp];
		if (next > 5)
			up = 1;
		else if (next == 5)
			up = a->trunc || a->dp + 1 < a->nd || (n & 1);
	}
	return n + up;
}

struct format {
	int mantbits; /* stored fraction bits */
	int expbits;
	int bias;     /* the exponent of 1.0 is 0; the smallest normal's is bias + 1 */
	int explicit_one;
};

static const struct format f32 = {23, 8, -127, 0};
static const struct format f64 = {52, 11, -1023, 0};
#if defined(__x86_64__)
static const struct format f80 = {63, 15, -16383, 1};
#endif

struct result {
	unsigned __int128 mant;
	int exp; /* the biased exponent field */
	int overflow, tiny;
	int inexact; /* bits were lost (from_binary only) */
};

/* Rounds a nonzero decimal to the format: Go's strconv decimal method. */
static struct result from_decimal(struct decimal *a, const struct format *f)
{
	static const int powtab[] = {1, 3, 6, 9, 13, 16, 19, 23, 26};
	struct result r = {0};
	int exp = 0;
	int maxexp = (1 << f->expbits) - 1;
	/* A double's or float's rounding is settled within 800 digits; only
	 * the x87 long double needs them all, and scaling that many is slow. */
	a->cap = f->mantbits > 52 ? MAX_DIGITS : 800;
	if (a->nd > a->cap) {
		for (int i = a->cap; i < a->nd; i++)
			if (a->d[i]) {
				a->trunc = 1;
				break;
			}
		a->nd = a->cap;
		trim(a);
	}
	if (a->dp > 5000) {
		r.overflow = 1;
		return r;
	}
	if (a->dp < -5000) {
		r.tiny = 1;
		return r;
	}
	while (a->dp > 0) {
		int n = a->dp >= 9 ? 27 : powtab[a->dp];
		shift(a, -n);
		exp += n;
	}
	while (a->dp < 0 || (a->dp == 0 && a->d[0] < 5)) {
		int n = -a->dp >= 9 ? 27 : powtab[-a->dp];
		shift(a, n);
		exp -= n;
	}
	/* Now 0.5 <= a < 1: the leading bit's exponent is exp - 1. */
	exp--;
	if (exp < f->bias + 1) {
		int n = f->bias + 1 - exp;
		shift(a, -n);
		exp += n;
	}
	if (exp - f->bias >= maxexp) {
		r.overflow = 1;
		return r;
	}
	shift(a, 1 + f->mantbits);
	unsigned __int128 mant = rounded_integer(a);
	unsigned __int128 top = (unsigned __int128)2 << f->mantbits;
	if (mant == top) {
		mant >>= 1;
		exp++;
		if (exp - f->bias >= maxexp) {
			r.overflow = 1;
			return r;
		}
	}
	if (!(mant & ((unsigned __int128)1 << f->mantbits))) {
		exp = f->bias; /* subnormal */
		r.tiny = 1;
	}
	r.mant = mant;
	r.exp = exp - f->bias;
	return r;
}

/* Rounds m * 2^e (m nonzero; sticky: nonzero bits were below m) to the format. */
static struct result from_binary(unsigned __int128 m, int e, int sticky, const struct format *f)
{
	struct result r = {0};
	int maxexp = (1 << f->expbits) - 1;
	uint64_t hi = (uint64_t)(m >> 64);
	int lead = hi ? 127 - __builtin_clzll(hi) : 63 - __builtin_clzll((uint64_t)m);
	int exp = e + lead; /* the leading bit's exponent */
	if (exp > f->bias + maxexp + 1) {
		r.overflow = 1;
		return r;
	}
	if (exp < f->bias - f->mantbits - 2) {
		r.tiny = r.inexact = 1;
		return r;
	}
	int target = exp < f->bias + 1 ? f->bias + 1 : exp; /* the exponent the format can give the leading bit */
	/* Keep the bits from 2^(target - mantbits) up; round what's below. */
	int drop = (target - f->mantbits) - e;
	unsigned __int128 mant;
	if (drop <= 0)
		mant = (unsigned __int128)m << -drop;
	else if (drop >= 127) {
		mant = 0; /* can't happen: m has at most 124 bits, and tiny ones left above */
		r.inexact = 1;
	} else {
		unsigned __int128 mm = m, half = (unsigned __int128)1 << (drop - 1);
		unsigned __int128 rest = mm & (((unsigned __int128)1 << drop) - 1);
		mant = mm >> drop;
		r.inexact = rest != 0;
		if (rest > half || (rest == half && (sticky || (mant & 1))))
			mant++;
	}
	r.inexact |= sticky;
	exp = target;
	if (mant == (unsigned __int128)2 << f->mantbits) {
		mant >>= 1;
		exp++;
	}
	if (exp - f->bias >= maxexp) {
		r.overflow = 1;
		return r;
	}
	if (!(mant & ((unsigned __int128)1 << f->mantbits))) {
		exp = f->bias;
		r.tiny = 1;
	}
	r.mant = mant;
	r.exp = exp - f->bias;
	return r;
}

/* ---- Reading the text ---- */

static int lower(int c) { return c >= 'A' && c <= 'Z' ? c + 32 : c; }

static int match(const char *s, const char *word)
{
	int i = 0;
	for (; word[i]; i++)
		if (lower((unsigned char)s[i]) != word[i])
			return 0;
	return i;
}

static int hexval(int c)
{
	if (c >= '0' && c <= '9')
		return c - '0';
	c = lower(c);
	return c >= 'a' && c <= 'f' ? c - 'a' + 10 : -1;
}

enum kind { K_NONE, K_ZERO, K_DEC, K_HEX, K_INF, K_NAN };

struct parsed {
	enum kind kind;
	int neg;
	struct decimal dec;
	unsigned __int128 hm; /* hex significand: up to 124 bits, enough for any format */
	int he;      /* its binary exponent */
	int hsticky;
	uint64_t payload; /* nan(n) */
};

/* Reads the longest number at the start of s; returns its length (0: none). */
static size_t parse(const char *s0, struct parsed *p)
{
	const char *s = s0;
	memset(p, 0, offsetof(struct parsed, dec));
	p->dec.nd = p->dec.dp = p->dec.trunc = 0;
	p->hm = 0;
	p->he = p->hsticky = 0;
	p->payload = 0;
	while (*s == ' ' || (*s >= '\t' && *s <= '\r'))
		s++;
	if (*s == '+' || *s == '-')
		p->neg = *s++ == '-';
	int n;
	if ((n = match(s, "inf"))) {
		p->kind = K_INF;
		s += n;
		if ((n = match(s, "inity")))
			s += n;
		return (size_t)(s - s0);
	}
	if ((n = match(s, "nan"))) {
		p->kind = K_NAN;
		s += n;
		if (*s == '(') {
			/* As macOS: anything up to the ")" is taken, and it's the
			 * payload only if all of it is one unsigned number (decimal,
			 * 0octal or 0xhex) that fits. */
			const char *q = strchr(s, ')');
			if (q) {
				if (s[1] >= '0' && s[1] <= '9') {
					int saved = errno;
					errno = 0;
					char *e;
					unsigned long long v = strtoull(s + 1, &e, 0);
					if (e == q && !errno)
						p->payload = v;
					errno = saved;
				}
				s = q + 1;
			}
		}
		return (size_t)(s - s0);
	}
	if (s[0] == '0' && lower(s[1]) == 'x' && (hexval((unsigned char)s[2]) >= 0 || (s[2] == '.' && hexval((unsigned char)s[3]) >= 0))) {
		s += 2;
		int any = 0, point = 0;
		long e = 0;
		for (;; s++) {
			int v;
			if (*s == '.' && !point) {
				point = 1;
				continue;
			}
			if ((v = hexval((unsigned char)*s)) < 0)
				break;
			any = 1;
			if (p->hm >> 120) {
				p->hsticky |= v != 0;
				if (!point)
					e += 4;
			} else {
				p->hm = p->hm << 4 | (unsigned)v;
				if (point)
					e -= 4;
			}
		}
		if (!any)
			return 0;
		if (lower(*s) == 'p') {
			const char *q = s + 1;
			int eneg = 0;
			if (*q == '+' || *q == '-')
				eneg = *q++ == '-';
			if (*q >= '0' && *q <= '9') {
				long x = 0;
				for (; *q >= '0' && *q <= '9'; q++)
					if (x < 100000)
						x = x * 10 + (*q - '0');
				e += eneg ? -x : x;
				s = q;
			}
		}
		p->he = (int)(e < -200000 ? -200000 : e > 200000 ? 200000 : e);
		p->kind = p->hm ? K_HEX : K_ZERO;
		return (size_t)(s - s0);
	}
	int any = 0, point = 0;
	struct decimal *d = &p->dec;
	/* value = 0.d[0]d[1]... x 10^dp */
	for (;; s++) {
		if (*s == '.' && !point) {
			point = 1;
			continue;
		}
		if (*s < '0' || *s > '9')
			break;
		any = 1;
		int v = *s - '0';
		if (v == 0 && d->nd == 0) {
			/* A leading zero moves the point only when it comes after it. */
			if (point)
				d->dp--;
			continue;
		}
		if (!point)
			d->dp++;
		if (d->nd < MAX_DIGITS)
			d->d[d->nd++] = (unsigned char)v;
		else if (v)
			d->trunc = 1;
	}
	if (!any)
		return 0;
	if (lower(*s) == 'e') {
		const char *q = s + 1;
		int eneg = 0;
		if (*q == '+' || *q == '-')
			eneg = *q++ == '-';
		if (*q >= '0' && *q <= '9') {
			long x = 0;
			for (; *q >= '0' && *q <= '9'; q++)
				if (x < 100000)
					x = x * 10 + (*q - '0');
			d->dp += (int)(eneg ? -x : x);
			s = q;
		}
	}
	trim(d);
	p->kind = d->nd ? K_DEC : K_ZERO;
	return (size_t)(s - s0);
}

/* ---- Putting the value together ---- */

static struct result convert(struct parsed *p, const struct format *f)
{
	if (p->kind == K_DEC)
		return from_decimal(&p->dec, f);
	return from_binary(p->hm, p->he, p->hsticky, f);
}

/* ERANGE for a result below the normal range: always for a decimal, as
 * macOS has it, but for a hex float only if bits were lost. */
static int tiny_range(const struct parsed *p, const struct result *r)
{
	return r->tiny && (p->kind == K_DEC || r->inexact);
}

static double make_double(struct parsed *p, int *erange)
{
	uint64_t sign = (uint64_t)p->neg << 63, bits;
	if (p->kind == K_NONE)
		sign = 0; /* no number: +0, even after a "-" */
	switch (p->kind) {
	case K_NONE:
	case K_ZERO:
		bits = sign;
		break;
	case K_INF:
		bits = sign | 0x7FF0000000000000ull;
		break;
	case K_NAN:
		bits = sign | 0x7FF8000000000000ull | (p->payload & 0x7FFFFFFFFFFFFull);
		break;
	default: {
		struct result r = convert(p, &f64);
		if (r.overflow) {
			*erange = 1;
			bits = sign | 0x7FF0000000000000ull;
		} else {
			*erange = tiny_range(p, &r);
			bits = sign | (uint64_t)r.exp << 52 | ((uint64_t)r.mant & 0xFFFFFFFFFFFFFull);
		}
	}
	}
	double v;
	memcpy(&v, &bits, sizeof v);
	return v;
}

static float make_float(struct parsed *p, int *erange)
{
	uint32_t sign = (uint32_t)p->neg << 31, bits;
	if (p->kind == K_NONE)
		sign = 0;
	switch (p->kind) {
	case K_NONE:
	case K_ZERO:
		bits = sign;
		break;
	case K_INF:
		bits = sign | 0x7F800000u;
		break;
	case K_NAN:
		bits = sign | 0x7FC00000u | (uint32_t)(p->payload & 0x3FFFFFu);
		break;
	default: {
		struct result r = convert(p, &f32);
		if (r.overflow) {
			*erange = 1;
			bits = sign | 0x7F800000u;
		} else {
			*erange = tiny_range(p, &r);
			bits = sign | (uint32_t)r.exp << 23 | ((uint32_t)r.mant & 0x7FFFFFu);
		}
	}
	}
	float v;
	memcpy(&v, &bits, sizeof v);
	return v;
}

static long double make_long_double(struct parsed *p, int *erange)
{
#if defined(__x86_64__)
	uint64_t mant;
	uint16_t se = (uint16_t)(p->kind == K_NONE ? 0 : p->neg << 15);
	switch (p->kind) {
	case K_NONE:
	case K_ZERO:
		mant = 0;
		break;
	case K_INF:
		mant = 0x8000000000000000ull;
		se |= 0x7FFF;
		break;
	case K_NAN:
		mant = 0xC000000000000000ull | (p->payload & 0x3FFFFFFFFFFFFFFFull);
		se |= 0x7FFF;
		break;
	default: {
		struct result r = convert(p, &f80);
		if (r.overflow) {
			*erange = 1;
			mant = 0x8000000000000000ull;
			se |= 0x7FFF;
		} else {
			*erange = tiny_range(p, &r);
			mant = (uint64_t)r.mant;
			se |= (uint16_t)r.exp;
		}
	}
	}
	long double v = 0;
	memcpy(&v, &mant, 8);
	memcpy((char *)&v + 8, &se, 2);
	return v;
#else
	return make_double(p, erange);
#endif
}

#define FROM_TEXT(name, type, make)                                       \
	API type name(const char *restrict s, char **restrict end)        \
	{                                                                 \
		struct parsed p;                                          \
		size_t n = parse(s, &p);                                  \
		int erange = 0;                                           \
		type v = make(&p, &erange);                               \
		if (erange)                                               \
			errno = ERANGE;                                   \
		if (end)                                                  \
			*end = (char *)(n ? s + n : s);                   \
		return v;                                                 \
	}                                                                 \
	API type name##_l(const char *restrict s, char **restrict end, locale_t l) { return name(s, end); }

FROM_TEXT(strtod, double, make_double)
FROM_TEXT(strtof, float, make_float)
FROM_TEXT(strtold, long double, make_long_double)

API double atof(const char *s) { return strtod(s, 0); }
API double atof_l(const char *s, locale_t l) { return strtod(s, 0); }

/* ---- The wide forms: the same, on a narrowed copy ---- */

/* Copies the ASCII start of a wide string (a number is ASCII). */
static char *narrow(const wchar_t *w, char *buf, size_t size)
{
	size_t i = 0;
	for (; w[i] && w[i] < 0x80 && i + 1 < size; i++)
		buf[i] = (char)w[i];
	buf[i] = 0;
	return buf;
}

#define FROM_WIDE(name, type, narrow_fn)                                            \
	API type name(const wchar_t *restrict w, wchar_t **restrict end)            \
	{                                                                           \
		char buf[2048], *e;                                                 \
		narrow(w, buf, sizeof buf);                                         \
		type v = narrow_fn(buf, &e);                                        \
		if (end)                                                            \
			*end = (wchar_t *)w + (e - buf);                            \
		return v;                                                           \
	}                                                                           \
	API type name##_l(const wchar_t *restrict w, wchar_t **restrict end, locale_t l) { return name(w, end); }

FROM_WIDE(wcstod, double, strtod)
FROM_WIDE(wcstof, float, strtof)
FROM_WIDE(wcstold, long double, strtold)

#define FROM_WIDE_INT(name, type, narrow_fn)                                                \
	API type name(const wchar_t *restrict w, wchar_t **restrict end, int base)          \
	{                                                                                   \
		char buf[512], *e;                                                          \
		narrow(w, buf, sizeof buf);                                                 \
		type v = narrow_fn(buf, &e, base);                                          \
		if (end)                                                                    \
			*end = (wchar_t *)w + (e - buf);                                    \
		return v;                                                                   \
	}                                                                                   \
	API type name##_l(const wchar_t *restrict w, wchar_t **restrict end, int base, locale_t l) \
	{                                                                                   \
		return name(w, end, base);                                                  \
	}

FROM_WIDE_INT(wcstol, long, strtol)
FROM_WIDE_INT(wcstoul, unsigned long, strtoul)
FROM_WIDE_INT(wcstoll, long long, strtoll)
FROM_WIDE_INT(wcstoull, unsigned long long, strtoull)
FROM_WIDE_INT(wcstoimax, intmax_t, strtoimax)
FROM_WIDE_INT(wcstoumax, uintmax_t, strtoumax)

/* The _l forms of the integer readers: locales don't change them. */
API long strtol_l(const char *s, char **end, int base, locale_t l) { return strtol(s, end, base); }
API unsigned long strtoul_l(const char *s, char **end, int base, locale_t l) { return strtoul(s, end, base); }
API long long strtoll_l(const char *s, char **end, int base, locale_t l) { return strtoll(s, end, base); }
API unsigned long long strtoull_l(const char *s, char **end, int base, locale_t l) { return strtoull(s, end, base); }
