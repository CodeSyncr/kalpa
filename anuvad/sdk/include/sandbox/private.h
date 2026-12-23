/*
 * Anuvad's sandbox/private.h (ADR-A004). Kalpa doesn't run Mac programs
 * in Apple's sandbox, so every check says the operation is allowed.
 */
#ifndef _ANUVAD_SANDBOX_PRIVATE_H
#define _ANUVAD_SANDBOX_PRIVATE_H

#include <sys/types.h>

enum sandbox_filter_type {
	SANDBOX_FILTER_NONE,
	SANDBOX_FILTER_PATH,
	SANDBOX_FILTER_GLOBAL_NAME,
	SANDBOX_FILTER_LOCAL_NAME,
	SANDBOX_FILTER_APPLEEVENT_DESTINATION,
	SANDBOX_FILTER_RIGHT_NAME,
	SANDBOX_FILTER_PREFERENCE_DOMAIN,
	SANDBOX_FILTER_KEXT_BUNDLE_ID,
	SANDBOX_FILTER_INFO_TYPE,
	SANDBOX_FILTER_NOTIFICATION,
};
#define SANDBOX_CHECK_NO_REPORT 0x40000000
#define SANDBOX_CHECK_CANONICAL 0x20000000

static inline int sandbox_check(pid_t pid, const char *operation, int type, ...)
{
	(void)pid; (void)operation; (void)type;
	return 0;
}

#endif
