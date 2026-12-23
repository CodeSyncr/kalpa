/* When a Mac program crashes, say where, as a much shorter macOS crash
 * report: the signal, the address it touched, and a backtrace of images,
 * offsets and symbols. The program then dies of the same signal.
 *
 * This talks to the kernel directly. A handler the program installs with
 * sigaction (signal.c) replaces this, and SIG_DFL puts it back. */
#include "internal.h"
#include <dlfcn.h>

/* Linux's numbers and structures. */
enum { L_SIGILL = 4, L_SIGTRAP = 5, L_SIGBUS = 7, L_SIGFPE = 8, L_SIGSEGV = 11 };
#define L_SA_SIGINFO 0x4ul
#define L_SA_ONSTACK 0x08000000ul
#define L_SA_RESTORER 0x04000000ul
#define L_SA_RESETHAND 0x80000000ul

#if defined(__aarch64__)
#define L_SYS_sigaltstack 132
#else
#define L_SYS_sigaltstack 131
#endif

struct l_sigaction {
	void (*handler)(int, void *, void *);
	unsigned long flags;
	void (*restorer)(void);
	uint64_t mask;
};

struct l_stack {
	void *sp;
	int flags;
	size_t size;
};

#if defined(__x86_64__)
/* x86_64 returns from a handler through a restorer that calls rt_sigreturn. */
void __anuvad_sigreturn(void);
__asm__(".text\n"
	".private_extern ___anuvad_sigreturn\n"
	"___anuvad_sigreturn:\n"
	"	movl $15, %eax\n"
	"	syscall\n");
#endif

#define UC_PC ANUVAD_UC_PC
#define UC_FP ANUVAD_UC_FP

/* ---- Text without malloc ---- */

struct line {
	char b[512];
	size_t n;
};

static void add(struct line *l, const char *s)
{
	while (*s && l->n < sizeof l->b - 1)
		l->b[l->n++] = *s++;
}

static void add_hex(struct line *l, uint64_t v, int width)
{
	char t[17];
	int n = 0;
	do {
		t[n++] = "0123456789abcdef"[v & 15];
		v >>= 4;
	} while (v || n < width);
	add(l, "0x");
	while (n--) {
		char c[2] = {t[n], 0};
		add(l, c);
	}
}

static void flush(struct line *l)
{
	__sys3(SYS_write, 2, l->b, l->n);
	l->n = 0;
}

static const char *base_name(const char *p)
{
	const char *s = p;
	for (; *p; p++)
		if (*p == '/')
			s = p + 1;
	return s;
}

/* "  3  libfoo.dylib  0x...  name + 12" */
static void frame(int i, uint64_t pc)
{
	struct line l = {.n = 0};
	char num[4] = {' ', (char)('0' + i / 10), (char)('0' + i % 10), 0};
	add(&l, num);
	add(&l, "  ");
	Dl_info info;
	if (dladdr((void *)pc, &info) && info.dli_fname) {
		add(&l, base_name(info.dli_fname));
		add(&l, "  ");
		add_hex(&l, pc, 16);
		if (info.dli_sname) {
			add(&l, "  ");
			add(&l, info.dli_sname);
			add(&l, " + ");
			add_hex(&l, pc - (uint64_t)info.dli_saddr, 0);
		} else {
			add(&l, "  ");
			add(&l, base_name(info.dli_fname));
			add(&l, " + ");
			add_hex(&l, pc - (uint64_t)info.dli_fbase, 0);
		}
	} else {
		add(&l, "???  ");
		add_hex(&l, pc, 16);
	}
	add(&l, "\n");
	flush(&l);
}

static void crashed(int sig, void *info, void *uc)
{
	const char *what = sig == L_SIGSEGV ? "EXC_BAD_ACCESS (SIGSEGV)"
			   : sig == L_SIGBUS ? "EXC_BAD_ACCESS (SIGBUS)"
			   : sig == L_SIGILL ? "EXC_BAD_INSTRUCTION (SIGILL)"
			   : sig == L_SIGFPE ? "EXC_ARITHMETIC (SIGFPE)"
					     : "EXC_BREAKPOINT (SIGTRAP)";
	struct line l = {.n = 0};
	add(&l, "anuvad: the program crashed: ");
	add(&l, what);
	if (sig == L_SIGSEGV || sig == L_SIGBUS) {
		add(&l, " at ");
		add_hex(&l, *(uint64_t *)((char *)info + 16), 0); /* si_addr */
	}
	add(&l, "\n");
	flush(&l);
	/* The faulting instruction, then the callers along the frame-pointer chain. */
	uint64_t pc = *(uint64_t *)((char *)uc + UC_PC);
	uint64_t *fp = (uint64_t *)*(uint64_t *)((char *)uc + UC_FP);
	frame(0, pc);
	for (int i = 1; i < 24 && fp && ((uintptr_t)fp & 7) == 0; i++) {
		uint64_t ret = fp[1];
		uint64_t *next = (uint64_t *)fp[0];
		if (!ret)
			break;
		frame(i, ret);
		if (next <= fp)
			break;
		fp = next;
	}
	/* The handler is now the default one (SA_RESETHAND): returning runs the
	 * instruction again, and the program dies of the same signal. */
}

static char alt_stack[64 * 1024] __attribute__((aligned(16)));

static const int sigs[] = {L_SIGSEGV, L_SIGBUS, L_SIGILL, L_SIGFPE, L_SIGTRAP};

static void report_on(int lsig)
{
	struct l_sigaction sa = {0};
	sa.handler = crashed;
	sa.flags = L_SA_SIGINFO | L_SA_ONSTACK | L_SA_RESETHAND;
#if defined(__x86_64__)
	sa.flags |= L_SA_RESTORER;
	sa.restorer = __anuvad_sigreturn;
#endif
	__sys4(SYS_rt_sigaction, lsig, &sa, 0, 8);
}

int __anuvad_crash_restore(int lsig)
{
	for (unsigned i = 0; i < sizeof sigs / sizeof *sigs; i++)
		if (sigs[i] == lsig) {
			report_on(lsig);
			return 1;
		}
	return 0;
}

void __anuvad_crash_init(void)
{
	struct l_stack st = {alt_stack, 0, sizeof alt_stack};
	__sys2(L_SYS_sigaltstack, &st, 0);
	for (unsigned i = 0; i < sizeof sigs / sizeof *sigs; i++)
		report_on(sigs[i]);
}
