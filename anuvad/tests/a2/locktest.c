/*
 * locktest: os_unfair_lock taken and dropped the way Apple's inline lock code
 * does it (os/lock_private.h, which objc4 uses): a compare-and-swap of the
 * thread's Mach port into the lock word, and a call to libSystem only when
 * the lock is contended. libSystem's slow path must read the word the same
 * way. Built on a Mac (build-on-mac.sh); on Kalpa its output must match.
 */
#include <mach/mach.h>
#include <os/lock.h>
#include <pthread.h>
#include <stdatomic.h>
#include <stdio.h>

enum { THREADS = 8, ROUNDS = 200000 };

static os_unfair_lock lock = OS_UNFAIR_LOCK_INIT;
static long counter;
static atomic_long fast_unlocks, slow_unlocks;

static void lock_inline(mach_port_t me) {
	uint32_t unlocked = 0;
	if (!atomic_compare_exchange_strong_explicit((_Atomic uint32_t *)&lock, &unlocked, me,
			memory_order_acquire, memory_order_relaxed))
		os_unfair_lock_lock(&lock);
}

static void unlock_inline(mach_port_t me) {
	uint32_t locked = me;
	if (atomic_compare_exchange_strong_explicit((_Atomic uint32_t *)&lock, &locked, 0,
			memory_order_release, memory_order_relaxed)) {
		atomic_fetch_add(&fast_unlocks, 1);
	} else {
		atomic_fetch_add(&slow_unlocks, 1);
		os_unfair_lock_unlock(&lock);
	}
}

static void *worker(void *arg) {
	(void)arg;
	mach_port_t me = pthread_mach_thread_np(pthread_self());
	for (int i = 0; i < ROUNDS; i++) {
		if (i & 1) {
			lock_inline(me);
			counter++;
			os_unfair_lock_assert_owner(&lock);
			unlock_inline(me);
		} else {
			os_unfair_lock_lock(&lock);
			counter++;
			os_unfair_lock_unlock(&lock);
		}
	}
	return NULL;
}

int main(void) {
	pthread_t t[THREADS];
	for (int i = 0; i < THREADS; i++) pthread_create(&t[i], NULL, worker, NULL);
	for (int i = 0; i < THREADS; i++) pthread_join(t[i], NULL);
	printf("counter %s\n", counter == (long)THREADS * ROUNDS ? "ok" : "WRONG");
	printf("inline unlocks %s\n", fast_unlocks + slow_unlocks == (long)THREADS * ROUNDS / 2 ? "ok" : "WRONG");
	printf("lock free at the end %s\n", os_unfair_lock_trylock(&lock) ? "ok" : "WRONG");
	os_unfair_lock_unlock(&lock);
	return 0;
}
