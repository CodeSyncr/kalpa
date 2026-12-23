/*
 * Included ahead of every libdispatch file built into Anuvad's libSystem
 * (ADR-A007). libdispatch is built for a Mac target, as Apple builds it, with
 * these differences for Linux's kernel:
 *
 * - its own worker threads (DISPATCH_USE_INTERNAL_WORKQUEUE) and its epoll
 *   event backend (libdispatch.patch), as on Linux: there are no kernel
 *   workqueues, kevent_qos or Mach ports;
 * - no kernel cooperative pool: Swift's cooperative queues are concurrent
 *   queues on the global ones, libdispatch's fallback on a Mac without it;
 * - no Mach vouchers: vouchers stay in user space, as on Linux;
 * - no commpage: CPU counts come from sysctlbyname("hw.*"), kdebug is never
 *   on, and dispatch_once is libSystem's own (src/dispatch.c).
 */
#define DISPATCH_ANUVAD 1
#define DISPATCH_USE_INTERNAL_WORKQUEUE 1
#define DISPATCH_USE_COOPERATIVE_WORKQUEUE 0
#define DISPATCH_USE_DTRACE 0
#define DISPATCH_USE_DTRACE_INTROSPECTION 0
#define VOUCHER_USE_MACH_VOUCHER 0
#define VOUCHER_USE_PERSONA 0
#define DISPATCH_HAVE_HW_CONFIG_COMMPAGE 0
/* As Apple's build sets them. */
#define OS_ATOMIC_CONFIG_MEMORY_ORDER_DEPENDENCY 1
#define __PTHREAD_EXPOSE_INTERNALS__ 1

#include <stdint.h>
#include <sys/_pthread/_pthread_attr_t.h>

/* Calls libSystem has that the SDK keeps private. */
struct timespec;
extern int mach_get_times(uint64_t *absolute_time, uint64_t *continuous_time, struct timespec *tp);
extern int kdebug_trace(uint32_t code, uint64_t arg1, uint64_t arg2, uint64_t arg3, uint64_t arg4);
/* libpthread's workloop calls (pthread/workqueue_private.h). Anuvad's return
 * ENOTSUP, so workloops run on libdispatch's own threads. */
extern int _pthread_workloop_create(uint64_t workloop_id, uint64_t options, pthread_attr_t *attr);
extern int _pthread_workloop_destroy(uint64_t workloop_id);

/* xnu's private QoS types (thread_qos_t, THREAD_QOS_*), which Apple's build
 * gets through the Mach module; the SDK's headers aren't modular. */
#include <mach/thread_policy_private.h>
/* The Mac's private kevent filters (EVFILT_MEMORYSTATUS), which libdispatch's
 * source types name. */
#include <sys/event_private.h>
/* libsystem_kernel's work-interval instance calls (include/sys). */
#include <sys/work_interval_instance.h>
