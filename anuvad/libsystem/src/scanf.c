/* The scanf family, reading from a string or a FILE. Numbers are read as
 * the longest text that could start one, then converted by strtoll,
 * strtoull, strtod and their kin, as macOS's (FreeBSD's) scanf does. */
#include "internal.h"
#include <inttypes.h>
#include <wchar.h>
#include <xlocale.h>

struct in {
	const unsigned char *s; /* a string, or */
	FILE *fp;               /* a stream */
	size_t count;           /* characters taken, for %n */
	int eof;
};

static int get(struct in *in)
{
	int c;
	if (in->fp)
		c = getc(in->fp);
	else
		c = *in->s ? *in->s++ : EOF;
	if (c == EOF)
		in->eof = 1;
	else
		in->count++;
	return c;
}

static void unget(struct in *in, int c)
{
	if (c == EOF)
		return;
	in->eof = 0;
	in->count--;
	if (in->fp)
		ungetc(c, in->fp);
	else
		in->s--;
}

static int is_space(int c) { return c == ' ' || (c >= '\t' && c <= '\r'); }

static int skip_space(struct in *in)
{
	int c;
	while ((c = get(in)) != EOF && is_space(c))
		;
	unget(in, c);
	return c;
}

enum { L_NONE, L_HH, L_H, L_L, L_LL, L_J, L_Z, L_T, L_BIG_L };

static int digit_in(int c, int base)
{
	int v = c >= '0' && c <= '9' ? c - '0' : c >= 'a' && c <= 'z' ? c - 'a' + 10 : c >= 'A' && c <= 'Z' ? c - 'A' + 10 : 99;
	return v < base;
}

/* Reads an integer's text (at most width characters) into buf; its length, or 0. */
static size_t read_int(struct in *in, char *buf, size_t width, int base)
{
	size_t n = 0;
	int c = get(in);
	if ((c == '+' || c == '-') && n < width) {
		buf[n++] = (char)c;
		c = get(in);
	}
	if ((base == 0 || base == 16) && c == '0' && n < width) {
		buf[n++] = (char)c;
		c = get(in);
		if ((c == 'x' || c == 'X') && n < width) {
			int next = get(in);
			if (digit_in(next, 16) && n + 1 < width) {
				buf[n++] = (char)c;
				base = 16;
				c = next;
			} else {
				/* "0x" with no digit after: the 0 is the number. */
				unget(in, next);
				unget(in, c);
				buf[n] = 0;
				return n;
			}
		} else if (base == 0)
			base = 8;
	}
	if (base == 0)
		base = 10;
	while (n < width && c != EOF && digit_in(c, base)) {
		buf[n++] = (char)c;
		c = get(in);
	}
	unget(in, c);
	buf[n] = 0;
	if (n == 0 || ((buf[0] == '+' || buf[0] == '-') && n == 1))
		return 0;
	return n;
}

static int lower(int c) { return c >= 'A' && c <= 'Z' ? c + 32 : c; }

/* A number's text, as long as it needs to be: macOS's scanf reads floats
 * of any length (integers stop at 512 characters). */
struct text {
	char *p;
	size_t n, cap;
	char local[256];
};

static void text_init(struct text *t)
{
	t->p = t->local;
	t->n = 0;
	t->cap = sizeof t->local;
}

static void text_free(struct text *t)
{
	if (t->p != t->local)
		free(t->p);
}

static int push(struct text *t, int c)
{
	if (t->n + 1 >= t->cap) {
		size_t cap = t->cap * 2;
		char *np = t->p == t->local ? malloc(cap) : realloc(t->p, cap);
		if (!np)
			return 0;
		if (t->p == t->local)
			memcpy(np, t->local, t->n);
		t->p = np;
		t->cap = cap;
	}
	t->p[t->n++] = (char)c;
	return 1;
}

/* Reads a floating-point number's text (at most width characters) into t:
 * its length, or 0. As macOS's scanf does, it takes every character that
 * could still be part of a number, then gives back what doesn't make one:
 * "1e+" reads as "1" and leaves "e+", "infin" reads as "inf". */
static size_t read_float(struct in *in, struct text *t, size_t width)
{
	int c = get(in);
#define ROOM (t->n < width)
#define TAKE()                       \
	do {                         \
		if (!push(t, c))     \
			goto out;    \
		c = get(in);         \
	} while (0)
	if ((c == '+' || c == '-') && ROOM)
		TAKE();
	if (lower(c) == 'i' || lower(c) == 'n') {
		const char *word = lower(c) == 'i' ? "infinity" : "nan";
		size_t k = 0;
		while (word[k] && ROOM && lower(c) == word[k]) {
			TAKE();
			k++;
		}
		if (word[0] == 'n' && k == 3 && c == '(' && ROOM) {
			TAKE();
			while (ROOM && c != EOF && (c == '_' || digit_in(c, 36)))
				TAKE();
			if (c == ')' && ROOM)
				TAKE();
		}
	} else {
		int hex = 0, digits = 0, point = 0;
		if (c == '0' && ROOM) {
			TAKE();
			digits = 1;
			if (lower(c) == 'x' && ROOM) {
				TAKE();
				hex = 1;
				digits = 0;
			}
		}
		while (ROOM && c != EOF) {
			if (c == '.' && !point)
				point = 1;
			else if (digit_in(c, hex ? 16 : 10))
				digits = 1;
			else
				break;
			TAKE();
		}
		if (digits && ROOM && lower(c) == (hex ? 'p' : 'e')) {
			TAKE();
			if ((c == '+' || c == '-') && ROOM)
				TAKE();
			while (ROOM && c >= '0' && c <= '9')
				TAKE();
		}
	}
out:
#undef TAKE
#undef ROOM
	unget(in, c);
	if (!push(t, 0)) {
		/* No memory for the end: drop the last character. */
		unget(in, (unsigned char)t->p[--t->n]);
		t->p[t->n] = 0;
	} else
		t->n--;
	/* Keep the longest start that is a number; give back the rest. */
	int saved = errno;
	char *end;
	strtold(t->p, &end);
	errno = saved;
	size_t keep = (size_t)(end - t->p);
	while (t->n > keep)
		unget(in, (unsigned char)t->p[--t->n]);
	t->p[t->n] = 0;
	return t->n;
}

static void store_int(void *p, int len, unsigned long long v)
{
	switch (len) {
	case L_HH: *(signed char *)p = (signed char)v; break;
	case L_H: *(short *)p = (short)v; break;
	case L_L: *(long *)p = (long)v; break;
	case L_LL: *(long long *)p = (long long)v; break;
	case L_J: *(intmax_t *)p = (intmax_t)v; break;
	case L_Z: *(size_t *)p = (size_t)v; break;
	case L_T: *(ptrdiff_t *)p = (ptrdiff_t)v; break;
	default: *(int *)p = (int)v; break;
	}
}

/* A scanset: which bytes %[ accepts. */
static const char *scanset(const char *f, unsigned char set[256])
{
	int negate = 0;
	if (*f == '^') {
		negate = 1;
		f++;
	}
	memset(set, 0, 256);
	if (*f == ']') {
		set[']'] = 1;
		f++;
	}
	for (; *f && *f != ']'; f++) {
		if (f[1] == '-' && f[2] && f[2] != ']' && (unsigned char)f[2] >= (unsigned char)f[0]) {
			for (int c = (unsigned char)f[0]; c <= (unsigned char)f[2]; c++)
				set[c] = 1;
			f += 2;
		} else
			set[(unsigned char)*f] = 1;
	}
	if (negate)
		for (int c = 0; c < 256; c++)
			set[c] = !set[c];
	return *f ? f + 1 : f;
}

static int vscan(struct in *in, const char *f, va_list ap)
{
	int assigned = 0, converted = 0;
	char buf[513]; /* integers: at most 512 characters, as on macOS */
	while (*f) {
		if (is_space((unsigned char)*f)) {
			while (is_space((unsigned char)*f))
				f++;
			skip_space(in);
			continue;
		}
		if (*f != '%' || f[1] == '%') {
			if (*f == '%') {
				f++;
				skip_space(in);
			}
			int c = get(in);
			if (c != (unsigned char)*f) {
				unget(in, c);
				goto done;
			}
			f++;
			continue;
		}
		f++;
		int skip = 0;
		if (*f == '*') {
			skip = 1;
			f++;
		}
		size_t width = 0;
		while (*f >= '0' && *f <= '9')
			width = width * 10 + (size_t)(*f++ - '0');
		int len = L_NONE;
		switch (*f) {
		case 'h': len = L_H; if (*++f == 'h') len = L_HH, f++; break;
		case 'l': len = L_L; if (*++f == 'l') len = L_LL, f++; break;
		case 'j': len = L_J; f++; break;
		case 'z': len = L_Z; f++; break;
		case 't': len = L_T; f++; break;
		case 'L': len = L_BIG_L; f++; break;
		case 'q': len = L_LL; f++; break;
		}
		int conv = *f++;
		if (!conv)
			break;
		if (conv == 'n') {
			if (!skip)
				store_int(va_arg(ap, void *), len, in->count);
			continue;
		}
		if (conv != 'c' && conv != '[' && conv != 'C' && skip_space(in) == EOF)
			goto input_failure;
		switch (conv) {
		case 'd': case 'i': case 'o': case 'u': case 'x': case 'X': case 'p': {
			int base = conv == 'd' || conv == 'u' ? 10 : conv == 'i' ? 0 : conv == 'o' ? 8 : 16;
			size_t w = width && width < sizeof buf - 1 ? width : sizeof buf - 1;
			if (!read_int(in, buf, w, base))
				goto match_failure;
			if (!skip) {
				void *p = va_arg(ap, void *);
				if (conv == 'p')
					*(void **)p = (void *)(uintptr_t)strtoull(buf, 0, 16);
				else if (conv == 'd' || conv == 'i')
					store_int(p, len, (unsigned long long)strtoll(buf, 0, base));
				else
					store_int(p, len, strtoull(buf, 0, base));
				assigned++;
			}
			break;
		}
		case 'a': case 'A': case 'e': case 'E': case 'f': case 'F': case 'g': case 'G': {
			struct text t;
			text_init(&t);
			if (!read_float(in, &t, width ? width : SIZE_MAX)) {
				text_free(&t);
				goto match_failure;
			}
			if (!skip) {
				void *p = va_arg(ap, void *);
				if (len == L_L)
					*(double *)p = strtod(t.p, 0);
				else if (len == L_BIG_L)
					*(long double *)p = strtold(t.p, 0);
				else
					*(float *)p = strtof(t.p, 0);
				assigned++;
			}
			text_free(&t);
			break;
		}
		case 's': case 'S': {
			int wide = conv == 'S' || len == L_L;
			char *out = skip || wide ? 0 : va_arg(ap, char *);
			wchar_t *wout = !skip && wide ? va_arg(ap, wchar_t *) : 0;
			size_t n = 0;
			int c;
			mbstate_t st;
			memset(&st, 0, sizeof st);
			for (;;) {
				if (width && n >= width)
					break;
				if ((c = get(in)) == EOF)
					break;
				if (is_space(c)) {
					unget(in, c);
					break;
				}
				if (out)
					out[n] = (char)c;
				if (wout) {
					char b = (char)c;
					wchar_t wc;
					size_t r = mbrtowc(&wc, &b, 1, &st);
					if (r != (size_t)-2)
						*wout++ = r == (size_t)-1 ? (wchar_t)(unsigned char)c : wc;
				}
				n++;
			}
			if (n == 0)
				goto match_failure;
			if (out)
				out[n] = 0;
			if (wout)
				*wout = 0;
			if (!skip)
				assigned++;
			break;
		}
		case 'c': case 'C': {
			int wide = conv == 'C' || len == L_L;
			if (!width)
				width = 1;
			char *out = skip || wide ? 0 : va_arg(ap, char *);
			wchar_t *wout = !skip && wide ? va_arg(ap, wchar_t *) : 0;
			size_t n = 0;
			int c;
			while (n < width && (c = get(in)) != EOF) {
				if (out)
					out[n] = (char)c;
				if (wout)
					wout[n] = (wchar_t)(unsigned char)c;
				n++;
			}
			if (n == 0)
				goto input_failure;
			if (n < width)
				goto match_failure;
			if (!skip)
				assigned++;
			break;
		}
		case '[': {
			unsigned char set[256];
			f = scanset(f, set);
			char *out = skip ? 0 : va_arg(ap, char *);
			size_t n = 0;
			int c = EOF;
			while ((!width || n < width) && (c = get(in)) != EOF && set[c]) {
				if (out)
					out[n] = (char)c;
				n++;
			}
			if (c != EOF && !set[c])
				unget(in, c);
			if (n == 0)
				goto match_failure;
			if (out)
				out[n] = 0;
			if (!skip)
				assigned++;
			break;
		}
		default:
			goto match_failure;
		}
		converted++;
	}
	goto done;
input_failure:
	if (!converted && !assigned)
		return EOF;
match_failure:
done:
	return assigned;
}

API int vsscanf(const char *s, const char *fmt, va_list ap)
{
	struct in in = {(const unsigned char *)s, 0, 0, 0};
	return vscan(&in, fmt, ap);
}

API int sscanf(const char *s, const char *fmt, ...)
{
	va_list ap;
	va_start(ap, fmt);
	int r = vsscanf(s, fmt, ap);
	va_end(ap);
	return r;
}

API int vfscanf(FILE *fp, const char *fmt, va_list ap)
{
	struct in in = {0, fp, 0, 0};
	return vscan(&in, fmt, ap);
}

API int fscanf(FILE *fp, const char *fmt, ...)
{
	va_list ap;
	va_start(ap, fmt);
	int r = vfscanf(fp, fmt, ap);
	va_end(ap);
	return r;
}

API int vscanf(const char *fmt, va_list ap) { return vfscanf(__stdinp, fmt, ap); }

API int scanf(const char *fmt, ...)
{
	va_list ap;
	va_start(ap, fmt);
	int r = vfscanf(__stdinp, fmt, ap);
	va_end(ap);
	return r;
}

API int vsscanf_l(const char *s, locale_t l, const char *fmt, va_list ap) { return vsscanf(s, fmt, ap); }
API int sscanf_l(const char *s, locale_t l, const char *fmt, ...)
{
	va_list ap;
	va_start(ap, fmt);
	int r = vsscanf(s, fmt, ap);
	va_end(ap);
	return r;
}
API int vfscanf_l(FILE *fp, locale_t l, const char *fmt, va_list ap) { return vfscanf(fp, fmt, ap); }
API int fscanf_l(FILE *fp, locale_t l, const char *fmt, ...)
{
	va_list ap;
	va_start(ap, fmt);
	int r = vfscanf(fp, fmt, ap);
	va_end(ap);
	return r;
}
API int vscanf_l(locale_t l, const char *fmt, va_list ap) { return vfscanf(__stdinp, fmt, ap); }
API int scanf_l(locale_t l, const char *fmt, ...)
{
	va_list ap;
	va_start(ap, fmt);
	int r = vfscanf(__stdinp, fmt, ap);
	va_end(ap);
	return r;
}
