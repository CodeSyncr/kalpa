/* The parts of libdispatch libobjc and the Swift runtime need before
 * libdispatch is here. On a Mac, libSystem re-exports libdispatch, so a
 * program finds these through libSystem either way. */
#include "internal.h"
#include <dispatch/dispatch.h>
#include <limits.h>
#include <pthread.h>

/* ---- dispatch_once ----
 * The predicate as libdispatch keeps it: 0 until the first call starts, ~0
 * once the function has returned, which dispatch/once.h tests for inline
 * before calling here at all. While it runs, the low word is 1, or 2 once
 * another thread waits on it (a futex).
 *
 * On arm64 that inline test is a plain load with no barrier after it, so a
 * caller that sees ~0 could still read what the function wrote from before
 * it ran: arm64 may do the later loads first. macOS's libdispatch keeps the
 * predicate at a middle value, which sends callers here for a load that
 * orders, until every CPU has passed a barrier (its "quiescent counter").
 * Here the thread that ran the function stores ONCE_UNPUBLISHED, has Linux
 * put a barrier on every CPU running this process (membarrier), and only
 * then stores ~0. If the kernel can't, the predicate stays unpublished:
 * every call then comes here, which is slower but right. Intel doesn't
 * reorder loads, so there ~0 goes in at once, as on a Mac. */
#undef dispatch_once /* once.h makes these its inline fast paths */
#undef dispatch_once_f
#define ONCE_DONE (~(intptr_t)0)
#define ONCE_RUNNING 1
#define ONCE_WAITED 2
#define ONCE_UNPUBLISHED 3

#if defined(__aarch64__)
enum { MEMBARRIER_CMD_PRIVATE_EXPEDITED = 1 << 3, MEMBARRIER_CMD_REGISTER_PRIVATE_EXPEDITED = 1 << 4 };

/* A barrier on every CPU running one of this process's threads, as
 * libdispatch's quiescent counter waits for. The registration is per
 * process: done on first use, and again after a fork. */
static bool barrier_everywhere(void)
{
	static int state; /* 0 untried, 1 registered, -1 the kernel can't */
	int st = __atomic_load_n(&state, __ATOMIC_RELAXED);
	if (st < 0)
		return false;
	if (st == 0 || __sys3(SYS_membarrier, MEMBARRIER_CMD_PRIVATE_EXPEDITED, 0, 0) != 0) {
		if (__sys3(SYS_membarrier, MEMBARRIER_CMD_REGISTER_PRIVATE_EXPEDITED, 0, 0) != 0 ||
		    __sys3(SYS_membarrier, MEMBARRIER_CMD_PRIVATE_EXPEDITED, 0, 0) != 0) {
			__atomic_store_n(&state, -1, __ATOMIC_RELAXED);
			return false;
		}
		__atomic_store_n(&state, 1, __ATOMIC_RELAXED);
	}
	return true;
}
#endif

API void dispatch_once_f(dispatch_once_t *pred, void *ctx, dispatch_function_t f)
{
	intptr_t v = __atomic_load_n(pred, __ATOMIC_ACQUIRE);
	if (v == ONCE_DONE || v == ONCE_UNPUBLISHED)
		return;
	v = 0;
	if (__atomic_compare_exchange_n(pred, &v, ONCE_RUNNING, false, __ATOMIC_ACQUIRE, __ATOMIC_ACQUIRE)) {
		f(ctx);
#if defined(__aarch64__)
		if (__atomic_exchange_n(pred, ONCE_UNPUBLISHED, __ATOMIC_RELEASE) == ONCE_WAITED)
			__anuvad_futex_wake((int *)pred, INT_MAX, 0);
		if (barrier_everywhere())
			__atomic_store_n(pred, ONCE_DONE, __ATOMIC_RELEASE);
#else
		if (__atomic_exchange_n(pred, ONCE_DONE, __ATOMIC_RELEASE) == ONCE_WAITED)
			__anuvad_futex_wake((int *)pred, INT_MAX, 0);
#endif
		return;
	}
	for (;;) {
		if (v == ONCE_DONE || v == ONCE_UNPUBLISHED)
			return;
		if (v == ONCE_RUNNING &&
		    !__atomic_compare_exchange_n(pred, &v, ONCE_WAITED, false, __ATOMIC_ACQUIRE, __ATOMIC_ACQUIRE))
			continue;
		__anuvad_futex_wait((int *)pred, ONCE_WAITED, 0, 0);
		v = __atomic_load_n(pred, __ATOMIC_ACQUIRE);
	}
}

static void call_block(void *block) { ((dispatch_block_t)block)(); }

API void dispatch_once(dispatch_once_t *pred, dispatch_block_t block) { dispatch_once_f(pred, (void *)block, call_block); }

/* There are no queues yet, so the current one is what libdispatch makes
 * current for a thread outside any queue: the main queue on the main
 * thread, the default global queue elsewhere. */
API const char *dispatch_queue_get_label(dispatch_queue_t dq)
{
	if (dq == DISPATCH_CURRENT_QUEUE_LABEL)
		return pthread_main_np() ? "com.apple.main-thread" : "com.apple.root.default-qos";
	return "";
}
