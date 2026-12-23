/*
 * Anuvad's mach-o/ldsyms.h (ADR-A004): the symbols the linker defines at
 * the Mach-O header of the image being linked.
 */
#ifndef _MACHO_LDSYMS_H_
#define _MACHO_LDSYMS_H_

#include <mach-o/loader.h>

#define MH_EXECUTE_SYM "__mh_execute_header"
#define _MH_EXECUTE_SYM "__mh_execute_header"
#define MH_BUNDLE_SYM "__mh_bundle_header"
#define _MH_BUNDLE_SYM "__mh_bundle_header"
#define MH_DYLIB_SYM "__mh_dylib_header"
#define _MH_DYLIB_SYM "__mh_dylib_header"
#define MH_DYLINKER_SYM "__mh_dylinker_header"
#define _MH_DYLINKER_SYM "__mh_dylinker_header"

extern const struct mach_header_64 _mh_execute_header;
extern const struct mach_header_64 _mh_bundle_header;
extern const struct mach_header_64 _mh_dylib_header;
extern const struct mach_header_64 _mh_dylinker_header;

#endif
