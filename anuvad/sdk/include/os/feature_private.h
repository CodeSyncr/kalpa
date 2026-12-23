/*
 * Anuvad's os/feature_private.h (ADR-A004). A Mac reads feature flags from
 * its settings; under Anuvad every feature has its built-in default.
 */
#ifndef _ANUVAD_OS_FEATURE_PRIVATE_H
#define _ANUVAD_OS_FEATURE_PRIVATE_H

#include <stdbool.h>

#define os_feature_enabled_simple(domain, feature, enabled_by_default) (enabled_by_default)
#define os_feature_enabled(domain, feature) false

#endif
