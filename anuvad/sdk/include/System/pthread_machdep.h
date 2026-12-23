/*
 * Anuvad's System/pthread_machdep.h (ADR-A004). Apple's private headers
 * moved its contents (the reserved thread-data keys) to libpthread's
 * pthread/tsd_private.h, which the Anuvad SDK has.
 */
#ifndef _ANUVAD_SYSTEM_PTHREAD_MACHDEP_H
#define _ANUVAD_SYSTEM_PTHREAD_MACHDEP_H
#include <pthread/tsd_private.h>
#endif
