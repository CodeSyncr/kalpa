/*
 * Anuvad's mach-o/getsect.h (ADR-A004): finding a segment or section in a
 * loaded Mach-O image. Anuvad's libSystem provides these.
 */
#ifndef _MACH_O_GETSECT_H_
#define _MACH_O_GETSECT_H_

#include <stdint.h>
#include <mach-o/loader.h>
#include <sys/cdefs.h>

__BEGIN_DECLS
extern char *getsectdata(const char *segname, const char *sectname, unsigned long *size);
extern char *getsectdatafromFramework(const char *FrameworkName, const char *segname, const char *sectname, unsigned long *size);
extern unsigned long get_end(void);
extern unsigned long get_etext(void);
extern unsigned long get_edata(void);
extern const struct section_64 *getsectbyname(const char *segname, const char *sectname);
extern uint8_t *getsectiondata(const struct mach_header_64 *mhp, const char *segname, const char *sectname, unsigned long *size);
extern const struct segment_command_64 *getsegbyname(const char *segname);
extern uint8_t *getsegmentdata(const struct mach_header_64 *mhp, const char *segname, unsigned long *size);
extern const struct section_64 *getsectbynamefromheader_64(const struct mach_header_64 *mhp, const char *segname, const char *sectname);
/* As Apple's header has it: a struct section, and a header that isn't const. */
extern const struct section *getsectbynamefromheaderwithswap_64(struct mach_header_64 *mhp, const char *segname, const char *sectname, int fSwap);
extern char *getsectdatafromheader_64(const struct mach_header_64 *mhp, const char *segname, const char *sectname, uint64_t *size);
__END_DECLS

#endif
