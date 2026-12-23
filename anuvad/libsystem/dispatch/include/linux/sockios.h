/* Linux's socket queue-size ioctls, for libdispatch on Anuvad (see
 * sys/anuvad_linux.h). They go to the kernel as they are, through
 * __anuvad_linux_ioctl, not through the Mac's ioctl(). */
#ifndef _ANUVAD_LINUX_SOCKIOS_H_
#define _ANUVAD_LINUX_SOCKIOS_H_

#include <sys/anuvad_linux.h>

#define SIOCINQ 0x541B
#define SIOCOUTQ 0x5411

__ANUVAD_LINUX int __anuvad_linux_ioctl(int fd, unsigned long request, void *arg);

#endif
