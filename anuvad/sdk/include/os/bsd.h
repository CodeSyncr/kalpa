/*
 * Anuvad's os/bsd.h (ADR-A004): the boot-argument lookups from Apple's
 * libdarwin, which Anuvad's libSystem provides. Kalpa passes no Mac boot
 * arguments, so they always report "not set".
 */
#ifndef _ANUVAD_OS_BSD_H
#define _ANUVAD_OS_BSD_H

#include <os/base.h>
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

__BEGIN_DECLS
bool os_parse_boot_arg_int(const char *which, int64_t *where);
bool os_parse_boot_arg_string(const char *which, char *where, size_t maxlen);
__END_DECLS

#endif
