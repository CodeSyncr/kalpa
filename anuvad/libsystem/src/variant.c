/* What kind of macOS install this is (os/variant_private.h, Libc's
 * os/variant.c). Anuvad is always a customer one: no internal content,
 * diagnostics or policies, and none of the special systems. */
#include "internal.h"
#include <os/variant_private.h>

API bool os_variant_has_internal_content(const char *subsystem) { return false; }
API bool os_variant_has_internal_diagnostics(const char *subsystem) { return false; }
API bool os_variant_has_internal_ui(const char *subsystem) { return false; }
API bool os_variant_allows_internal_security_policies(const char *subsystem) { return false; }
API bool os_variant_has_factory_content(const char *subsystem) { return false; }
API bool os_variant_is_darwinos(const char *subsystem) { return false; }
API bool os_variant_uses_ephemeral_storage(const char *subsystem) { return false; }
API bool os_variant_allows_security_research(const char *subsystem) { return false; }
API bool os_variant_is_basesystem(const char *subsystem) { return false; }
API bool os_variant_is_recovery(const char *subsystem) { return false; }
API bool os_variant_check(const char *subsystem, const char *variant) { return false; }
