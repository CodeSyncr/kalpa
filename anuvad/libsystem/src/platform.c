/* libsystem_platform's and libcompiler_rt's small pieces that aren't in
 * LLVM's compiler-rt: OSSpinLock, the cache-flush calls, and the stack
 * probe the compiler calls before a big stack frame. */
#include "internal.h"
#include <libkern/OSCacheControl.h>
#include <libkern/OSSpinLockDeprecated.h>

/* ---- OSSpinLock (0 free), long deprecated but still used ---- */

API bool OSSpinLockTry(volatile OSSpinLock *l)
{
	return __atomic_exchange_n(l, 1, __ATOMIC_ACQUIRE) == 0;
}

API void OSSpinLockLock(volatile OSSpinLock *l)
{
	for (int spins = 0; __atomic_exchange_n(l, 1, __ATOMIC_ACQUIRE); spins++)
		if (spins > 100)
			__sys0(SYS_sched_yield);
}

API void OSSpinLockUnlock(volatile OSSpinLock *l) { __atomic_store_n(l, 0, __ATOMIC_RELEASE); }

/* ---- Making new code visible to the processor (JITs, trampolines) ---- */

API void sys_dcache_flush(void *start, size_t len)
{
#if defined(__aarch64__)
	uint64_t ctr;
	__asm__ volatile("mrs %0, ctr_el0" : "=r"(ctr));
	uintptr_t line = 4u << ((ctr >> 16) & 15), a = (uintptr_t)start & ~(line - 1);
	for (; a < (uintptr_t)start + len; a += line)
		__asm__ volatile("dc cvau, %0" ::"r"(a) : "memory");
	__asm__ volatile("dsb ish" ::: "memory");
#endif
}

API void sys_icache_invalidate(void *start, size_t len)
{
#if defined(__aarch64__)
	uint64_t ctr;
	__asm__ volatile("mrs %0, ctr_el0" : "=r"(ctr));
	sys_dcache_flush(start, len);
	uintptr_t line = 4u << (ctr & 15), a = (uintptr_t)start & ~(line - 1);
	for (; a < (uintptr_t)start + len; a += line)
		__asm__ volatile("ic ivau, %0" ::"r"(a) : "memory");
	__asm__ volatile("dsb ish\n\tisb" ::: "memory");
#endif
}

/* ---- ___chkstk_darwin: touches each page of a big stack frame in order
 * from the top, so a guard page is hit rather than jumped over. Compilers
 * call it before moving the stack pointer: arm64 ones by this name (from
 * libcompiler_rt) with the size in x9, x86_64 ones as ____chkstk_darwin
 * (libsystem_pthread's, with thread_chkstk_darwin) with the size in rax,
 * in bytes. macOS exports all three names for both CPUs. These keep every
 * register but arm64's x16 and x17, which any call may change. ---- */

#if defined(__aarch64__)
__asm__(".text\n"
	".globl ___chkstk_darwin\n"
	".globl ____chkstk_darwin\n"
	".globl _thread_chkstk_darwin\n"
	".p2align 2\n"
	"___chkstk_darwin:\n"
	"____chkstk_darwin:\n"
	"_thread_chkstk_darwin:\n"
	"	mov x16, x9\n"
	"	mov x17, sp\n"
	"1:	cmp x16, #4096\n"
	"	b.lo 2f\n"
	"	sub x17, x17, #4096\n"
	"	ldr xzr, [x17]\n"
	"	sub x16, x16, #4096\n"
	"	b 1b\n"
	"2:	sub x17, x17, x16\n"
	"	ldr xzr, [x17]\n"
	"	ret\n");
#else
__asm__(".text\n"
	".globl ___chkstk_darwin\n"
	".globl ____chkstk_darwin\n"
	".globl _thread_chkstk_darwin\n"
	"___chkstk_darwin:\n"
	"____chkstk_darwin:\n"
	"_thread_chkstk_darwin:\n"
	"	pushq %rcx\n"
	"	pushq %rax\n"
	"	leaq 24(%rsp), %rcx\n" /* the caller's stack pointer */
	"1:	cmpq $4096, %rax\n"
	"	jb 2f\n"
	"	subq $4096, %rcx\n"
	"	testq %rcx, (%rcx)\n"
	"	subq $4096, %rax\n"
	"	jmp 1b\n"
	"2:	subq %rax, %rcx\n"
	"	testq %rcx, (%rcx)\n"
	"	popq %rax\n"
	"	popq %rcx\n"
	"	ret\n");
#endif
