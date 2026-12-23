/* Linux's event interfaces for libdispatch's epoll backend
 * (dispatch/include/sys/anuvad_linux.h). They're hidden: Mac programs never
 * see them. Flags and structures are Linux's and go to the kernel as they
 * are; signal sets and clock ids come in as the Mac's. */
#include "internal.h"
#include <signal.h>

#define LINUXEV __attribute__((visibility("hidden")))

LINUXEV int __anuvad_linux_epoll_create1(int flags)
{
	return (int)__anuvad_ret(__sys1(SYS_epoll_create1, flags));
}

LINUXEV int __anuvad_linux_epoll_ctl(int epfd, int op, int fd, void *ev)
{
	return (int)__anuvad_ret(__sys4(SYS_epoll_ctl, epfd, op, fd, ev));
}

LINUXEV int __anuvad_linux_epoll_wait(int epfd, void *evs, int max, int timeout_ms)
{
	return (int)__anuvad_ret(__sys6(SYS_epoll_pwait, epfd, (long)evs, max, timeout_ms, 0, 8));
}

LINUXEV int __anuvad_linux_eventfd(unsigned int initval, int flags)
{
	return (int)__anuvad_ret(__sys2(SYS_eventfd2, initval, flags));
}

LINUXEV int __anuvad_linux_eventfd_read(int fd, uint64_t *value)
{
	return __anuvad_ret(__sys3(SYS_read, fd, value, 8)) == 8 ? 0 : -1;
}

LINUXEV int __anuvad_linux_eventfd_write(int fd, uint64_t value)
{
	return __anuvad_ret(__sys3(SYS_write, fd, &value, 8)) == 8 ? 0 : -1;
}

/* The Mac's clock ids, and CLOCK_BOOTTIME as sys/timerfd.h numbers it. */
LINUXEV int __anuvad_linux_timerfd_create(clockid_t clock, int flags)
{
	int l;
	switch ((int)clock) {
	case CLOCK_REALTIME: l = 0; break;
	case CLOCK_MONOTONIC: l = 1; break; /* mach_absolute_time's clock */
	case 0x7007: l = 7; break;          /* CLOCK_BOOTTIME: mach_continuous_time's */
	default:
		errno = EINVAL;
		return -1;
	}
	return (int)__anuvad_ret(__sys2(SYS_timerfd_create, l, flags));
}

/* struct itimerspec: two timespecs, which Mac and Linux lay out alike. */
LINUXEV int __anuvad_linux_timerfd_settime(int fd, int flags, const void *new_value, void *old_value)
{
	return (int)__anuvad_ret(__sys4(SYS_timerfd_settime, fd, flags, new_value, old_value));
}

LINUXEV int __anuvad_linux_signalfd(int fd, const sigset_t *mask, int flags)
{
	uint64_t l = __anuvad_sigset_to_linux(*mask);
	return (int)__anuvad_ret(__sys6(SYS_signalfd4, fd, (long)&l, 8, flags, 0, 0));
}

LINUXEV int __anuvad_linux_ioctl(int fd, unsigned long request, void *arg)
{
	return (int)__anuvad_ret(__sys3(SYS_ioctl, fd, request, arg));
}
