/* What libdispatch asks of xnu's scheduler and of libpthread's private
 * calls: work intervals (the deadlines os_workgroup reports), workloops,
 * cluster and QoS parallelism, and bsdthread_ctl. Linux's scheduler takes
 * none of these hints; each call keeps what it's given and succeeds, or
 * says it isn't supported where libdispatch has a way without it. */
#include "internal.h"
#include <mach/mach.h>
#include <pthread.h>
#include <pthread/qos_private.h>
#include <sys/work_interval.h>

/* pthread/bsdthread_private.h's, which it shows only to libpthread itself. */
#define BSDTHREAD_CTL_DISPATCH_APPLY_ATTR 0x2000
#define _PTHREAD_DISPATCH_APPLY_ATTR_CLUSTER_SHARED_RSRC_SET 0x1

/* ---- Work intervals ---- */

struct work_interval {
	uint32_t flags;
	mach_port_t port;
	struct work_interval *next;
};

/* Their ports, so a work interval can be found from one (0x80000003 | id << 2). */
static struct work_interval *intervals;
static uint32_t next_id;
static int intervals_lock;

API int work_interval_create(work_interval_t *out, uint32_t flags)
{
	struct work_interval *w = calloc(1, sizeof *w);
	if (!w) {
		errno = ENOMEM;
		return -1;
	}
	w->flags = flags;
	__anuvad_lock(&intervals_lock);
	w->port = 0x80000003u | ((++next_id & 0x0fffffffu) << 2);
	w->next = intervals;
	intervals = w;
	__anuvad_unlock(&intervals_lock);
	*out = (work_interval_t)w;
	return 0;
}

API int work_interval_destroy(work_interval_t h)
{
	struct work_interval *w = (struct work_interval *)h, **p;
	if (!w) {
		errno = EINVAL;
		return -1;
	}
	__anuvad_lock(&intervals_lock);
	for (p = &intervals; *p && *p != w; p = &(*p)->next)
		;
	if (*p)
		*p = w->next;
	__anuvad_unlock(&intervals_lock);
	free(w);
	return 0;
}

static struct work_interval *by_port(mach_port_t port)
{
	struct work_interval *w;
	__anuvad_lock(&intervals_lock);
	for (w = intervals; w && w->port != port; w = w->next)
		;
	__anuvad_unlock(&intervals_lock);
	return w;
}

API int work_interval_copy_port(work_interval_t h, mach_port_t *port)
{
	*port = ((struct work_interval *)h)->port;
	return 0;
}

API int work_interval_get_flags_from_port(mach_port_t port, uint32_t *flags)
{
	struct work_interval *w = by_port(port);
	if (!w) {
		errno = EINVAL;
		return -1;
	}
	*flags = w->flags;
	return 0;
}

API int work_interval_join(work_interval_t h) { (void)h; return 0; }

API int work_interval_join_port(mach_port_t port)
{
	if (!by_port(port)) {
		errno = EINVAL;
		return -1;
	}
	return 0;
}

API int work_interval_leave(void) { return 0; }

API int work_interval_notify(work_interval_t h, uint64_t start, uint64_t finish, uint64_t deadline,
			     uint64_t next_start, uint32_t flags)
{
	(void)h, (void)start, (void)finish, (void)deadline, (void)next_start, (void)flags;
	return 0;
}

API int work_interval_notify_simple(work_interval_t h, uint64_t start, uint64_t deadline, uint64_t next_start)
{
	(void)h, (void)start, (void)deadline, (void)next_start;
	return 0;
}

/* The kernel's side: naming an interval and setting its workload. */
API int __work_interval_ctl(uint32_t op, uint64_t id, void *arg, size_t len)
{
	(void)op, (void)id, (void)arg, (void)len;
	return 0;
}

/* One instance of an interval's work: its start, deadline and finish. */
struct work_interval_instance {
	work_interval_t interval;
	uint64_t start, deadline, finish, complexity;
};

struct work_interval_data {
	uint64_t external_wakeups, total_wakeups, cycles, instructions, user_time, system_time;
};

API work_interval_instance_t work_interval_instance_alloc(work_interval_t h)
{
	struct work_interval_instance *i = calloc(1, sizeof *i);
	if (i)
		i->interval = h;
	return i;
}

API void work_interval_instance_free(work_interval_instance_t i) { free(i); }

API void work_interval_instance_clear(work_interval_instance_t i)
{
	work_interval_t h = i->interval;
	memset(i, 0, sizeof *i);
	i->interval = h;
}

API void work_interval_instance_set_start(work_interval_instance_t i, uint64_t t) { i->start = t; }
API void work_interval_instance_set_deadline(work_interval_instance_t i, uint64_t t) { i->deadline = t; }
API void work_interval_instance_set_finish(work_interval_instance_t i, uint64_t t) { i->finish = t; }
API void work_interval_instance_set_complexity(work_interval_instance_t i, uint64_t c) { i->complexity = c; }
API int work_interval_instance_start(work_interval_instance_t i) { (void)i; return 0; }
API int work_interval_instance_update(work_interval_instance_t i) { (void)i; return 0; }
API int work_interval_instance_finish(work_interval_instance_t i) { (void)i; return 0; }

/* No counters: the kernel's telemetry is all zero. */
API int work_interval_instance_get_telemetry_data(work_interval_instance_t i, struct work_interval_data *d, size_t size)
{
	(void)i;
	memset(d, 0, size);
	return 0;
}

/* ---- libpthread's private calls for libdispatch ---- */

/* Kernel workloops: libdispatch runs workloops on its own threads instead. */
API int _pthread_workloop_create(uint64_t id, uint64_t options, pthread_attr_t *attr)
{
	(void)id, (void)options, (void)attr;
	return ENOTSUP;
}

API int _pthread_workloop_destroy(uint64_t id)
{
	(void)id;
	return ENOTSUP;
}

/* Lets the thread that's enqueuing finish, as xnu's hand-off would. */
API int _pthread_yield_to_enqueuer_4dispatch(unsigned long slot, void *expected, unsigned int timeout_ms)
{
	(void)slot, (void)expected, (void)timeout_ms;
	__sys0(SYS_sched_yield);
	return 0;
}

/* libdispatch's way to start a thread in a workgroup (pthread/workgroup_private.h). */
struct pthread_workgroup_functions_s {
	int version;
	int (*create_with_workgroup)(pthread_t *thread, void *wg, const pthread_attr_t *attr,
				     void *(*start)(void *), void *arg);
};
static const struct pthread_workgroup_functions_s *workgroup_functions;

API void pthread_install_workgroup_functions_np(const struct pthread_workgroup_functions_s *f)
{
	__atomic_store_n(&workgroup_functions, f, __ATOMIC_RELEASE);
}

API int pthread_create_with_workgroup_np(pthread_t *thread, void *wg, const pthread_attr_t *attr,
					 void *(*start)(void *), void *arg)
{
	const struct pthread_workgroup_functions_s *f = __atomic_load_n(&workgroup_functions, __ATOMIC_ACQUIRE);
	if (!f)
		return ENOTSUP;
	return f->create_with_workgroup(thread, wg, attr, start, arg);
}

static int ncpus(void)
{
	uint64_t set[16] = {0};
	long r = __sys3(SYS_sched_getaffinity, 0, sizeof set, set);
	int n = 0;
	for (long i = 0; r > 0 && i < r / 8; i++)
		n += __builtin_popcountll(set[i]);
	return n > 0 ? n : 1;
}

/* All of the machine's processors, in one cluster: Linux doesn't say which
 * share a cache the way xnu's clusters do. */
API int pthread_qos_max_parallelism(qos_class_t qos, unsigned long flags)
{
	(void)qos;
	if (flags & PTHREAD_MAX_PARALLELISM_CLUSTER)
		return 1;
	return ncpus();
}

API int pthread_time_constraint_max_parallelism(unsigned long flags)
{
	(void)flags;
	return ncpus();
}

/* xnu's thread controls: QoS overrides (hints, kept to nothing) and
 * dispatch_apply's cluster placement, which there's no cluster to say yes to. */
API int __bsdthread_ctl(uintptr_t cmd, uintptr_t arg1, uintptr_t arg2, uintptr_t arg3)
{
	(void)arg2, (void)arg3;
	if (cmd == BSDTHREAD_CTL_DISPATCH_APPLY_ATTR && arg1 == _PTHREAD_DISPATCH_APPLY_ATTR_CLUSTER_SHARED_RSRC_SET) {
		errno = ENOTSUP;
		return -1;
	}
	return 0;
}

/* ---- libmalloc's and libsystem_asl's ---- */

/* Whether malloc's nano allocator is on: it isn't. */
API int malloc_engaged_nano(void) { return 0; }

/* A Mac writes this to the system log, not the terminal; Anuvad has no
 * system log yet, so it goes nowhere. */
API void _simple_asl_log(int level, const char *facility, const char *message)
{
	(void)level, (void)facility, (void)message;
}
