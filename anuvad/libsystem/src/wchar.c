/* Wide-character strings, wide stdio (as the current locale's multibyte
 * text), swprintf, and the printf family's _l forms. */
#include "internal.h"
#include <limits.h>
#include <wchar.h>
#include <xlocale.h>

/* ---- Wide strings ---- */

API size_t wcslen(const wchar_t *s)
{
	const wchar_t *p = s;
	while (*p)
		p++;
	return (size_t)(p - s);
}

API size_t wcsnlen(const wchar_t *s, size_t max)
{
	size_t n = 0;
	while (n < max && s[n])
		n++;
	return n;
}

API int wcscmp(const wchar_t *a, const wchar_t *b)
{
	for (; *a && *a == *b; a++, b++)
		;
	return *a < *b ? -1 : *a > *b;
}

API int wcsncmp(const wchar_t *a, const wchar_t *b, size_t n)
{
	for (; n; n--, a++, b++) {
		if (*a != *b)
			return *a < *b ? -1 : 1;
		if (!*a)
			return 0;
	}
	return 0;
}

API wchar_t *wcscpy(wchar_t *d, const wchar_t *s)
{
	wchar_t *r = d;
	while ((*d++ = *s++))
		;
	return r;
}

API wchar_t *wcsncpy(wchar_t *d, const wchar_t *s, size_t n)
{
	size_t i = 0;
	for (; i < n && s[i]; i++)
		d[i] = s[i];
	for (; i < n; i++)
		d[i] = 0;
	return d;
}

API wchar_t *wcscat(wchar_t *d, const wchar_t *s)
{
	wcscpy(d + wcslen(d), s);
	return d;
}

API wchar_t *wcsncat(wchar_t *d, const wchar_t *s, size_t n)
{
	wchar_t *e = d + wcslen(d);
	size_t i = 0;
	for (; i < n && s[i]; i++)
		e[i] = s[i];
	e[i] = 0;
	return d;
}

API size_t wcslcpy(wchar_t *d, const wchar_t *s, size_t size)
{
	size_t n = wcslen(s);
	if (size) {
		size_t k = n < size ? n : size - 1;
		memcpy(d, s, k * sizeof *s);
		d[k] = 0;
	}
	return n;
}

API size_t wcslcat(wchar_t *d, const wchar_t *s, size_t size)
{
	size_t dl = wcsnlen(d, size);
	if (dl == size)
		return size + wcslen(s);
	return dl + wcslcpy(d + dl, s, size - dl);
}

API wchar_t *wcschr(const wchar_t *s, wchar_t c)
{
	for (;; s++) {
		if (*s == c)
			return (wchar_t *)s;
		if (!*s)
			return 0;
	}
}

API wchar_t *wcsrchr(const wchar_t *s, wchar_t c)
{
	const wchar_t *last = 0;
	for (;; s++) {
		if (*s == c)
			last = s;
		if (!*s)
			return (wchar_t *)last;
	}
}

API size_t wcsspn(const wchar_t *s, const wchar_t *accept)
{
	size_t n = 0;
	while (s[n] && wcschr(accept, s[n]))
		n++;
	return n;
}

API size_t wcscspn(const wchar_t *s, const wchar_t *reject)
{
	size_t n = 0;
	while (s[n] && !wcschr(reject, s[n]))
		n++;
	return n;
}

API wchar_t *wcspbrk(const wchar_t *s, const wchar_t *accept)
{
	s += wcscspn(s, accept);
	return *s ? (wchar_t *)s : 0;
}

API wchar_t *wcsstr(const wchar_t *h, const wchar_t *n)
{
	size_t len = wcslen(n);
	if (!len)
		return (wchar_t *)h;
	for (; *h; h++)
		if (*h == *n && !wcsncmp(h, n, len))
			return (wchar_t *)h;
	return 0;
}

API wchar_t *wcstok(wchar_t *s, const wchar_t *delim, wchar_t **save)
{
	if (!s)
		s = *save;
	s += wcsspn(s, delim);
	if (!*s) {
		*save = s;
		return 0;
	}
	wchar_t *end = s + wcscspn(s, delim);
	if (*end)
		*end++ = 0;
	*save = end;
	return s;
}

API wchar_t *wcsdup(const wchar_t *s)
{
	size_t n = (wcslen(s) + 1) * sizeof *s;
	wchar_t *d = malloc(n);
	if (d)
		memcpy(d, s, n);
	return d;
}

API wchar_t *wmemchr(const wchar_t *s, wchar_t c, size_t n)
{
	for (; n; n--, s++)
		if (*s == c)
			return (wchar_t *)s;
	return 0;
}

API int wmemcmp(const wchar_t *a, const wchar_t *b, size_t n)
{
	for (; n; n--, a++, b++)
		if (*a != *b)
			return *a < *b ? -1 : 1;
	return 0;
}

API wchar_t *wmemcpy(wchar_t *d, const wchar_t *s, size_t n) { return memcpy(d, s, n * sizeof *s); }
API wchar_t *wmemmove(wchar_t *d, const wchar_t *s, size_t n) { return memmove(d, s, n * sizeof *s); }

API wchar_t *wmemset(wchar_t *d, wchar_t c, size_t n)
{
	for (size_t i = 0; i < n; i++)
		d[i] = c;
	return d;
}

API int wcscasecmp_l(const wchar_t *a, const wchar_t *b, locale_t l)
{
	for (;; a++, b++) {
		wint_t x = towlower_l((wint_t)*a, l), y = towlower_l((wint_t)*b, l);
		if (x != y)
			return x < y ? -1 : 1;
		if (!x)
			return 0;
	}
}
API int wcscasecmp(const wchar_t *a, const wchar_t *b) { return wcscasecmp_l(a, b, LC_GLOBAL_LOCALE); }

API int wcsncasecmp_l(const wchar_t *a, const wchar_t *b, size_t n, locale_t l)
{
	for (; n; n--, a++, b++) {
		wint_t x = towlower_l((wint_t)*a, l), y = towlower_l((wint_t)*b, l);
		if (x != y)
			return x < y ? -1 : 1;
		if (!x)
			return 0;
	}
	return 0;
}
API int wcsncasecmp(const wchar_t *a, const wchar_t *b, size_t n) { return wcsncasecmp_l(a, b, n, LC_GLOBAL_LOCALE); }

/* ---- Wide stdio: characters go in and out as the locale's multibyte text ---- */

API wint_t fputwc_l(wchar_t wc, FILE *fp, locale_t l)
{
	char buf[MB_LEN_MAX];
	size_t n = wcrtomb_l(buf, wc, 0, l);
	if (n == (size_t)-1) {
		fp->_flags |= __SERR;
		return WEOF;
	}
	return fwrite(buf, 1, n, fp) == n ? (wint_t)wc : WEOF;
}
API wint_t fputwc(wchar_t wc, FILE *fp) { return fputwc_l(wc, fp, LC_GLOBAL_LOCALE); }
API wint_t putwc(wchar_t wc, FILE *fp) { return fputwc(wc, fp); }
API wint_t putwc_l(wchar_t wc, FILE *fp, locale_t l) { return fputwc_l(wc, fp, l); }
API wint_t putwchar(wchar_t wc) { return fputwc(wc, __stdoutp); }
API wint_t putwchar_l(wchar_t wc, locale_t l) { return fputwc_l(wc, __stdoutp, l); }

API int fputws_l(const wchar_t *s, FILE *fp, locale_t l)
{
	for (; *s; s++)
		if (fputwc_l(*s, fp, l) == WEOF)
			return -1;
	return 0;
}
API int fputws(const wchar_t *s, FILE *fp) { return fputws_l(s, fp, LC_GLOBAL_LOCALE); }

/* A character pushed back by ungetwc, kept per stream until read. */
#define PUSHBACK 8
static struct {
	FILE *fp;
	wint_t c;
} pushed[PUSHBACK];
static int pushed_lock;

static int take_pushed(FILE *fp, wint_t *c)
{
	int found = 0;
	__anuvad_lock(&pushed_lock);
	for (int i = 0; i < PUSHBACK; i++)
		if (pushed[i].fp == fp) {
			*c = pushed[i].c;
			pushed[i].fp = 0;
			found = 1;
			break;
		}
	__anuvad_unlock(&pushed_lock);
	return found;
}

API wint_t fgetwc_l(FILE *fp, locale_t l)
{
	wint_t pc;
	if (take_pushed(fp, &pc))
		return pc;
	mbstate_t st;
	memset(&st, 0, sizeof st);
	for (;;) {
		int c = getc(fp);
		if (c == EOF)
			return WEOF;
		char b = (char)c;
		wchar_t wc;
		size_t r = mbrtowc_l(&wc, &b, 1, &st, l);
		if (r == (size_t)-1) {
			fp->_flags |= __SERR;
			return WEOF;
		}
		if (r != (size_t)-2)
			return (wint_t)wc;
	}
}
API wint_t fgetwc(FILE *fp) { return fgetwc_l(fp, LC_GLOBAL_LOCALE); }
API wint_t getwc(FILE *fp) { return fgetwc(fp); }
API wint_t getwc_l(FILE *fp, locale_t l) { return fgetwc_l(fp, l); }
API wint_t getwchar(void) { return fgetwc(__stdinp); }
API wint_t getwchar_l(locale_t l) { return fgetwc_l(__stdinp, l); }

API wint_t ungetwc_l(wint_t c, FILE *fp, locale_t l)
{
	if (c == WEOF)
		return WEOF;
	__anuvad_lock(&pushed_lock);
	for (int i = 0; i < PUSHBACK; i++)
		if (!pushed[i].fp || pushed[i].fp == fp) {
			pushed[i].fp = fp;
			pushed[i].c = c;
			__anuvad_unlock(&pushed_lock);
			fp->_flags &= ~__SEOF;
			return c;
		}
	__anuvad_unlock(&pushed_lock);
	return WEOF;
}
API wint_t ungetwc(wint_t c, FILE *fp) { return ungetwc_l(c, fp, LC_GLOBAL_LOCALE); }

API wchar_t *fgetws_l(wchar_t *s, int n, FILE *fp, locale_t l)
{
	int i = 0;
	if (n <= 0)
		return 0;
	while (i < n - 1) {
		wint_t c = fgetwc_l(fp, l);
		if (c == WEOF)
			break;
		s[i++] = (wchar_t)c;
		if (c == L'\n')
			break;
	}
	if (i == 0)
		return 0;
	s[i] = 0;
	return s;
}
API wchar_t *fgetws(wchar_t *s, int n, FILE *fp) { return fgetws_l(s, n, fp, LC_GLOBAL_LOCALE); }

/* Stream orientation isn't tracked: every stream takes both. */
API int fwide(FILE *fp, int mode) { return mode; }

/* ---- swprintf: formatted as UTF-8 (as printf writes %ls), then widened ---- */

static locale_t utf8(void)
{
	static locale_t l;
	locale_t cur = __atomic_load_n(&l, __ATOMIC_ACQUIRE);
	if (!cur) {
		locale_t made = newlocale(LC_CTYPE_MASK, "C.UTF-8", 0), expect = 0;
		if (!__atomic_compare_exchange_n(&l, &expect, made, 0, __ATOMIC_ACQ_REL, __ATOMIC_ACQUIRE))
			freelocale(made);
		cur = __atomic_load_n(&l, __ATOMIC_ACQUIRE);
	}
	return cur;
}

/* The format, narrowed: its directives are ASCII, and other characters go through as UTF-8. */
static char *narrow_format(const wchar_t *f)
{
	size_t cap = wcslen(f) * 4 + 1, n = 0;
	char *s = malloc(cap);
	if (!s)
		return 0;
	for (; *f; f++) {
		size_t k = wcrtomb_l(s + n, *f, 0, utf8());
		if (k == (size_t)-1) {
			free(s);
			return 0;
		}
		n += k;
	}
	s[n] = 0;
	return s;
}

API int vswprintf(wchar_t *restrict out, size_t n, const wchar_t *restrict fmt, va_list ap)
{
	char *f = narrow_format(fmt), *text = 0;
	if (!f)
		return -1;
	int len = vasprintf(&text, f, ap);
	free(f);
	if (len < 0)
		return -1;
	const char *src = text;
	mbstate_t st;
	memset(&st, 0, sizeof st);
	size_t w = mbsrtowcs_l(0, &src, 0, &st, utf8());
	int r;
	if (w == (size_t)-1 || w >= n) {
		/* Too long for the buffer (or not text): -1, as swprintf gives. */
		if (n) {
			memset(&st, 0, sizeof st);
			src = text;
			size_t k = w == (size_t)-1 ? 0 : mbsrtowcs_l(out, &src, n - 1, &st, utf8());
			out[k == (size_t)-1 ? 0 : k] = 0;
		}
		errno = w == (size_t)-1 ? EILSEQ : EOVERFLOW;
		r = -1;
	} else {
		src = text;
		memset(&st, 0, sizeof st);
		mbsrtowcs_l(out, &src, n, &st, utf8());
		r = (int)w;
	}
	free(text);
	return r;
}

API int swprintf(wchar_t *restrict out, size_t n, const wchar_t *restrict fmt, ...)
{
	va_list ap;
	va_start(ap, fmt);
	int r = vswprintf(out, n, fmt, ap);
	va_end(ap);
	return r;
}

API int vswprintf_l(wchar_t *restrict out, size_t n, locale_t l, const wchar_t *restrict fmt, va_list ap)
{
	return vswprintf(out, n, fmt, ap);
}
API int swprintf_l(wchar_t *restrict out, size_t n, locale_t l, const wchar_t *restrict fmt, ...)
{
	va_list ap;
	va_start(ap, fmt);
	int r = vswprintf(out, n, fmt, ap);
	va_end(ap);
	return r;
}

API int vfwprintf(FILE *restrict fp, const wchar_t *restrict fmt, va_list ap)
{
	char *f = narrow_format(fmt);
	if (!f)
		return -1;
	char *text = 0;
	int len = vasprintf(&text, f, ap);
	free(f);
	if (len < 0)
		return -1;
	size_t n = fwrite(text, 1, (size_t)len, fp);
	const char *src = text;
	mbstate_t st;
	memset(&st, 0, sizeof st);
	size_t w = mbsrtowcs_l(0, &src, 0, &st, utf8());
	free(text);
	return n == (size_t)len && w != (size_t)-1 ? (int)w : -1;
}

API int fwprintf(FILE *restrict fp, const wchar_t *restrict fmt, ...)
{
	va_list ap;
	va_start(ap, fmt);
	int r = vfwprintf(fp, fmt, ap);
	va_end(ap);
	return r;
}
API int vwprintf(const wchar_t *restrict fmt, va_list ap) { return vfwprintf(__stdoutp, fmt, ap); }
API int wprintf(const wchar_t *restrict fmt, ...)
{
	va_list ap;
	va_start(ap, fmt);
	int r = vfwprintf(__stdoutp, fmt, ap);
	va_end(ap);
	return r;
}

/* ---- The printf family's _l forms: every locale formats as C does ---- */

API int vsnprintf_l(char *buf, size_t n, locale_t l, const char *fmt, va_list ap) { return vsnprintf(buf, n, fmt, ap); }
API int snprintf_l(char *buf, size_t n, locale_t l, const char *fmt, ...)
{
	va_list ap;
	va_start(ap, fmt);
	int r = vsnprintf(buf, n, fmt, ap);
	va_end(ap);
	return r;
}
API int vsprintf_l(char *buf, locale_t l, const char *fmt, va_list ap) { return vsnprintf(buf, SIZE_MAX >> 1, fmt, ap); }
API int sprintf_l(char *buf, locale_t l, const char *fmt, ...)
{
	va_list ap;
	va_start(ap, fmt);
	int r = vsnprintf(buf, SIZE_MAX >> 1, fmt, ap);
	va_end(ap);
	return r;
}
API int vasprintf_l(char **out, locale_t l, const char *fmt, va_list ap) { return vasprintf(out, fmt, ap); }
API int asprintf_l(char **out, locale_t l, const char *fmt, ...)
{
	va_list ap;
	va_start(ap, fmt);
	int r = vasprintf(out, fmt, ap);
	va_end(ap);
	return r;
}
API int vfprintf_l(FILE *fp, locale_t l, const char *fmt, va_list ap) { return vfprintf(fp, fmt, ap); }
API int fprintf_l(FILE *fp, locale_t l, const char *fmt, ...)
{
	va_list ap;
	va_start(ap, fmt);
	int r = vfprintf(fp, fmt, ap);
	va_end(ap);
	return r;
}
API int vprintf_l(locale_t l, const char *fmt, va_list ap) { return vfprintf(__stdoutp, fmt, ap); }
API int printf_l(locale_t l, const char *fmt, ...)
{
	va_list ap;
	va_start(ap, fmt);
	int r = vfprintf(__stdoutp, fmt, ap);
	va_end(ap);
	return r;
}
