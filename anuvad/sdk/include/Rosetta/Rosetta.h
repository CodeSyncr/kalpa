/*
 * Anuvad's Rosetta/Rosetta.h (ADR-A004). Anuvad runs each program on its
 * own CPU and never translates, so no process is translated.
 */
#ifndef _ANUVAD_ROSETTA_H
#define _ANUVAD_ROSETTA_H
#include <stdbool.h>
static inline bool rosetta_is_current_process_translated(void) { return false; }
#endif
