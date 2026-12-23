/* Linux's epoll, for libdispatch on Anuvad (see sys/anuvad_linux.h). */
#ifndef _ANUVAD_SYS_EPOLL_H_
#define _ANUVAD_SYS_EPOLL_H_

#include <sys/anuvad_linux.h>

#define EPOLL_CLOEXEC __ANUVAD_L_O_CLOEXEC

#define EPOLL_CTL_ADD 1
#define EPOLL_CTL_DEL 2
#define EPOLL_CTL_MOD 3

#define EPOLLIN      0x001u
#define EPOLLPRI     0x002u
#define EPOLLOUT     0x004u
#define EPOLLERR     0x008u
#define EPOLLHUP     0x010u
#define EPOLLRDHUP   0x2000u
#define EPOLLONESHOT (1u << 30)
#define EPOLLET      (1u << 31)

typedef union epoll_data {
	void *ptr;
	int fd;
	uint32_t u32;
	uint64_t u64;
} epoll_data_t;

/* Packed on x86_64 only, as Linux's is. */
struct epoll_event {
	uint32_t events;
	epoll_data_t data;
}
#ifdef __x86_64__
__attribute__((packed))
#endif
;

#define epoll_create1 __anuvad_linux_epoll_create1
#define epoll_ctl __anuvad_linux_epoll_ctl
#define epoll_wait __anuvad_linux_epoll_wait
__ANUVAD_LINUX int epoll_create1(int flags);
__ANUVAD_LINUX int epoll_ctl(int epfd, int op, int fd, struct epoll_event *ev);
__ANUVAD_LINUX int epoll_wait(int epfd, struct epoll_event *evs, int max, int timeout_ms);

#endif
