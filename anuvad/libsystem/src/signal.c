/* Signals as a Mac program sees them. Mac and Linux number most signals
 * differently, and lay out sigaction, siginfo_t, signal sets and the
 * context a handler gets differently. A program's handlers run through
 * deliver(), which Linux calls: it hands them the Mac's signal number, a
 * Mac siginfo_t and a Mac ucontext_t, and copies the registers back after,
 * so a handler that moves the pc or changes registers (a garbage
 * collector's, a JIT's) works as on a Mac.
 *
 * Anuvad's own pause signal (mach.c) is Linux's signal 64, which no Mac
 * signal number reaches. The crash report (crash.c) stays on the fault
 * signals until the program sets a handler there, and comes back with
 * SIG_DFL. */
#include "internal.h"
#include <signal.h>
#include <sys/ucontext.h>
#include <pthread.h>

/* ---- Numbers ---- */

/* Mac signal n as Linux numbers it. SIGEMT and SIGINFO, which Linux lacks,
 * take Linux's SIGSTKFLT and SIGPWR, which the Mac lacks. */
static const unsigned char to_linux[NSIG] = {
	[SIGHUP] = 1, [SIGINT] = 2, [SIGQUIT] = 3, [SIGILL] = 4, [SIGTRAP] = 5, [SIGABRT] = 6,
	[SIGEMT] = 16, [SIGFPE] = 8, [SIGKILL] = 9, [SIGBUS] = 7, [SIGSEGV] = 11, [SIGSYS] = 31,
	[SIGPIPE] = 13, [SIGALRM] = 14, [SIGTERM] = 15, [SIGURG] = 23, [SIGSTOP] = 19, [SIGTSTP] = 20,
	[SIGCONT] = 18, [SIGCHLD] = 17, [SIGTTIN] = 21, [SIGTTOU] = 22, [SIGIO] = 29, [SIGXCPU] = 24,
	[SIGXFSZ] = 25, [SIGVTALRM] = 26, [SIGPROF] = 27, [SIGWINCH] = 28, [SIGINFO] = 30,
	[SIGUSR1] = 10, [SIGUSR2] = 12,
};

int __anuvad_sig_to_linux(int sig) { return sig > 0 && sig < NSIG ? to_linux[sig] : 0; }

int __anuvad_sig_from_linux(int l)
{
	for (int s = 1; s < NSIG; s++)
		if (to_linux[s] == l)
			return s;
	return 0;
}

uint64_t __anuvad_sigset_to_linux(uint32_t set)
{
	uint64_t l = 0;
	for (int s = 1; s < NSIG; s++)
		if (set & (1u << (s - 1)))
			l |= 1ull << (to_linux[s] - 1);
	return l;
}

uint32_t __anuvad_sigset_from_linux(uint64_t l)
{
	uint32_t set = 0;
	for (int s = 1; s < NSIG; s++)
		if (l & (1ull << (to_linux[s] - 1)))
			set |= 1u << (s - 1);
	return set;
}

/* ---- Linux's structures ---- */

#define L_SA_NOCLDSTOP 0x1ul
#define L_SA_NOCLDWAIT 0x2ul
#define L_SA_SIGINFO 0x4ul
#define L_SA_RESTORER 0x04000000ul
#define L_SA_ONSTACK 0x08000000ul
#define L_SA_RESTART 0x10000000ul
#define L_SA_NODEFER 0x40000000ul
#define L_SA_RESETHAND 0x80000000ul
#define L_SIG_DFL 0
#define L_SIG_IGN 1
#define L_SI_USER 0
#define L_SI_KERNEL 0x80
#define L_SI_QUEUE (-1)
#define L_SI_TIMER (-2)
#define L_SI_MESGQ (-3)
#define L_SI_ASYNCIO (-4)
#define L_SI_TKILL (-6)
#define L_SS_ONSTACK 1
#define L_SS_DISABLE 2

struct l_sigaction {
	void *handler;
	unsigned long flags;
	void (*restorer)(void);
	uint64_t mask;
};

struct l_stack {
	void *sp;
	int flags;
	size_t size;
};

/* Linux's siginfo_t: three ints, then a union at 16 whose fields depend on
 * the signal and si_code. */
struct l_siginfo {
	int signo, errno_, code, pad;
	union {
		struct { int pid, uid; union sigval value; } kill;
		struct { int pid, uid, status; } chld;
		struct { void *addr; } fault;
		struct { long band; int fd; } poll;
		char bytes[112];
	} u;
};

#if defined(__x86_64__)
void __anuvad_sigreturn(void); /* crash.c */
#endif

/* ---- The program's handlers ---- */

struct action {
	void *handler;
	int flags;
	uint32_t mask;
	int known; /* set by sigaction, or read from the kernel */
};
static struct action actions[NSIG];
static int actions_lock;
static uint32_t interrupting; /* siginterrupt's signals */

static void deliver(int lsig, struct l_siginfo *li, void *luc);

/* A Linux si_code as the Mac's, for signal sig. */
static int mac_code(int sig, int c)
{
	switch (c) {
	case L_SI_USER:
	case L_SI_TKILL:
		return SI_USER;
	case L_SI_QUEUE:
		return SI_QUEUE;
	case L_SI_TIMER:
		return SI_TIMER;
	case L_SI_MESGQ:
		return SI_MESGQ;
	case L_SI_ASYNCIO:
		return SI_ASYNCIO;
	case L_SI_KERNEL:
		return 0;
	}
	if (c < 0)
		return 0;
	switch (sig) {
	case SIGILL: {
		static const unsigned char ill[] = {0, ILL_ILLOPC, ILL_ILLOPN, ILL_ILLADR, ILL_ILLTRP,
						    ILL_PRVOPC, ILL_PRVREG, ILL_COPROC, ILL_BADSTK};
		return c < (int)sizeof ill ? ill[c] : 0;
	}
	case SIGFPE: {
		static const unsigned char fpe[] = {0, FPE_INTDIV, FPE_INTOVF, FPE_FLTDIV, FPE_FLTOVF,
						    FPE_FLTUND, FPE_FLTRES, FPE_FLTINV, FPE_FLTSUB};
		return c < (int)sizeof fpe ? fpe[c] : 0;
	}
	case SIGSEGV:
		return c == 1 ? SEGV_MAPERR : SEGV_ACCERR;
	}
	return c; /* SIGBUS, SIGTRAP, SIGCHLD and SIGPOLL's codes are numbered alike */
}

static void mac_info(int sig, const struct l_siginfo *li, siginfo_t *si)
{
	memset(si, 0, sizeof *si);
	si->si_signo = sig;
	si->si_errno = li->errno_ ? __anuvad_errno(li->errno_) : 0;
	si->si_code = mac_code(sig, li->code);
	if (li->code <= 0) {
		si->si_pid = li->u.kill.pid;
		si->si_uid = (uid_t)li->u.kill.uid;
		si->si_value = li->u.kill.value;
		return;
	}
	switch (sig) {
	case SIGCHLD:
		si->si_pid = li->u.chld.pid;
		si->si_uid = (uid_t)li->u.chld.uid;
		/* A killed child's status is the signal, which the Mac numbers its way. */
		si->si_status = li->code == CLD_EXITED ? li->u.chld.status : __anuvad_sig_from_linux(li->u.chld.status);
		break;
	case SIGILL: case SIGFPE: case SIGSEGV: case SIGBUS: case SIGTRAP:
		si->si_addr = li->u.fault.addr;
		break;
	case SIGIO:
		si->si_band = li->u.poll.band;
		break;
	}
}

/* ---- The handler's context ---- */

/* Where the parts of the ucontext Linux hands a handler are. */
#define L_UC_STACK 16
#if defined(__aarch64__)
#define L_UC_SIGMASK 40
#define L_UC_FAULT 176 /* uc_mcontext: fault_address, x0-x30, sp, pc, pstate */
#define L_UC_REGS 184
#define L_UC_SP 432
#define L_UC_PC 440
#define L_UC_PSTATE 448
#define L_UC_RESERVED 464 /* records: FPSIMD state, ESR, ... ending with a zero magic */
#define L_FPSIMD_MAGIC 0x46508001u
#define L_ESR_MAGIC 0x45535201u
#define L_EXTRA_MAGIC 0x45585401u
#else
#define L_UC_SIGMASK 296
#define L_UC_GREGS 40 /* r8-r15, rdi, rsi, rbp, rbx, rdx, rax, rcx, rsp, rip, eflags, cs/gs/fs/ss, err, trapno, oldmask, cr2, fpstate */
#endif

#define AT(base, off, type) ((type *)((char *)(base) + (off)))

static void mac_stack(const struct l_stack *l, stack_t *m)
{
	m->ss_sp = l->sp;
	m->ss_size = l->size;
	m->ss_flags = (l->flags & L_SS_ONSTACK ? SS_ONSTACK : 0) | (l->flags & L_SS_DISABLE ? SS_DISABLE : 0);
}

#if defined(__aarch64__)
/* The FPSIMD and ESR records in the reserved area. */
static void *record(void *luc, uint32_t magic)
{
	char *p = AT(luc, L_UC_RESERVED, char), *end = p + 4096;
	while (p + 8 <= end) {
		uint32_t m = *(uint32_t *)p, size = *(uint32_t *)(p + 4);
		if (!m || size < 8)
			return 0;
		if (m == magic)
			return p;
		p += size;
	}
	return 0;
}
#endif

static void mac_context(void *luc, ucontext_t *uc, _STRUCT_MCONTEXT64 *mc)
{
	memset(uc, 0, sizeof *uc);
	memset(mc, 0, sizeof *mc);
	mac_stack(AT(luc, L_UC_STACK, struct l_stack), &uc->uc_stack);
	uc->uc_onstack = (uc->uc_stack.ss_flags & SS_ONSTACK) != 0;
	uc->uc_sigmask = __anuvad_sigset_from_linux(*AT(luc, L_UC_SIGMASK, uint64_t));
	uc->uc_mcsize = sizeof *mc;
	uc->uc_mcontext = mc;
#if defined(__aarch64__)
	uint64_t *x = AT(luc, L_UC_REGS, uint64_t);
	for (int i = 0; i < 29; i++)
		mc->__ss.__x[i] = x[i];
	mc->__ss.__fp = x[29];
	mc->__ss.__lr = x[30];
	mc->__ss.__sp = *AT(luc, L_UC_SP, uint64_t);
	mc->__ss.__pc = *AT(luc, L_UC_PC, uint64_t);
	mc->__ss.__cpsr = (uint32_t)*AT(luc, L_UC_PSTATE, uint64_t);
	mc->__es.__far = *AT(luc, L_UC_FAULT, uint64_t);
	char *esr = record(luc, L_ESR_MAGIC);
	if (esr)
		mc->__es.__esr = (uint32_t)*(uint64_t *)(esr + 8);
	char *fp = record(luc, L_FPSIMD_MAGIC);
	if (fp) {
		mc->__ns.__fpsr = *(uint32_t *)(fp + 8);
		mc->__ns.__fpcr = *(uint32_t *)(fp + 12);
		memcpy(mc->__ns.__v, fp + 16, sizeof mc->__ns.__v);
	}
#else
	uint64_t *g = AT(luc, L_UC_GREGS, uint64_t);
	mc->__ss.__r8 = g[0], mc->__ss.__r9 = g[1], mc->__ss.__r10 = g[2], mc->__ss.__r11 = g[3];
	mc->__ss.__r12 = g[4], mc->__ss.__r13 = g[5], mc->__ss.__r14 = g[6], mc->__ss.__r15 = g[7];
	mc->__ss.__rdi = g[8], mc->__ss.__rsi = g[9], mc->__ss.__rbp = g[10], mc->__ss.__rbx = g[11];
	mc->__ss.__rdx = g[12], mc->__ss.__rax = g[13], mc->__ss.__rcx = g[14], mc->__ss.__rsp = g[15];
	mc->__ss.__rip = g[16], mc->__ss.__rflags = g[17];
	uint16_t *seg = (uint16_t *)&g[18];
	mc->__ss.__cs = seg[0], mc->__ss.__gs = seg[1], mc->__ss.__fs = seg[2];
	mc->__es.__err = (uint32_t)g[19];
	mc->__es.__trapno = (uint16_t)g[20];
	mc->__es.__faultvaddr = g[22];
	/* After two reserved ints, the Mac's float state is FXSAVE's 512 bytes,
	 * which is what Linux's fpstate starts with. */
	void *fx = (void *)g[23];
	if (fx)
		memcpy(&mc->__fs.__fpu_fcw, fx, 512);
#endif
}

/* The registers and mask a handler may have changed, back into Linux's context. */
static void linux_context(const ucontext_t *uc, const _STRUCT_MCONTEXT64 *mc, void *luc)
{
	*AT(luc, L_UC_SIGMASK, uint64_t) = __anuvad_sigset_to_linux(uc->uc_sigmask);
#if defined(__aarch64__)
	uint64_t *x = AT(luc, L_UC_REGS, uint64_t);
	for (int i = 0; i < 29; i++)
		x[i] = mc->__ss.__x[i];
	x[29] = mc->__ss.__fp;
	x[30] = mc->__ss.__lr;
	*AT(luc, L_UC_SP, uint64_t) = mc->__ss.__sp;
	*AT(luc, L_UC_PC, uint64_t) = mc->__ss.__pc;
	/* Only the condition flags: the rest of PSTATE isn't the program's to change. */
	uint64_t *ps = AT(luc, L_UC_PSTATE, uint64_t);
	*ps = (*ps & ~0xf0000000ull) | (mc->__ss.__cpsr & 0xf0000000u);
	char *fp = record(luc, L_FPSIMD_MAGIC);
	if (fp) {
		*(uint32_t *)(fp + 8) = mc->__ns.__fpsr;
		*(uint32_t *)(fp + 12) = mc->__ns.__fpcr;
		memcpy(fp + 16, mc->__ns.__v, sizeof mc->__ns.__v);
	}
#else
	uint64_t *g = AT(luc, L_UC_GREGS, uint64_t);
	g[0] = mc->__ss.__r8, g[1] = mc->__ss.__r9, g[2] = mc->__ss.__r10, g[3] = mc->__ss.__r11;
	g[4] = mc->__ss.__r12, g[5] = mc->__ss.__r13, g[6] = mc->__ss.__r14, g[7] = mc->__ss.__r15;
	g[8] = mc->__ss.__rdi, g[9] = mc->__ss.__rsi, g[10] = mc->__ss.__rbp, g[11] = mc->__ss.__rbx;
	g[12] = mc->__ss.__rdx, g[13] = mc->__ss.__rax, g[14] = mc->__ss.__rcx, g[15] = mc->__ss.__rsp;
	g[16] = mc->__ss.__rip;
	/* The arithmetic flags, direction and trap; not IOPL or the like. */
	g[17] = (g[17] & ~0xdd5ull) | (mc->__ss.__rflags & 0xdd5);
	void *fx = (void *)g[23];
	if (fx)
		memcpy(fx, &mc->__fs.__fpu_fcw, 512);
#endif
}

/* ---- Installing ---- */

static long l_sigaction(int lsig, const struct l_sigaction *act, struct l_sigaction *old)
{
	return __sys4(SYS_rt_sigaction, lsig, act, old, 8);
}

/* What the kernel has for a signal no sigaction here has touched: Mac
 * programs start with SIG_DFL, or SIG_IGN if the parent ignored it. The
 * crash report counts as SIG_DFL. */
static void learn(int sig)
{
	struct action *a = &actions[sig];
	if (a->known)
		return;
	struct l_sigaction old;
	if (l_sigaction(to_linux[sig], 0, &old) == 0 && old.handler == (void *)L_SIG_IGN)
		a->handler = SIG_IGN;
	else
		a->handler = SIG_DFL;
	a->known = 1;
}

static int install(int sig, const struct sigaction *act)
{
	int lsig = to_linux[sig];
	void *h = (void *)act->sa_handler;
	if (h == (void *)SIG_DFL && __anuvad_crash_restore(lsig))
		return 0;
	struct l_sigaction la = {0};
	if (h == (void *)SIG_DFL)
		la.handler = (void *)L_SIG_DFL;
	else if (h == (void *)SIG_IGN)
		la.handler = (void *)L_SIG_IGN;
	else
		la.handler = (void *)deliver;
	int f = act->sa_flags;
	la.flags = L_SA_SIGINFO;
	if (f & SA_ONSTACK) la.flags |= L_SA_ONSTACK;
	if (f & SA_RESTART) la.flags |= L_SA_RESTART;
	if (f & SA_RESETHAND) la.flags |= L_SA_RESETHAND;
	if (f & SA_NODEFER) la.flags |= L_SA_NODEFER;
	if (f & SA_NOCLDSTOP) la.flags |= L_SA_NOCLDSTOP;
	if (f & SA_NOCLDWAIT) la.flags |= L_SA_NOCLDWAIT;
#if defined(__x86_64__)
	la.flags |= L_SA_RESTORER;
	la.restorer = __anuvad_sigreturn;
#endif
	la.mask = __anuvad_sigset_to_linux(act->sa_mask);
	long r = l_sigaction(lsig, &la, 0);
	if (r < 0) {
		errno = __anuvad_errno(-r);
		return -1;
	}
	return 0;
}

API int sigaction(int sig, const struct sigaction *restrict act, struct sigaction *restrict old)
{
	if (sig <= 0 || sig >= NSIG || (act && (sig == SIGKILL || sig == SIGSTOP))) {
		errno = EINVAL;
		return -1;
	}
	__anuvad_lock(&actions_lock);
	struct action *a = &actions[sig];
	learn(sig);
	if (old) {
		old->sa_handler = (void (*)(int))a->handler;
		old->sa_mask = a->mask;
		old->sa_flags = a->flags;
	}
	int r = 0;
	if (act) {
		/* The table first: a signal can come the moment Linux has the handler. */
		__atomic_store_n(&a->flags, act->sa_flags, __ATOMIC_RELAXED);
		__atomic_store_n(&a->mask, act->sa_mask, __ATOMIC_RELAXED);
		__atomic_store_n(&a->handler, (void *)act->sa_handler, __ATOMIC_RELEASE);
		r = install(sig, act);
	}
	__anuvad_unlock(&actions_lock);
	return r;
}

/* The signal Linux sent, for a Mac program's handler. */
static void deliver(int lsig, struct l_siginfo *li, void *luc)
{
	int sig = __anuvad_sig_from_linux(lsig);
	struct action *a = &actions[sig];
	void *h = __atomic_load_n(&a->handler, __ATOMIC_ACQUIRE);
	int flags = __atomic_load_n(&a->flags, __ATOMIC_RELAXED);
	if (!sig || h == (void *)SIG_IGN)
		return;
	if (h == (void *)SIG_DFL) {
		/* sigaction changed it as the signal came: take the default. */
		struct l_sigaction dfl = {0};
		l_sigaction(lsig, &dfl, 0);
		__sys3(SYS_tgkill, __sys0(SYS_getpid), __sys0(SYS_gettid), lsig);
		return;
	}
	if (flags & SA_RESETHAND)
		__atomic_store_n(&a->handler, (void *)SIG_DFL, __ATOMIC_RELAXED); /* Linux has reset its own */
	if (flags & SA_SIGINFO) {
		siginfo_t si;
		ucontext_t uc;
		_STRUCT_MCONTEXT64 mc;
		mac_info(sig, li, &si);
		mac_context(luc, &uc, &mc);
		((void (*)(int, siginfo_t *, void *))h)(sig, &si, &uc);
		linux_context(&uc, &mc, luc);
	} else {
		((void (*)(int))h)(sig);
	}
}

API void (*signal(int sig, void (*handler)(int)))(int)
{
	struct sigaction act = {0}, old;
	act.sa_handler = handler;
	if (sig > 0 && sig < NSIG && !(interrupting & (1u << (sig - 1))))
		act.sa_flags = SA_RESTART;
	if (sigaction(sig, &act, &old) < 0)
		return SIG_ERR;
	return old.sa_handler;
}

API int siginterrupt(int sig, int flag)
{
	struct sigaction act;
	if (sigaction(sig, 0, &act) < 0)
		return -1;
	if (flag) {
		__atomic_or_fetch(&interrupting, 1u << (sig - 1), __ATOMIC_RELAXED);
		act.sa_flags &= ~SA_RESTART;
	} else {
		__atomic_and_fetch(&interrupting, ~(1u << (sig - 1)), __ATOMIC_RELAXED);
		act.sa_flags |= SA_RESTART;
	}
	return sigaction(sig, &act, 0);
}

/* ---- Masks ---- */

static int linux_how(int how)
{
	switch (how) {
	case SIG_BLOCK: return 0;
	case SIG_UNBLOCK: return 1;
	case SIG_SETMASK: return 2;
	}
	return -1;
}

API int pthread_sigmask(int how, const sigset_t *restrict set, sigset_t *restrict old)
{
	uint64_t l, lold;
	int lhow = set ? linux_how(how) : 0;
	if (lhow < 0)
		return EINVAL;
	if (set)
		l = __anuvad_sigset_to_linux(*set);
	long r = __sys4(SYS_rt_sigprocmask, lhow, set ? &l : 0, &lold, 8);
	if (r < 0)
		return __anuvad_errno(-r);
	if (old)
		*old = __anuvad_sigset_from_linux(lold);
	return 0;
}

API int sigprocmask(int how, const sigset_t *restrict set, sigset_t *restrict old)
{
	int e = pthread_sigmask(how, set, old);
	if (e) {
		errno = e;
		return -1;
	}
	return 0;
}

API int sigsuspend(const sigset_t *mask)
{
	uint64_t l = __anuvad_sigset_to_linux(*mask);
	return (int)__anuvad_ret(__sys2(SYS_rt_sigsuspend, &l, 8));
}

API int sigpending(sigset_t *set)
{
	uint64_t l;
	long r = __anuvad_ret(__sys2(SYS_rt_sigpending, &l, 8));
	if (r == 0)
		*set = __anuvad_sigset_from_linux(l);
	return (int)r;
}

API int sigwait(const sigset_t *restrict set, int *restrict sig)
{
	uint64_t l = __anuvad_sigset_to_linux(*set);
	long r;
	do
		r = __sys4(SYS_rt_sigtimedwait, &l, 0, 0, 8);
	while (r == -4 /* EINTR */);
	if (r < 0)
		return __anuvad_errno(-r);
	*sig = __anuvad_sig_from_linux((int)r);
	return 0;
}

/* signal.h has these as macros too; programs that take their address, or
 * #undef them, call these. */
#undef sigemptyset
#undef sigfillset
#undef sigaddset
#undef sigdelset
#undef sigismember

API int sigemptyset(sigset_t *set) { *set = 0; return 0; }
API int sigfillset(sigset_t *set) { *set = ~(sigset_t)0; return 0; }

static int valid(int sig)
{
	if (sig > 0 && sig < NSIG)
		return 1;
	errno = EINVAL;
	return 0;
}

API int sigaddset(sigset_t *set, int sig) { if (!valid(sig)) return -1; *set |= 1u << (sig - 1); return 0; }
API int sigdelset(sigset_t *set, int sig) { if (!valid(sig)) return -1; *set &= ~(1u << (sig - 1)); return 0; }
API int sigismember(const sigset_t *set, int sig) { if (!valid(sig)) return -1; return (*set >> (sig - 1)) & 1; }

/* ---- Sending ---- */

API int kill(pid_t pid, int sig)
{
	if (sig < 0 || sig >= NSIG) {
		errno = EINVAL;
		return -1;
	}
	return (int)__anuvad_ret(__sys2(SYS_kill, pid, sig ? to_linux[sig] : 0));
}

API int killpg(pid_t pgrp, int sig)
{
	if (pgrp < 0) {
		errno = EINVAL;
		return -1;
	}
	return kill(-pgrp, sig);
}

API int pthread_kill(pthread_t th, int sig)
{
	if (sig < 0 || sig >= NSIG)
		return EINVAL;
	int tid = __atomic_load_n(&((struct anuvad_thread *)th)->tid, __ATOMIC_ACQUIRE);
	if (!tid)
		return ESRCH;
	long r = __sys3(SYS_tgkill, __sys0(SYS_getpid), tid, sig ? to_linux[sig] : 0);
	return r < 0 ? __anuvad_errno(-r) : 0;
}

API int raise(int sig)
{
	int e = pthread_kill(pthread_self(), sig);
	if (e) {
		errno = e;
		return -1;
	}
	return 0;
}

/* ---- The signal stack ---- */

API int sigaltstack(const stack_t *restrict ss, stack_t *restrict old)
{
	struct l_stack l, lold;
	if (ss) {
		if (ss->ss_flags & ~SS_DISABLE) {
			errno = EINVAL;
			return -1;
		}
		if (!(ss->ss_flags & SS_DISABLE) && ss->ss_size < MINSIGSTKSZ) {
			errno = ENOMEM;
			return -1;
		}
		l.sp = ss->ss_sp;
		l.size = ss->ss_size;
		l.flags = ss->ss_flags & SS_DISABLE ? L_SS_DISABLE : 0;
	}
	long r = __anuvad_ret(__sys2(SYS_sigaltstack, ss ? &l : 0, &lold));
	if (r == 0 && old)
		mac_stack(&lold, old);
	return (int)r;
}

/* ---- Names ---- */

API const char *const sys_signame[NSIG] = {
	"Signal 0", "hup", "int", "quit", "ill", "trap", "abrt", "emt", "fpe", "kill", "bus", "segv",
	"sys", "pipe", "alrm", "term", "urg", "stop", "tstp", "cont", "chld", "ttin", "ttou", "io",
	"xcpu", "xfsz", "vtalrm", "prof", "winch", "info", "usr1", "usr2",
};

API const char *const sys_siglist[NSIG] = {
	"Signal 0", "Hangup", "Interrupt", "Quit", "Illegal instruction", "Trace/BPT trap",
	"Abort trap", "EMT trap", "Floating point exception", "Killed", "Bus error",
	"Segmentation fault", "Bad system call", "Broken pipe", "Alarm clock", "Terminated",
	"Urgent I/O condition", "Suspended (signal)", "Suspended", "Continued", "Child exited",
	"Stopped (tty input)", "Stopped (tty output)", "I/O possible", "Cputime limit exceeded",
	"Filesize limit exceeded", "Virtual timer expired", "Profiling timer expired",
	"Window size changes", "Information request", "User defined signal 1",
	"User defined signal 2",
};

API char *strsignal(int sig)
{
	static char unknown[32];
	if (sig >= 0 && sig < NSIG)
		return (char *)sys_siglist[sig];
	snprintf(unknown, sizeof unknown, "Unknown signal: %d", sig);
	return unknown;
}

API void psignal(int sig, const char *s)
{
	const char *m = sig >= 0 && sig < NSIG ? sys_siglist[sig] : "Unknown signal";
	if (s && *s)
		fprintf(stderr, "%s: %s\n", s, m);
	else
		fprintf(stderr, "%s\n", m);
}
