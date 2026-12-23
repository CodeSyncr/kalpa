/* The Mach calls Mac libraries make of their own task: its port name, the
 * page size, allocating and remapping memory, and restartable ranges.
 * Linux has no Mach; each call here does for the program's own task what
 * xnu does, with Linux's calls. Another task's port isn't supported. */
#include "internal.h"
#include <kern/restartable.h>
#include <mach/mach.h>
#include <mach/mach_vm.h>
#include <mach/vm_statistics.h>

/* The task's port name, as a Mac's bootstrap gives it. Anuvad's Mach calls
 * take it for the program's own task. */
API mach_port_t mach_task_self_ = 0x203;

#if defined(__aarch64__)
#define MAC_PAGE_SHIFT 14
#else
#define MAC_PAGE_SHIFT 12
#endif
API vm_size_t vm_page_size = (vm_size_t)1 << MAC_PAGE_SHIFT;
API vm_size_t vm_page_mask = ((vm_size_t)1 << MAC_PAGE_SHIFT) - 1;
API int vm_page_shift = MAC_PAGE_SHIFT;
API vm_size_t vm_kernel_page_size = (vm_size_t)1 << MAC_PAGE_SHIFT;
API vm_size_t vm_kernel_page_mask = ((vm_size_t)1 << MAC_PAGE_SHIFT) - 1;
API int vm_kernel_page_shift = MAC_PAGE_SHIFT;

/* Linux's numbers. */
#define L_PROT_READ 1
#define L_PROT_WRITE 2
#define L_PROT_EXEC 4
#define L_MAP_PRIVATE 0x02
#define L_MAP_FIXED 0x10
#define L_MAP_ANONYMOUS 0x20
#define L_MAP_FIXED_NOREPLACE 0x100000
#define L_ENOMEM 12
#define L_EEXIST 17

static int own(vm_map_t task) { return task == mach_task_self_; }

static long l_mmap(uintptr_t at, size_t len, int prot, int flags)
{
	return __sys6(SYS_mmap, (long)at, (long)len, prot, flags, -1, 0);
}
static int failed(long r) { return r < 0 && r > -4096; }

/* Zero-filled read-write pages, at *addr (VM_FLAGS_FIXED, replacing what's
 * there with VM_FLAGS_OVERWRITE) or wherever there's room (VM_FLAGS_ANYWHERE),
 * there at a multiple of align: a Mac page or more, a power of two. */
static kern_return_t allocate_aligned(uintptr_t *addr, size_t size, size_t align, int flags)
{
	if (size == 0) {
		if (flags & VM_FLAGS_ANYWHERE)
			*addr = 0;
		return KERN_SUCCESS;
	}
	size_t len = (size + vm_page_mask) & ~vm_page_mask;
	if (len < size)
		return KERN_INVALID_ARGUMENT;
	long r;
	if (flags & VM_FLAGS_ANYWHERE) {
		/* Linux's pages are 4 KiB: map align more and trim. */
		if (len + align < len)
			return KERN_NO_SPACE;
		r = l_mmap(0, len + align, L_PROT_READ | L_PROT_WRITE, L_MAP_PRIVATE | L_MAP_ANONYMOUS);
		if (failed(r))
			return KERN_NO_SPACE;
		uintptr_t a = (uintptr_t)r, at = (a + align - 1) & ~(uintptr_t)(align - 1);
		if (at > a)
			__sys2(SYS_munmap, a, at - a);
		if (a + align > at)
			__sys2(SYS_munmap, at + len, a + align - at);
		*addr = at;
		return KERN_SUCCESS;
	}
	if (*addr & (align - 1))
		return KERN_INVALID_ADDRESS;
	int f = L_MAP_PRIVATE | L_MAP_ANONYMOUS | ((flags & VM_FLAGS_OVERWRITE) ? L_MAP_FIXED : L_MAP_FIXED_NOREPLACE);
	r = l_mmap(*addr, len, L_PROT_READ | L_PROT_WRITE, f);
	if (r == -L_EEXIST)
		return KERN_NO_SPACE;
	if (failed(r))
		return r == -L_ENOMEM ? KERN_RESOURCE_SHORTAGE : KERN_INVALID_ADDRESS;
	return KERN_SUCCESS;
}

static kern_return_t allocate(uintptr_t *addr, size_t size, int flags)
{
	return allocate_aligned(addr, size, vm_page_size, flags);
}

API kern_return_t vm_allocate(vm_map_t task, vm_address_t *addr, vm_size_t size, int flags)
{
	if (!own(task))
		return KERN_INVALID_ARGUMENT;
	uintptr_t a = *addr;
	kern_return_t kr = allocate(&a, size, flags);
	if (kr == KERN_SUCCESS)
		*addr = a;
	return kr;
}

API kern_return_t mach_vm_allocate(vm_map_t task, mach_vm_address_t *addr, mach_vm_size_t size, int flags)
{
	if (!own(task))
		return KERN_INVALID_ARGUMENT;
	uintptr_t a = (uintptr_t)*addr;
	kern_return_t kr = allocate(&a, (size_t)size, flags);
	if (kr == KERN_SUCCESS)
		*addr = a;
	return kr;
}

static int l_prot(vm_prot_t p);

/* mach_vm_map for fresh zero-filled memory, with no memory object, as
 * libdispatch's allocator asks for it: the address has mask's bits clear. */
API kern_return_t mach_vm_map(vm_map_t task, mach_vm_address_t *addr, mach_vm_size_t size, mach_vm_offset_t mask,
			      int flags, mem_entry_name_port_t object, memory_object_offset_t offset, boolean_t copy,
			      vm_prot_t cur, vm_prot_t max, vm_inherit_t inherit)
{
	(void)offset, (void)copy, (void)max, (void)inherit;
	if (!own(task))
		return KERN_INVALID_ARGUMENT;
	if (object != MACH_PORT_NULL)
		return KERN_NOT_SUPPORTED;
	size_t align = vm_page_size;
	while (align - 1 < (size_t)mask && align)
		align <<= 1;
	if (!align)
		return KERN_INVALID_ARGUMENT;
	uintptr_t a = (uintptr_t)*addr;
	kern_return_t kr = allocate_aligned(&a, (size_t)size, align, flags);
	if (kr != KERN_SUCCESS)
		return kr;
	if ((cur & VM_PROT_ALL) != (VM_PROT_READ | VM_PROT_WRITE) && size)
		__sys3(SYS_mprotect, a, ((size_t)size + vm_page_mask) & ~vm_page_mask, l_prot(cur));
	*addr = a;
	return KERN_SUCCESS;
}

/* Memory entries are Mach ports a task hands others to share memory with
 * them: none yet. */
API kern_return_t mach_make_memory_entry_64(vm_map_t task, memory_object_size_t *size, memory_object_offset_t offset,
					    vm_prot_t permission, mach_port_t *object_handle, mem_entry_name_port_t parent)
{
	(void)task, (void)size, (void)offset, (void)permission, (void)parent;
	*object_handle = MACH_PORT_NULL;
	return KERN_NOT_SUPPORTED;
}

static kern_return_t deallocate(uintptr_t addr, size_t size)
{
	uintptr_t lo = addr & ~vm_page_mask, hi = (addr + size + vm_page_mask) & ~vm_page_mask;
	if (size == 0)
		return KERN_SUCCESS;
	if (hi < lo)
		return KERN_INVALID_ARGUMENT;
	return failed(__sys2(SYS_munmap, lo, hi - lo)) ? KERN_INVALID_ADDRESS : KERN_SUCCESS;
}

API kern_return_t vm_deallocate(vm_map_t task, vm_address_t addr, vm_size_t size)
{
	return own(task) ? deallocate(addr, size) : KERN_INVALID_ARGUMENT;
}

API kern_return_t mach_vm_deallocate(vm_map_t task, mach_vm_address_t addr, mach_vm_size_t size)
{
	return own(task) ? deallocate((uintptr_t)addr, (size_t)size) : KERN_INVALID_ARGUMENT;
}

static int l_prot(vm_prot_t p)
{
	return (p & VM_PROT_READ ? L_PROT_READ : 0) | (p & VM_PROT_WRITE ? L_PROT_WRITE : 0) |
	       (p & VM_PROT_EXECUTE ? L_PROT_EXEC : 0);
}

API kern_return_t vm_protect(vm_map_t task, vm_address_t addr, vm_size_t size, boolean_t set_max, vm_prot_t prot)
{
	if (!own(task))
		return KERN_INVALID_ARGUMENT;
	if (set_max)
		return KERN_SUCCESS; /* Linux keeps no maximum protection. */
	uintptr_t lo = addr & ~vm_page_mask, hi = (addr + size + vm_page_mask) & ~vm_page_mask;
	return failed(__sys3(SYS_mprotect, lo, hi - lo, l_prot(prot))) ? KERN_PROTECTION_FAILURE : KERN_SUCCESS;
}

API kern_return_t mach_vm_protect(vm_map_t task, mach_vm_address_t addr, mach_vm_size_t size, boolean_t set_max,
				  vm_prot_t prot)
{
	return vm_protect(task, (vm_address_t)addr, (vm_size_t)size, set_max, prot);
}

/* The protection of the mapping at addr, from /proc/self/maps; -1 if none. */
static int protection_at(uintptr_t addr)
{
	int fd = (int)__sys4(SYS_openat, -100, "/proc/self/maps", O_RDONLY | O_CLOEXEC, 0);
	if (fd < 0)
		return -1;
	char buf[4096], line[256];
	size_t n = 0;
	int prot = -1;
	long got;
	while (prot < 0 && (got = __sys3(SYS_read, fd, buf, sizeof buf)) > 0) {
		for (long i = 0; i < got && prot < 0; i++) {
			if (buf[i] != '\n') {
				if (n < sizeof line - 1)
					line[n++] = buf[i];
				continue;
			}
			line[n] = 0;
			n = 0;
			/* "lo-hi rwxp ..." */
			char *p = line;
			uintptr_t lo = (uintptr_t)strtoull(p, &p, 16), hi = 0;
			if (*p == '-')
				hi = (uintptr_t)strtoull(p + 1, &p, 16);
			if (addr >= lo && addr < hi && p[0] == ' ')
				prot = (p[1] == 'r' ? VM_PROT_READ : 0) | (p[2] == 'w' ? VM_PROT_WRITE : 0) |
				       (p[3] == 'x' ? VM_PROT_EXECUTE : 0);
		}
	}
	__sys1(SYS_close, fd);
	return prot;
}

/* What libobjc does with it: a copy of another range of its own task
 * (copy TRUE), with the source's protection. Sharing the pages (copy
 * FALSE) isn't supported. */
static kern_return_t remap(uintptr_t *dest, size_t size, uintptr_t mask, int flags, uintptr_t src, boolean_t copy,
			   vm_prot_t *cur, vm_prot_t *max)
{
	if (!copy)
		return KERN_NOT_SUPPORTED;
	if ((src & vm_page_mask) || size == 0)
		return KERN_INVALID_ARGUMENT;
	int prot = protection_at(src);
	if (prot < 0)
		return KERN_INVALID_ADDRESS;
	size_t len = (size + vm_page_mask) & ~vm_page_mask;
	uintptr_t at = *dest;
	kern_return_t kr = allocate(&at, len, flags & (VM_FLAGS_ANYWHERE | VM_FLAGS_OVERWRITE));
	if (kr != KERN_SUCCESS)
		return kr;
	memcpy((void *)at, (const void *)src, len);
	if (failed(__sys3(SYS_mprotect, at, len, l_prot(prot)))) {
		deallocate(at, len);
		return KERN_PROTECTION_FAILURE;
	}
	*dest = at;
	*cur = prot;
	*max = VM_PROT_ALL;
	return KERN_SUCCESS;
}

API kern_return_t vm_remap(vm_map_t task, vm_address_t *dest, vm_size_t size, vm_address_t mask, int flags,
			   vm_map_t src_task, vm_address_t src, boolean_t copy, vm_prot_t *cur, vm_prot_t *max,
			   vm_inherit_t inherit)
{
	if (!own(task) || !own(src_task))
		return KERN_INVALID_ARGUMENT;
	uintptr_t d = *dest;
	kern_return_t kr = remap(&d, size, mask, flags, src, copy, cur, max);
	if (kr == KERN_SUCCESS)
		*dest = d;
	return kr;
}

API kern_return_t mach_vm_remap(vm_map_t task, mach_vm_address_t *dest, mach_vm_size_t size, mach_vm_offset_t mask,
				int flags, vm_map_t src_task, mach_vm_address_t src, boolean_t copy, vm_prot_t *cur,
				vm_prot_t *max, vm_inherit_t inherit)
{
	if (!own(task) || !own(src_task))
		return KERN_INVALID_ARGUMENT;
	uintptr_t d = (uintptr_t)*dest;
	kern_return_t kr = remap(&d, (size_t)size, (uintptr_t)mask, flags, (uintptr_t)src, copy, cur, max);
	if (kr == KERN_SUCCESS)
		*dest = d;
	return kr;
}

/* ---- Restartable ranges ----
 *
 * A thread that's interrupted strictly inside a registered range resumes
 * at its recovery point; synchronize returns once every other thread has
 * been interrupted. xnu does this when it preempts a thread. Linux can't,
 * so synchronize sends each other thread Anuvad's restart signal, whose
 * handler moves a thread found inside a range to its recovery point.
 * The handler runs with SA_RESTART, so system calls carry on, except those
 * Linux always ends with EINTR (nanosleep, poll, select and a few more).
 * A Mac's threads never see the pause, so Anuvad's versions of those carry
 * on when it was the pause that ended them: the handler counts each one in
 * the thread's pauses. */

#define L_SIG_RESTART 64 /* Linux's last real-time signal; a Mac has none. */
#define L_SA_SIGINFO 0x4ul
#define L_SA_RESTART 0x10000000ul
#define L_SA_RESTORER 0x04000000ul
#define L_ESRCH 3

#if defined(__aarch64__)
#define L_SYS_getdents64 61
#else
#define L_SYS_getdents64 217
void __anuvad_sigreturn(void);
#endif

static task_restartable_range_t ranges[64];
static uint32_t nranges;

/* The threads that have taken this round's signal. A buffer outgrown is
 * kept, not freed: a late handler may still write to it. */
static int *acked, *ack_buf;
static int acked_cap, acked_n, ack_size;
static int sync_lock;

static void restart(int sig, void *info, void *uc)
{
	/* For the calls Linux ends early when a handler runs (nanosleep). */
	__atomic_fetch_add(&__anuvad_self()->pauses, 1, __ATOMIC_RELAXED);
	uint64_t *pc = (uint64_t *)((char *)uc + ANUVAD_UC_PC);
	uint32_t l = 0, r = nranges;
	while (l < r) {
		uint32_t i = (l + r) / 2;
		uint64_t at = ranges[i].location;
		if (*pc <= at)
			r = i;
		else if (at + ranges[i].length <= *pc)
			l = i + 1;
		else {
			*pc = at + ranges[i].recovery_offs;
			break;
		}
	}
	int k = __atomic_fetch_add(&acked_n, 1, __ATOMIC_ACQ_REL);
	int *a = __atomic_load_n(&acked, __ATOMIC_ACQUIRE);
	if (k < __atomic_load_n(&acked_cap, __ATOMIC_ACQUIRE))
		__atomic_store_n(&a[k], (int)__sys0(SYS_gettid), __ATOMIC_RELEASE);
}

static int by_location(const void *a, const void *b)
{
	const task_restartable_range_t *x = a, *y = b;
	return x->location < y->location ? -1 : x->location > y->location;
}

API kern_return_t task_restartable_ranges_register(task_t task, task_restartable_range_array_t in,
						   mach_msg_type_number_t count)
{
	if (!own(task))
		return KERN_FAILURE;
	if (count == 0 || count > 64)
		return KERN_INVALID_ARGUMENT;
	task_restartable_range_t r[64];
	memcpy(r, in, count * sizeof *r);
	qsort(r, count, sizeof *r, by_location);
	for (uint32_t i = 0; i < count; i++) {
		uint64_t end = r[i].location + r[i].length;
		if (r[i].length > TASK_RESTARTABLE_OFFSET_MAX || r[i].recovery_offs > TASK_RESTARTABLE_OFFSET_MAX ||
		    r[i].flags || end < r[i].location || r[i].location + r[i].recovery_offs < r[i].location ||
		    (i + 1 < count && end > r[i + 1].location))
			return KERN_INVALID_ARGUMENT;
	}
	/* As a release kernel: once, and before the task has more threads. */
	if (__anuvad_live_threads() > 1 || nranges)
		return KERN_NOT_SUPPORTED;
	memcpy(ranges, r, count * sizeof *r);
	__atomic_store_n(&nranges, count, __ATOMIC_RELEASE);

	struct {
		void (*handler)(int, void *, void *);
		unsigned long flags;
		void (*restorer)(void);
		uint64_t mask;
	} sa = {restart, L_SA_SIGINFO | L_SA_RESTART, 0, 0};
#if defined(__x86_64__)
	sa.flags |= L_SA_RESTORER;
	sa.restorer = __anuvad_sigreturn;
#endif
	if (failed(__sys4(SYS_rt_sigaction, L_SIG_RESTART, &sa, 0, 8)))
		return KERN_RESOURCE_SHORTAGE;
	return KERN_SUCCESS;
}

/* The other threads' ids, from /proc/self/task; their count, or -1. */
static int other_threads(int **out)
{
	int fd = (int)__sys4(SYS_openat, -100, "/proc/self/task", O_RDONLY | O_DIRECTORY | O_CLOEXEC, 0);
	if (fd < 0)
		return -1;
	int self = (int)__sys0(SYS_gettid), n = 0, cap = 0, *tids = 0;
	char buf[4096];
	long got;
	while ((got = __sys3(L_SYS_getdents64, fd, buf, sizeof buf)) > 0) {
		for (long off = 0; off < got;) {
			unsigned short reclen = *(unsigned short *)(buf + off + 16);
			const char *name = buf + off + 19;
			off += reclen;
			if (name[0] < '0' || name[0] > '9')
				continue;
			int tid = atoi(name);
			if (tid == self)
				continue;
			if (n == cap) {
				int *t = realloc(tids, (size_t)(cap = cap ? cap * 2 : 16) * sizeof *t);
				if (!t) {
					free(tids);
					__sys1(SYS_close, fd);
					return -1;
				}
				tids = t;
			}
			tids[n++] = tid;
		}
	}
	__sys1(SYS_close, fd);
	*out = tids;
	return n;
}

API kern_return_t task_restartable_ranges_synchronize(task_t task)
{
	if (!own(task))
		return KERN_FAILURE;
	if (!__atomic_load_n(&nranges, __ATOMIC_ACQUIRE) || __anuvad_live_threads() == 1)
		return KERN_SUCCESS;
	__anuvad_lock(&sync_lock);
	int *tids;
	int n = other_threads(&tids);
	if (n < 0) {
		__anuvad_unlock(&sync_lock);
		return KERN_RESOURCE_SHORTAGE;
	}
	/* Room for a few late answers from threads signalled twice. */
	int cap = n * 4 + 16;
	__atomic_store_n(&acked_cap, 0, __ATOMIC_RELEASE);
	if (cap > ack_size) {
		int *b = malloc((size_t)cap * sizeof *b);
		if (!b) {
			free(tids);
			__anuvad_unlock(&sync_lock);
			return KERN_RESOURCE_SHORTAGE;
		}
		ack_buf = b;
		ack_size = cap;
	}
	int *ack = ack_buf;
	for (int k = 0; k < cap; k++)
		__atomic_store_n(&ack[k], 0, __ATOMIC_RELAXED);
	__atomic_store_n(&acked, ack, __ATOMIC_RELEASE);
	__atomic_store_n(&acked_n, 0, __ATOMIC_RELEASE);
	__atomic_store_n(&acked_cap, cap, __ATOMIC_RELEASE);

	long pid = __sys0(SYS_getpid);
	for (int i = 0; i < n; i++)
		if (__sys3(SYS_tgkill, pid, tids[i], L_SIG_RESTART) == -L_ESRCH)
			tids[i] = 0; /* it has ended */
	/* Wait for each thread's answer, or its end. One that hasn't answered
	 * after a while is signalled again: its id may be a new thread's. */
	for (int round = 0, left = n; left > 0; round++) {
		left = 0;
		int seen = __atomic_load_n(&acked_n, __ATOMIC_ACQUIRE);
		if (seen > cap)
			seen = cap;
		for (int i = 0; i < n; i++) {
			if (!tids[i])
				continue;
			int done = 0;
			for (int k = 0; k < seen && !done; k++)
				done = __atomic_load_n(&ack[k], __ATOMIC_ACQUIRE) == tids[i];
			if (done || __sys3(SYS_tgkill, pid, tids[i], 0) == -L_ESRCH) {
				tids[i] = 0;
				continue;
			}
			left++;
			if (round % 200 == 199 && __atomic_load_n(&acked_n, __ATOMIC_ACQUIRE) < cap)
				__sys3(SYS_tgkill, pid, tids[i], L_SIG_RESTART);
		}
		if (left) {
			struct timespec ts = {0, 50 * 1000};
			__sys2(SYS_nanosleep, &ts, 0);
		}
	}
	/* Answers still to come write nowhere. */
	__atomic_store_n(&acked_cap, 0, __ATOMIC_RELEASE);
	__atomic_store_n(&acked_n, cap, __ATOMIC_RELEASE);
	free(tids);
	__anuvad_unlock(&sync_lock);
	return KERN_SUCCESS;
}

/* ---- Errors ---- */

/* xnu's mach_error (libsyscall/mach/mach_error.c, built into libSystem)
 * writes through this. */
__attribute__((visibility("hidden"))) int fprintf_stderr(const char *format, ...)
{
	va_list ap;
	va_start(ap, format);
	int r = vfprintf(stderr, format, ap);
	va_end(ap);
	return r;
}

/* ...and builds its message with this, as libsyscall's string.c does. */
__attribute__((visibility("hidden"))) int _mach_snprintf(char *buf, int len, const char *format, ...)
{
	va_list ap;
	va_start(ap, format);
	int r = vsnprintf(buf, len < 0 ? 0 : (size_t)len, format, ap);
	va_end(ap);
	return r;
}
