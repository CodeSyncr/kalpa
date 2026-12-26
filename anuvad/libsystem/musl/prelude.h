/* Included before each of musl's math files (ADR-A006): what musl's own
 * build gives them from its src/include/features.h. Its helpers
 * (__rem_pio2l, __sinl and the rest) stay inside libSystem. */
#define hidden __attribute__((__visibility__("hidden")))
/* musl's weak_alias(old, new) is an ELF alias, which Mach-O doesn't have in
 * C: new is set beside old in assembly, and exported (signgam). Files whose
 * second name libm.cpp defines are built with ANUVAD_NO_ALIAS. */
#ifdef ANUVAD_NO_ALIAS
#define weak_alias(old, new)
#else
#define weak_alias(old, new) __asm__(".globl _" #new "\n.set _" #new ", _" #old)
#endif
/* lgamma's sign, which a Mac exports only as signgam. */
extern hidden int __signgam;
