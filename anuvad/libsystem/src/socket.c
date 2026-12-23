/* Socket options, as the Mac numbers them. SOL_SOCKET is 0xffff on a Mac
 * and 1 on Linux, and its options are numbered differently; IPPROTO_IP,
 * IPPROTO_TCP and IPPROTO_IPV6's common ones are numbered alike. Values
 * that hold a time or an error number are translated too. */
#include "internal.h"
#include <sys/socket.h>
#include <sys/time.h>

#define L_SOL_SOCKET 1

struct option {
	int mac, linux_;
	enum { INT, TIMEVAL, ERROR, LINGER } kind;
};

static const struct option socket_options[] = {
	{SO_DEBUG, 1, INT},       {SO_REUSEADDR, 2, INT}, {SO_TYPE, 3, INT},
	{SO_ERROR, 4, ERROR},     {SO_DONTROUTE, 5, INT}, {SO_BROADCAST, 6, INT},
	{SO_SNDBUF, 7, INT},      {SO_RCVBUF, 8, INT},    {SO_KEEPALIVE, 9, INT},
	{SO_OOBINLINE, 10, INT},  {SO_LINGER, 13, LINGER}, {SO_REUSEPORT, 15, INT},
	{SO_RCVLOWAT, 18, INT},   {SO_SNDLOWAT, 19, INT}, {SO_RCVTIMEO, 20, TIMEVAL},
	{SO_SNDTIMEO, 21, TIMEVAL}, {SO_TIMESTAMP, 29, INT}, {SO_ACCEPTCONN, 30, INT},
};

static const struct option *find(int name)
{
	for (unsigned i = 0; i < sizeof socket_options / sizeof *socket_options; i++)
		if (socket_options[i].mac == name)
			return &socket_options[i];
	return 0;
}

/* Linux's timeval is two longs; the Mac's has an int for microseconds. */
struct l_timeval {
	long sec, usec;
};

API int getsockopt(int fd, int level, int name, void *restrict value, socklen_t *restrict len)
{
	if (level != SOL_SOCKET)
		return (int)__anuvad_ret(__sys6(SYS_getsockopt, fd, level, name, (long)value, (long)len, 0));
	int v;
	switch (name) {
	case SO_NOSIGPIPE:
		v = fcntl(fd, F_GETNOSIGPIPE);
		goto give_int;
	case SO_NREAD:  /* bytes waiting to be read: Linux's SIOCINQ */
	case SO_NWRITE: /* bytes not yet sent: Linux's SIOCOUTQ */
		if (__anuvad_ret(__sys3(SYS_ioctl, fd, name == SO_NREAD ? 0x541B : 0x5411, &v)) < 0)
			return -1;
	give_int:
		if (v < 0)
			return -1;
		if (*len < sizeof(int)) {
			errno = EINVAL;
			return -1;
		}
		memcpy(value, &v, sizeof v);
		*len = sizeof v;
		return 0;
	}
	const struct option *o = find(name);
	if (!o) {
		errno = ENOPROTOOPT;
		return -1;
	}
	switch (o->kind) {
	case TIMEVAL: {
		struct l_timeval l;
		socklen_t n = sizeof l;
		if (*len < sizeof(struct timeval)) {
			errno = EINVAL;
			return -1;
		}
		if (__anuvad_ret(__sys6(SYS_getsockopt, fd, L_SOL_SOCKET, o->linux_, (long)&l, (long)&n, 0)) < 0)
			return -1;
		struct timeval tv = {l.sec, (int)l.usec};
		memcpy(value, &tv, sizeof tv);
		*len = sizeof tv;
		return 0;
	}
	case LINGER: /* struct linger: two ints on both */
	case INT:
	case ERROR: {
		long r = __anuvad_ret(__sys6(SYS_getsockopt, fd, L_SOL_SOCKET, o->linux_, (long)value, (long)len, 0));
		if (r == 0 && o->kind == ERROR && *len >= sizeof(int))
			*(int *)value = *(int *)value ? __anuvad_errno(*(int *)value) : 0;
		return (int)r;
	}
	}
	return -1;
}

API int setsockopt(int fd, int level, int name, const void *value, socklen_t len)
{
	if (level != SOL_SOCKET)
		return (int)__anuvad_ret(__sys6(SYS_setsockopt, fd, level, name, (long)value, len, 0));
	if (name == SO_NOSIGPIPE) {
		/* Kept with the descriptor, as F_SETNOSIGPIPE keeps it. */
		return fcntl(fd, F_SETNOSIGPIPE, len >= sizeof(int) && *(const int *)value);
	}
	const struct option *o = find(name);
	if (!o) {
		errno = ENOPROTOOPT;
		return -1;
	}
	if (o->kind == TIMEVAL) {
		if (len < sizeof(struct timeval)) {
			errno = EINVAL;
			return -1;
		}
		const struct timeval *tv = value;
		struct l_timeval l = {tv->tv_sec, tv->tv_usec};
		return (int)__anuvad_ret(__sys6(SYS_setsockopt, fd, L_SOL_SOCKET, o->linux_, (long)&l, sizeof l, 0));
	}
	return (int)__anuvad_ret(__sys6(SYS_setsockopt, fd, L_SOL_SOCKET, o->linux_, (long)value, len, 0));
}
