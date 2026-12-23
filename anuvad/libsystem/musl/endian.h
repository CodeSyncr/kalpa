/* musl's libm.h reads the byte order from <endian.h>, which a Mac doesn't
 * have. Both CPUs Anuvad runs on are little-endian. */
#ifndef ANUVAD_MUSL_ENDIAN_H
#define ANUVAD_MUSL_ENDIAN_H
#define __LITTLE_ENDIAN 1234
#define __BIG_ENDIAN 4321
#define __BYTE_ORDER __LITTLE_ENDIAN
#endif
