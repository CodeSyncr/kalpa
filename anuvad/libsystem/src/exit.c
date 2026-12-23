/* Ending a program: exit with its atexit and C++ destructors, abort, and
 * the stack protector's guard. */
#include "internal.h"

struct handler {
	void (*fn)(void *);
	void *arg;
	void *dso;
	int with_arg;
};

#define MAX_HANDLERS 512
static struct handler handlers[MAX_HANDLERS];
static int nhandlers;
static volatile int lock_word;

static void lock(void)
{
	while (__atomic_exchange_n(&lock_word, 1, __ATOMIC_ACQUIRE))
		__sys0(SYS_sched_yield);
}
static void unlock(void) { __atomic_store_n(&lock_word, 0, __ATOMIC_RELEASE); }

static int add(void (*fn)(void *), void *arg, void *dso, int with_arg)
{
	lock();
	if (nhandlers == MAX_HANDLERS) {
		unlock();
		return -1;
	}
	handlers[nhandlers++] = (struct handler){fn, arg, dso, with_arg};
	unlock();
	return 0;
}

API int __cxa_atexit(void (*fn)(void *), void *arg, void *dso) { return add(fn, arg, dso, 1); }

API int atexit(void (*fn)(void)) { return add((void (*)(void *))fn, 0, 0, 0); }

/* Runs the handlers registered by `dso` (all of them when it's null), newest first. */
API void __cxa_finalize(void *dso)
{
	for (;;) {
		lock();
		int i = nhandlers - 1;
		while (i >= 0 && (!handlers[i].fn || (dso && handlers[i].dso != dso)))
			i--;
		if (i < 0) {
			unlock();
			return;
		}
		struct handler h = handlers[i];
		handlers[i].fn = 0;
		if (i == nhandlers - 1)
			nhandlers--;
		unlock();
		if (h.with_arg)
			h.fn(h.arg);
		else
			((void (*)(void))h.fn)();
	}
}

API NORETURN void _exit(int status)
{
	for (;;)
		__sys1(SYS_exit_group, status);
}

API NORETURN void _Exit(int status) { _exit(status); }

API NORETURN void exit(int status)
{
	/* As macOS's: this thread's thread_local destructors first, then atexit's. */
	__anuvad_tlv_thread_exit();
	__cxa_finalize(0);
	__anuvad_stdio_flush_all();
	_exit(status);
}

API NORETURN void abort(void)
{
	long pid = __sys0(SYS_getpid), tid = __sys0(SYS_gettid);
	/* SIGABRT is 6 on both; unblock it first, then send it. */
	uint64_t set = 1ull << (6 - 1);
	__sys4(SYS_rt_sigprocmask, 1 /* SIG_UNBLOCK */, &set, 0, 8);
	__sys3(SYS_tgkill, pid, tid, 6);
	_exit(134);
}

/* abort_with_reason and abort_with_payload end the process as xnu does:
 * killed by SIGABRT, without running a handler for it. The reason goes into
 * a Mac's crash report; Anuvad's crash report doesn't cover aborts yet. */
static NORETURN void abort_now(void)
{
	struct {
		void *handler;
		unsigned long flags;
		void *restorer;
		uint64_t mask;
	} dfl = {0, 0, 0, 0};
	__sys4(SYS_rt_sigaction, 6, &dfl, 0, 8);
	abort();
}

API NORETURN void abort_with_reason(uint32_t ns, uint64_t code, const char *reason, uint64_t flags) { abort_now(); }

API NORETURN void abort_with_payload(uint32_t ns, uint64_t code, void *payload, uint32_t size, const char *reason,
				     uint64_t flags)
{
	abort_now();
}

/* A Mac makes a crash report and carries on; Anuvad makes none, so it
 * answers as a Mac with them turned off does. */
API int os_fault_with_payload(uint32_t ns, uint64_t code, void *payload, uint32_t size, const char *reason,
			      uint64_t flags)
{
	return ENOTSUP;
}

API uintptr_t __stack_chk_guard = 0x7a5b2c1d0e9f8a63;

API NORETURN void __stack_chk_fail(void)
{
	static const char msg[] = "stack buffer overflow detected\n";
	__sys3(SYS_write, 2, msg, sizeof msg - 1);
	abort();
}

API void __assert_rtn(const char *func, const char *file, int line, const char *expr)
{
	if (func)
		fprintf(__stderrp, "Assertion failed: (%s), function %s, file %s, line %d.\n", expr, func, file, line);
	else
		fprintf(__stderrp, "Assertion failed: (%s), file %s, line %d.\n", expr, file, line);
	abort();
}
