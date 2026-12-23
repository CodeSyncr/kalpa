/* Shared by libSystem's parts. Built for macOS targets (arm64-apple-macos,
 * x86_64-apple-macos) against the Anuvad SDK (ADR-A004): Apple's own
 * headers give every type, constant and symbol name a Mac program expects.
 * What talks to Linux below them is Anuvad's, and its names say so. */
#ifndef ANUVAD_INTERNAL_H
#define ANUVAD_INTERNAL_H

#include <errno.h>
#include <fcntl.h>
#include <stdarg.h>
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/types.h>
#include <time.h>
#include <unistd.h>
#include "anuvad_api.h"

/* What Mac programs see; everything else stays inside the library. */
#define API __attribute__((visibility("default")))
#define NORETURN __attribute__((noreturn))
#define UNUSED __attribute__((unused))

extern const struct anuvad_api *__anuvad;

/* ---- Linux system calls ---- */

#if defined(__aarch64__)
enum {
	SYS_getcwd = 17, SYS_fcntl = 25, SYS_ioctl = 29, SYS_mkdirat = 34, SYS_unlinkat = 35,
	SYS_openat = 56, SYS_close = 57, SYS_lseek = 62, SYS_read = 63, SYS_write = 64,
	SYS_readv = 65, SYS_writev = 66, SYS_pread64 = 67, SYS_pwrite64 = 68,
	SYS_readlinkat = 78, SYS_newfstatat = 79, SYS_fstat = 80,
	SYS_exit = 93, SYS_exit_group = 94, SYS_set_tid_address = 96, SYS_futex = 98,
	SYS_nanosleep = 101, SYS_clock_gettime = 113, SYS_sched_yield = 124,
	SYS_kill = 129, SYS_tgkill = 131, SYS_rt_sigaction = 134, SYS_rt_sigprocmask = 135,
	SYS_uname = 160, SYS_gettimeofday = 169, SYS_getpid = 172, SYS_getppid = 173,
	SYS_getuid = 174, SYS_geteuid = 175, SYS_getgid = 176, SYS_getegid = 177, SYS_gettid = 178,
	SYS_sched_getaffinity = 123, SYS_prctl = 167, SYS_clone = 220, SYS_munmap = 215, SYS_mmap = 222, SYS_mprotect = 226, SYS_madvise = 233, SYS_getrandom = 278,
	SYS_membarrier = 283,
	SYS_eventfd2 = 19, SYS_epoll_create1 = 20, SYS_epoll_ctl = 21, SYS_epoll_pwait = 22,
	SYS_signalfd4 = 74, SYS_timerfd_create = 85, SYS_timerfd_settime = 86,
	SYS_sigaltstack = 132, SYS_rt_sigsuspend = 133, SYS_rt_sigpending = 136,
	SYS_rt_sigtimedwait = 137, SYS_setsockopt = 208, SYS_getsockopt = 209, SYS_fsync = 82, SYS_fdatasync = 83,
};
#elif defined(__x86_64__)
enum {
	SYS_read = 0, SYS_write = 1, SYS_close = 3, SYS_fstat = 5, SYS_lseek = 8, SYS_mmap = 9,
	SYS_mprotect = 10, SYS_munmap = 11, SYS_rt_sigaction = 13, SYS_rt_sigprocmask = 14,
	SYS_ioctl = 16, SYS_pread64 = 17, SYS_pwrite64 = 18, SYS_readv = 19, SYS_writev = 20,
	SYS_sched_yield = 24, SYS_madvise = 28, SYS_nanosleep = 35, SYS_getpid = 39, SYS_kill = 62,
	SYS_uname = 63, SYS_fcntl = 72, SYS_getcwd = 79, SYS_gettimeofday = 96,
	SYS_getuid = 102, SYS_getgid = 104, SYS_geteuid = 107, SYS_getegid = 108, SYS_getppid = 110,
	SYS_arch_prctl = 158, SYS_gettid = 186, SYS_futex = 202, SYS_set_tid_address = 218,
	SYS_clock_gettime = 228, SYS_exit_group = 231, SYS_tgkill = 234, SYS_openat = 257,
	SYS_mkdirat = 258, SYS_newfstatat = 262, SYS_unlinkat = 263, SYS_readlinkat = 267,
	SYS_getrandom = 318, SYS_exit = 60, SYS_sched_getaffinity = 204, SYS_clone = 56, SYS_prctl = 157,
	SYS_membarrier = 324,
	SYS_eventfd2 = 290, SYS_epoll_create1 = 291, SYS_epoll_ctl = 233, SYS_epoll_pwait = 281,
	SYS_signalfd4 = 289, SYS_timerfd_create = 283, SYS_timerfd_settime = 286,
	SYS_sigaltstack = 131, SYS_rt_sigsuspend = 130, SYS_rt_sigpending = 127,
	SYS_rt_sigtimedwait = 128, SYS_setsockopt = 54, SYS_getsockopt = 55, SYS_fsync = 74, SYS_fdatasync = 75,
};
#else
#error "Anuvad's libSystem is for arm64 and x86_64"
#endif

static inline long __sys6(long n, long a, long b, long c, long d, long e, long f)
{
#if defined(__aarch64__)
	register long x8 __asm__("x8") = n;
	register long x0 __asm__("x0") = a;
	register long x1 __asm__("x1") = b;
	register long x2 __asm__("x2") = c;
	register long x3 __asm__("x3") = d;
	register long x4 __asm__("x4") = e;
	register long x5 __asm__("x5") = f;
	__asm__ volatile("svc #0" : "+r"(x0) : "r"(x8), "r"(x1), "r"(x2), "r"(x3), "r"(x4), "r"(x5) : "memory");
	return x0;
#else
	register long r10 __asm__("r10") = d;
	register long r8 __asm__("r8") = e;
	register long r9 __asm__("r9") = f;
	long ret;
	__asm__ volatile("syscall" : "=a"(ret) : "a"(n), "D"(a), "S"(b), "d"(c), "r"(r10), "r"(r8), "r"(r9)
			 : "rcx", "r11", "memory");
	return ret;
#endif
}

#define __sys0(n) __sys6(n, 0, 0, 0, 0, 0, 0)
#define __sys1(n, a) __sys6(n, (long)(a), 0, 0, 0, 0, 0)
#define __sys2(n, a, b) __sys6(n, (long)(a), (long)(b), 0, 0, 0, 0)
#define __sys3(n, a, b, c) __sys6(n, (long)(a), (long)(b), (long)(c), 0, 0, 0)
#define __sys4(n, a, b, c, d) __sys6(n, (long)(a), (long)(b), (long)(c), (long)(d), 0, 0)

/* A Linux error number as macOS numbers it. */
int __anuvad_errno(long linux_errno);

/* A raw call's result, with a failure stored in errno (macOS's number) and turned into -1. */
long __anuvad_ret(long r);

/* ---- Threads (pthread.c) ---- */

/* A thread's slots, as macOS numbers them: 0 is the pthread_t, 1 points at
 * errno, 10-255 are the libraries' fixed keys (pthread/tsd_private.h) and
 * 256-767 are pthread_key_create's. The thread pointer is the address of
 * slot 0: TPIDR_EL0 on arm64, the GS base on x86_64 (os/tsd.h, patched). */
#define ANUVAD_TSD_SLOTS 768
#define ANUVAD_KEY_FIRST 256

struct anuvad_tlv_term;

/* pthread_t. It starts like Apple's struct _opaque_pthread_t, because
 * pthread_cleanup_push, a macro, reaches into __cleanup_stack. */
struct anuvad_thread {
	long sig;
	struct __darwin_pthread_handler_rec *cleanup_stack;
	int tid;   /* the kernel clears it and wakes joiners when the thread ends */
	int err;   /* errno */
	int state; /* joinable, detached or exited */
	int qos;
	void *(*start)(void *);
	void *arg;
	void *result;
	void *map; /* the stack and this struct; 0 for the main thread */
	size_t map_len;
	char *stack_top;
	size_t stack_size;
	uint64_t sigmask;
	struct anuvad_tlv_term *tlv_terms; /* _tlv_atexit's, newest first */
	unsigned pauses; /* Anuvad's pause signals this thread has taken (mach.c) */
	char name[64];
	void *tsd[ANUVAD_TSD_SLOTS];
};

static inline struct anuvad_thread *__anuvad_self(void)
{
	struct anuvad_thread *t;
#if defined(__aarch64__)
	void **tp;
	__asm__("mrs %0, tpidr_el0" : "=r"(tp));
	t = (struct anuvad_thread *)tp[0];
#else
	__asm__("mov %%gs:0, %0" : "=r"(t));
#endif
	return t;
}

/* Where the registers are in the ucontext Linux hands a signal handler. */
#if defined(__aarch64__)
#define ANUVAD_UC_PC 440 /* uc_mcontext (at 176): fault_address, x0-x30, sp, pc */
#define ANUVAD_UC_FP (184 + 29 * 8)
#else
#define ANUVAD_UC_PC 168 /* uc_mcontext (at 40): r8-r15, rdi, rsi, rbp, rbx, rdx, rax, rcx, rsp, rip */
#define ANUVAD_UC_FP (40 + 80)
#endif

/* A thread's Mach port name, as mach_thread_self() gives it: its Linux
 * thread id, with the low two bits set as a Mac's port names have them
 * (libdispatch's locks keep those bits for flags). */
static inline uint32_t __anuvad_thread_port(int tid) { return ((uint32_t)tid << 2) | 3; }
static inline int __anuvad_port_thread(uint32_t port) { return (int)(port >> 2); }

/* Threads running now, the main one included. */
int __anuvad_live_threads(void);

/* Starts the main thread's slots; libSystem's first act. */
void __anuvad_threads_init(void);

/* A small lock (a futex word) for libSystem's own tables. */
void __anuvad_lock(int *w);
void __anuvad_unlock(int *w);

/* futex(2), private to the process unless shared is set. */
long __anuvad_futex_wait(int *w, int expect, const struct timespec *rel, int shared);
long __anuvad_futex_wake(int *w, int n, int shared);

/* Thread-local variables (tlv.c). */
void __anuvad_tlv_init(void);

/* Reports a crash on stderr before the program dies of it (crash.c). */
void __anuvad_crash_init(void);
/* Puts the crash report back on a Linux signal, for sigaction's SIG_DFL;
 * 0 if the signal isn't one it reports. */
int __anuvad_crash_restore(int linux_sig);

/* ---- Signals (signal.c) ---- */

/* A Mac signal number as Linux numbers it, and back; 0 for none. */
int __anuvad_sig_to_linux(int mac_sig);
int __anuvad_sig_from_linux(int linux_sig);
/* A Mac signal set (sigset_t, bit n-1 for signal n) as a Linux one, and back. */
uint64_t __anuvad_sigset_to_linux(uint32_t mac_set);
uint32_t __anuvad_sigset_from_linux(uint64_t linux_set);
/* open's and fcntl's file status flags, Mac to Linux and back (posix.c). */
int __anuvad_open_flags(int mac_flags);
int __anuvad_open_flags_from_linux(int linux_flags);
void __anuvad_tlv_thread_exit(void);

/* ---- Inside the library ---- */

void __anuvad_stdio_init(void);
void __anuvad_stdio_flush_all(void);
void *__anuvad_map(size_t len);
void __anuvad_unmap(void *p, size_t len);

typedef struct anuvad_sink {
	/* Writes n bytes; returns 0, or -1 on failure. */
	int (*write)(struct anuvad_sink *, const char *, size_t);
	size_t count;
	int failed;
} anuvad_sink;

int __anuvad_vformat(anuvad_sink *s, const char *fmt, va_list ap);

#endif
