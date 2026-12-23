/* Anuvad's Rosetta/Traps.h (ADR-A004): see Rosetta/Rosetta.h. */
#ifndef _ANUVAD_ROSETTA_TRAPS_H
#define _ANUVAD_ROSETTA_TRAPS_H
#include <mach/mach.h>
static inline kern_return_t objc_thread_get_rip(thread_t thread, uint64_t *rip)
{
	(void)thread; (void)rip;
	return KERN_FAILURE;
}
#endif
