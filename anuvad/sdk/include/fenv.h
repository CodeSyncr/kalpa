/*
 * Anuvad's fenv.h (ADR-A004). On a Mac this header comes from Apple's
 * Libm, which A004 doesn't cover. The C standard's interface, with a
 * Mac's layout of fenv_t and its flag values, which are the CPU's own
 * register bits (FPSR/FPCR on arm64, x87 and MXCSR on x86_64). The
 * functions are libSystem's.
 */
#ifndef __FENV_H__
#define __FENV_H__

#include <sys/cdefs.h>

__BEGIN_DECLS

#if defined(__arm64__) || defined(__aarch64__)

typedef struct {
	unsigned long long __fpsr;
	unsigned long long __fpcr;
} fenv_t;
typedef unsigned short fexcept_t;

#define FE_INVALID 0x0001
#define FE_DIVBYZERO 0x0002
#define FE_OVERFLOW 0x0004
#define FE_UNDERFLOW 0x0008
#define FE_INEXACT 0x0010
/* Arm only: a denormal input was flushed to zero (FPSR.IDC). */
#define FE_FLUSHTOZERO 0x0080
#define FE_ALL_EXCEPT (FE_INVALID | FE_DIVBYZERO | FE_OVERFLOW | FE_UNDERFLOW | FE_INEXACT | FE_FLUSHTOZERO)

#define FE_TONEAREST 0x00000000
#define FE_UPWARD 0x00400000
#define FE_DOWNWARD 0x00800000
#define FE_TOWARDZERO 0x00C00000

/* FPCR bits, by the names Apple's header gives them: the trap enables
 * (Apple's CPUs don't trap, so they read as zero) and flush-to-zero. */
#define __fpcr_trap_invalid 0x00000100
#define __fpcr_trap_divbyzero 0x00000200
#define __fpcr_trap_overflow 0x00000400
#define __fpcr_trap_underflow 0x00000800
#define __fpcr_trap_inexact 0x00001000
#define __fpcr_trap_denormal 0x00008000
#define __fpcr_flush_to_zero 0x01000000

/* The default environment with denormals flushed to zero (FPCR.FZ). */
extern const fenv_t _FE_DFL_DISABLE_DENORMS_ENV;
#define FE_DFL_DISABLE_DENORMS_ENV (&_FE_DFL_DISABLE_DENORMS_ENV)

#elif defined(__x86_64__) || defined(__i386__)

typedef struct {
	unsigned short __control;
	unsigned short __status;
	unsigned int __mxcsr;
	char __reserved[8];
} fenv_t;
typedef unsigned short fexcept_t;

#define FE_INVALID 0x0001
#define FE_DENORMALOPERAND 0x0002
#define FE_DIVBYZERO 0x0004
#define FE_OVERFLOW 0x0008
#define FE_UNDERFLOW 0x0010
#define FE_INEXACT 0x0020
#define FE_ALL_EXCEPT (FE_INVALID | FE_DENORMALOPERAND | FE_DIVBYZERO | FE_OVERFLOW | FE_UNDERFLOW | FE_INEXACT)

#define FE_TONEAREST 0x0000
#define FE_DOWNWARD 0x0400
#define FE_UPWARD 0x0800
#define FE_TOWARDZERO 0x0C00

extern const fenv_t _FE_DFL_DISABLE_SSE_DENORMS_ENV;
#define FE_DFL_DISABLE_SSE_DENORMS_ENV (&_FE_DFL_DISABLE_SSE_DENORMS_ENV)

#else
#error "fenv.h: Anuvad supports arm64 and x86_64"
#endif

extern const fenv_t _FE_DFL_ENV;
#define FE_DFL_ENV (&_FE_DFL_ENV)

extern int feclearexcept(int);
extern int fegetexceptflag(fexcept_t *, int);
extern int feraiseexcept(int);
extern int fesetexceptflag(const fexcept_t *, int);
extern int fetestexcept(int);
extern int fegetround(void);
extern int fesetround(int);
extern int fegetenv(fenv_t *);
extern int feholdexcept(fenv_t *);
extern int fesetenv(const fenv_t *);
extern int feupdateenv(const fenv_t *);
__END_DECLS

#endif /* __FENV_H__ */
