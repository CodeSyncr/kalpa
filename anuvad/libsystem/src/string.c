/* <string.h> and <strings.h>, plus the _chk versions macOS's headers call
 * when a program is built with _FORTIFY_SOURCE (the default in Xcode). */
#include "internal.h"

API void *memcpy(void *d, const void *s, size_t n)
{
	unsigned char *dp = d;
	const unsigned char *sp = s;
	if ((((uintptr_t)dp | (uintptr_t)sp) & 7) == 0) {
		for (; n >= 8; n -= 8, dp += 8, sp += 8)
			*(uint64_t *)dp = *(const uint64_t *)sp;
	}
	while (n--)
		*dp++ = *sp++;
	return d;
}

API void *memmove(void *d, const void *s, size_t n)
{
	unsigned char *dp = d;
	const unsigned char *sp = s;
	if (dp == sp || n == 0)
		return d;
	if (dp < sp || dp >= sp + n)
		return memcpy(d, s, n);
	while (n--)
		dp[n] = sp[n];
	return d;
}

API void *memset(void *d, int c, size_t n)
{
	unsigned char *p = d;
	if (((uintptr_t)p & 7) == 0 && n >= 8) {
		uint64_t v = (unsigned char)c * 0x0101010101010101ull;
		for (; n >= 8; n -= 8, p += 8)
			*(uint64_t *)p = v;
	}
	while (n--)
		*p++ = (unsigned char)c;
	return d;
}

API int memcmp(const void *a, const void *b, size_t n)
{
	const unsigned char *x = a, *y = b;
	for (; n; n--, x++, y++)
		if (*x != *y)
			return *x - *y;
	return 0;
}

API int bcmp(const void *a, const void *b, size_t n) { return memcmp(a, b, n); }
API void bzero(void *d, size_t n) { memset(d, 0, n); }
API void bcopy(const void *s, void *d, size_t n) { memmove(d, s, n); }

/* C11's memset_s (Annex K), which Swift's Concurrency calls to clear task
 * memory: the compiler may not drop it, since memset here isn't the
 * compiler's builtin to it. RSIZE_MAX is SIZE_MAX >> 1, as on a Mac. */
API int memset_s(void *s, size_t smax, int c, size_t n)
{
	const size_t rsize_max = SIZE_MAX >> 1;
	int err = 0;
	if (!s)
		return EINVAL;
	if (smax > rsize_max)
		return E2BIG;
	if (n > rsize_max) {
		err = E2BIG;
		n = smax;
	}
	if (n > smax) {
		err = EOVERFLOW;
		n = smax;
	}
	memset(s, c, n);
	return err;
}

API void *memchr(const void *s, int c, size_t n)
{
	const unsigned char *p = s;
	for (; n; n--, p++)
		if (*p == (unsigned char)c)
			return (void *)p;
	return 0;
}

API void *memrchr(const void *s, int c, size_t n)
{
	const unsigned char *p = s;
	while (n--)
		if (p[n] == (unsigned char)c)
			return (void *)(p + n);
	return 0;
}

API size_t strlen(const char *s)
{
	const char *p = s;
	while (*p)
		p++;
	return (size_t)(p - s);
}

API size_t strnlen(const char *s, size_t max)
{
	size_t n = 0;
	while (n < max && s[n])
		n++;
	return n;
}

API int strcmp(const char *a, const char *b)
{
	for (; *a && *a == *b; a++, b++)
		;
	return (unsigned char)*a - (unsigned char)*b;
}

API int strncmp(const char *a, const char *b, size_t n)
{
	for (; n; n--, a++, b++) {
		if (*a != *b)
			return (unsigned char)*a - (unsigned char)*b;
		if (!*a)
			return 0;
	}
	return 0;
}

static int lower(int c) { return c >= 'A' && c <= 'Z' ? c + 32 : c; }

API int strcasecmp(const char *a, const char *b)
{
	for (; *a && lower((unsigned char)*a) == lower((unsigned char)*b); a++, b++)
		;
	return lower((unsigned char)*a) - lower((unsigned char)*b);
}

API int strncasecmp(const char *a, const char *b, size_t n)
{
	for (; n; n--, a++, b++) {
		int x = lower((unsigned char)*a), y = lower((unsigned char)*b);
		if (x != y)
			return x - y;
		if (!x)
			return 0;
	}
	return 0;
}

API char *strcpy(char *d, const char *s)
{
	char *r = d;
	while ((*d++ = *s++))
		;
	return r;
}

API char *stpcpy(char *d, const char *s)
{
	while ((*d = *s++))
		d++;
	return d;
}

API char *strncpy(char *d, const char *s, size_t n)
{
	size_t i = 0;
	for (; i < n && s[i]; i++)
		d[i] = s[i];
	for (; i < n; i++)
		d[i] = 0;
	return d;
}

API char *strcat(char *d, const char *s)
{
	strcpy(d + strlen(d), s);
	return d;
}

API char *strncat(char *d, const char *s, size_t n)
{
	char *e = d + strlen(d);
	while (n-- && *s)
		*e++ = *s++;
	*e = 0;
	return d;
}

API size_t strlcpy(char *d, const char *s, size_t size)
{
	size_t len = strlen(s);
	if (size) {
		size_t n = len < size - 1 ? len : size - 1;
		memcpy(d, s, n);
		d[n] = 0;
	}
	return len;
}

API size_t strlcat(char *d, const char *s, size_t size)
{
	size_t dl = strnlen(d, size);
	if (dl == size)
		return size + strlen(s);
	return dl + strlcpy(d + dl, s, size - dl);
}

API char *strchr(const char *s, int c)
{
	for (;; s++) {
		if (*s == (char)c)
			return (char *)s;
		if (!*s)
			return 0;
	}
}

API char *strrchr(const char *s, int c)
{
	const char *r = 0;
	for (;; s++) {
		if (*s == (char)c)
			r = s;
		if (!*s)
			return (char *)r;
	}
}

API char *index(const char *s, int c) { return strchr(s, c); }
API char *rindex(const char *s, int c) { return strrchr(s, c); }

API size_t strspn(const char *s, const char *accept)
{
	size_t n = 0;
	while (s[n] && strchr(accept, s[n]))
		n++;
	return n;
}

API size_t strcspn(const char *s, const char *reject)
{
	size_t n = 0;
	while (s[n] && !strchr(reject, s[n]))
		n++;
	return n;
}

API char *strpbrk(const char *s, const char *accept)
{
	s += strcspn(s, accept);
	return *s ? (char *)s : 0;
}

API char *strstr(const char *h, const char *n)
{
	size_t nl = strlen(n);
	if (!nl)
		return (char *)h;
	for (; *h; h++)
		if (*h == *n && !strncmp(h, n, nl))
			return (char *)h;
	return 0;
}

API char *strdup(const char *s)
{
	size_t n = strlen(s) + 1;
	char *d = malloc(n);
	return d ? memcpy(d, s, n) : 0;
}

API char *strndup(const char *s, size_t max)
{
	size_t n = strnlen(s, max);
	char *d = malloc(n + 1);
	if (!d)
		return 0;
	memcpy(d, s, n);
	d[n] = 0;
	return d;
}

API char *strsep(char **sp, const char *delim)
{
	char *s = *sp, *e;
	if (!s)
		return 0;
	e = s + strcspn(s, delim);
	if (*e)
		*e++ = 0;
	else
		e = 0;
	*sp = e;
	return s;
}

API char *strtok_r(char *s, const char *delim, char **save)
{
	if (!s)
		s = *save;
	if (!s)
		return 0;
	s += strspn(s, delim);
	if (!*s) {
		*save = 0;
		return 0;
	}
	char *e = s + strcspn(s, delim);
	if (*e)
		*e++ = 0;
	else
		e = 0;
	*save = e;
	return s;
}

API char *strtok(char *s, const char *delim)
{
	static char *save;
	return strtok_r(s, delim, &save);
}

/* ---- _FORTIFY_SOURCE: the compiler passes the destination's size ---- */

static NORETURN void overflow(void)
{
	static const char msg[] = "detected buffer overflow\n";
	__sys3(SYS_write, 2, msg, sizeof msg - 1);
	extern NORETURN void abort(void);
	abort();
}

API void *__memcpy_chk(void *d, const void *s, size_t n, size_t dsize)
{
	if (n > dsize)
		overflow();
	return memcpy(d, s, n);
}

API void *__memmove_chk(void *d, const void *s, size_t n, size_t dsize)
{
	if (n > dsize)
		overflow();
	return memmove(d, s, n);
}

API void *__memset_chk(void *d, int c, size_t n, size_t dsize)
{
	if (n > dsize)
		overflow();
	return memset(d, c, n);
}

API char *__strcpy_chk(char *d, const char *s, size_t dsize)
{
	if (strlen(s) >= dsize)
		overflow();
	return strcpy(d, s);
}

API char *__stpcpy_chk(char *d, const char *s, size_t dsize)
{
	if (strlen(s) >= dsize)
		overflow();
	return stpcpy(d, s);
}

API char *__strncpy_chk(char *d, const char *s, size_t n, size_t dsize)
{
	if (n > dsize)
		overflow();
	return strncpy(d, s, n);
}

API char *__strcat_chk(char *d, const char *s, size_t dsize)
{
	if (strlen(d) + strlen(s) >= dsize)
		overflow();
	return strcat(d, s);
}

API char *__strncat_chk(char *d, const char *s, size_t n, size_t dsize)
{
	size_t sl = strnlen(s, n);
	if (strlen(d) + sl >= dsize)
		overflow();
	return strncat(d, s, n);
}

API size_t __strlcpy_chk(char *d, const char *s, size_t n, size_t dsize)
{
	if (n > dsize)
		overflow();
	return strlcpy(d, s, n);
}

API size_t __strlcat_chk(char *d, const char *s, size_t n, size_t dsize)
{
	if (n > dsize)
		overflow();
	return strlcat(d, s, n);
}

/* What clang calls for a zeroing memset on Intel Macs. */
API void __bzero(void *p, size_t n) { memset(p, 0, n); }
