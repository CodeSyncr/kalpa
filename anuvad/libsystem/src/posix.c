/* The POSIX and BSD calls in use from the start: files, the environment,
 * time, randomness and numbers from text. macOS's flag and constant values
 * are turned into Linux's here. */
#include "internal.h"
#include <sys/mman.h>
#include <sys/sysctl.h>
#include <sys/uio.h>

/* ---- Files ---- */

#define MAC_AT_FDCWD (-2)
#define LINUX_AT_FDCWD (-100)

int __anuvad_open_flags(int mac)
{
	int l = mac & 3; /* O_RDONLY, O_WRONLY, O_RDWR are the same */
	if (mac & 0x4) l |= 04000;          /* O_NONBLOCK */
	if (mac & 0x8) l |= 02000;          /* O_APPEND */
	if (mac & 0x80) l |= 04010000;      /* O_SYNC */
	if (mac & 0x200) l |= 0100;         /* O_CREAT */
	if (mac & 0x400) l |= 01000;        /* O_TRUNC */
	if (mac & 0x800) l |= 0200;         /* O_EXCL */
	if (mac & 0x20000) l |= 0400;       /* O_NOCTTY */
	if (mac & 0x400000) l |= 010000;    /* O_DSYNC */
	if (mac & 0x1000000) l |= 02000000; /* O_CLOEXEC */
#if defined(__aarch64__)
	if (mac & 0x100) l |= 0100000;  /* O_NOFOLLOW */
	if (mac & 0x100000) l |= 040000; /* O_DIRECTORY */
#else
	if (mac & 0x100) l |= 0400000;   /* O_NOFOLLOW */
	if (mac & 0x100000) l |= 0200000; /* O_DIRECTORY */
#endif
	return l;
}

int __anuvad_open_flags_from_linux(int l)
{
	int mac = l & 3;
	if (l & 04000) mac |= 0x4;        /* O_NONBLOCK */
	if (l & 02000) mac |= 0x8;        /* O_APPEND */
	if (l & 020000) mac |= 0x40;      /* O_ASYNC */
	if ((l & 04010000) == 04010000) mac |= 0x80; /* O_SYNC */
	else if (l & 010000) mac |= 0x400000;       /* O_DSYNC */
	if (l & 0400) mac |= 0x20000;     /* O_NOCTTY */
	if (l & 02000000) mac |= 0x1000000; /* O_CLOEXEC */
	return mac;
}

static long dirfd_of(int fd) { return fd == MAC_AT_FDCWD ? LINUX_AT_FDCWD : fd; }

API int openat(int dirfd, const char *path, int flags, ...)
{
	int mode = 0;
	if (flags & 0x200) {
		va_list ap;
		va_start(ap, flags);
		mode = va_arg(ap, int);
		va_end(ap);
	}
	return (int)__anuvad_ret(__sys4(SYS_openat, dirfd_of(dirfd), path, __anuvad_open_flags(flags), mode));
}

API int open(const char *path, int flags, ...)
{
	int mode = 0;
	if (flags & 0x200) {
		va_list ap;
		va_start(ap, flags);
		mode = va_arg(ap, int);
		va_end(ap);
	}
	return (int)__anuvad_ret(__sys4(SYS_openat, LINUX_AT_FDCWD, path, __anuvad_open_flags(flags), mode));
}

API int creat(const char *path, mode_t mode) { return open(path, 0x1 | 0x200 | 0x400, (int)mode); }
API int close(int fd) { return (int)__anuvad_ret(__sys1(SYS_close, fd)); }
API ssize_t read(int fd, void *b, size_t n) { return __anuvad_ret(__sys3(SYS_read, fd, b, n)); }
API ssize_t write(int fd, const void *b, size_t n) { return __anuvad_ret(__sys3(SYS_write, fd, b, n)); }
API ssize_t pread(int fd, void *b, size_t n, off_t o) { return __anuvad_ret(__sys4(SYS_pread64, fd, b, n, o)); }
API ssize_t pwrite(int fd, const void *b, size_t n, off_t o) { return __anuvad_ret(__sys4(SYS_pwrite64, fd, b, n, o)); }
API ssize_t readv(int fd, const struct iovec *v, int n) { return __anuvad_ret(__sys3(SYS_readv, fd, v, n)); }
API ssize_t writev(int fd, const struct iovec *v, int n) { return __anuvad_ret(__sys3(SYS_writev, fd, v, n)); }
API off_t lseek(int fd, off_t o, int whence) { return __anuvad_ret(__sys3(SYS_lseek, fd, o, whence)); }

API int isatty(int fd)
{
	unsigned char termios[64];
	if (__anuvad_ret(__sys3(SYS_ioctl, fd, 0x5401, termios)) < 0) {
		errno = ENOTTY;
		return 0;
	}
	return 1;
}

API int unlink(const char *path) { return (int)__anuvad_ret(__sys3(SYS_unlinkat, LINUX_AT_FDCWD, path, 0)); }
API int rmdir(const char *path) { return (int)__anuvad_ret(__sys3(SYS_unlinkat, LINUX_AT_FDCWD, path, 0x200)); }
API int mkdir(const char *path, mode_t mode) { return (int)__anuvad_ret(__sys3(SYS_mkdirat, LINUX_AT_FDCWD, path, mode)); }

API ssize_t readlink(const char *path, char *buf, size_t n)
{
	return __anuvad_ret(__sys4(SYS_readlinkat, LINUX_AT_FDCWD, path, buf, n));
}

API char *getcwd(char *buf, size_t n)
{
	char *own = 0;
	if (!buf) {
		n = n ? n : 4096;
		buf = own = malloc(n);
		if (!buf)
			return 0;
	}
	if (__anuvad_ret(__sys2(SYS_getcwd, buf, n)) < 0) {
		free(own);
		return 0;
	}
	return buf;
}

/* ---- The process ---- */

API int getpid(void) { return (int)__sys0(SYS_getpid); }
API int getppid(void) { return (int)__sys0(SYS_getppid); }
API unsigned getuid(void) { return (unsigned)__sys0(SYS_getuid); }
API unsigned geteuid(void) { return (unsigned)__sys0(SYS_geteuid); }
API unsigned getgid(void) { return (unsigned)__sys0(SYS_getgid); }
API unsigned getegid(void) { return (unsigned)__sys0(SYS_getegid); }
/* macOS's page size: 16 KiB on Apple silicon, 4 KiB on Intel. Linux's is
 * 4 KiB (or 16 KiB), which divides it, so the page-aligned requests a Mac
 * program makes stay aligned. */
#if defined(__aarch64__)
#define MAC_PAGE 16384
#else
#define MAC_PAGE 4096
#endif

API int getpagesize(void) { return MAC_PAGE; }

/* Whether the program started set-user-ID or set-group-ID: the kernel's AT_SECURE. */
API int issetugid(void) { return __anuvad->secure != 0; }

static long ncpu(void)
{
	unsigned long mask[16] = {0};
	long r = __sys3(SYS_sched_getaffinity, 0, sizeof mask, mask);
	if (r <= 0)
		return 1;
	long n = 0;
	for (int i = 0; i < 16; i++)
		n += __builtin_popcountl(mask[i]);
	return n ? n : 1;
}

/* sysconf: the names macOS numbers. */
API long sysconf(int name)
{
	switch (name) {
	case 29: /* _SC_PAGESIZE */
		return MAC_PAGE;
	case 5: /* _SC_OPEN_MAX */
		return 1024;
	case 3: /* _SC_CLK_TCK */
		return 100;
	case 57: /* _SC_NPROCESSORS_CONF */
	case 58: /* _SC_NPROCESSORS_ONLN */
		return ncpu();
	}
	errno = EINVAL;
	return -1;
}

/* sysctl and sysctlbyname: the questions programs ask most, about the
 * hardware and the system, as a Mac answers them for macOS 13.0 (the
 * release Anuvad says it is, dyld.c); the rest say there's no such name. */
enum { INT32, INT64, TEXT };
static const struct sysctl_name {
	const char *name;
	int mib[2];
	int kind;
	const char *text; /* TEXT's value */
} sysctls[] = {
	{"hw.ncpu", {CTL_HW, HW_NCPU}, INT32, 0},
	{"hw.activecpu", {CTL_HW, HW_AVAILCPU}, INT32, 0},
	{"hw.logicalcpu", {0, 0}, INT32, 0},
	{"hw.logicalcpu_max", {0, 0}, INT32, 0},
	{"hw.physicalcpu", {0, 0}, INT32, 0},
	{"hw.physicalcpu_max", {0, 0}, INT32, 0},
	{"hw.pagesize", {CTL_HW, HW_PAGESIZE}, INT64, 0},
	{"kern.ostype", {CTL_KERN, KERN_OSTYPE}, TEXT, "Darwin"},
	{"kern.osrelease", {CTL_KERN, KERN_OSRELEASE}, TEXT, "22.1.0"},
	{"kern.osversion", {CTL_KERN, KERN_OSVERSION}, TEXT, "22A380"},
	{"kern.osproductversion", {0, 0}, TEXT, "13.0"},
};

static int answer(const struct sysctl_name *n, void *old, size_t *oldlen, void *new)
{
	if (new) {
		errno = EPERM;
		return -1;
	}
	int32_t i32 = 0;
	int64_t i64 = 0;
	const void *v;
	size_t len;
	switch (n->kind) {
	case INT32:
		i32 = n->mib[1] == HW_PAGESIZE ? MAC_PAGE : ncpu();
		v = &i32, len = sizeof i32;
		break;
	case INT64:
		i64 = MAC_PAGE;
		v = &i64, len = sizeof i64;
		break;
	default:
		v = n->text, len = strlen(n->text) + 1;
	}
	if (!oldlen)
		return 0;
	if (!old) {
		*oldlen = len;
		return 0;
	}
	/* hw.pagesize also answers as an int, as a Mac's does, given one. */
	if (n->kind == INT64 && *oldlen == sizeof(int32_t)) {
		i32 = (int32_t)i64;
		v = &i32, len = sizeof i32;
	}
	if (*oldlen < len) {
		if (n->kind != TEXT) {
			errno = ENOMEM;
			return -1;
		}
		memcpy(old, v, *oldlen);
		errno = ENOMEM;
		return -1;
	}
	memcpy(old, v, len);
	*oldlen = len;
	return 0;
}

API int sysctlbyname(const char *name, void *old, size_t *oldlen, void *new, size_t newlen)
{
	(void)newlen;
	for (unsigned i = 0; i < sizeof sysctls / sizeof *sysctls; i++)
		if (!strcmp(name, sysctls[i].name))
			return answer(&sysctls[i], old, oldlen, new);
	errno = ENOENT;
	return -1;
}

API int sysctl(int *mib, u_int n, void *old, size_t *oldlen, void *new, size_t newlen)
{
	(void)newlen;
	if (n == 2)
		for (unsigned i = 0; i < sizeof sysctls / sizeof *sysctls; i++)
			if (sysctls[i].mib[0] && sysctls[i].mib[0] == mib[0] && sysctls[i].mib[1] == mib[1])
				return answer(&sysctls[i], old, oldlen, new);
	errno = ENOENT;
	return -1;
}

/* rand, as a Mac's libc has it (FreeBSD's): Park and Miller's minimal
 * standard generator, so a seeded program draws the same numbers. */
static int park_miller(unsigned long *ctx)
{
	long hi, lo, x;
	if (*ctx == 0)
		*ctx = 123459876;
	hi = (long)(*ctx / 127773);
	lo = (long)(*ctx % 127773);
	x = 16807 * lo - 2836 * hi;
	if (x < 0)
		x += 0x7fffffff;
	return (int)((*ctx = (unsigned long)x) % ((unsigned long)RAND_MAX + 1));
}

static unsigned long rand_next = 1;

API int rand(void) { return park_miller(&rand_next); }
API void srand(unsigned seed) { rand_next = seed; }

API int rand_r(unsigned *ctx)
{
	unsigned long v = *ctx;
	int r = park_miller(&v);
	*ctx = (unsigned)v;
	return r;
}

/* ---- Memory mappings ---- */

#define MAC_MAP_ANON 0x1000
#define MAC_MAP_NORESERVE 0x40
#define LINUX_MAP_ANONYMOUS 0x20
#define LINUX_MAP_NORESERVE 0x4000

API void *mmap(void *addr, size_t len, int prot, int flags, int fd, off_t off)
{
	/* MAP_SHARED, MAP_PRIVATE and MAP_FIXED are numbered alike; MAP_JIT and the cache hints mean nothing here. */
	long lf = flags & 0x13;
	if (flags & MAC_MAP_ANON) {
		lf |= LINUX_MAP_ANONYMOUS;
		fd = -1;
	}
	if (flags & MAC_MAP_NORESERVE)
		lf |= LINUX_MAP_NORESERVE;
	long r = __anuvad_ret(__sys6(SYS_mmap, (long)addr, (long)len, prot & 7, lf, fd, off));
	return r == -1 ? MAP_FAILED : (void *)r;
}

API int munmap(void *addr, size_t len) { return (int)__anuvad_ret(__sys2(SYS_munmap, addr, len)); }
API int mprotect(void *addr, size_t len, int prot) { return (int)__anuvad_ret(__sys3(SYS_mprotect, addr, len, prot & 7)); }

API int madvise(void *addr, size_t len, int advice)
{
	switch (advice) {
	case 0: case 1: case 2: case 3: case 4: /* NORMAL RANDOM SEQUENTIAL WILLNEED DONTNEED: alike */
		break;
	case 5: /* MADV_FREE */
	case 9: /* MADV_FREE_REUSABLE */
		advice = 8;
		break;
	default: /* macOS's own hints */
		return 0;
	}
	return (int)__anuvad_ret(__sys3(SYS_madvise, addr, len, advice));
}

API int posix_madvise(void *addr, size_t len, int advice) { return madvise(addr, len, advice) ? errno : 0; }

/* ---- The environment ---- */

extern char **environ;

API char *getenv(const char *name)
{
	size_t n = strlen(name);
	if (!environ)
		return 0;
	for (char **e = environ; *e; e++)
		if (!strncmp(*e, name, n) && (*e)[n] == '=')
			return *e + n + 1;
	return 0;
}

static char **own_env; /* environ, once setenv has copied it */

static int env_index(const char *name, size_t n)
{
	for (int i = 0; environ && environ[i]; i++)
		if (!strncmp(environ[i], name, n) && environ[i][n] == '=')
			return i;
	return -1;
}

static int put(char *entry, size_t n)
{
	int i = env_index(entry, n);
	if (i >= 0) {
		environ[i] = entry;
		return 0;
	}
	int count = 0;
	while (environ && environ[count])
		count++;
	char **ne = malloc((size_t)(count + 2) * sizeof *ne);
	if (!ne)
		return -1;
	for (int k = 0; k < count; k++)
		ne[k] = environ[k];
	ne[count] = entry;
	ne[count + 1] = 0;
	free(own_env);
	own_env = environ = ne;
	return 0;
}

API int setenv(const char *name, const char *value, int overwrite)
{
	size_t n = strlen(name);
	if (!n || strchr(name, '=')) {
		errno = EINVAL;
		return -1;
	}
	if (!overwrite && getenv(name))
		return 0;
	size_t v = strlen(value);
	char *e = malloc(n + v + 2);
	if (!e)
		return -1;
	memcpy(e, name, n);
	e[n] = '=';
	memcpy(e + n + 1, value, v + 1);
	return put(e, n);
}

API int putenv(char *entry)
{
	char *eq = strchr(entry, '=');
	if (!eq) {
		errno = EINVAL;
		return -1;
	}
	return put(entry, (size_t)(eq - entry));
}

API int unsetenv(const char *name)
{
	size_t n = strlen(name);
	int i;
	while ((i = env_index(name, n)) >= 0)
		for (; environ[i]; i++)
			environ[i] = environ[i + 1];
	return 0;
}

/* ---- Errors ---- */

static const char *const messages[] = {
	"Undefined error: 0", "Operation not permitted", "No such file or directory", "No such process",
	"Interrupted system call", "Input/output error", "Device not configured", "Argument list too long",
	"Exec format error", "Bad file descriptor", "No child processes", "Resource deadlock avoided",
	"Cannot allocate memory", "Permission denied", "Bad address", "Block device required", "Resource busy",
	"File exists", "Cross-device link", "Operation not supported by device", "Not a directory", "Is a directory",
	"Invalid argument", "Too many open files in system", "Too many open files", "Inappropriate ioctl for device",
	"Text file busy", "File too large", "No space left on device", "Illegal seek", "Read-only file system",
	"Too many links", "Broken pipe", "Numerical argument out of domain", "Result too large",
	"Resource temporarily unavailable", "Operation now in progress", "Operation already in progress",
	"Socket operation on non-socket", "Destination address required", "Message too long",
	"Protocol wrong type for socket", "Protocol not available", "Protocol not supported",
	"Socket type not supported", "Operation not supported", "Protocol family not supported",
	"Address family not supported by protocol family", "Address already in use", "Can't assign requested address",
	"Network is down", "Network is unreachable", "Network dropped connection on reset",
	"Software caused connection abort", "Connection reset by peer", "No buffer space available",
	"Socket is already connected", "Socket is not connected", "Can't send after socket shutdown",
	"Too many references: can't splice", "Operation timed out", "Connection refused",
	"Too many levels of symbolic links", "File name too long", "Host is down", "No route to host",
	"Directory not empty", "Too many processes", "Too many users", "Disc quota exceeded", "Stale NFS file handle",
	"Too many levels of remote in path", "RPC struct is bad", "RPC version wrong", "RPC prog. not avail",
	"Program version wrong", "Bad procedure for program", "No locks available", "Function not implemented",
	"Inappropriate file type or format", "Authentication error", "Need authenticator", "Device power is off",
	"Device error", "Value too large to be stored in data type", "Bad executable (or shared library)",
	"Bad CPU type in executable", "Shared library version mismatch", "Malformed Mach-o file", "Operation canceled",
	"Identifier removed", "No message of desired type", "Illegal byte sequence", "Attribute not found",
	"Bad message", "EMULTIHOP (Reserved)", "No message available on STREAM", "ENOLINK (Reserved)",
	"No STREAM resources", "Not a STREAM", "Protocol error", "STREAM ioctl timeout",
	"Operation not supported on socket", "Policy not found", "State not recoverable", "Previous owner died",
	"Interface output queue is full",
};

#define NMESSAGES (int)(sizeof messages / sizeof *messages)

API int strerror_r(int e, char *buf, size_t n)
{
	if (e >= 0 && e < NMESSAGES) {
		if (strlcpy(buf, messages[e], n) >= n)
			return ERANGE;
		return 0;
	}
	snprintf(buf, n, "Unknown error: %d", e);
	return EINVAL;
}

API char *strerror(int e)
{
	static char unknown[40];
	if (e >= 0 && e < NMESSAGES)
		return (char *)messages[e];
	snprintf(unknown, sizeof unknown, "Unknown error: %d", e);
	return unknown;
}

/* ---- Time ---- */

/* macOS's clock ids, as Linux's. */
static int linux_clock(clockid_t mac)
{
	switch (mac) {
	case 0: return 0;  /* CLOCK_REALTIME */
	case 4: return 4;  /* CLOCK_MONOTONIC_RAW */
	case 5: return 4;  /* CLOCK_MONOTONIC_RAW_APPROX */
	case 6: return 7;  /* CLOCK_MONOTONIC: counts sleep on macOS (BOOTTIME) */
	case 8: return 1;  /* CLOCK_UPTIME_RAW: doesn't count sleep (MONOTONIC) */
	case 9: return 1;  /* CLOCK_UPTIME_RAW_APPROX */
	case 12: return 2; /* CLOCK_PROCESS_CPUTIME_ID */
	case 16: return 3; /* CLOCK_THREAD_CPUTIME_ID */
	}
	return -1;
}

API int clock_gettime(clockid_t clk, struct timespec *ts)
{
	int l = linux_clock(clk);
	if (l < 0) {
		errno = EINVAL;
		return -1;
	}
	return (int)__anuvad_ret(__sys2(SYS_clock_gettime, l, ts));
}

API __uint64_t clock_gettime_nsec_np(clockid_t clk)
{
	struct timespec ts;
	if (clock_gettime(clk, &ts))
		return 0;
	return (uint64_t)ts.tv_sec * 1000000000u + (uint64_t)ts.tv_nsec;
}

API int clock_getres(clockid_t clk, struct timespec *ts)
{
	if (linux_clock(clk) < 0) {
		errno = EINVAL;
		return -1;
	}
	if (ts) {
		ts->tv_sec = 0;
		ts->tv_nsec = clk == 0 ? 1000 : 1;
	}
	return 0;
}

API int gettimeofday(struct timeval *tv, void *tz)
{
	(void)tz;
	struct timespec ts;
	if (__sys2(SYS_clock_gettime, 0, &ts))
		return -1;
	if (tv) {
		tv->tv_sec = ts.tv_sec;
		tv->tv_usec = (int)(ts.tv_nsec / 1000);
	}
	return 0;
}

API time_t time(time_t *t)
{
	struct timespec ts;
	__sys2(SYS_clock_gettime, 0, &ts);
	if (t)
		*t = ts.tv_sec;
	return ts.tv_sec;
}

/* mach_absolute_time counts nanoseconds here (timebase 1/1), on both architectures. */
API uint64_t mach_absolute_time(void)
{
	struct timespec ts;
	__sys2(SYS_clock_gettime, 1, &ts);
	return (uint64_t)ts.tv_sec * 1000000000u + (uint64_t)ts.tv_nsec;
}

API uint64_t mach_continuous_time(void)
{
	struct timespec ts;
	__sys2(SYS_clock_gettime, 7, &ts);
	return (uint64_t)ts.tv_sec * 1000000000u + (uint64_t)ts.tv_nsec;
}

API uint64_t mach_approximate_time(void) { return mach_absolute_time(); }

struct mach_timebase_info {
	uint32_t numer, denom;
};

API int mach_timebase_info(struct mach_timebase_info *info)
{
	info->numer = 1;
	info->denom = 1;
	return 0;
}

/* Linux ends a nanosleep that a signal handler interrupts, SA_RESTART or
 * not. A Mac's never sees Anuvad's pause signal (mach.c), so a sleep that
 * the pause cut short goes on for the time left. A signal handler of the
 * program's own still ends it, as on a Mac; when Anuvad gives programs
 * sigaction, its handlers must be told apart from the pause here (today
 * the pause is the only handler that returns). */
API int nanosleep(const struct timespec *req, struct timespec *rem)
{
	struct anuvad_thread *self = __anuvad_self();
	const struct timespec *ask = req;
	struct timespec left;
	for (;;) {
		unsigned seen = __atomic_load_n(&self->pauses, __ATOMIC_RELAXED);
		long r = __sys2(SYS_nanosleep, ask, &left);
		if (r == -4 /* EINTR, the same number on Linux */ && __atomic_load_n(&self->pauses, __ATOMIC_RELAXED) != seen) {
			ask = &left;
			continue;
		}
		if (r == -4 && rem)
			*rem = left;
		return (int)__anuvad_ret(r);
	}
}

API int usleep(unsigned us)
{
	struct timespec ts = {us / 1000000, (long)(us % 1000000) * 1000};
	return nanosleep(&ts, 0);
}

API unsigned sleep(unsigned s)
{
	struct timespec ts = {s, 0}, rem = {0, 0};
	if (nanosleep(&ts, &rem))
		return (unsigned)rem.tv_sec;
	return 0;
}

/* ---- Randomness ---- */

API void arc4random_buf(void *buf, size_t n)
{
	unsigned char *p = buf;
	while (n) {
		long r = __sys3(SYS_getrandom, p, n, 0);
		if (r <= 0)
			continue;
		p += r;
		n -= (size_t)r;
	}
}

API uint32_t arc4random(void)
{
	uint32_t v;
	arc4random_buf(&v, sizeof v);
	return v;
}

API uint32_t arc4random_uniform(uint32_t bound)
{
	if (bound < 2)
		return 0;
	uint32_t min = -bound % bound;
	for (;;) {
		uint32_t r = arc4random();
		if (r >= min)
			return r % bound;
	}
}

API int getentropy(void *buf, size_t n)
{
	if (n > 256) {
		errno = EIO;
		return -1;
	}
	arc4random_buf(buf, n);
	return 0;
}

/* ---- Numbers from text ---- */

static int is_space(int c) { return c == ' ' || (c >= '\t' && c <= '\r'); }

static unsigned long long to_ull(const char *s, char **end, int base, int *neg, int *overflow)
{
	const char *p = s;
	unsigned long long v = 0;
	int any = 0;
	*neg = 0;
	*overflow = 0;
	if (base < 0 || base == 1 || base > 36) {
		if (end)
			*end = (char *)s;
		errno = EINVAL;
		return 0;
	}
	while (is_space((unsigned char)*p))
		p++;
	if (*p == '-' || *p == '+')
		*neg = *p++ == '-';
	if ((base == 0 || base == 16) && p[0] == '0' && (p[1] == 'x' || p[1] == 'X')) {
		int c = (unsigned char)p[2];
		if ((c >= '0' && c <= '9') || ((c | 32) >= 'a' && (c | 32) <= 'f')) {
			p += 2;
			base = 16;
		}
	}
	if (base == 0)
		base = *p == '0' ? 8 : 10;
	for (;; p++) {
		int c = (unsigned char)*p, d;
		if (c >= '0' && c <= '9')
			d = c - '0';
		else if ((c | 32) >= 'a' && (c | 32) <= 'z')
			d = (c | 32) - 'a' + 10;
		else
			break;
		if (d >= base)
			break;
		any = 1;
		if (v > (~0ull - (unsigned)d) / (unsigned)base)
			*overflow = 1;
		else
			v = v * (unsigned)base + (unsigned)d;
	}
	if (end)
		*end = (char *)(any ? p : s);
	if (!any)
		errno = EINVAL; /* macOS: no number to convert */
	return v;
}

API unsigned long long strtoull(const char *s, char **end, int base)
{
	int neg, of;
	unsigned long long v = to_ull(s, end, base, &neg, &of);
	if (of) {
		errno = ERANGE;
		return ~0ull;
	}
	return neg ? 0ull - v : v;
}

API long long strtoll(const char *s, char **end, int base)
{
	int neg, of;
	unsigned long long v = to_ull(s, end, base, &neg, &of);
	if (of || (!neg && v > 0x7fffffffffffffffull) || (neg && v > 0x8000000000000000ull)) {
		errno = ERANGE;
		return neg ? (long long)0x8000000000000000ull : 0x7fffffffffffffffll;
	}
	return neg ? (long long)(0ull - v) : (long long)v;
}

API long strtol(const char *s, char **end, int base) { return (long)strtoll(s, end, base); }
API unsigned long strtoul(const char *s, char **end, int base) { return (unsigned long)strtoull(s, end, base); }
API long long strtoq(const char *s, char **end, int base) { return strtoll(s, end, base); }
API unsigned long long strtouq(const char *s, char **end, int base) { return strtoull(s, end, base); }
API long long strtoimax(const char *s, char **end, int base) { return strtoll(s, end, base); }
API unsigned long long strtoumax(const char *s, char **end, int base) { return strtoull(s, end, base); }
API int atoi(const char *s) { return (int)strtol(s, 0, 10); }
API long atol(const char *s) { return strtol(s, 0, 10); }
API long long atoll(const char *s) { return strtoll(s, 0, 10); }

API int abs(int v) { return v < 0 ? -v : v; }
API long labs(long v) { return v < 0 ? -v : v; }
API long long llabs(long long v) { return v < 0 ? -v : v; }
