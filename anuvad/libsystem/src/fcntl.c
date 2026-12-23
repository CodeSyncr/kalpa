/* fcntl: the Mac's commands as Linux's. Some are numbered alike; the lock
 * commands, F_GETOWN and F_SETOWN, and struct flock aren't, and the Mac's
 * own commands (F_GETPATH, F_FULLFSYNC, F_NOCACHE and the rest) are done
 * with Linux's calls or, where they're only hints, accepted. */
#include "internal.h"
#include <sys/param.h>

#define L_F_DUPFD 0
#define L_F_GETFD 1
#define L_F_SETFD 2
#define L_F_GETFL 3
#define L_F_SETFL 4
#define L_F_GETLK 5
#define L_F_SETLK 6
#define L_F_SETLKW 7
#define L_F_SETOWN 8
#define L_F_GETOWN 9
#define L_F_OFD_GETLK 36
#define L_F_OFD_SETLK 37
#define L_F_OFD_SETLKW 38
#define L_F_DUPFD_CLOEXEC 1030
#define L_AT_FDCWD (-100)

/* Linux's struct flock, and its lock types. */
struct l_flock {
	short type, whence;
	int64_t start, len;
	int pid;
};
#define L_F_RDLCK 0
#define L_F_WRLCK 1
#define L_F_UNLCK 2

/* The Mac's flock: l_start, l_len, l_pid, l_type, l_whence. */
static int lock(int fd, int lcmd, struct flock *fl)
{
	struct l_flock l = {0};
	switch (fl->l_type) {
	case F_RDLCK: l.type = L_F_RDLCK; break;
	case F_WRLCK: l.type = L_F_WRLCK; break;
	case F_UNLCK: l.type = L_F_UNLCK; break;
	default:
		errno = EINVAL;
		return -1;
	}
	l.whence = fl->l_whence;
	l.start = fl->l_start;
	l.len = fl->l_len;
	l.pid = fl->l_pid;
	long r = __anuvad_ret(__sys3(SYS_fcntl, fd, lcmd, &l));
	if (r < 0)
		return -1;
	if (lcmd == L_F_GETLK || lcmd == L_F_OFD_GETLK) {
		fl->l_type = l.type == L_F_RDLCK ? F_RDLCK : l.type == L_F_WRLCK ? F_WRLCK : F_UNLCK;
		fl->l_whence = l.whence;
		fl->l_start = l.start;
		fl->l_len = l.len;
		fl->l_pid = l.pid;
	}
	return (int)r;
}

/* F_SETNOSIGPIPE's flag, per descriptor. Linux has no such flag: it's
 * kept here and given back, and send() with MSG_NOSIGNAL is how sockets
 * get the same effect. */
#define NOSIGPIPE_FDS 4096
static uint64_t nosigpipe[NOSIGPIPE_FDS / 64];

static int path_of(int fd, char *out)
{
	char proc[32];
	snprintf(proc, sizeof proc, "/proc/self/fd/%d", fd);
	long n = __sys4(SYS_readlinkat, L_AT_FDCWD, proc, out, MAXPATHLEN - 1);
	if (n < 0) {
		errno = n == -2 /* ENOENT */ ? EBADF : __anuvad_errno(-n);
		return -1;
	}
	out[n] = 0;
	return 0;
}

API int fcntl(int fd, int cmd, ...)
{
	va_list ap;
	va_start(ap, cmd);
	long arg = va_arg(ap, long);
	va_end(ap);
	switch (cmd) {
	case F_DUPFD:
		return (int)__anuvad_ret(__sys3(SYS_fcntl, fd, L_F_DUPFD, (int)arg));
	case F_DUPFD_CLOEXEC:
		return (int)__anuvad_ret(__sys3(SYS_fcntl, fd, L_F_DUPFD_CLOEXEC, (int)arg));
	case F_GETFD:
		return (int)__anuvad_ret(__sys2(SYS_fcntl, fd, L_F_GETFD)); /* FD_CLOEXEC is 1 on both */
	case F_SETFD:
		return (int)__anuvad_ret(__sys3(SYS_fcntl, fd, L_F_SETFD, (int)arg & FD_CLOEXEC));
	case F_GETFL: {
		long r = __anuvad_ret(__sys2(SYS_fcntl, fd, L_F_GETFL));
		return r < 0 ? -1 : __anuvad_open_flags_from_linux((int)r);
	}
	case F_SETFL: {
		/* Only these can change once a file is open. */
		int l = __anuvad_open_flags((int)arg & (O_NONBLOCK | O_APPEND));
		if ((int)arg & O_ASYNC)
			l |= 020000;
		return (int)__anuvad_ret(__sys3(SYS_fcntl, fd, L_F_SETFL, l));
	}
	case F_GETOWN:
		return (int)__anuvad_ret(__sys2(SYS_fcntl, fd, L_F_GETOWN));
	case F_SETOWN:
		return (int)__anuvad_ret(__sys3(SYS_fcntl, fd, L_F_SETOWN, (int)arg));
	case F_GETLK:
		return lock(fd, L_F_GETLK, (struct flock *)arg);
	case F_SETLK:
		return lock(fd, L_F_SETLK, (struct flock *)arg);
	case F_SETLKW:
		return lock(fd, L_F_SETLKW, (struct flock *)arg);
	case F_OFD_GETLK:
		return lock(fd, L_F_OFD_GETLK, (struct flock *)arg);
	case F_OFD_SETLK:
		return lock(fd, L_F_OFD_SETLK, (struct flock *)arg);
	case F_OFD_SETLKW:
		return lock(fd, L_F_OFD_SETLKW, (struct flock *)arg);
	case F_GETPATH:
	case F_GETPATH_NOFIRMLINK:
		return path_of(fd, (char *)arg);
	case F_FULLFSYNC:
		return (int)__anuvad_ret(__sys1(SYS_fsync, fd));
	case F_BARRIERFSYNC:
		return (int)__anuvad_ret(__sys1(SYS_fdatasync, fd));
	case F_SETNOSIGPIPE:
		if (fd < 0 || fd >= NOSIGPIPE_FDS)
			break;
		if ((int)arg)
			__atomic_or_fetch(&nosigpipe[fd / 64], 1ull << (fd % 64), __ATOMIC_RELAXED);
		else
			__atomic_and_fetch(&nosigpipe[fd / 64], ~(1ull << (fd % 64)), __ATOMIC_RELAXED);
		return 0;
	case F_GETNOSIGPIPE:
		if (fd < 0 || fd >= NOSIGPIPE_FDS)
			break;
		return (int)((__atomic_load_n(&nosigpipe[fd / 64], __ATOMIC_RELAXED) >> (fd % 64)) & 1);
	case F_PREALLOCATE: {
		/* Space is found as the file grows; say all of it was. */
		fstore_t *st = (fstore_t *)arg;
		if (__sys2(SYS_fcntl, fd, L_F_GETFD) < 0) {
			errno = EBADF;
			return -1;
		}
		st->fst_bytesalloc = st->fst_length;
		return 0;
	}
	case F_NOCACHE:
	case F_RDAHEAD:
	case F_RDADVISE:
	case F_GLOBAL_NOCACHE:
	case F_NODIRECT:
	case F_SINGLE_WRITER:
	case F_FLUSH_DATA:
		/* Hints for the Mac's buffer cache, which Linux decides for itself. */
		if (__sys2(SYS_fcntl, fd, L_F_GETFD) < 0) {
			errno = EBADF;
			return -1;
		}
		return 0;
	}
	errno = EINVAL;
	return -1;
}
