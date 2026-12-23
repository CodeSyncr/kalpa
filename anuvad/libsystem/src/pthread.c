/* Threads: libpthread's part of libSystem. Each pthread is a Linux thread
 * made with clone(2); locks, condition variables and joins wait on futexes.
 * The types are Apple's (the SDK's pthread.h), so a Mac program's static
 * initializers (PTHREAD_MUTEX_INITIALIZER and the rest) and the sizes it
 * reserves are what this file works with. */
#include "internal.h"
#include <limits.h>
#include <os/lock_private.h>
#include <pthread.h>
#include <pthread/qos.h>
#include <sched.h>

/* Apple's signatures: what a live object holds in __sig. */
#define SIG_THREAD 0x54485244   /* THRD */
#define SIG_ATTR 0x54484441     /* THDA */
#define SIG_MUTEX 0x4D555458    /* MUTX */
#define SIG_MUTEXATTR 0x4D545841 /* MTXA */
#define SIG_COND 0x434F4E44     /* COND */
#define SIG_CONDATTR 0x434E4441 /* CNDA */
#define SIG_RWLOCK 0x52574C4B   /* RWLK */
#define SIG_RWLOCKATTR 0x52574C41 /* RWLA */
#define SIG_ONCE 0x4F4E4345     /* ONCE */

#define FUTEX_WAIT 0
#define FUTEX_WAKE 1
#define FUTEX_WAIT_BITSET 9
#define FUTEX_PRIVATE 128
#define FUTEX_CLOCK_REALTIME 256

#define CLONE_FLAGS (0x100 /* VM */ | 0x200 /* FS */ | 0x400 /* FILES */ | 0x800 /* SIGHAND */ | \
		     0x10000 /* THREAD */ | 0x40000 /* SYSVSEM */ | 0x80000 /* SETTLS */ |        \
		     0x100000 /* PARENT_SETTID */ | 0x200000 /* CHILD_CLEARTID */)

enum { JOINABLE, DETACHED, EXITED };

#define LINUX_EINTR 4
#define LINUX_EAGAIN 11
#define LINUX_ETIMEDOUT 110

#define STACK_DEFAULT (512 * 1024) /* macOS's for threads other than the main one */
#define PAGE 16384                 /* a multiple of Linux's 4 KiB and 16 KiB pages */

static struct anuvad_thread main_thread;
static int live_threads = 1;

static size_t round_page(size_t n) { return (n + PAGE - 1) & ~(size_t)(PAGE - 1); }

static void crash(const char *what) NORETURN;
static void crash(const char *what)
{
	write(2, what, strlen(what));
	write(2, "\n", 1);
	abort();
}

/* ---- futexes and libSystem's own lock ---- */

long __anuvad_futex_wait(int *w, int expect, const struct timespec *rel, int shared)
{
	return __sys4(SYS_futex, w, FUTEX_WAIT | (shared ? 0 : FUTEX_PRIVATE), expect, rel);
}

long __anuvad_futex_wake(int *w, int n, int shared)
{
	return __sys3(SYS_futex, w, FUTEX_WAKE | (shared ? 0 : FUTEX_PRIVATE), n);
}

/* Waits until an absolute CLOCK_REALTIME time, as pthread_cond_timedwait's is. */
static long futex_wait_until(int *w, int expect, const struct timespec *abstime, int shared)
{
	if (!abstime)
		return __anuvad_futex_wait(w, expect, 0, shared);
	return __sys6(SYS_futex, (long)w, FUTEX_WAIT_BITSET | FUTEX_CLOCK_REALTIME | (shared ? 0 : FUTEX_PRIVATE),
		      expect, (long)abstime, 0, (long)0xffffffff);
}

/* 0 free, 1 held, 2 held with others waiting. */
static void word_lock(int *w, int shared)
{
	int c = 0;
	if (__atomic_compare_exchange_n(w, &c, 1, 0, __ATOMIC_ACQUIRE, __ATOMIC_RELAXED))
		return;
	if (c != 2)
		c = __atomic_exchange_n(w, 2, __ATOMIC_ACQUIRE);
	while (c != 0) {
		__anuvad_futex_wait(w, 2, 0, shared);
		c = __atomic_exchange_n(w, 2, __ATOMIC_ACQUIRE);
	}
}

static void word_unlock(int *w, int shared)
{
	if (__atomic_exchange_n(w, 0, __ATOMIC_RELEASE) == 2)
		__anuvad_futex_wake(w, 1, shared);
}

void __anuvad_lock(int *w) { word_lock(w, 0); }
void __anuvad_unlock(int *w) { word_unlock(w, 0); }

/* ---- Making and ending threads ---- */

static long set_sigmask(int how, const uint64_t *set, uint64_t *old)
{
	return __sys4(SYS_rt_sigprocmask, how, set, old, 8);
}

/* clone(2) with the new thread running fn(arg) on stack, then exit(2).
 * Written in assembly because the new thread mustn't return through C. */
long __anuvad_clone(unsigned long flags, void *stack, int *ptid, void *tls, int *ctid, void (*fn)(void *), void *arg);
/* Unmaps a dead detached thread's stack from under it, then ends it. */
void __anuvad_unmap_exit(void *map, size_t len) NORETURN;

#if defined(__aarch64__)
__asm__(".text\n"
	".globl ___anuvad_clone\n"
	".private_extern ___anuvad_clone\n"
	".globl ___anuvad_unmap_exit\n"
	".private_extern ___anuvad_unmap_exit\n"
	".p2align 2\n"
	"___anuvad_clone:\n"
	"	and x1, x1, #-16\n"
	"	stp x5, x6, [x1, #-16]!\n"
	"	mov x8, #220\n" /* clone(flags, stack, ptid, tls, ctid) */
	"	svc #0\n"
	"	cbz x0, 1f\n"
	"	ret\n"
	"1:	ldp x1, x0, [sp], #16\n"
	"	mov x29, #0\n"
	"	mov x30, #0\n"
	"	blr x1\n"
	"	mov x0, #0\n"
	"	mov x8, #93\n" /* exit */
	"	svc #0\n"
	"	brk #1\n"
	"___anuvad_unmap_exit:\n"
	"	mov x9, x0\n"
	"	mov x10, x1\n"
	"	mov x0, #0\n"
	"	mov x8, #96\n" /* set_tid_address(0): nothing to clear once the memory is gone */
	"	svc #0\n"
	"	mov x0, x9\n"
	"	mov x1, x10\n"
	"	mov x8, #215\n" /* munmap */
	"	svc #0\n"
	"	mov x0, #0\n"
	"	mov x8, #93\n" /* exit */
	"	svc #0\n"
	"	brk #1\n");
#else
__asm__(".text\n"
	".globl ___anuvad_clone\n"
	".private_extern ___anuvad_clone\n"
	".globl ___anuvad_unmap_exit\n"
	".private_extern ___anuvad_unmap_exit\n"
	"___anuvad_clone:\n"
	"	and $-16, %rsi\n"
	"	movq 8(%rsp), %rax\n" /* arg */
	"	subq $16, %rsi\n"
	"	movq %r9, 0(%rsi)\n" /* fn */
	"	movq %rax, 8(%rsi)\n"
	"	movq %r8, %r10\n" /* ctid */
	"	movq %rcx, %r8\n" /* tls (unused here: the thread sets its GS base itself) */
	"	movl $56, %eax\n" /* clone(flags, stack, ptid, ctid, tls) */
	"	syscall\n"
	"	testq %rax, %rax\n"
	"	jz 1f\n"
	"	ret\n"
	"1:	xorl %ebp, %ebp\n"
	"	popq %rax\n"
	"	popq %rdi\n"
	"	callq *%rax\n"
	"	xorl %edi, %edi\n"
	"	movl $60, %eax\n" /* exit */
	"	syscall\n"
	"	hlt\n"
	"___anuvad_unmap_exit:\n"
	"	movq %rdi, %r8\n"
	"	movq %rsi, %r9\n"
	"	xorl %edi, %edi\n"
	"	movl $218, %eax\n" /* set_tid_address(0) */
	"	syscall\n"
	"	movq %r8, %rdi\n"
	"	movq %r9, %rsi\n"
	"	movl $11, %eax\n" /* munmap */
	"	syscall\n"
	"	xorl %edi, %edi\n"
	"	movl $60, %eax\n" /* exit */
	"	syscall\n"
	"	hlt\n");
#endif

static void set_thread_pointer(struct anuvad_thread *t)
{
#if defined(__aarch64__)
	__asm__ volatile("msr tpidr_el0, %0" ::"r"(&t->tsd[0]));
#else
	__sys2(SYS_arch_prctl, 0x1001 /* ARCH_SET_GS */, &t->tsd[0]);
#endif
}

static void init_thread(struct anuvad_thread *t)
{
	t->sig = SIG_THREAD;
	t->tsd[0] = t;
	t->tsd[1] = &t->err;
	t->qos = QOS_CLASS_DEFAULT;
}

void __anuvad_threads_init(void)
{
	struct anuvad_thread *t = &main_thread;
	init_thread(t);
	set_thread_pointer(t);
	t->tid = (int)__sys0(SYS_gettid);
	t->state = DETACHED;
	t->tsd[3] = (void *)(uintptr_t)__anuvad_thread_port(t->tid); /* __TSD_MACH_THREAD_SELF */
	/* The main thread's stack: its top is above the arguments; macOS's is 8 MiB. */
	t->stack_top = (char *)(((uintptr_t)__anuvad->argv + PAGE - 1) & ~(uintptr_t)(PAGE - 1));
	t->stack_size = 8 << 20;
}

struct attr {
	long sig;
	size_t stacksize;
	char *stackaddr; /* the top, as on macOS */
	size_t guardsize;
	int detached;
	int policy;
	int priority;
	int inherit;
	int scope;
	int qos;
};
_Static_assert(sizeof(struct attr) <= sizeof(pthread_attr_t), "pthread_attr_t");

static void attr_defaults(struct attr *a)
{
	memset(a, 0, sizeof *a);
	a->sig = SIG_ATTR;
	a->stacksize = STACK_DEFAULT;
	a->guardsize = PAGE;
	a->detached = PTHREAD_CREATE_JOINABLE;
	a->policy = SCHED_OTHER;
	a->priority = 31;
	a->inherit = PTHREAD_INHERIT_SCHED;
	a->scope = PTHREAD_SCOPE_SYSTEM;
	a->qos = QOS_CLASS_DEFAULT;
}

static void thread_start(void *p)
{
	struct anuvad_thread *t = p;
#if defined(__x86_64__)
	set_thread_pointer(t);
#endif
	t->tsd[3] = (void *)(uintptr_t)__anuvad_thread_port(t->tid);
	set_sigmask(2 /* SIG_SETMASK */, &t->sigmask, 0);
	pthread_exit(t->start(t->arg));
}

static void free_thread(struct anuvad_thread *t)
{
	if (t->map)
		__anuvad_unmap(t->map, t->map_len);
}

static int threaded;

API int pthread_create(pthread_t *out, const pthread_attr_t *pa, void *(*start)(void *), void *arg)
{
	struct attr def, *a = (struct attr *)pa;
	if (!a) {
		attr_defaults(&def);
		a = &def;
	} else if (a->sig != SIG_ATTR)
		return EINVAL;
	size_t self = round_page(sizeof(struct anuvad_thread));
	size_t stack = a->stackaddr ? 0 : round_page(a->stacksize);
	size_t guard = a->stackaddr ? 0 : round_page(a->guardsize);
	size_t len = guard + stack + self;
	long r = __sys6(SYS_mmap, 0, (long)len, 0 /* PROT_NONE */, 0x22 /* MAP_PRIVATE | MAP_ANONYMOUS */, -1, 0);
	if (r < 0 && r > -4096)
		return EAGAIN;
	char *map = (char *)r;
	if (__sys3(SYS_mprotect, map + guard, stack + self, 3 /* PROT_READ | PROT_WRITE */)) {
		__anuvad_unmap(map, len);
		return EAGAIN;
	}
	struct anuvad_thread *t = (struct anuvad_thread *)(map + guard + stack);
	init_thread(t);
	t->map = map;
	t->map_len = len;
	t->start = start;
	t->arg = arg;
	t->state = a->detached == PTHREAD_CREATE_DETACHED ? DETACHED : JOINABLE;
	t->qos = a->qos;
	t->stack_top = a->stackaddr ? a->stackaddr : (char *)t;
	t->stack_size = a->stackaddr ? a->stacksize : stack;

	/* No signal handler may run in the new thread before its thread pointer is set. */
	uint64_t all = ~0ull, old;
	set_sigmask(2, &all, &old);
	t->sigmask = old;
	__atomic_add_fetch(&live_threads, 1, __ATOMIC_RELAXED);
	r = __anuvad_clone(CLONE_FLAGS, t->stack_top, &t->tid, &t->tsd[0], &t->tid, thread_start, t);
	set_sigmask(2, &old, 0);
	if (r < 0) {
		__atomic_sub_fetch(&live_threads, 1, __ATOMIC_RELAXED);
		free_thread(t);
		return EAGAIN;
	}
	*out = (pthread_t)t;
	__atomic_store_n(&threaded, 1, __ATOMIC_RELAXED);
	return 0;
}

int __anuvad_live_threads(void) { return __atomic_load_n(&live_threads, __ATOMIC_RELAXED); }

/* Whether the program has ever started a thread, as libpthread's __is_threaded. */
API int pthread_is_threaded_np(void) { return __atomic_load_n(&threaded, __ATOMIC_RELAXED); }

static void (*destructors[ANUVAD_TSD_SLOTS])(void *);
static unsigned char key_used[ANUVAD_TSD_SLOTS];
static int keys_lock;

static void run_destructors(struct anuvad_thread *t)
{
	for (int round = 0; round < PTHREAD_DESTRUCTOR_ITERATIONS; round++) {
		int any = 0;
		for (int k = 10; k < ANUVAD_TSD_SLOTS; k++) {
			void (*d)(void *) = destructors[k];
			void *v = t->tsd[k];
			if (d && v) {
				t->tsd[k] = 0;
				d(v);
				any = 1;
			}
		}
		if (!any)
			break;
	}
}

API void pthread_exit(void *value)
{
	struct anuvad_thread *t = __anuvad_self();
	struct __darwin_pthread_handler_rec *h;
	while ((h = t->cleanup_stack)) {
		t->cleanup_stack = h->__next;
		h->__routine(h->__arg);
	}
	t->result = value;
	__anuvad_tlv_thread_exit();
	run_destructors(t);
	/* The process ends, as exit(0), when its last thread does. */
	if (__atomic_sub_fetch(&live_threads, 1, __ATOMIC_ACQ_REL) == 0)
		exit(0);
	uint64_t all = ~0ull;
	set_sigmask(2, &all, 0);
	int s = JOINABLE;
	if (t == &main_thread ||
	    __atomic_compare_exchange_n(&t->state, &s, EXITED, 0, __ATOMIC_ACQ_REL, __ATOMIC_ACQUIRE))
		for (;;)
			__sys1(SYS_exit, 0);
	__anuvad_unmap_exit(t->map, t->map_len);
}

static void wait_gone(struct anuvad_thread *t)
{
	int tid;
	/* Not FUTEX_PRIVATE: the kernel's wake at thread exit is a shared one. */
	while ((tid = __atomic_load_n(&t->tid, __ATOMIC_ACQUIRE)) != 0)
		__anuvad_futex_wait(&t->tid, tid, 0, 1);
}

API int pthread_join(pthread_t th, void **value)
{
	struct anuvad_thread *t = (struct anuvad_thread *)th;
	if (!t || t->sig != SIG_THREAD)
		return ESRCH;
	if (t == __anuvad_self())
		return EDEADLK;
	if (__atomic_load_n(&t->state, __ATOMIC_ACQUIRE) == DETACHED)
		return EINVAL;
	wait_gone(t);
	if (value)
		*value = t->result;
	t->sig = 0;
	free_thread(t);
	return 0;
}

API int pthread_detach(pthread_t th)
{
	struct anuvad_thread *t = (struct anuvad_thread *)th;
	if (!t || t->sig != SIG_THREAD)
		return ESRCH;
	int s = JOINABLE;
	if (__atomic_compare_exchange_n(&t->state, &s, DETACHED, 0, __ATOMIC_ACQ_REL, __ATOMIC_ACQUIRE))
		return 0;
	if (s != EXITED)
		return EINVAL;
	wait_gone(t);
	t->sig = 0;
	free_thread(t);
	return 0;
}

API pthread_t pthread_self(void) { return (pthread_t)__anuvad_self(); }
API int pthread_equal(pthread_t a, pthread_t b) { return a == b; }
API int pthread_main_np(void) { return __anuvad_self() == &main_thread; }
API int sched_yield(void) { return (int)__anuvad_ret(__sys0(SYS_sched_yield)); }
API void pthread_yield_np(void) { __sys0(SYS_sched_yield); }

API mach_port_t pthread_mach_thread_np(pthread_t th) { return __anuvad_thread_port(((struct anuvad_thread *)th)->tid); }

API int pthread_threadid_np(pthread_t th, uint64_t *id)
{
	struct anuvad_thread *t = th ? (struct anuvad_thread *)th : __anuvad_self();
	if (!id)
		return EINVAL;
	*id = (uint64_t)t->tid;
	return 0;
}

API void *pthread_get_stackaddr_np(pthread_t th) { return ((struct anuvad_thread *)th)->stack_top; }
API size_t pthread_get_stacksize_np(pthread_t th) { return ((struct anuvad_thread *)th)->stack_size; }

API int pthread_setname_np(const char *name)
{
	struct anuvad_thread *t = __anuvad_self();
	size_t n = strlen(name);
	if (n >= sizeof t->name)
		return ENAMETOOLONG;
	memcpy(t->name, name, n + 1);
	char linux_name[16];
	size_t m = n < 15 ? n : 15;
	memcpy(linux_name, name, m);
	linux_name[m] = 0;
	__sys2(SYS_prctl, 15 /* PR_SET_NAME */, linux_name);
	return 0;
}

API int pthread_getname_np(pthread_t th, char *buf, size_t n)
{
	struct anuvad_thread *t = (struct anuvad_thread *)th;
	if (!n)
		return EINVAL;
	size_t m = strlen(t->name);
	if (m >= n)
		m = n - 1;
	memcpy(buf, t->name, m);
	buf[m] = 0;
	return 0;
}

/* Quality of service: kept, and reported back; Linux schedules all alike. */
API int pthread_set_qos_class_self_np(qos_class_t q, int rel)
{
	__anuvad_self()->qos = q;
	return 0;
}
API int pthread_get_qos_class_np(pthread_t th, qos_class_t *q, int *rel)
{
	if (q)
		*q = (qos_class_t)((struct anuvad_thread *)th)->qos;
	if (rel)
		*rel = 0;
	return 0;
}
API qos_class_t qos_class_self(void) { return (qos_class_t)__anuvad_self()->qos; }
API qos_class_t qos_class_main(void) { return (qos_class_t)main_thread.qos; }

/* ---- Thread attributes ---- */

#define ATTR(a) ((struct attr *)(a))

API int pthread_attr_init(pthread_attr_t *a)
{
	attr_defaults(ATTR(a));
	return 0;
}
API int pthread_attr_destroy(pthread_attr_t *a)
{
	ATTR(a)->sig = 0;
	return 0;
}
API int pthread_attr_setdetachstate(pthread_attr_t *a, int d)
{
	if (d != PTHREAD_CREATE_JOINABLE && d != PTHREAD_CREATE_DETACHED)
		return EINVAL;
	ATTR(a)->detached = d;
	return 0;
}
API int pthread_attr_getdetachstate(const pthread_attr_t *a, int *d)
{
	*d = ATTR(a)->detached;
	return 0;
}
API int pthread_attr_setstacksize(pthread_attr_t *a, size_t n)
{
	if (n < PTHREAD_STACK_MIN || (n & (4096 - 1)))
		return EINVAL;
	ATTR(a)->stacksize = n;
	return 0;
}
API int pthread_attr_getstacksize(const pthread_attr_t *a, size_t *n)
{
	*n = ATTR(a)->stacksize;
	return 0;
}
API int pthread_attr_setstackaddr(pthread_attr_t *a, void *top)
{
	ATTR(a)->stackaddr = top;
	return 0;
}
API int pthread_attr_getstackaddr(const pthread_attr_t *a, void **top)
{
	*top = ATTR(a)->stackaddr;
	return 0;
}
API int pthread_attr_setstack(pthread_attr_t *a, void *lo, size_t n)
{
	if (n < PTHREAD_STACK_MIN)
		return EINVAL;
	ATTR(a)->stackaddr = (char *)lo + n;
	ATTR(a)->stacksize = n;
	return 0;
}
API int pthread_attr_getstack(const pthread_attr_t *a, void **lo, size_t *n)
{
	*lo = ATTR(a)->stackaddr ? ATTR(a)->stackaddr - ATTR(a)->stacksize : 0;
	*n = ATTR(a)->stacksize;
	return 0;
}
API int pthread_attr_setguardsize(pthread_attr_t *a, size_t n)
{
	ATTR(a)->guardsize = n;
	return 0;
}
API int pthread_attr_getguardsize(const pthread_attr_t *a, size_t *n)
{
	*n = ATTR(a)->guardsize;
	return 0;
}
API int pthread_attr_setschedpolicy(pthread_attr_t *a, int p)
{
	ATTR(a)->policy = p;
	return 0;
}
API int pthread_attr_getschedpolicy(const pthread_attr_t *a, int *p)
{
	*p = ATTR(a)->policy;
	return 0;
}
API int pthread_attr_setschedparam(pthread_attr_t *a, const struct sched_param *p)
{
	ATTR(a)->priority = p->sched_priority;
	return 0;
}
API int pthread_attr_getschedparam(const pthread_attr_t *a, struct sched_param *p)
{
	p->sched_priority = ATTR(a)->priority;
	return 0;
}
API int pthread_attr_setinheritsched(pthread_attr_t *a, int i)
{
	ATTR(a)->inherit = i;
	return 0;
}
API int pthread_attr_getinheritsched(const pthread_attr_t *a, int *i)
{
	*i = ATTR(a)->inherit;
	return 0;
}
API int pthread_attr_setscope(pthread_attr_t *a, int s)
{
	if (s != PTHREAD_SCOPE_SYSTEM)
		return s == PTHREAD_SCOPE_PROCESS ? ENOTSUP : EINVAL;
	ATTR(a)->scope = s;
	return 0;
}
API int pthread_attr_getscope(const pthread_attr_t *a, int *s)
{
	*s = ATTR(a)->scope;
	return 0;
}
API int pthread_attr_set_qos_class_np(pthread_attr_t *a, qos_class_t q, int rel)
{
	ATTR(a)->qos = q;
	return 0;
}
API int pthread_attr_get_qos_class_np(pthread_attr_t *a, qos_class_t *q, int *rel)
{
	if (q)
		*q = (qos_class_t)ATTR(a)->qos;
	if (rel)
		*rel = 0;
	return 0;
}

API int pthread_getschedparam(pthread_t th, int *policy, struct sched_param *p)
{
	if (policy)
		*policy = SCHED_OTHER;
	if (p)
		p->sched_priority = 31;
	return 0;
}
API int pthread_setschedparam(pthread_t th, int policy, const struct sched_param *p) { return 0; }
API int sched_get_priority_min(int policy) { return 15; }
API int sched_get_priority_max(int policy) { return 47; }
API int pthread_getconcurrency(void) { return 0; }
API int pthread_setconcurrency(int n) { return n < 0 ? EINVAL : 0; }

/* ---- Keys ---- */

API int pthread_key_create(pthread_key_t *key, void (*d)(void *))
{
	__anuvad_lock(&keys_lock);
	for (int k = ANUVAD_KEY_FIRST; k < ANUVAD_TSD_SLOTS; k++)
		if (!key_used[k]) {
			key_used[k] = 1;
			destructors[k] = d;
			__anuvad_unlock(&keys_lock);
			*key = (pthread_key_t)k;
			return 0;
		}
	__anuvad_unlock(&keys_lock);
	return EAGAIN;
}

API int pthread_key_delete(pthread_key_t k)
{
	if (k < ANUVAD_KEY_FIRST || k >= ANUVAD_TSD_SLOTS || !key_used[k])
		return EINVAL;
	__anuvad_lock(&keys_lock);
	key_used[k] = 0;
	destructors[k] = 0;
	__anuvad_unlock(&keys_lock);
	return 0;
}

/* Apple's libraries' fixed keys (10-255) take a destructor this way. */
API int pthread_key_init_np(int k, void (*d)(void *))
{
	if (k < 10 || k >= ANUVAD_KEY_FIRST)
		return EINVAL;
	destructors[k] = d;
	key_used[k] = 1;
	return 0;
}

API void *pthread_getspecific(pthread_key_t k)
{
	return k < ANUVAD_TSD_SLOTS ? __anuvad_self()->tsd[k] : 0;
}

API int pthread_setspecific(pthread_key_t k, const void *v)
{
	if (k >= ANUVAD_TSD_SLOTS)
		return EINVAL;
	__anuvad_self()->tsd[k] = (void *)v;
	return 0;
}

/* ---- Mutexes ---- */

struct mutexattr {
	long sig;
	unsigned char type, pshared, protocol, policy;
	int ceiling;
};
_Static_assert(sizeof(struct mutexattr) <= sizeof(pthread_mutexattr_t), "pthread_mutexattr_t");
#define MATTR(a) ((struct mutexattr *)(a))

API int pthread_mutexattr_init(pthread_mutexattr_t *a)
{
	memset(a, 0, sizeof *a);
	MATTR(a)->sig = SIG_MUTEXATTR;
	MATTR(a)->type = PTHREAD_MUTEX_DEFAULT;
	MATTR(a)->pshared = PTHREAD_PROCESS_PRIVATE;
	MATTR(a)->policy = PTHREAD_MUTEX_POLICY_FAIRSHARE_NP;
	return 0;
}
API int pthread_mutexattr_destroy(pthread_mutexattr_t *a)
{
	MATTR(a)->sig = 0;
	return 0;
}
API int pthread_mutexattr_settype(pthread_mutexattr_t *a, int t)
{
	if (t < PTHREAD_MUTEX_NORMAL || t > PTHREAD_MUTEX_RECURSIVE)
		return EINVAL;
	MATTR(a)->type = (unsigned char)t;
	return 0;
}
API int pthread_mutexattr_gettype(const pthread_mutexattr_t *a, int *t)
{
	*t = MATTR(a)->type;
	return 0;
}
API int pthread_mutexattr_setpshared(pthread_mutexattr_t *a, int p)
{
	if (p != PTHREAD_PROCESS_PRIVATE && p != PTHREAD_PROCESS_SHARED)
		return EINVAL;
	MATTR(a)->pshared = (unsigned char)p;
	return 0;
}
API int pthread_mutexattr_getpshared(const pthread_mutexattr_t *a, int *p)
{
	*p = MATTR(a)->pshared;
	return 0;
}
API int pthread_mutexattr_setprotocol(pthread_mutexattr_t *a, int p)
{
	MATTR(a)->protocol = (unsigned char)p;
	return 0;
}
API int pthread_mutexattr_getprotocol(const pthread_mutexattr_t *a, int *p)
{
	*p = MATTR(a)->protocol;
	return 0;
}
API int pthread_mutexattr_setpolicy_np(pthread_mutexattr_t *a, int p)
{
	MATTR(a)->policy = (unsigned char)p;
	return 0;
}
API int pthread_mutexattr_getpolicy_np(const pthread_mutexattr_t *a, int *p)
{
	*p = MATTR(a)->policy;
	return 0;
}
API int pthread_mutexattr_setprioceiling(pthread_mutexattr_t *a, int c)
{
	MATTR(a)->ceiling = c;
	return 0;
}
API int pthread_mutexattr_getprioceiling(const pthread_mutexattr_t *a, int *c)
{
	*c = MATTR(a)->ceiling;
	return 0;
}

struct mutex {
	long sig;
	int word;
	int type;
	int owner; /* the holder's thread id */
	unsigned count; /* a recursive mutex's extra locks */
	int pshared;
};
_Static_assert(sizeof(struct mutex) <= sizeof(pthread_mutex_t), "pthread_mutex_t");
#define MUTEX(m) ((struct mutex *)(m))

/* A statically initialized mutex says its type in its signature. */
static int mutex_type(const struct mutex *m)
{
	switch (m->sig) {
	case SIG_MUTEX:
		return m->type;
	case _PTHREAD_ERRORCHECK_MUTEX_SIG_init:
		return PTHREAD_MUTEX_ERRORCHECK;
	case _PTHREAD_RECURSIVE_MUTEX_SIG_init:
		return PTHREAD_MUTEX_RECURSIVE;
	case _PTHREAD_MUTEX_SIG_init:
	case _PTHREAD_FIRSTFIT_MUTEX_SIG_init:
		return PTHREAD_MUTEX_NORMAL;
	}
	return -1;
}

API int pthread_mutex_init(pthread_mutex_t *pm, const pthread_mutexattr_t *a)
{
	struct mutex *m = MUTEX(pm);
	memset(pm, 0, sizeof *pm);
	m->type = a ? MATTR(a)->type : PTHREAD_MUTEX_DEFAULT;
	m->pshared = a && MATTR(a)->pshared == PTHREAD_PROCESS_SHARED;
	__atomic_store_n(&m->sig, SIG_MUTEX, __ATOMIC_RELEASE);
	return 0;
}

API int pthread_mutex_destroy(pthread_mutex_t *pm)
{
	struct mutex *m = MUTEX(pm);
	if (mutex_type(m) < 0)
		return EINVAL;
	if (__atomic_load_n(&m->word, __ATOMIC_RELAXED))
		return EBUSY;
	m->sig = 0;
	return 0;
}

static int mutex_lock(struct mutex *m, int try)
{
	int type = mutex_type(m);
	if (type < 0)
		return EINVAL;
	int me = __anuvad_self()->tid;
	if (type != PTHREAD_MUTEX_NORMAL && __atomic_load_n(&m->owner, __ATOMIC_RELAXED) == me) {
		if (type == PTHREAD_MUTEX_ERRORCHECK)
			return try ? EBUSY : EDEADLK;
		m->count++;
		return 0;
	}
	if (try) {
		int c = 0;
		if (!__atomic_compare_exchange_n(&m->word, &c, 1, 0, __ATOMIC_ACQUIRE, __ATOMIC_RELAXED))
			return EBUSY;
	} else
		word_lock(&m->word, m->pshared);
	__atomic_store_n(&m->owner, me, __ATOMIC_RELAXED);
	return 0;
}

API int pthread_mutex_lock(pthread_mutex_t *m) { return mutex_lock(MUTEX(m), 0); }
API int pthread_mutex_trylock(pthread_mutex_t *m) { return mutex_lock(MUTEX(m), 1); }

API int pthread_mutex_unlock(pthread_mutex_t *pm)
{
	struct mutex *m = MUTEX(pm);
	int type = mutex_type(m);
	if (type < 0)
		return EINVAL;
	/* As on macOS, only the checking kinds of mutex mind who unlocks them. */
	if (type != PTHREAD_MUTEX_NORMAL && __atomic_load_n(&m->owner, __ATOMIC_RELAXED) != __anuvad_self()->tid)
		return EPERM;
	if (type == PTHREAD_MUTEX_RECURSIVE && m->count) {
		m->count--;
		return 0;
	}
	__atomic_store_n(&m->owner, 0, __ATOMIC_RELAXED);
	word_unlock(&m->word, m->pshared);
	return 0;
}

/* ---- Condition variables ---- */

struct condattr {
	long sig;
	int pshared;
};
_Static_assert(sizeof(struct condattr) <= sizeof(pthread_condattr_t), "pthread_condattr_t");

API int pthread_condattr_init(pthread_condattr_t *a)
{
	memset(a, 0, sizeof *a);
	((struct condattr *)a)->sig = SIG_CONDATTR;
	((struct condattr *)a)->pshared = PTHREAD_PROCESS_PRIVATE;
	return 0;
}
API int pthread_condattr_destroy(pthread_condattr_t *a)
{
	((struct condattr *)a)->sig = 0;
	return 0;
}
API int pthread_condattr_setpshared(pthread_condattr_t *a, int p)
{
	if (p != PTHREAD_PROCESS_PRIVATE && p != PTHREAD_PROCESS_SHARED)
		return EINVAL;
	((struct condattr *)a)->pshared = p;
	return 0;
}
API int pthread_condattr_getpshared(const pthread_condattr_t *a, int *p)
{
	*p = ((const struct condattr *)a)->pshared;
	return 0;
}

struct cond {
	long sig;
	int seq;
	int pshared;
};
_Static_assert(sizeof(struct cond) <= sizeof(pthread_cond_t), "pthread_cond_t");
#define COND(c) ((struct cond *)(c))

API int pthread_cond_init(pthread_cond_t *pc, const pthread_condattr_t *a)
{
	memset(pc, 0, sizeof *pc);
	COND(pc)->pshared = a && ((const struct condattr *)a)->pshared == PTHREAD_PROCESS_SHARED;
	__atomic_store_n(&COND(pc)->sig, SIG_COND, __ATOMIC_RELEASE);
	return 0;
}

API int pthread_cond_destroy(pthread_cond_t *pc)
{
	COND(pc)->sig = 0;
	return 0;
}

static int cond_wait(struct cond *c, pthread_mutex_t *pm, const struct timespec *abstime, const struct timespec *rel)
{
	struct mutex *m = MUTEX(pm);
	if (c->sig != SIG_COND && c->sig != _PTHREAD_COND_SIG_init)
		return EINVAL;
	if (mutex_type(m) != PTHREAD_MUTEX_NORMAL && __atomic_load_n(&m->owner, __ATOMIC_RELAXED) != __anuvad_self()->tid)
		return EPERM;
	int seq = __atomic_load_n(&c->seq, __ATOMIC_ACQUIRE);
	/* A recursive mutex is let go of entirely while waiting. */
	unsigned count = m->count;
	m->count = 0;
	pthread_mutex_unlock(pm);
	long r = rel ? __anuvad_futex_wait(&c->seq, seq, rel, c->pshared)
		     : futex_wait_until(&c->seq, seq, abstime, c->pshared);
	mutex_lock(m, 0);
	m->count = count;
	return r == -LINUX_ETIMEDOUT ? ETIMEDOUT : 0;
}

API int pthread_cond_wait(pthread_cond_t *c, pthread_mutex_t *m) { return cond_wait(COND(c), m, 0, 0); }

API int pthread_cond_timedwait(pthread_cond_t *c, pthread_mutex_t *m, const struct timespec *abstime)
{
	if (abstime->tv_nsec < 0 || abstime->tv_nsec >= 1000000000)
		return EINVAL;
	return cond_wait(COND(c), m, abstime, 0);
}

API int pthread_cond_timedwait_relative_np(pthread_cond_t *c, pthread_mutex_t *m, const struct timespec *rel)
{
	if (rel->tv_nsec < 0 || rel->tv_nsec >= 1000000000)
		return EINVAL;
	return cond_wait(COND(c), m, 0, rel);
}

API int pthread_cond_signal(pthread_cond_t *pc)
{
	struct cond *c = COND(pc);
	__atomic_add_fetch(&c->seq, 1, __ATOMIC_RELEASE);
	__anuvad_futex_wake(&c->seq, 1, c->pshared);
	return 0;
}

API int pthread_cond_broadcast(pthread_cond_t *pc)
{
	struct cond *c = COND(pc);
	__atomic_add_fetch(&c->seq, 1, __ATOMIC_RELEASE);
	__anuvad_futex_wake(&c->seq, INT_MAX, c->pshared);
	return 0;
}

API int pthread_cond_signal_thread_np(pthread_cond_t *c, pthread_t th) { return pthread_cond_broadcast(c); }

/* ---- Read-write locks ---- */

struct rwlockattr {
	long sig;
	int pshared;
};
_Static_assert(sizeof(struct rwlockattr) <= sizeof(pthread_rwlockattr_t), "pthread_rwlockattr_t");

API int pthread_rwlockattr_init(pthread_rwlockattr_t *a)
{
	memset(a, 0, sizeof *a);
	((struct rwlockattr *)a)->sig = SIG_RWLOCKATTR;
	((struct rwlockattr *)a)->pshared = PTHREAD_PROCESS_PRIVATE;
	return 0;
}
API int pthread_rwlockattr_destroy(pthread_rwlockattr_t *a)
{
	((struct rwlockattr *)a)->sig = 0;
	return 0;
}
API int pthread_rwlockattr_setpshared(pthread_rwlockattr_t *a, int p)
{
	if (p != PTHREAD_PROCESS_PRIVATE && p != PTHREAD_PROCESS_SHARED)
		return EINVAL;
	((struct rwlockattr *)a)->pshared = p;
	return 0;
}
API int pthread_rwlockattr_getpshared(const pthread_rwlockattr_t *a, int *p)
{
	*p = ((const struct rwlockattr *)a)->pshared;
	return 0;
}

struct rwlock {
	long sig;
	int state; /* readers holding it, or -1 for a writer */
	int waiters;
	int writer; /* the writer's thread id */
	int pshared;
};
_Static_assert(sizeof(struct rwlock) <= sizeof(pthread_rwlock_t), "pthread_rwlock_t");
#define RW(l) ((struct rwlock *)(l))

API int pthread_rwlock_init(pthread_rwlock_t *pl, const pthread_rwlockattr_t *a)
{
	memset(pl, 0, sizeof *pl);
	RW(pl)->pshared = a && ((const struct rwlockattr *)a)->pshared == PTHREAD_PROCESS_SHARED;
	__atomic_store_n(&RW(pl)->sig, SIG_RWLOCK, __ATOMIC_RELEASE);
	return 0;
}

API int pthread_rwlock_destroy(pthread_rwlock_t *pl)
{
	if (__atomic_load_n(&RW(pl)->state, __ATOMIC_RELAXED))
		return EBUSY;
	RW(pl)->sig = 0;
	return 0;
}

static int rw_valid(struct rwlock *l) { return l->sig == SIG_RWLOCK || l->sig == _PTHREAD_RWLOCK_SIG_init; }

static int rw_lock(struct rwlock *l, int write, int try)
{
	if (!rw_valid(l))
		return EINVAL;
	int me = __anuvad_self()->tid;
	if (__atomic_load_n(&l->writer, __ATOMIC_RELAXED) == me)
		return EDEADLK;
	for (;;) {
		int s = __atomic_load_n(&l->state, __ATOMIC_RELAXED);
		if (write ? s == 0 : s >= 0) {
			if (__atomic_compare_exchange_n(&l->state, &s, write ? -1 : s + 1, 1, __ATOMIC_ACQUIRE,
							__ATOMIC_RELAXED)) {
				if (write)
					__atomic_store_n(&l->writer, me, __ATOMIC_RELAXED);
				return 0;
			}
			continue;
		}
		if (try)
			return EBUSY;
		__atomic_add_fetch(&l->waiters, 1, __ATOMIC_ACQ_REL);
		__anuvad_futex_wait(&l->state, s, 0, l->pshared);
		__atomic_sub_fetch(&l->waiters, 1, __ATOMIC_ACQ_REL);
	}
}

API int pthread_rwlock_rdlock(pthread_rwlock_t *l) { return rw_lock(RW(l), 0, 0); }
API int pthread_rwlock_tryrdlock(pthread_rwlock_t *l) { return rw_lock(RW(l), 0, 1); }
API int pthread_rwlock_wrlock(pthread_rwlock_t *l) { return rw_lock(RW(l), 1, 0); }
API int pthread_rwlock_trywrlock(pthread_rwlock_t *l) { return rw_lock(RW(l), 1, 1); }

API int pthread_rwlock_unlock(pthread_rwlock_t *pl)
{
	struct rwlock *l = RW(pl);
	if (!rw_valid(l))
		return EINVAL;
	int s = __atomic_load_n(&l->state, __ATOMIC_RELAXED);
	if (s == -1) {
		if (__atomic_load_n(&l->writer, __ATOMIC_RELAXED) != __anuvad_self()->tid)
			return EPERM;
		__atomic_store_n(&l->writer, 0, __ATOMIC_RELAXED);
		__atomic_store_n(&l->state, 0, __ATOMIC_RELEASE);
	} else if (s > 0)
		__atomic_sub_fetch(&l->state, 1, __ATOMIC_RELEASE);
	else
		return EPERM;
	if (__atomic_load_n(&l->waiters, __ATOMIC_ACQUIRE))
		__anuvad_futex_wake(&l->state, INT_MAX, l->pshared);
	return 0;
}

/* ---- Once ---- */

struct once {
	long sig;
	int state; /* 0 not yet, 1 running, 2 running with waiters, 3 done */
};
_Static_assert(sizeof(struct once) <= sizeof(pthread_once_t), "pthread_once_t");

API int pthread_once(pthread_once_t *po, void (*f)(void))
{
	struct once *o = (struct once *)po;
	for (;;) {
		int s = __atomic_load_n(&o->state, __ATOMIC_ACQUIRE);
		if (s == 3)
			return 0;
		if (s == 0) {
			if (!__atomic_compare_exchange_n(&o->state, &s, 1, 0, __ATOMIC_ACQUIRE, __ATOMIC_RELAXED))
				continue;
			f();
			if (__atomic_exchange_n(&o->state, 3, __ATOMIC_RELEASE) == 2)
				__anuvad_futex_wake(&o->state, INT_MAX, 0);
			return 0;
		}
		if (s == 1 && !__atomic_compare_exchange_n(&o->state, &s, 2, 0, __ATOMIC_RELAXED, __ATOMIC_RELAXED))
			continue;
		__anuvad_futex_wait(&o->state, 2, 0, 0);
	}
}

/* ---- __ulock_wait and __ulock_wake: the kernel waits libc++ and libdispatch use ---- */

#define UL_OPCODE_MASK 0xff
#define UL_COMPARE_AND_WAIT_SHARED 3
#define UL_UNFAIR_LOCK64_SHARED 4
#define UL_COMPARE_AND_WAIT64 5
#define UL_COMPARE_AND_WAIT64_SHARED 6
#define ULF_WAKE_ALL 0x100
#define ULF_NO_ERRNO 0x01000000

static int ulock_result(uint32_t op, int e)
{
	if (!e)
		return 0;
	if (op & ULF_NO_ERRNO)
		return -e;
	errno = e;
	return -1;
}

static int ulock_shared(uint32_t op)
{
	uint32_t k = op & UL_OPCODE_MASK;
	return k == UL_COMPARE_AND_WAIT_SHARED || k == UL_UNFAIR_LOCK64_SHARED || k == UL_COMPARE_AND_WAIT64_SHARED;
}

API int __ulock_wait2(uint32_t op, void *addr, uint64_t value, uint64_t timeout_ns, uint64_t value2)
{
	uint32_t k = op & UL_OPCODE_MASK;
	if (!addr)
		return ulock_result(op, EINVAL);
	/* A 64-bit wait waits on the low half (Linux futexes are 32 bits); callers recheck. */
	if ((k == UL_COMPARE_AND_WAIT64 || k == UL_COMPARE_AND_WAIT64_SHARED) &&
	    __atomic_load_n((uint64_t *)addr, __ATOMIC_ACQUIRE) != value)
		return 0;
	struct timespec ts, *rel = 0;
	if (timeout_ns) {
		ts.tv_sec = (long)(timeout_ns / 1000000000u);
		ts.tv_nsec = (long)(timeout_ns % 1000000000u);
		rel = &ts;
	}
	long r = __anuvad_futex_wait((int *)addr, (int)(uint32_t)value, rel, ulock_shared(op));
	if (r == -LINUX_ETIMEDOUT)
		return ulock_result(op, ETIMEDOUT);
	if (r == -LINUX_EINTR)
		return ulock_result(op, EINTR);
	return 0;
}

API int __ulock_wait(uint32_t op, void *addr, uint64_t value, uint32_t timeout_us)
{
	return __ulock_wait2(op, addr, value, (uint64_t)timeout_us * 1000u, 0);
}

API int __ulock_wake(uint32_t op, void *addr, uint64_t wake_value)
{
	long r = __anuvad_futex_wake((int *)addr, (op & ULF_WAKE_ALL) ? INT_MAX : 1, ulock_shared(op));
	return r > 0 ? 0 : ulock_result(op, ENOENT);
}

/* ---- os_unfair_lock, encoded as a Mac's libplatform encodes it: the word
 * holds the owner's Mach thread port (what mach_thread_self() and the
 * thread's TSD slot give), and bit 0 is cleared while others wait. Apple's
 * inline lock code (os/lock_private.h, which objc4 uses) takes and drops an
 * uncontended lock itself, writing the port, and calls these functions
 * only when it finds the lock contended; both sides must agree. ---- */

#define UNFAIR_NOWAITERS 1u

static uint32_t unfair_self(void) { return __anuvad_thread_port(__anuvad_self()->tid); }

/* The owner's port, whether or not others wait; 0 if unlocked. */
static uint32_t unfair_owner_of(uint32_t v) { return v ? v | UNFAIR_NOWAITERS : 0; }

API void os_unfair_lock_lock(os_unfair_lock_t l)
{
	uint32_t *w = &l->_os_unfair_lock_opaque;
	uint32_t me = unfair_self(), c = 0;
	if (__atomic_compare_exchange_n(w, &c, me, 0, __ATOMIC_ACQUIRE, __ATOMIC_RELAXED))
		return;
	for (;;) {
		if (c == 0) {
			/* Others may still be waiting: mark it so the unlock wakes one. */
			if (__atomic_compare_exchange_n(w, &c, me & ~UNFAIR_NOWAITERS, 0, __ATOMIC_ACQUIRE, __ATOMIC_RELAXED))
				return;
			continue;
		}
		if (unfair_owner_of(c) == me)
			crash("BUG IN CLIENT OF LIBPLATFORM: Trying to recursively lock an os_unfair_lock");
		if (c & UNFAIR_NOWAITERS) {
			if (!__atomic_compare_exchange_n(w, &c, c & ~UNFAIR_NOWAITERS, 0, __ATOMIC_RELAXED, __ATOMIC_RELAXED))
				continue;
			c &= ~UNFAIR_NOWAITERS;
		}
		__anuvad_futex_wait((int *)w, (int)c, 0, 0);
		c = __atomic_load_n(w, __ATOMIC_RELAXED);
	}
}

API void os_unfair_lock_lock_with_options(os_unfair_lock_t l, os_unfair_lock_options_t o) { os_unfair_lock_lock(l); }

API bool os_unfair_lock_trylock(os_unfair_lock_t l)
{
	uint32_t c = 0;
	return __atomic_compare_exchange_n(&l->_os_unfair_lock_opaque, &c, unfair_self(), 0,
					   __ATOMIC_ACQUIRE, __ATOMIC_RELAXED);
}

API void os_unfair_lock_unlock(os_unfair_lock_t l)
{
	uint32_t c = __atomic_exchange_n(&l->_os_unfair_lock_opaque, 0, __ATOMIC_RELEASE);
	if (unfair_owner_of(c) != unfair_self())
		crash("BUG IN CLIENT OF LIBPLATFORM: Unlock of an os_unfair_lock not owned by current thread");
	if (!(c & UNFAIR_NOWAITERS))
		__anuvad_futex_wake((int *)&l->_os_unfair_lock_opaque, 1, 0);
}

API void os_unfair_lock_assert_owner(const os_unfair_lock *l)
{
	if (unfair_owner_of(__atomic_load_n(&l->_os_unfair_lock_opaque, __ATOMIC_RELAXED)) != unfair_self())
		crash("BUG IN CLIENT OF LIBPLATFORM: os_unfair_lock is not owned by current thread");
}

API void os_unfair_lock_assert_not_owner(const os_unfair_lock *l)
{
	if (unfair_owner_of(__atomic_load_n(&l->_os_unfair_lock_opaque, __ATOMIC_RELAXED)) == unfair_self())
		crash("BUG IN CLIENT OF LIBPLATFORM: os_unfair_lock is owned by current thread");
}

/* ---- os_unfair_recursive_lock, as libplatform's (os/lock.c): the lock,
 * and how many more times its owner holds it ---- */

API bool os_unfair_recursive_lock_owned(os_unfair_recursive_lock_t l)
{
	return unfair_owner_of(__atomic_load_n(&l->ourl_lock._os_unfair_lock_opaque, __ATOMIC_RELAXED)) == unfair_self();
}

API void os_unfair_recursive_lock_lock_with_options(os_unfair_recursive_lock_t l, os_unfair_lock_options_t o)
{
	if (os_unfair_recursive_lock_owned(l)) {
		l->ourl_count++;
		return;
	}
	os_unfair_lock_lock(&l->ourl_lock);
}

API bool os_unfair_recursive_lock_trylock(os_unfair_recursive_lock_t l)
{
	if (os_unfair_lock_trylock(&l->ourl_lock))
		return true;
	if (os_unfair_recursive_lock_owned(l)) {
		l->ourl_count++;
		return true;
	}
	return false;
}

API void os_unfair_recursive_lock_unlock(os_unfair_recursive_lock_t l)
{
	if (l->ourl_count) {
		if (!os_unfair_recursive_lock_owned(l))
			crash("BUG IN CLIENT OF LIBPLATFORM: Unlock of an os_unfair_lock not owned by current thread");
		l->ourl_count--;
		return;
	}
	os_unfair_lock_unlock(&l->ourl_lock);
}

API bool os_unfair_recursive_lock_tryunlock4objc(os_unfair_recursive_lock_t l)
{
	if (!os_unfair_recursive_lock_owned(l))
		return false;
	os_unfair_recursive_lock_unlock(l);
	return true;
}

/* In a fork's child, whose one thread has a new id: the lock as the parent's
 * forking thread held it, now held by this one, or released. */
API void os_unfair_recursive_lock_unlock_forked_child(os_unfair_recursive_lock_t l)
{
	uint32_t *w = &l->ourl_lock._os_unfair_lock_opaque;
	if (__atomic_load_n(w, __ATOMIC_RELAXED) == 0)
		crash("BUG IN CLIENT OF LIBPLATFORM: Lock was not held");
	if (l->ourl_count) {
		l->ourl_count--;
		__atomic_store_n(w, unfair_self(), __ATOMIC_RELAXED);
	} else {
		__atomic_store_n(w, 0, __ATOMIC_RELAXED);
	}
}
