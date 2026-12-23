/*
 * <fenv.h>, the floating-point environment (ADR-A006), with a Mac's fenv_t
 * and flag values (Anuvad's fenv.h), which are the CPU's own register bits.
 *
 * The work is LLVM libc's per-CPU code. On arm64 that is its Darwin
 * version, written for exactly this fenv_t. On Intel, LLVM's code for the
 * exception flags and the rounding mode sets both the SSE unit (MXCSR) and
 * the x87, as a Mac's does. Saving and restoring the whole environment is
 * written here instead: LLVM's assumes Linux's fenv_t, which is the x87's
 * 28-byte environment, and a Mac's holds the x87 control and status words
 * and MXCSR.
 *
 * libm.cpp's math functions call these to raise exceptions and read the
 * rounding mode (shared/libc_common.h's LIBC_MATH_USE_SYSTEM_FENV). This
 * file must not set that, or LLVM's fputil functions would call these back.
 */
#include <fenv.h>
#include <string.h>

/* Raising an exception that a program has unmasked traps, as the
 * arithmetic that raises it would (on Intel, LLVM's code otherwise only
 * sets the flag; on arm64 it always does the arithmetic). */
#define LIBC_TRAP_ON_RAISE_FP_EXCEPT

#if defined(__aarch64__)
#include "src/__support/FPUtil/FEnvImpl.h"
#elif defined(__x86_64__)
/* FEnvImpl.h gives Intel Macs placeholders that do nothing; this is LLVM's
 * real Intel code, which it uses on other systems. */
#include "src/__support/FPUtil/x86_64/FEnvImpl.h"
#endif

namespace f = LIBC_NAMESPACE::fputil;
#define API extern "C" __attribute__((visibility("default")))

#if defined(__aarch64__)
API const fenv_t _FE_DFL_ENV = {0, 0};
API const fenv_t _FE_DFL_DISABLE_DENORMS_ENV = {0, __fpcr_flush_to_zero};
#else
/* The x87 with every exception masked, 64-bit precision and rounding to
 * nearest; MXCSR likewise (0x1f80). */
API const fenv_t _FE_DFL_ENV = {0x037f, 0, 0x1f80, {0}};
/* ...with the SSE unit flushing denormal results to zero (FTZ, 0x8000) and
 * reading denormal inputs as zero (DAZ, 0x40). */
API const fenv_t _FE_DFL_DISABLE_SSE_DENORMS_ENV = {0x037f, 0, 0x9fc0, {0}};
#endif

API int feclearexcept(int excepts)
{
	return f::clear_except(excepts);
}

API int fetestexcept(int excepts)
{
	return f::test_except(excepts);
}

API int fegetexceptflag(fexcept_t *flagp, int excepts)
{
	*flagp = static_cast<fexcept_t>(f::test_except(excepts));
	return 0;
}

API int fesetexceptflag(const fexcept_t *flagp, int excepts)
{
	int on = static_cast<int>(*flagp) & excepts;
	f::clear_except(excepts);
#if defined(__aarch64__)
	return f::set_except(on);
#else
	/* LLVM's Intel set_except replaces every flag with the given ones (its
	 * arm64 one adds them). The flags are added to MXCSR, as
	 * feraiseexcept does, but without the arithmetic that would trap. */
	f::sse::write_mxcsr(f::sse::get_mxcsr() | static_cast<uint32_t>(on & FE_ALL_EXCEPT));
	return 0;
#endif
}

API int feraiseexcept(int excepts)
{
#if defined(__aarch64__)
	/* LLVM's code has no operation that raises this one (it reports
	 * failure), so its flag (FPSR.IDC) is set directly. */
	if (excepts & FE_FLUSHTOZERO) {
		f::set_except(FE_FLUSHTOZERO);
		excepts &= ~FE_FLUSHTOZERO;
	}
#else
	/* C leaves it to the library whether raising overflow or underflow
	 * raises inexact too. A Mac's does, as the arithmetic would (and as
	 * LLVM's arm64 code does); LLVM's Intel code sets only the one flag. */
	if (excepts & (FE_OVERFLOW | FE_UNDERFLOW))
		excepts |= FE_INEXACT;
#endif
	return f::raise_except(excepts) ? -1 : 0;
}

API int fegetround(void)
{
	return f::get_round();
}

API int fesetround(int mode)
{
	/* For a mode it doesn't know, a Mac's returns the mode, which is
	 * nonzero (C only asks for nonzero). */
	return f::set_round(mode) ? mode : 0;
}

#if defined(__aarch64__)
API int fegetenv(fenv_t *envp)
{
	return f::get_env(envp);
}

API int fesetenv(const fenv_t *envp)
{
	return f::set_env(envp);
}
#else
API int fegetenv(fenv_t *envp)
{
	envp->__control = f::x87::get_x87_control_word();
	envp->__status = f::x87::get_x87_status_word();
	envp->__mxcsr = f::sse::get_mxcsr();
	memset(envp->__reserved, 0, sizeof envp->__reserved);
	return 0;
}

API int fesetenv(const fenv_t *envp)
{
	/* The x87's status word can only be written with the whole x87
	 * environment: take the current one and put in the control word and
	 * the six exception flags, keeping the stack top and condition codes. */
	f::internal::X87StateDescriptor x87;
	f::x87::get_x87_state_descriptor(x87);
	x87.control_word = envp->__control;
	x87.status_word = static_cast<uint16_t>((x87.status_word & ~0x3f) | (envp->__status & 0x3f));
	f::x87::write_x87_state_descriptor(x87);
	f::sse::write_mxcsr(envp->__mxcsr);
	return 0;
}
#endif

API int feholdexcept(fenv_t *envp)
{
	fegetenv(envp);
	f::clear_except(FE_ALL_EXCEPT);
	f::disable_except(FE_ALL_EXCEPT);
	return 0;
}

API int feupdateenv(const fenv_t *envp)
{
	int raised = f::test_except(FE_ALL_EXCEPT);
	int r = fesetenv(envp);
	feraiseexcept(raised);
	return r;
}
