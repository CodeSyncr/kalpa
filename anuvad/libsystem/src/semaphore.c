/* Named POSIX semaphores: sem_open and the rest, which Swift's Darwin
 * overlay imports. A Mac keeps them in its kernel by name (XNU's
 * bsd/kern/posix_sem.c). Here each one is a small file in /dev/shm, the
 * tmpfs systemd mounts, mapped shared and waited on with futexes, so every
 * process that opens a name shares its count. The files are named apart from
 * Linux programs' semaphores (glibc's sem.NAME), whose layout differs.
 *
 * As on a Mac:
 * - a name is used as given (a leading slash is part of it) and may be at
 *   most 30 bytes, since XNU counts the terminating NUL against its 31
 *   (ENAMETOOLONG);
 * - O_CREAT with an initial value above SEM_VALUE_MAX is EINVAL;
 * - the mode isn't narrowed by the umask;
 * - sem_init, sem_destroy and sem_getvalue fail with ENOSYS, because a Mac
 *   has only named semaphores.
 *
 * A Mac's sem_t * is a descriptor number; here it is the shared mapping, one
 * for each sem_open, so a forked child keeps its semaphores and exec closes
 * them, as POSIX asks. Opening a semaphore needs read and write permission
 * on its file, so the file grants both to each class (owner, group, others)
 * the Mac mode grants either to. */
#include "internal.h"
#include <limits.h>
#include <semaphore.h>
#include <sys/mman.h>
#include <sys/stat.h>

#define SEM_DIR "/dev/shm/anuvad-sem."
#define SEM_NAME_MAX 30 /* XNU's PSEMNAMLEN, 31, less the NUL */
#define SEM_MAGIC 0x4d455341u /* "ASEM" */

struct shared_sem {
	uint32_t magic;
	int value;   /* the count; the futex word */
	int waiters; /* threads asleep on value, in every process */
};

/* This process's open semaphores, so a stale or made-up sem_t * is EBADF,
 * as on a Mac, where it is a descriptor that isn't a semaphore's. */
struct opened {
	struct opened *next;
	struct shared_sem *s;
};
static struct opened *opened;
static int opened_lock;

/* buf holds PATH_MAX bytes; a name is at most 30, each at most 3 there. */
static int sem_path(char *buf, const char *name)
{
	if (!name) {
		errno = EFAULT;
		return -1;
	}
	size_t len = strlen(name);
	if (len > SEM_NAME_MAX) {
		errno = ENAMETOOLONG;
		return -1;
	}
	/* Bytes other than letters, digits, '.', '_' and '-' become %XX. */
	static const char hex[] = "0123456789ABCDEF";
	size_t o = strlen(SEM_DIR);
	memcpy(buf, SEM_DIR, o);
	for (size_t i = 0; i < len; i++) {
		unsigned char c = (unsigned char)name[i];
		if ((c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') || (c >= '0' && c <= '9') ||
		    c == '.' || c == '_' || c == '-') {
			buf[o++] = (char)c;
		} else {
			buf[o++] = '%';
			buf[o++] = hex[c >> 4];
			buf[o++] = hex[c & 15];
		}
	}
	buf[o] = 0;
	return 0;
}

/* rw for each class the Mac mode gives r or w. */
static mode_t file_mode(mode_t mac)
{
	mode_t m = 0;
	for (int shift = 0; shift <= 6; shift += 3)
		if (mac & (06 << shift))
			m |= 06 << shift;
	return m;
}

static int track(struct shared_sem *s)
{
	struct opened *o = malloc(sizeof *o);
	if (!o) {
		errno = ENOMEM;
		return -1;
	}
	o->s = s;
	__anuvad_lock(&opened_lock);
	o->next = opened;
	opened = o;
	__anuvad_unlock(&opened_lock);
	return 0;
}

static struct shared_sem *find(sem_t *sem)
{
	struct shared_sem *s = 0;
	__anuvad_lock(&opened_lock);
	for (struct opened *o = opened; o; o = o->next)
		if (o->s == (struct shared_sem *)sem) {
			s = o->s;
			break;
		}
	__anuvad_unlock(&opened_lock);
	if (!s)
		errno = EBADF;
	return s;
}

static sem_t *map(int fd)
{
	struct stat st;
	if (fstat(fd, &st) || st.st_size < (off_t)sizeof(struct shared_sem)) {
		close(fd);
		errno = EINVAL;
		return SEM_FAILED;
	}
	void *p = mmap(0, sizeof(struct shared_sem), PROT_READ | PROT_WRITE, MAP_SHARED, fd, 0);
	int e = errno;
	close(fd);
	if (p == MAP_FAILED) {
		errno = e;
		return SEM_FAILED;
	}
	struct shared_sem *s = p;
	if (__atomic_load_n(&s->magic, __ATOMIC_ACQUIRE) != SEM_MAGIC || track(s)) {
		munmap(p, sizeof *s);
		errno = errno == ENOMEM ? ENOMEM : EINVAL;
		return SEM_FAILED;
	}
	return (sem_t *)s;
}

/* Makes the semaphore under a private name, filled in, and links it into
 * place, so no other process ever sees it half made. 0, or -1 with errno
 * (EEXIST if the name was taken first). */
static int create(const char *path, mode_t mode, unsigned value, int *fd_out)
{
	static unsigned counter;
	char tmp[PATH_MAX];
	snprintf(tmp, sizeof tmp, "%s.new.%d.%u", path, getpid(),
		 __atomic_fetch_add(&counter, 1, __ATOMIC_RELAXED));
	int fd = open(tmp, O_RDWR | O_CREAT | O_EXCL | O_CLOEXEC | O_NOFOLLOW, 0600);
	if (fd < 0)
		return -1;
	struct shared_sem init = { SEM_MAGIC, (int)value, 0 };
	if (pwrite(fd, &init, sizeof init, 0) != (ssize_t)sizeof init || fchmod(fd, file_mode(mode))) {
		int e = errno;
		unlink(tmp);
		close(fd);
		errno = e;
		return -1;
	}
	int r = link(tmp, path);
	int e = errno;
	unlink(tmp);
	if (r) {
		close(fd);
		errno = e;
		return -1;
	}
	*fd_out = fd;
	return 0;
}

API sem_t *sem_open(const char *name, int oflag, ...)
{
	char path[PATH_MAX];
	if (sem_path(path, name))
		return SEM_FAILED;
	mode_t mode = 0;
	unsigned value = 0;
	if (oflag & O_CREAT) {
		va_list ap;
		va_start(ap, oflag);
		mode = (mode_t)va_arg(ap, int);
		value = va_arg(ap, unsigned);
		va_end(ap);
		if (value > SEM_VALUE_MAX) {
			errno = EINVAL;
			return SEM_FAILED;
		}
	}
	for (;;) {
		int fd;
		/* O_CREAT | O_EXCL fails on an existing name before any access check. */
		if ((oflag & (O_CREAT | O_EXCL)) != (O_CREAT | O_EXCL)) {
			fd = open(path, O_RDWR | O_CLOEXEC | O_NOFOLLOW);
			if (fd >= 0)
				return map(fd);
			if (errno != ENOENT || !(oflag & O_CREAT))
				return SEM_FAILED;
		}
		if (!create(path, mode & ALLPERMS, value, &fd))
			return map(fd);
		if (errno != EEXIST || (oflag & O_EXCL))
			return SEM_FAILED;
		/* Another process made it first: open theirs. */
	}
}

API int sem_close(sem_t *sem)
{
	struct opened **p, *o = 0;
	__anuvad_lock(&opened_lock);
	for (p = &opened; *p; p = &(*p)->next)
		if ((*p)->s == (struct shared_sem *)sem) {
			o = *p;
			*p = o->next;
			break;
		}
	__anuvad_unlock(&opened_lock);
	if (!o) {
		errno = EBADF;
		return -1;
	}
	munmap(o->s, sizeof *o->s);
	free(o);
	return 0;
}

API int sem_unlink(const char *name)
{
	char path[PATH_MAX];
	if (sem_path(path, name))
		return -1;
	if (unlink(path)) {
		if (errno == EPERM) /* /dev/shm is sticky: someone else's */
			errno = EACCES;
		return -1;
	}
	return 0;
}

static int down(sem_t *sem, int block)
{
	struct shared_sem *s = find(sem);
	if (!s)
		return -1;
	for (;;) {
		int v = __atomic_load_n(&s->value, __ATOMIC_SEQ_CST);
		while (v > 0)
			if (__atomic_compare_exchange_n(&s->value, &v, v - 1, 0, __ATOMIC_SEQ_CST, __ATOMIC_SEQ_CST))
				return 0;
		if (!block) {
			errno = EAGAIN;
			return -1;
		}
		/* sem_post reads waiters after it raises value, so either it sees
		 * this thread or the futex sees the new value. */
		__atomic_fetch_add(&s->waiters, 1, __ATOMIC_SEQ_CST);
		long r = __anuvad_futex_wait(&s->value, 0, 0, 1);
		__atomic_fetch_sub(&s->waiters, 1, __ATOMIC_SEQ_CST);
		if (r == -4 /* Linux's EINTR */) {
			errno = EINTR;
			return -1;
		}
	}
}

API int sem_wait(sem_t *sem) { return down(sem, 1); }
API int sem_trywait(sem_t *sem) { return down(sem, 0); }

/* The non-cancelable entry points, under both of a Mac's names. */
API int sem_wait_nocancel(sem_t *sem) { return down(sem, 1); }
API int sem_wait_nocancel_dollar(sem_t *sem) __asm__("_sem_wait$NOCANCEL");
API int sem_wait_nocancel_dollar(sem_t *sem) { return down(sem, 1); }

API int sem_post(sem_t *sem)
{
	struct shared_sem *s = find(sem);
	if (!s)
		return -1;
	int v = __atomic_load_n(&s->value, __ATOMIC_SEQ_CST);
	do {
		if (v == INT_MAX) {
			errno = EOVERFLOW;
			return -1;
		}
	} while (!__atomic_compare_exchange_n(&s->value, &v, v + 1, 0, __ATOMIC_SEQ_CST, __ATOMIC_SEQ_CST));
	if (__atomic_load_n(&s->waiters, __ATOMIC_SEQ_CST))
		__anuvad_futex_wake(&s->value, 1, 1);
	return 0;
}

/* Macs have no unnamed semaphores. */
API int sem_init(sem_t *sem, int pshared, unsigned value)
{
	(void)sem, (void)pshared, (void)value;
	errno = ENOSYS;
	return -1;
}

API int sem_destroy(sem_t *sem)
{
	(void)sem;
	errno = ENOSYS;
	return -1;
}

API int sem_getvalue(sem_t *restrict sem, int *restrict value)
{
	(void)sem, (void)value;
	errno = ENOSYS;
	return -1;
}
