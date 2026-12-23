/* Included before each of musl's math files (ADR-A006): what musl's own
 * build gives them from its src/include/features.h. Its helpers
 * (__rem_pio2l, __sinl and the rest) stay inside libSystem. */
#define hidden __attribute__((__visibility__("hidden")))
