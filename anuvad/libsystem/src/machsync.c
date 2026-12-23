/* Mach's synchronization for a task's own threads: semaphores (which
 * libdispatch's dispatch_semaphore and libplatform's os_semaphore wait on),
 * thread_switch, thread ports, and the calls libdispatch makes of an xnu
 * that has things Linux lacks (eventlinks, kdebug), which say so.
 *
 * A semaphore is a futex word in a table here; its port name says where.
 * Port names are 32 bits, as a Mac's: thread ports are (tid << 2) | 3
 * (internal.h), semaphores 0x40000003 | (index << 2). */
#include "internal.h"
#include <mach/mach.h>
#include <mach/mach_eventlink.h>
#include <mach/mach_time.h>
#include <mach/semaphore.h>
#include <mach/thread_switch.h>
#include <os/semaphore_private.h>

#define L_EINTR 4

/* ---- Semaphores ---- */

struct sem {
	int value;   /* the count; waiters sleep on it at 0 */
	int waiters;
	int live;
	uint32_t next_free; /* index + 1 of the next free slot, when this is free */
};

#define SEM_CHUNK 1024
#define SEM_CHUNKS 256 /* 262,144 semaphores */
#define SEM_NAME 0x40000003u
#define SEM_NAME_MASK 0xc0000003u

static struct sem *chunks[SEM_CHUNKS];
static uint32_t used, free_head;
static int table_lock;

static struct sem *slot(uint32_t i) { return &chunks[i / SEM_CHUNK][i % SEM_CHUNK]; }

static struct sem *sem_of(semaphore_t name)
{
	if ((name & SEM_NAME_MASK) != SEM_NAME)
		return 0;
	uint32_t i = (name & ~SEM_NAME_MASK) >> 2;
	if (i >= __atomic_load_n(&used, __ATOMIC_ACQUIRE))
		return 0;
	struct sem *s = slot(i);
	return __atomic_load_n(&s->live, __ATOMIC_ACQUIRE) ? s : 0;
}

API kern_return_t semaphore_create(task_t task, semaphore_t *out, int policy, int value)
{
	(void)policy; /* FIFO or LIFO: futexes wake in no promised order */
	if (task != mach_task_self() || value < 0)
		return KERN_INVALID_ARGUMENT;
	__anuvad_lock(&table_lock);
	uint32_t i;
	if (free_head) {
		i = free_head - 1;
		free_head = slot(i)->next_free;
	} else {
		if (used == SEM_CHUNK * SEM_CHUNKS) {
			__anuvad_unlock(&table_lock);
			return KERN_RESOURCE_SHORTAGE;
		}
		i = used;
		if (!chunks[i / SEM_CHUNK]) {
			chunks[i / SEM_CHUNK] = __anuvad_map(SEM_CHUNK * sizeof(struct sem));
			if (!chunks[i / SEM_CHUNK]) {
				__anuvad_unlock(&table_lock);
				return KERN_RESOURCE_SHORTAGE;
			}
		}
		__atomic_store_n(&used, i + 1, __ATOMIC_RELEASE);
	}
	struct sem *s = slot(i);
	s->value = value;
	s->waiters = 0;
	s->next_free = 0;
	__atomic_store_n(&s->live, 1, __ATOMIC_RELEASE);
	__anuvad_unlock(&table_lock);
	*out = SEM_NAME | (i << 2);
	return KERN_SUCCESS;
}

API kern_return_t semaphore_destroy(task_t task, semaphore_t name)
{
	if (task != mach_task_self())
		return KERN_INVALID_ARGUMENT;
	__anuvad_lock(&table_lock);
	struct sem *s = sem_of(name);
	if (!s) {
		__anuvad_unlock(&table_lock);
		return KERN_INVALID_NAME;
	}
	__atomic_store_n(&s->live, 0, __ATOMIC_RELEASE);
	s->next_free = free_head;
	free_head = ((name & ~SEM_NAME_MASK) >> 2) + 1;
	__anuvad_unlock(&table_lock);
	return KERN_SUCCESS;
}

static void post(struct sem *s, int n)
{
	__atomic_add_fetch(&s->value, n, __ATOMIC_SEQ_CST);
	if (__atomic_load_n(&s->waiters, __ATOMIC_SEQ_CST))
		__anuvad_futex_wake(&s->value, n, 0);
}

API kern_return_t semaphore_signal(semaphore_t name)
{
	struct sem *s = sem_of(name);
	if (!s)
		return KERN_INVALID_ARGUMENT;
	post(s, 1);
	return KERN_SUCCESS;
}

/* Wakes every thread waiting now, and no later one. */
API kern_return_t semaphore_signal_all(semaphore_t name)
{
	struct sem *s = sem_of(name);
	if (!s)
		return KERN_INVALID_ARGUMENT;
	int n = __atomic_load_n(&s->waiters, __ATOMIC_SEQ_CST);
	if (n > 0)
		post(s, n);
	return KERN_SUCCESS;
}

static uint64_t now_ns(void)
{
	struct timespec ts;
	__sys2(SYS_clock_gettime, 1, &ts);
	return (uint64_t)ts.tv_sec * 1000000000u + (uint64_t)ts.tv_nsec;
}

/* Takes one from the count, waiting for it until the timeout, if there is one. */
static kern_return_t take(struct sem *s, const mach_timespec_t *timeout)
{
	uint64_t deadline = 0;
	if (timeout)
		deadline = now_ns() + (uint64_t)timeout->tv_sec * 1000000000u + (uint64_t)timeout->tv_nsec;
	for (;;) {
		int v = __atomic_load_n(&s->value, __ATOMIC_ACQUIRE);
		while (v > 0)
			if (__atomic_compare_exchange_n(&s->value, &v, v - 1, 0, __ATOMIC_ACQUIRE, __ATOMIC_ACQUIRE))
				return KERN_SUCCESS;
		struct timespec rel, *prel = 0;
		if (timeout) {
			uint64_t now = now_ns();
			if (now >= deadline)
				return KERN_OPERATION_TIMED_OUT;
			rel.tv_sec = (time_t)((deadline - now) / 1000000000u);
			rel.tv_nsec = (long)((deadline - now) % 1000000000u);
			prel = &rel;
		}
		__atomic_add_fetch(&s->waiters, 1, __ATOMIC_SEQ_CST);
		long r = __anuvad_futex_wait(&s->value, 0, prel, 0);
		__atomic_sub_fetch(&s->waiters, 1, __ATOMIC_SEQ_CST);
		if (r == -L_EINTR)
			return KERN_ABORTED; /* as a Mac's: callers wait again */
	}
}

API kern_return_t semaphore_wait(semaphore_t name)
{
	struct sem *s = sem_of(name);
	return s ? take(s, 0) : KERN_INVALID_ARGUMENT;
}

API kern_return_t semaphore_timedwait(semaphore_t name, mach_timespec_t wait_time)
{
	struct sem *s = sem_of(name);
	if (!s || wait_time.tv_nsec < 0 || wait_time.tv_nsec >= 1000000000)
		return KERN_INVALID_ARGUMENT;
	return take(s, &wait_time);
}

API kern_return_t semaphore_wait_signal(semaphore_t wait_name, semaphore_t signal_name)
{
	struct sem *w = sem_of(wait_name), *s = sem_of(signal_name);
	if (!w || !s)
		return KERN_INVALID_ARGUMENT;
	post(s, 1);
	return take(w, 0);
}

API kern_return_t semaphore_timedwait_signal(semaphore_t wait_name, semaphore_t signal_name, mach_timespec_t wait_time)
{
	struct sem *w = sem_of(wait_name), *s = sem_of(signal_name);
	if (!w || !s)
		return KERN_INVALID_ARGUMENT;
	post(s, 1);
	return take(w, &wait_time);
}

/* libplatform's: a semaphore libdispatch keeps one of per thread. */
API os_semaphore_t _os_semaphore_create(void)
{
	semaphore_t s;
	if (semaphore_create(mach_task_self(), &s, SYNC_POLICY_FIFO, 0) != KERN_SUCCESS)
		__builtin_trap();
	return (os_semaphore_t)s;
}

API void _os_semaphore_dispose(os_semaphore_t s) { semaphore_destroy(mach_task_self(), (semaphore_t)s); }
API void _os_semaphore_signal(os_semaphore_t s) { semaphore_signal((semaphore_t)s); }

API void _os_semaphore_wait(os_semaphore_t s)
{
	while (semaphore_wait((semaphore_t)s) == KERN_ABORTED)
		;
}

/* ---- Threads ---- */

API mach_port_t mach_thread_self(void) { return __anuvad_thread_port(__anuvad_self()->tid); }

/* Gives the processor up: for a while (WAIT, DISPATCH_CONTENTION), or to
 * whoever's next. xnu can hand it to a named thread or lower this one's
 * priority for a while; Linux can't, so those yield. */
API kern_return_t thread_switch(mach_port_name_t thread, int option, mach_msg_timeout_t time)
{
	(void)thread;
	struct timespec ts;
	switch (option) {
	case SWITCH_OPTION_WAIT:
	case SWITCH_OPTION_OSLOCK_WAIT:
		ts.tv_sec = time / 1000;
		ts.tv_nsec = (long)(time % 1000) * 1000000;
		__sys2(SYS_nanosleep, &ts, 0);
		break;
	case SWITCH_OPTION_DISPATCH_CONTENTION: /* in microseconds */
		ts.tv_sec = time / 1000000;
		ts.tv_nsec = (long)(time % 1000000) * 1000;
		__sys2(SYS_nanosleep, &ts, 0);
		break;
	default:
		__sys0(SYS_sched_yield);
	}
	return KERN_SUCCESS;
}

/* ---- Port rights ---- */

/* The task's ports have no rights to count here: thread ports and
 * semaphores live as long as what they name. */
API kern_return_t mach_port_deallocate(ipc_space_t task, mach_port_name_t name)
{
	if (task != mach_task_self())
		return KERN_INVALID_ARGUMENT;
	return name == MACH_PORT_NULL || name == MACH_PORT_DEAD ? KERN_INVALID_NAME : KERN_SUCCESS;
}

API kern_return_t mach_port_mod_refs(ipc_space_t task, mach_port_name_t name, mach_port_right_t right,
				     mach_port_delta_t delta)
{
	(void)right, (void)delta;
	return mach_port_deallocate(task, name);
}

/* ---- What Linux lacks ---- */

/* Eventlinks are xnu's paired wake-ups between two threads (os_eventlink). */
API kern_return_t mach_eventlink_create(task_t task, mach_eventlink_create_option_t option,
					eventlink_port_pair_t pair)
{
	(void)task, (void)option;
	pair[0] = pair[1] = MACH_PORT_NULL;
	return KERN_NOT_SUPPORTED;
}

API kern_return_t mach_eventlink_destroy(mach_port_t eventlink) { (void)eventlink; return KERN_NOT_SUPPORTED; }

API kern_return_t mach_eventlink_associate(mach_port_t eventlink, thread_t thread, mach_vm_address_t copyin_addr_wait,
					   uint64_t copyin_mask_wait, mach_vm_address_t copyin_addr_signal,
					   uint64_t copyin_mask_signal, mach_eventlink_associate_option_t option)
{
	(void)eventlink, (void)thread, (void)copyin_addr_wait, (void)copyin_mask_wait;
	(void)copyin_addr_signal, (void)copyin_mask_signal, (void)option;
	return KERN_NOT_SUPPORTED;
}

API kern_return_t mach_eventlink_disassociate(mach_port_t eventlink, mach_eventlink_disassociate_option_t option)
{
	(void)eventlink, (void)option;
	return KERN_NOT_SUPPORTED;
}

API kern_return_t mach_eventlink_signal(mach_port_t eventlink, uint64_t count)
{
	(void)eventlink, (void)count;
	return KERN_NOT_SUPPORTED;
}

API kern_return_t mach_eventlink_wait_until(mach_port_t eventlink, uint64_t *count,
					    mach_eventlink_signal_wait_option_t option, kern_clock_id_t clock,
					    uint64_t deadline)
{
	(void)eventlink, (void)count, (void)option, (void)clock, (void)deadline;
	return KERN_NOT_SUPPORTED;
}

API kern_return_t mach_eventlink_signal_wait_until(mach_port_t eventlink, uint64_t *count, uint64_t signal_count,
						   mach_eventlink_signal_wait_option_t option, kern_clock_id_t clock,
						   uint64_t deadline)
{
	(void)eventlink, (void)count, (void)signal_count, (void)option, (void)clock, (void)deadline;
	return KERN_NOT_SUPPORTED;
}

/* The three clocks at (as near as Linux allows) one instant. */
API kern_return_t mach_get_times(uint64_t *absolute, uint64_t *continuous, struct timespec *tp)
{
	if (absolute)
		*absolute = mach_absolute_time();
	if (continuous)
		*continuous = mach_continuous_time();
	if (tp)
		__sys2(SYS_clock_gettime, 0, tp);
	return KERN_SUCCESS;
}

/* kdebug, xnu's kernel trace buffer: never on. */
API int kdebug_trace(uint32_t code, uint64_t a, uint64_t b, uint64_t c, uint64_t d)
{
	(void)code, (void)a, (void)b, (void)c, (void)d;
	return 0;
}
