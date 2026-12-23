/* Linux's eventfd, for libdispatch on Anuvad (see sys/anuvad_linux.h). */
#ifndef _ANUVAD_SYS_EVENTFD_H_
#define _ANUVAD_SYS_EVENTFD_H_

#include <sys/anuvad_linux.h>

typedef uint64_t eventfd_t;

#define EFD_SEMAPHORE 1
#define EFD_CLOEXEC __ANUVAD_L_O_CLOEXEC
#define EFD_NONBLOCK __ANUVAD_L_O_NONBLOCK

#define eventfd __anuvad_linux_eventfd
#define eventfd_read __anuvad_linux_eventfd_read
#define eventfd_write __anuvad_linux_eventfd_write
__ANUVAD_LINUX int eventfd(unsigned int initval, int flags);
__ANUVAD_LINUX int eventfd_read(int fd, eventfd_t *value);
__ANUVAD_LINUX int eventfd_write(int fd, eventfd_t value);

#endif
