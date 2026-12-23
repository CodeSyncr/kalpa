/* The printf family's formatting, written for Anuvad. Floating-point
 * numbers are converted exactly (big-number arithmetic on the binary
 * value) and rounded half to even, so output matches macOS digit for digit. */
#include "internal.h"

/* ---- Arguments, in order or by position (%2$s) ---- */

enum { T_NONE, T_INT, T_LONG, T_PTR, T_DBL, T_LDBL };

union arg {
	long long i;
	void *p;
	double d;
#if __LDBL_MANT_DIG__ == 64
	struct {
		uint64_t m;
		uint16_t se;
	} x; /* an Intel long double, as its bits */
#endif
};

#define MAX_POS 64

struct args {
	va_list *ap;
	union arg *pos; /* when the format uses positions */
};

static union arg fetch(va_list *ap, int type)
{
	union arg a = {0};
	switch (type) {
	case T_INT: a.i = va_arg(*ap, int); break;
	case T_LONG: a.i = va_arg(*ap, long long); break;
	case T_PTR: a.p = va_arg(*ap, void *); break;
	case T_DBL: a.d = va_arg(*ap, double); break;
#if __LDBL_MANT_DIG__ == 64
	/* Kept as its bits: no arithmetic on it, so printing raises no
	 * floating-point exceptions. */
	case T_LDBL: {
		long double v = va_arg(*ap, long double);
		memcpy(&a.x, &v, 10);
		break;
	}
#else
	case T_LDBL: a.d = va_arg(*ap, long double); break;
#endif
	}
	return a;
}

static union arg get(struct args *g, int index, int type)
{
	if (g->pos)
		return index > 0 && index <= MAX_POS ? g->pos[index - 1] : (union arg){0};
	return fetch(g->ap, type);
}

/* ---- Output with padding ---- */

static void out(anuvad_sink *s, const char *p, size_t n)
{
	if (!n)
		return;
	if (!s->failed && s->write(s, p, n))
		s->failed = 1;
	s->count += n;
}

static void pad(anuvad_sink *s, char c, long n)
{
	char buf[32];
	if (n <= 0)
		return;
	memset(buf, c, sizeof buf);
	while (n > 0) {
		long k = n < (long)sizeof buf ? n : (long)sizeof buf;
		out(s, buf, (size_t)k);
		n -= k;
	}
}

enum { F_MINUS = 1, F_PLUS = 2, F_SPACE = 4, F_HASH = 8, F_ZERO = 16 };

/* prefix (sign, 0x), zeros, body, then trailing zeros: padded to width. */
static void emit(anuvad_sink *s, int flags, long width, const char *prefix, size_t plen, long zeros, const char *body,
		 size_t blen, long tail)
{
	long total = (long)plen + zeros + (long)blen + tail;
	if (!(flags & F_MINUS) && !(flags & F_ZERO))
		pad(s, ' ', width - total);
	out(s, prefix, plen);
	if (!(flags & F_MINUS) && (flags & F_ZERO))
		pad(s, '0', width - total);
	pad(s, '0', zeros);
	out(s, body, blen);
	pad(s, '0', tail);
	if (flags & F_MINUS)
		pad(s, ' ', width - total);
}

/* ---- Integers ---- */

static void fmt_int(anuvad_sink *s, unsigned long long v, int neg, int base, int upper, int flags, long width,
		    long prec, char conv)
{
	char buf[72], *e = buf + sizeof buf, *p = e;
	const char *digits = upper ? "0123456789ABCDEF" : "0123456789abcdef";
	while (v) {
		*--p = digits[v % (unsigned)base];
		v /= (unsigned)base;
	}
	long n = e - p;
	char prefix[3];
	size_t plen = 0;
	if (neg)
		prefix[plen++] = '-';
	else if (flags & F_PLUS && (conv == 'd' || conv == 'i'))
		prefix[plen++] = '+';
	else if (flags & F_SPACE && (conv == 'd' || conv == 'i'))
		prefix[plen++] = ' ';
	long zeros = prec >= 0 ? (prec > n ? prec - n : 0) : 0;
	if (flags & F_HASH) {
		if (base == 8 && zeros == 0 && (n == 0 || *p != '0'))
			zeros = 1;
		else if (base == 16 && (n > 0 || conv == 'p')) {
			prefix[plen++] = '0';
			prefix[plen++] = upper ? 'X' : 'x';
		}
	}
	if (prec >= 0)
		flags &= ~F_ZERO;
	if (prec != 0 && n == 0 && zeros == 0)
		zeros = 1;
	emit(s, flags, width, prefix, plen, zeros, p, (size_t)n, 0);
}

/* ---- Floating point ---- */

#define BASE 1000000000u

/* A number to print: value = m × 2^e when finite. h[0..hfrac] are its hex
 * digits for %a, laid out as macOS lays out its type (one before the point,
 * hfrac after), and hexp is the exponent that goes with them. */
struct fnum {
	int neg, inf, nan;
	uint64_t m;
	int e;
	unsigned char h[18];
	int hfrac, hexp;
};

static void decode_double(double x, struct fnum *v)
{
	union {
		double d;
		uint64_t u;
	} b = {x};
	int ef = (int)((b.u >> 52) & 0x7ff);
	uint64_t f = b.u & ((1ull << 52) - 1);
	memset(v, 0, sizeof *v);
	v->neg = (int)(b.u >> 63);
	v->hfrac = 13;
	if (ef == 0x7ff) {
		v->nan = f != 0;
		v->inf = !v->nan;
		return;
	}
	v->m = ef ? f | 1ull << 52 : f;
	v->e = ef ? ef - 1075 : -1074;
	if (v->m == 0)
		return;
	/* Hexadecimal: 1.hhh, subnormals normalized. */
	int e = ef ? ef - 1023 : -1022;
	if (!ef) {
		while (!(f & (1ull << 52))) {
			f <<= 1;
			e--;
		}
		f &= (1ull << 52) - 1;
	}
	v->h[0] = 1;
	for (int i = 0; i < 13; i++)
		v->h[1 + i] = (unsigned char)((f >> (48 - 4 * i)) & 0xf);
	v->hexp = e;
}

#if __LDBL_MANT_DIG__ == 64
/* An Intel long double, from its bits: a 64-bit significand with its
 * leading bit explicit, then the sign and a 15-bit exponent. */
static void decode_x87(uint64_t m, unsigned se, struct fnum *v)
{
	int ef = (int)(se & 0x7fff);
	memset(v, 0, sizeof *v);
	v->neg = (int)((se >> 15) & 1);
	v->hfrac = 15;
	if (ef == 0x7fff) {
		v->nan = (m << 1) != 0;
		v->inf = !v->nan;
		return;
	}
	/* Exponent 0 scales as 1 does: subnormals (and pseudo-denormals). */
	v->m = m;
	v->e = (ef ? ef : 1) - 16383 - 63;
	if (m == 0)
		return;
	/* Hexadecimal: the significand's top four bits before the point
	 * (8 to f), subnormals normalized so. */
	int e = v->e + 60;
	while (!(m >> 63)) {
		m <<= 1;
		e--;
	}
	for (int i = 0; i < 16; i++)
		v->h[i] = (unsigned char)((m >> (60 - 4 * i)) & 0xf);
	v->hexp = e;
}
#endif

/* The exact decimal digits of m × 2^e (m > 0): value = 0.DIGITS × 10^*dexp.
 * limb has room for the number in base 10^9, out_digits for its digits. */
static int exact_digits(uint64_t m, int e, uint32_t *limb, char *out_digits, int *dexp)
{
	while (!(m & 1)) {
		m >>= 1;
		e++;
	}
	int n = 0;
	while (m) {
		limb[n++] = (uint32_t)(m % BASE);
		m /= BASE;
	}
	int shift = 0;
	if (e > 0) {
		while (e > 0) {
			int k = e > 29 ? 29 : e;
			uint64_t carry = 0;
			for (int i = 0; i < n; i++) {
				uint64_t t = ((uint64_t)limb[i] << k) + carry;
				limb[i] = (uint32_t)(t % BASE);
				carry = t / BASE;
			}
			while (carry) {
				limb[n++] = (uint32_t)(carry % BASE);
				carry /= BASE;
			}
			e -= k;
		}
	} else if (e < 0) {
		/* m / 2^k = m × 5^k / 10^k */
		shift = -e;
		int k = shift;
		while (k > 0) {
			int step = k > 13 ? 13 : k;
			uint64_t mul = 1;
			for (int i = 0; i < step; i++)
				mul *= 5;
			uint64_t carry = 0;
			for (int i = 0; i < n; i++) {
				uint64_t t = (uint64_t)limb[i] * mul + carry;
				limb[i] = (uint32_t)(t % BASE);
				carry = t / BASE;
			}
			while (carry) {
				limb[n++] = (uint32_t)(carry % BASE);
				carry /= BASE;
			}
			k -= step;
		}
	}
	/* Most significant limb without padding, the rest as nine digits each. */
	int len = 0;
	char tmp[10];
	int t = 0;
	uint32_t top = limb[n - 1];
	do {
		tmp[t++] = (char)('0' + top % 10);
		top /= 10;
	} while (top);
	while (t)
		out_digits[len++] = tmp[--t];
	for (int i = n - 2; i >= 0; i--) {
		uint32_t v = limb[i];
		for (int j = 8; j >= 0; j--) {
			out_digits[len + j] = (char)('0' + v % 10);
			v /= 10;
		}
		len += 9;
	}
	*dexp = len - shift;
	while (len > 1 && out_digits[len - 1] == '0')
		len--;
	return len;
}

/* Whether digits[0..len) round up when cut to keep digits (half to even). */
static int rounds_up(const char *d, int len, int keep)
{
	char r = d[keep];
	if (r != '5')
		return r > '5';
	for (int i = keep + 1; i < len; i++)
		if (d[i] != '0')
			return 1;
	return keep > 0 ? (d[keep - 1] - '0') & 1 : 0;
}

/* Rounds digits[0..len) to keep digits (half to even); returns the new
 * length, and moves *dexp up when it carries into a new digit. */
static int round_digits(char *d, int len, int keep, int *dexp)
{
	if (keep >= len)
		return len;
	if (keep < 0) {
		d[0] = '0';
		return 0;
	}
	int up = rounds_up(d, len, keep);
	len = keep;
	if (up) {
		int i = keep - 1;
		while (i >= 0 && d[i] == '9')
			d[i--] = '0';
		if (i >= 0)
			d[i]++;
		else {
			/* 999 → 1000: one more digit at the front. */
			memmove(d + 1, d, (size_t)keep);
			d[0] = '1';
			(*dexp)++;
			len = keep + 1;
			if (keep == 0)
				len = 1;
		}
	}
	while (len > 0 && d[len - 1] == '0')
		len--;
	return len;
}

/* %e, %f and %g, from the exact digits: d and limb have room for them, body
 * for what's printed (bcap bytes), fb for %f's fraction (fcap). Digits that
 * don't fit print as zeros, which only those past the exact ones are. */
static void fmt_decimal(anuvad_sink *s, const struct fnum *v, char lc, int upper, int flags, long width, long prec,
			const char *prefix, size_t plen, uint32_t *limb, char *d, char *body, int bcap, char *fb, int fcap)
{
	int zero = v->m == 0;
	int dexp = 1;
	int len = zero ? 0 : exact_digits(v->m, v->e, limb, d, &dexp);
	int strip = 0;
	if (lc == 'g') {
		long p = prec == 0 ? 1 : prec;
		/* The exponent once rounded to p digits. */
		int de = dexp;
		if (p < len && rounds_up(d, len, (int)p)) {
			int i = 0;
			while (i < p && d[i] == '9')
				i++;
			if (i == p)
				de++;
		}
		int X = zero ? 0 : de - 1;
		if (p > X && X >= -4) {
			lc = 'f';
			prec = p - 1 - X;
		} else {
			lc = 'e';
			prec = p - 1;
		}
		strip = !(flags & F_HASH);
	}
	int n = 0;
	if (lc == 'f') {
		int keep = dexp + (int)prec;
		len = round_digits(d, len, keep, &dexp);
		/* Integer part. */
		if (dexp <= 0)
			body[n++] = '0';
		else
			for (int i = 0; i < dexp; i++) {
				if (n >= bcap - 8)
					break;
				body[n++] = i < len ? d[i] : '0';
			}
		long frac = prec;
		long tail = 0;
		int fn = 0;
		for (long i = 0; i < frac; i++) {
			int idx = dexp + (int)i;
			char c = idx >= 0 && idx < len ? d[idx] : '0';
			if (fn < fcap)
				fb[fn++] = c;
			else
				tail++;
		}
		if (strip) {
			while (fn > 0 && fb[fn - 1] == '0')
				fn--;
			tail = 0;
		}
		if (fn > 0 || tail > 0 || (flags & F_HASH))
			body[n++] = '.';
		if (n + fn > bcap) {
			tail += n + fn - bcap;
			fn = bcap - n;
		}
		memcpy(body + n, fb, (size_t)fn);
		n += fn;
		emit(s, flags, width, prefix, plen, 0, body, (size_t)n, tail);
		return;
	}
	/* e */
	len = round_digits(d, len, (int)prec + 1, &dexp);
	int X = zero ? 0 : dexp - 1;
	body[n++] = len > 0 ? d[0] : '0';
	int fn = (int)prec;
	if (strip) {
		while (fn > 0 && (fn >= len ? '0' : d[fn]) == '0')
			fn--;
	}
	if (fn > 0 || (flags & F_HASH))
		body[n++] = '.';
	long tail = 0;
	for (int i = 1; i <= fn; i++) {
		if (n < bcap - 8)
			body[n++] = i < len ? d[i] : '0';
		else
			tail++;
	}
	char eb[8];
	int en = 0, ae = X < 0 ? -X : X;
	do {
		eb[en++] = (char)('0' + ae % 10);
		ae /= 10;
	} while (ae);
	if (en < 2)
		eb[en++] = '0';
	char exp[12];
	int xn = 0;
	exp[xn++] = upper ? 'E' : 'e';
	exp[xn++] = X < 0 ? '-' : '+';
	while (en)
		exp[xn++] = eb[--en];
	if (tail) {
		/* Very long precision: digits, then zeros, then the exponent. */
		emit(s, flags | F_MINUS, 0, prefix, plen, 0, body, (size_t)n, tail);
		out(s, exp, (size_t)xn);
		return;
	}
	memcpy(body + n, exp, (size_t)xn);
	n += xn;
	emit(s, flags, width, prefix, plen, 0, body, (size_t)n, 0);
}

static void fmt_float(anuvad_sink *s, const struct fnum *v, char conv, int flags, long width, long prec)
{
	int upper = conv >= 'A' && conv <= 'Z';
	char prefix[4];
	size_t plen = 0;
	if (v->neg)
		prefix[plen++] = '-';
	else if (flags & F_PLUS)
		prefix[plen++] = '+';
	else if (flags & F_SPACE)
		prefix[plen++] = ' ';
	if (v->inf || v->nan) {
		const char *w = v->nan ? (upper ? "NAN" : "nan") : (upper ? "INF" : "inf");
		/* macOS never signs a NaN, whatever its sign bit or the flags. */
		emit(s, flags & ~F_ZERO, width, prefix, v->nan ? 0 : plen, 0, w, 3, 0);
		return;
	}
	char lc = (char)(conv | 32);

	if (lc == 'a') {
		/* Hexadecimal, as macOS prints it: rounding looks at the first
		   dropped digit (up past 8; at exactly 8 when the digit after it
		   is odd), and a carry into the leading digit adds one to it,
		   except that past f it becomes 1 and the exponent moves by 4. */
		int hf = v->hfrac;
		unsigned char h[18];
		memcpy(h, v->h, sizeof h);
		int e = v->hexp;
		int fd;
		if (prec >= 0 && prec < hf) {
			int nd = (int)prec + 1;
			if (h[nd] > 8 || (h[nd] == 8 && (h[nd + 1] & 1))) {
				int i = nd - 1;
				while (h[i] == 0xf && i > 0)
					h[i--] = 0;
				if (h[i] == 0xf) {
					h[i] = 1;
					e += 4;
				} else
					h[i]++;
			}
			fd = (int)prec;
		} else if (prec >= hf)
			fd = (int)prec;
		else {
			fd = hf;
			while (fd > 0 && h[fd] == 0)
				fd--;
		}
		const char *hex = upper ? "0123456789ABCDEF" : "0123456789abcdef";
		char body[48];
		int n = 0;
		long tail = 0;
		body[n++] = hex[h[0]];
		if (fd > 0 || (flags & F_HASH))
			body[n++] = '.';
		for (int i = 1; i <= fd; i++) {
			if (i <= hf)
				body[n++] = hex[h[i]];
			else
				tail++;
		}
		char exp[8];
		int xn = 0, ae = e < 0 ? -e : e;
		char eb[6];
		int en = 0;
		exp[xn++] = upper ? 'P' : 'p';
		exp[xn++] = e < 0 ? '-' : '+';
		do {
			eb[en++] = (char)('0' + ae % 10);
			ae /= 10;
		} while (ae);
		while (en)
			exp[xn++] = eb[--en];
		prefix[plen++] = '0';
		prefix[plen++] = upper ? 'X' : 'x';
		if (tail) {
			long total = (long)plen + n + tail + xn;
			if (!(flags & F_MINUS) && !(flags & F_ZERO))
				pad(s, ' ', width - total);
			out(s, prefix, plen);
			if (!(flags & F_MINUS) && (flags & F_ZERO))
				pad(s, '0', width - total);
			out(s, body, (size_t)n);
			pad(s, '0', tail);
			out(s, exp, (size_t)xn);
			if (flags & F_MINUS)
				pad(s, ' ', width - total);
			return;
		}
		memcpy(body + n, exp, (size_t)xn);
		n += xn;
		emit(s, flags, width, prefix, plen, 0, body, (size_t)n, 0);
		return;
	}

	if (prec < 0)
		prec = 6;
	if (prec > 4000)
		prec = 4000;
	/* A double's digits fit these: at most 767 exact digits, the last
	   1074 places after the point. A long double outside a double's range
	   can have 11,500 (log10 5 < 0.7 a place, log10 2 < 0.31 a bit past
	   the point), so its buffers are allocated, with room for all the
	   digits printed. */
	if (v->e >= -1074 && v->e <= 1023) {
		uint32_t limb[130];
		char d[1100], body[1200], fb[1100];
		fmt_decimal(s, v, lc, upper, flags, width, prec, prefix, plen, limb, d, body, (int)sizeof body, fb, (int)sizeof fb);
		return;
	}
	int ae = v->e < 0 ? -v->e : v->e;
	size_t nd = 22 + (size_t)(v->e < 0 ? ae * 7 / 10 : ae * 31 / 100);
	size_t nlimb = nd / 9 + 2, dcap = nlimb * 9 + 9, bcap = dcap + (size_t)prec + 24;
	char *heap = malloc(nlimb * sizeof(uint32_t) + dcap + 2 * bcap);
	if (!heap) {
		s->failed = 1;
		errno = ENOMEM;
		return;
	}
	char *d = heap + nlimb * sizeof(uint32_t), *body = d + dcap;
	fmt_decimal(s, v, lc, upper, flags, width, prec, prefix, plen, (uint32_t *)heap, d, body, (int)bcap, body + bcap, (int)bcap);
	free(heap);
}

/* ---- Wide characters: UTF-8 once setlocale picks a UTF-8 locale; before
   that (the C locale) one byte each, up to 0xff, as on macOS ---- */

int __anuvad_utf8_locale;
static int wide_error;

static int utf8(uint32_t c, char *b)
{
	if (!__anuvad_utf8_locale) {
		if (c > 0xff) {
			wide_error = 1;
			return 0;
		}
		b[0] = (char)c;
		return 1;
	}
	if (c < 0x80) {
		b[0] = (char)c;
		return 1;
	}
	if (c < 0x800) {
		b[0] = (char)(0xc0 | c >> 6);
		b[1] = (char)(0x80 | (c & 0x3f));
		return 2;
	}
	if (c < 0x10000) {
		b[0] = (char)(0xe0 | c >> 12);
		b[1] = (char)(0x80 | ((c >> 6) & 0x3f));
		b[2] = (char)(0x80 | (c & 0x3f));
		return 3;
	}
	b[0] = (char)(0xf0 | c >> 18);
	b[1] = (char)(0x80 | ((c >> 12) & 0x3f));
	b[2] = (char)(0x80 | ((c >> 6) & 0x3f));
	b[3] = (char)(0x80 | (c & 0x3f));
	return 4;
}

/* ---- The format string ---- */

enum { L_NONE, L_HH, L_H, L_L, L_LL, L_J, L_Z, L_T, L_BIG_L };

static int type_of(char conv, int len)
{
	switch (conv) {
	case 'd': case 'i': case 'u': case 'o': case 'x': case 'X': case 'c': case 'C':
		return (len == L_NONE || len == L_HH || len == L_H) && conv != 'C' ? T_INT : (conv == 'c' || conv == 'C') ? T_INT : T_LONG;
	case 'D': case 'U': case 'O':
		return T_LONG;
	case 'e': case 'E': case 'f': case 'F': case 'g': case 'G': case 'a': case 'A':
		return len == L_BIG_L ? T_LDBL : T_DBL;
	case 's': case 'S': case 'p': case 'n':
		return T_PTR;
	}
	return T_NONE;
}

static int num(const char **f)
{
	int n = 0;
	while (**f >= '0' && **f <= '9')
		n = n * 10 + (*(*f)++ - '0');
	return n;
}

/* Reads one specification after '%': fills in its parts. */
struct spec {
	int argpos, flags, len;
	long width, prec;
	int width_arg, prec_arg; /* -1: none; 0: next; n: position n */
	char conv;
};

static const char *parse(const char *f, struct spec *sp)
{
	*sp = (struct spec){.prec = -1, .width_arg = -1, .prec_arg = -1};
	const char *save = f;
	int n = num(&f);
	if (*f == '$' && n)
		sp->argpos = n, f++;
	else
		f = save;
	for (;; f++) {
		if (*f == '-') sp->flags |= F_MINUS;
		else if (*f == '+') sp->flags |= F_PLUS;
		else if (*f == ' ') sp->flags |= F_SPACE;
		else if (*f == '#') sp->flags |= F_HASH;
		else if (*f == '0') sp->flags |= F_ZERO;
		else if (*f == '\'') ;
		else break;
	}
	if (*f == '*') {
		f++;
		save = f;
		n = num(&f);
		if (*f == '$' && n)
			sp->width_arg = n, f++;
		else
			f = save, sp->width_arg = 0;
	} else
		sp->width = num(&f);
	if (*f == '.') {
		f++;
		if (*f == '*') {
			f++;
			save = f;
			n = num(&f);
			if (*f == '$' && n)
				sp->prec_arg = n, f++;
			else
				f = save, sp->prec_arg = 0;
		} else
			sp->prec = num(&f);
	}
	switch (*f) {
	case 'h': f++; sp->len = L_H; if (*f == 'h') f++, sp->len = L_HH; break;
	case 'l': f++; sp->len = L_L; if (*f == 'l') f++, sp->len = L_LL; break;
	case 'q': f++; sp->len = L_LL; break;
	case 'j': f++; sp->len = L_J; break;
	case 'z': f++; sp->len = L_Z; break;
	case 't': f++; sp->len = L_T; break;
	case 'L': f++; sp->len = L_BIG_L; break;
	}
	sp->conv = *f;
	return *f ? f + 1 : f;
}

/* With positions, every argument's type is known before any is read. */
static int collect(const char *fmt, va_list *ap, union arg *vals)
{
	int types[MAX_POS] = {0}, max = 0;
	for (const char *f = fmt; *f;) {
		if (*f++ != '%')
			continue;
		if (*f == '%') {
			f++;
			continue;
		}
		struct spec sp;
		f = parse(f, &sp);
		if (!sp.argpos)
			return -1;
		if (sp.width_arg > 0 && sp.width_arg <= MAX_POS)
			types[sp.width_arg - 1] = T_INT, max = sp.width_arg > max ? sp.width_arg : max;
		if (sp.prec_arg > 0 && sp.prec_arg <= MAX_POS)
			types[sp.prec_arg - 1] = T_INT, max = sp.prec_arg > max ? sp.prec_arg : max;
		if (sp.argpos <= MAX_POS) {
			types[sp.argpos - 1] = type_of(sp.conv, sp.len);
			max = sp.argpos > max ? sp.argpos : max;
		}
	}
	/* Integers are fetched as whole 8-byte slots (every variadic argument
	   gets one on both architectures), so one position used as two types
	   still reads as macOS reads it. */
	for (int i = 0; i < max; i++)
		vals[i] = fetch(ap, !types[i] || types[i] == T_INT ? T_LONG : types[i]);
	return 0;
}

static int format(anuvad_sink *s, const char *fmt, va_list ap_in);

static int count_only(anuvad_sink *s, const char *p, size_t n) { return 0; }

int __anuvad_vformat(anuvad_sink *s, const char *fmt, va_list ap_in)
{
	/* In the C locale a wide character past 0xff fails the whole call, and
	   macOS prints none of it: find out before writing anything. */
	if (!__anuvad_utf8_locale) {
		int wide = 0;
		for (const char *f = fmt; *f; f++)
			if (*f == '%') {
				const char *q = f + 1;
				while (*q && !strchr("diouxXDOUeEfFgGaAcCsSpn%", *q))
					q++;
				if (*q == 'C' || *q == 'S' || ((*q == 'c' || *q == 's') && q[-1] == 'l'))
					wide = 1;
				f = *q ? q : q - 1;
			}
		if (wide) {
			va_list ap;
			va_copy(ap, ap_in);
			anuvad_sink dry = {count_only, 0, 0};
			wide_error = 0;
			format(&dry, fmt, ap);
			va_end(ap);
			if (wide_error) {
				errno = EILSEQ;
				return -1;
			}
		}
	}
	return format(s, fmt, ap_in);
}

static int format(anuvad_sink *s, const char *fmt, va_list ap_in)
{
	va_list ap;
	va_copy(ap, ap_in);
	union arg vals[MAX_POS];
	struct args g = {&ap, 0};
	for (const char *f = fmt; *f; f++)
		if (*f == '$') {
			va_list ap2;
			va_copy(ap2, ap_in);
			if (collect(fmt, &ap2, vals) == 0)
				g.pos = vals;
			va_end(ap2);
			break;
		}

	const char *f = fmt;
	while (*f) {
		const char *lit = f;
		while (*f && *f != '%')
			f++;
		out(s, lit, (size_t)(f - lit));
		if (!*f)
			break;
		f++;
		if (*f == '%') {
			out(s, "%", 1);
			f++;
			continue;
		}
		struct spec sp;
		f = parse(f, &sp);
		if (sp.width_arg >= 0) {
			sp.width = (int)get(&g, sp.width_arg, T_INT).i;
			if (sp.width < 0) {
				sp.flags |= F_MINUS;
				sp.width = -sp.width;
			}
		}
		if (sp.prec_arg >= 0) {
			sp.prec = (int)get(&g, sp.prec_arg, T_INT).i;
			if (sp.prec < 0)
				sp.prec = -1;
		}
		if (sp.flags & F_MINUS)
			sp.flags &= ~F_ZERO;
		if (sp.flags & F_PLUS)
			sp.flags &= ~F_SPACE;
		char c = sp.conv;
		if (!c)
			break;
		union arg a = {0};
		int type = type_of(c, sp.len);
		if (type != T_NONE)
			a = get(&g, sp.argpos, type);
		switch (c) {
		case 'd': case 'i': case 'D': {
			long long v = a.i;
			if (c == 'D') ;
			else if (sp.len == L_HH) v = (signed char)v;
			else if (sp.len == L_H) v = (short)v;
			else if (sp.len == L_NONE) v = (int)v;
			int neg = v < 0;
			fmt_int(s, neg ? 0ull - (unsigned long long)v : (unsigned long long)v, neg, 10, 0, sp.flags, sp.width, sp.prec, 'd');
			break;
		}
		case 'u': case 'o': case 'x': case 'X': case 'U': case 'O': {
			unsigned long long v = (unsigned long long)a.i;
			if (c == 'U' || c == 'O') ;
			else if (sp.len == L_HH) v = (unsigned char)v;
			else if (sp.len == L_H) v = (unsigned short)v;
			else if (sp.len == L_NONE) v = (unsigned)v;
			int base = (c == 'o' || c == 'O') ? 8 : (c == 'x' || c == 'X') ? 16 : 10;
			fmt_int(s, v, 0, base, c == 'X', sp.flags, sp.width, sp.prec, c);
			break;
		}
		case 'p':
			fmt_int(s, (uintptr_t)a.p, 0, 16, 0, sp.flags | F_HASH, sp.width, sp.prec, 'p');
			break;
		case '%':
			/* "%5%" pads, as on macOS. */
			emit(s, sp.flags & ~F_ZERO, sp.width, "", 0, 0, "%", 1, 0);
			break;
		case 'c': case 'C': {
			char b[4];
			int n = 1;
			if (c == 'C' || sp.len == L_L)
				n = utf8((uint32_t)a.i, b);
			else
				b[0] = (char)a.i;
			emit(s, sp.flags & ~F_ZERO, sp.width, "", 0, 0, b, (size_t)n, 0);
			break;
		}
		case 's': case 'S':
			if (c == 'S' || sp.len == L_L) {
				const int *w = a.p;
				if (!w)
					w = (const int[]){'(', 'n', 'u', 'l', 'l', ')', 0};
				/* Width and precision count bytes, as on macOS. */
				long bytes = 0;
				for (const int *q = w; *q; q++) {
					char b[4];
					int n = utf8((uint32_t)*q, b);
					if (sp.prec >= 0 && bytes + n > sp.prec)
						break;
					bytes += n;
				}
				if (!(sp.flags & F_MINUS))
					pad(s, ' ', sp.width - bytes);
				long done = 0;
				for (const int *q = w; *q; q++) {
					char b[4];
					int n = utf8((uint32_t)*q, b);
					if (done + n > bytes)
						break;
					out(s, b, (size_t)n);
					done += n;
				}
				if (sp.flags & F_MINUS)
					pad(s, ' ', sp.width - bytes);
			} else {
				const char *str = a.p ? (const char *)a.p : "(null)";
				size_t n = sp.prec >= 0 ? strnlen(str, (size_t)sp.prec) : strlen(str);
				emit(s, sp.flags & ~F_ZERO, sp.width, "", 0, 0, str, n, 0);
			}
			break;
		case 'e': case 'E': case 'f': case 'F': case 'g': case 'G': case 'a': case 'A': {
			struct fnum v;
#if __LDBL_MANT_DIG__ == 64
			if (sp.len == L_BIG_L)
				decode_x87(a.x.m, a.x.se, &v);
			else
#endif
				decode_double(a.d, &v);
			fmt_float(s, &v, c, sp.flags, sp.width, sp.prec);
			break;
		}
		case 'n':
			if (a.p) {
				switch (sp.len) {
				case L_HH: *(signed char *)a.p = (signed char)s->count; break;
				case L_H: *(short *)a.p = (short)s->count; break;
				case L_L: case L_LL: case L_J: case L_Z: case L_T: *(long long *)a.p = (long long)s->count; break;
				default: *(int *)a.p = (int)s->count;
				}
			}
			break;
		default:
			/* Not a conversion: print it as it is, as macOS does. */
			out(s, &c, 1);
		}
	}
	va_end(ap);
	return s->count > 0x7fffffff ? -1 : (int)s->count;
}
