/*
 * Anuvad's AvailabilityMacros.h (ADR-A004): the MAC_OS_X_VERSION_ and
 * MAC_OS_VERSION_ constants (generated from sdk/availability) and the
 * plain attribute names. Deprecation markers expand to nothing, as in
 * Anuvad's Availability.h.
 */
#ifndef __AVAILABILITYMACROS__
#define __AVAILABILITYMACROS__

#include <Availability.h>
#include <AvailabilityMacrosVersions.h>

#ifdef __MAC_OS_X_VERSION_MIN_REQUIRED
#define MAC_OS_X_VERSION_MIN_REQUIRED __MAC_OS_X_VERSION_MIN_REQUIRED
#define MAC_OS_X_VERSION_MAX_ALLOWED __MAC_OS_X_VERSION_MAX_ALLOWED
#endif

#define WEAK_IMPORT_ATTRIBUTE __attribute__((weak_import))
#define DEPRECATED_ATTRIBUTE __attribute__((deprecated))
#define DEPRECATED_MSG_ATTRIBUTE(s) __attribute__((deprecated(s)))
#define UNAVAILABLE_ATTRIBUTE __attribute__((unavailable))

#endif /* __AVAILABILITYMACROS__ */
