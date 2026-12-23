/* libplatform's crash and assertion helpers (os/assumes.h), and the
 * _platform_ string functions it exports, which libclosure calls. */
#include "internal.h"

void *memmove(void *, const void *, size_t);
void *memset(void *, int, size_t);
int memcmp(const void *, const void *, size_t);
void *memchr(const void *, int, size_t);
size_t strlen(const char *);
int strcmp(const char *, const char *);
int strncmp(const char *, const char *, size_t);
char *strchr(const char *, int);
int snprintf(char *, size_t, const char *, ...);

/* os_crash(msg) calls this, then traps. macOS puts the message in the crash
 * report; Anuvad has no crash reports to put it in yet, so it goes to
 * standard error, where the crash message will follow it. */
API void _os_crash(const char *msg)
{
	if (!msg)
		return;
	__sys3(SYS_write, 2, msg, strlen(msg));
	__sys3(SYS_write, 2, "\n", 1);
}

API void _os_crash_fmt(void *callout, const char *fmt, ...)
{
	(void)callout;
	_os_crash(fmt);
}

/* os_assert and os_assumes: macOS logs the failing value and returns the
 * message for the crash report. */
static char *assert_message(uint64_t code)
{
	char buf[64];
	snprintf(buf, sizeof buf, "assertion failed: 0x%llx", (unsigned long long)code);
	size_t n = strlen(buf) + 1;
	char *m = malloc(n);
	if (m)
		memmove(m, buf, n);
	return m;
}

API char *_os_assert_log(uint64_t code) { return assert_message(code); }
API char *_os_assert_log_ctx(void *callout, void *ctx, uint64_t code)
{
	(void)callout;
	(void)ctx;
	return assert_message(code);
}
API void _os_assumes_log(uint64_t code) { (void)code; }
API void _os_assumes_log_ctx(void *callout, void *ctx, uint64_t code)
{
	(void)callout;
	(void)ctx;
	(void)code;
}

API void *_platform_memmove(void *d, const void *s, size_t n) { return memmove(d, s, n); }
API void *_platform_memset(void *d, int c, size_t n) { return memset(d, c, n); }
API void _platform_bzero(void *d, size_t n) { memset(d, 0, n); }
API int _platform_memcmp(const void *a, const void *b, size_t n) { return memcmp(a, b, n); }
API void *_platform_memchr(const void *s, int c, size_t n) { return memchr(s, c, n); }
API size_t _platform_strlen(const char *s) { return strlen(s); }
API int _platform_strcmp(const char *a, const char *b) { return strcmp(a, b); }
API int _platform_strncmp(const char *a, const char *b, size_t n) { return strncmp(a, b, n); }
API char *_platform_strchr(const char *s, int c) { return strchr(s, c); }
