/* Linux's timerfd, for libdispatch on Anuvad (see sys/anuvad_linux.h).
 * Clock ids are the Mac's (CLOCK_REALTIME, CLOCK_MONOTONIC), plus
 * CLOCK_BOOTTIME, which the Mac lacks: the clock mach_continuous_time()
 * reads. Anuvad's Mach time is in nanoseconds, so deadlines from
 * mach_absolute_time() and mach_continuous_time() go to these unchanged. */
#ifndef _ANUVAD_SYS_TIMERFD_H_
#define _ANUVAD_SYS_TIMERFD_H_

#include <sys/anuvad_linux.h>

#ifndef CLOCK_BOOTTIME
#define CLOCK_BOOTTIME 0x7007
#endif

#define TFD_TIMER_ABSTIME 1
#define TFD_CLOEXEC __ANUVAD_L_O_CLOEXEC
#define TFD_NONBLOCK __ANUVAD_L_O_NONBLOCK

struct itimerspec {
	struct timespec it_interval;
	struct timespec it_value;
};

#define timerfd_create __anuvad_linux_timerfd_create
#define timerfd_settime __anuvad_linux_timerfd_settime
__ANUVAD_LINUX int timerfd_create(clockid_t clock, int flags);
__ANUVAD_LINUX int timerfd_settime(int fd, int flags, const struct itimerspec *new_value,
		struct itimerspec *old_value);

#endif
