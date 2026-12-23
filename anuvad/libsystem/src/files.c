/* Files and directories beyond open/read/write: stat, directories, links,
 * renames, permissions, times, statvfs, realpath and fcopyfile.
 *
 * Darwin's structures differ from Linux's and are filled in here. On Intel
 * Macs the 64-bit-inode forms carry a $INODE64 suffix; Apple's headers add
 * it to the names below, so those are the names this file exports. */
#include "internal.h"
#include <copyfile.h>
#include <dirent.h>
#include <limits.h>
#include <sys/stat.h>
#include <sys/statvfs.h>
#include <sys/time.h>

#if defined(__aarch64__)
enum {
	L_getdents64 = 61, L_chdir = 49, L_fchdir = 50, L_fchmod = 52, L_fchmodat = 53, L_fchownat = 54,
	L_fchown = 55, L_truncate = 45, L_ftruncate = 46, L_linkat = 37, L_symlinkat = 36,
	L_renameat2 = 276, L_faccessat = 48, L_utimensat = 88, L_statfs = 43, L_fstatfs = 44,
	L_dup = 23, L_dup3 = 24, L_pipe2 = 59, L_fsync = 82, L_fdatasync = 83, L_umask = 166,
	L_statx = 291, L_copy_file_range = 285,
};
#else
enum {
	L_getdents64 = 217, L_chdir = 80, L_fchdir = 81, L_fchmod = 91, L_fchmodat = 268, L_fchownat = 260,
	L_fchown = 93, L_truncate = 76, L_ftruncate = 77, L_linkat = 265, L_symlinkat = 266,
	L_renameat2 = 316, L_faccessat = 269, L_utimensat = 280, L_statfs = 137, L_fstatfs = 138,
	L_dup = 32, L_dup3 = 292, L_pipe2 = 293, L_fsync = 74, L_fdatasync = 75, L_umask = 95,
	L_statx = 332, L_copy_file_range = 326,
};
#endif

#define L_AT_FDCWD (-100)
#define L_AT_SYMLINK_NOFOLLOW 0x100
#define L_AT_REMOVEDIR 0x200
#define L_AT_EACCESS 0x200
#define L_AT_SYMLINK_FOLLOW 0x400
#define L_AT_EMPTY_PATH 0x1000

static long dfd(int fd) { return fd == AT_FDCWD ? L_AT_FDCWD : fd; }

/* Darwin's AT_ flags as Linux's. */
static long at_flags(int f)
{
	long l = 0;
	if (f & AT_SYMLINK_NOFOLLOW) l |= L_AT_SYMLINK_NOFOLLOW;
	if (f & AT_SYMLINK_FOLLOW) l |= L_AT_SYMLINK_FOLLOW;
	if (f & AT_REMOVEDIR) l |= L_AT_REMOVEDIR;
	if (f & AT_EACCESS) l |= L_AT_EACCESS;
	return l;
}

/* ---- stat ---- */

struct l_statx_ts {
	int64_t sec;
	uint32_t nsec;
	int32_t pad;
};

struct l_statx {
	uint32_t mask, blksize;
	uint64_t attributes;
	uint32_t nlink, uid, gid;
	uint16_t mode, pad0;
	uint64_t ino, size, blocks, attributes_mask;
	struct l_statx_ts atime, btime, ctime, mtime;
	uint32_t rdev_major, rdev_minor, dev_major, dev_minor;
	uint64_t spare[14];
};

static dev_t mac_dev(uint32_t major, uint32_t minor) { return (dev_t)((major & 0xff) << 24 | (minor & 0xffffff)); }

static int do_stat(long dirfd, const char *path, long flags, struct stat *st)
{
	struct l_statx x;
	long r = __sys6(L_statx, dirfd, (long)path, flags, 0xfff /* STATX_BASIC_STATS | STATX_BTIME */, (long)&x, 0);
	if (__anuvad_ret(r) < 0)
		return -1;
	memset(st, 0, sizeof *st);
	st->st_dev = mac_dev(x.dev_major, x.dev_minor);
	st->st_mode = x.mode;
	st->st_nlink = x.nlink > 0xffff ? 0xffff : (nlink_t)x.nlink;
	st->st_ino = x.ino;
	st->st_uid = x.uid;
	st->st_gid = x.gid;
	st->st_rdev = mac_dev(x.rdev_major, x.rdev_minor);
	st->st_atimespec = (struct timespec){x.atime.sec, x.atime.nsec};
	st->st_mtimespec = (struct timespec){x.mtime.sec, x.mtime.nsec};
	st->st_ctimespec = (struct timespec){x.ctime.sec, x.ctime.nsec};
	/* No birth time (some file systems): macOS falls back on the change time. */
	st->st_birthtimespec = (x.mask & 0x800) ? (struct timespec){x.btime.sec, x.btime.nsec} : st->st_ctimespec;
	st->st_size = (off_t)x.size;
	st->st_blocks = (blkcnt_t)x.blocks;
	st->st_blksize = (blksize_t)x.blksize;
	return 0;
}

API int stat(const char *restrict path, struct stat *restrict st) { return do_stat(L_AT_FDCWD, path, 0, st); }
API int lstat(const char *restrict path, struct stat *restrict st) { return do_stat(L_AT_FDCWD, path, L_AT_SYMLINK_NOFOLLOW, st); }
API int fstat(int fd, struct stat *st) { return do_stat(fd, "", L_AT_EMPTY_PATH, st); }

API int fstatat(int fd, const char *path, struct stat *st, int flags)
{
	return do_stat(dfd(fd), path, at_flags(flags & AT_SYMLINK_NOFOLLOW), st);
}

/* ---- Permissions, owners, times ---- */

API int chmod(const char *path, mode_t m) { return (int)__anuvad_ret(__sys4(L_fchmodat, L_AT_FDCWD, path, m, 0)); }
API int fchmod(int fd, mode_t m) { return (int)__anuvad_ret(__sys2(L_fchmod, fd, m)); }

API int fchmodat(int fd, const char *path, mode_t m, int flags)
{
	if (flags & AT_SYMLINK_NOFOLLOW) {
		/* Linux can't change a link's own mode; a link to anything else is fine. */
		struct stat st;
		if (fstatat(fd, path, &st, AT_SYMLINK_NOFOLLOW))
			return -1;
		if (S_ISLNK(st.st_mode)) {
			errno = EOPNOTSUPP;
			return -1;
		}
	}
	return (int)__anuvad_ret(__sys4(L_fchmodat, dfd(fd), path, m, 0));
}

API int chown(const char *path, uid_t u, gid_t g) { return (int)__anuvad_ret(__sys6(L_fchownat, L_AT_FDCWD, (long)path, (int)u, (int)g, 0, 0)); }
API int lchown(const char *path, uid_t u, gid_t g) { return (int)__anuvad_ret(__sys6(L_fchownat, L_AT_FDCWD, (long)path, (int)u, (int)g, L_AT_SYMLINK_NOFOLLOW, 0)); }
API int fchown(int fd, uid_t u, gid_t g) { return (int)__anuvad_ret(__sys3(L_fchown, fd, (int)u, (int)g)); }

API int fchownat(int fd, const char *path, uid_t u, gid_t g, int flags)
{
	return (int)__anuvad_ret(__sys6(L_fchownat, dfd(fd), (long)path, (int)u, (int)g, at_flags(flags), 0));
}

API mode_t umask(mode_t m) { return (mode_t)__sys1(L_umask, m); }

/* Darwin's UTIME_NOW and UTIME_OMIT as Linux's. */
static long times_arg(const struct timespec in[2], struct timespec out[2])
{
	if (!in)
		return 0;
	for (int i = 0; i < 2; i++) {
		out[i] = in[i];
		if (in[i].tv_nsec == UTIME_NOW)
			out[i].tv_nsec = (1L << 30) - 1;
		else if (in[i].tv_nsec == UTIME_OMIT)
			out[i].tv_nsec = (1L << 30) - 2;
	}
	return (long)out;
}

API int utimensat(int fd, const char *path, const struct timespec times[2], int flags)
{
	struct timespec t[2];
	return (int)__anuvad_ret(__sys4(L_utimensat, dfd(fd), path, times_arg(times, t), at_flags(flags)));
}

API int futimens(int fd, const struct timespec times[2])
{
	struct timespec t[2];
	return (int)__anuvad_ret(__sys4(L_utimensat, fd, 0, times_arg(times, t), 0));
}

static int timevals(int fd, const char *path, const struct timeval tv[2], long flags)
{
	struct timespec t[2], *tp = 0;
	if (tv) {
		for (int i = 0; i < 2; i++)
			t[i] = (struct timespec){tv[i].tv_sec, (long)tv[i].tv_usec * 1000};
		tp = t;
	}
	return (int)__anuvad_ret(__sys4(L_utimensat, fd, path, (long)tp, flags));
}

API int utimes(const char *path, const struct timeval tv[2]) { return timevals(L_AT_FDCWD, path, tv, 0); }
API int lutimes(const char *path, const struct timeval tv[2]) { return timevals(L_AT_FDCWD, path, tv, L_AT_SYMLINK_NOFOLLOW); }
API int futimes(int fd, const struct timeval tv[2]) { return timevals(fd, 0, tv, 0); }

API int access(const char *path, int mode) { return (int)__anuvad_ret(__sys4(L_faccessat, L_AT_FDCWD, path, mode, 0)); }

API int faccessat(int fd, const char *path, int mode, int flags)
{
	/* The kernel's faccessat takes no flags; faccessat2 (439 on both) does. */
	if (!flags)
		return (int)__anuvad_ret(__sys4(L_faccessat, dfd(fd), path, mode, 0));
	return (int)__anuvad_ret(__sys4(439, dfd(fd), path, mode, at_flags(flags)));
}

/* ---- Names: links, renames, removal ---- */

API int link(const char *from, const char *to) { return (int)__anuvad_ret(__sys6(L_linkat, L_AT_FDCWD, (long)from, L_AT_FDCWD, (long)to, 0, 0)); }

API int linkat(int fd1, const char *from, int fd2, const char *to, int flags)
{
	return (int)__anuvad_ret(__sys6(L_linkat, dfd(fd1), (long)from, dfd(fd2), (long)to, at_flags(flags), 0));
}

API int symlink(const char *target, const char *path) { return (int)__anuvad_ret(__sys3(L_symlinkat, target, L_AT_FDCWD, path)); }
API int symlinkat(const char *target, int fd, const char *path) { return (int)__anuvad_ret(__sys3(L_symlinkat, target, dfd(fd), path)); }

API ssize_t readlinkat(int fd, const char *restrict path, char *restrict buf, size_t n)
{
	return __anuvad_ret(__sys4(SYS_readlinkat, dfd(fd), path, buf, n));
}

API int rename(const char *from, const char *to) { return (int)__anuvad_ret(__sys6(L_renameat2, L_AT_FDCWD, (long)from, L_AT_FDCWD, (long)to, 0, 0)); }

API int renameat(int fd1, const char *from, int fd2, const char *to)
{
	return (int)__anuvad_ret(__sys6(L_renameat2, dfd(fd1), (long)from, dfd(fd2), (long)to, 0, 0));
}

API int unlinkat(int fd, const char *path, int flags) { return (int)__anuvad_ret(__sys3(SYS_unlinkat, dfd(fd), path, at_flags(flags))); }
API int mkdirat(int fd, const char *path, mode_t m) { return (int)__anuvad_ret(__sys3(SYS_mkdirat, dfd(fd), path, m)); }

API int remove(const char *path)
{
	struct stat st;
	if (lstat(path, &st))
		return -1;
	return S_ISDIR(st.st_mode) ? rmdir(path) : unlink(path);
}

/* ---- Sizes, syncing, descriptors ---- */

API int truncate(const char *path, off_t n) { return (int)__anuvad_ret(__sys2(L_truncate, path, n)); }
API int ftruncate(int fd, off_t n) { return (int)__anuvad_ret(__sys2(L_ftruncate, fd, n)); }
API int fsync(int fd) { return (int)__anuvad_ret(__sys1(L_fsync, fd)); }
API int chdir(const char *path) { return (int)__anuvad_ret(__sys1(L_chdir, path)); }
API int fchdir(int fd) { return (int)__anuvad_ret(__sys1(L_fchdir, fd)); }
API int dup(int fd) { return (int)__anuvad_ret(__sys1(L_dup, fd)); }

API int dup2(int fd, int to)
{
	if (fd == to) {
		/* dup3 refuses this; dup2 checks fd is open and returns it. */
		if (__anuvad_ret(__sys2(SYS_fcntl, fd, 1 /* F_GETFD */)) < 0)
			return -1;
		return to;
	}
	return (int)__anuvad_ret(__sys3(L_dup3, fd, to, 0));
}

API int pipe(int fds[2]) { return (int)__anuvad_ret(__sys2(L_pipe2, fds, 0)); }

/* ---- Directories ---- */

/* DIR is Apple's; the entry readdir hands out lives after it. */
struct dir {
	DIR d;
	struct dirent ent;
};

#define DIRBUF 32768

/* Linux's struct linux_dirent64. */
struct l_dirent {
	uint64_t ino;
	int64_t off;
	uint16_t reclen;
	uint8_t type;
	char name[];
};

API DIR *fdopendir(int fd)
{
	struct stat st;
	if (fstat(fd, &st))
		return 0;
	if (!S_ISDIR(st.st_mode)) {
		errno = ENOTDIR;
		return 0;
	}
	struct dir *d = calloc(1, sizeof *d);
	char *buf = malloc(DIRBUF);
	if (!d || !buf) {
		free(d);
		free(buf);
		errno = ENOMEM;
		return 0;
	}
	d->d.__dd_fd = fd;
	d->d.__dd_buf = buf;
	d->d.__dd_len = DIRBUF;
	/* Close the descriptor across exec, as macOS's fdopendir does. */
	__sys3(SYS_fcntl, fd, 2 /* F_SETFD */, 1 /* FD_CLOEXEC */);
	return &d->d;
}

API DIR *opendir(const char *path)
{
	int fd = open(path, O_RDONLY | O_DIRECTORY | O_CLOEXEC);
	if (fd < 0)
		return 0;
	DIR *d = fdopendir(fd);
	if (!d) {
		int e = errno;
		close(fd);
		errno = e;
	}
	return d;
}

API int closedir(DIR *d)
{
	int fd = d->__dd_fd;
	free(d->__dd_buf);
	free(d);
	return close(fd);
}

API struct dirent *readdir(DIR *d)
{
	struct dir *dd = (struct dir *)d;
	if (d->__dd_loc >= d->__dd_size) {
		long n = __sys3(L_getdents64, d->__dd_fd, d->__dd_buf, d->__dd_len);
		if (n <= 0) {
			if (n < 0)
				__anuvad_ret(n);
			return 0; /* the end: errno untouched */
		}
		d->__dd_size = (size_t)n;
		d->__dd_loc = 0;
	}
	struct l_dirent *l = (struct l_dirent *)(d->__dd_buf + d->__dd_loc);
	d->__dd_loc += l->reclen;
	d->__dd_seek = l->off;
	struct dirent *e = &dd->ent;
	size_t len = strnlen(l->name, sizeof e->d_name - 1);
	e->d_ino = l->ino;
	e->d_seekoff = (uint64_t)l->off;
	e->d_type = l->type; /* DT_ values are the same */
	e->d_namlen = (uint16_t)len;
	memcpy(e->d_name, l->name, len);
	e->d_name[len] = 0;
	e->d_reclen = (uint16_t)((offsetof(struct dirent, d_name) + len + 1 + 3) & ~3u);
	return e;
}

API int readdir_r(DIR *d, struct dirent *entry, struct dirent **result)
{
	int e = errno;
	errno = 0;
	struct dirent *r = readdir(d);
	int err = errno;
	errno = e;
	if (!r) {
		*result = 0;
		return err;
	}
	memcpy(entry, r, offsetof(struct dirent, d_name) + r->d_namlen + 1);
	*result = entry;
	return 0;
}

API long telldir(DIR *d)
{
	/* Where the next entry is: the last one's d_off, which seekdir accepts. */
	return d->__dd_seek;
}

API void seekdir(DIR *d, long pos)
{
	lseek(d->__dd_fd, pos, SEEK_SET);
	d->__dd_loc = d->__dd_size = 0;
	d->__dd_seek = pos;
}

API void rewinddir(DIR *d) { seekdir(d, 0); }
API int dirfd(DIR *d) { return d->__dd_fd; }

API int alphasort(const struct dirent **a, const struct dirent **b) { return strcmp((*a)->d_name, (*b)->d_name); }

API int scandir(const char *path, struct dirent ***list, int (*select)(const struct dirent *),
		int (*compar)(const struct dirent **, const struct dirent **))
{
	DIR *d = opendir(path);
	if (!d)
		return -1;
	struct dirent **v = 0, *e;
	size_t n = 0, cap = 0;
	while ((e = readdir(d))) {
		if (select && !select(e))
			continue;
		if (n == cap) {
			struct dirent **nv = realloc(v, sizeof *v * (cap = cap ? cap * 2 : 16));
			if (!nv)
				goto fail;
			v = nv;
		}
		size_t sz = offsetof(struct dirent, d_name) + e->d_namlen + 1;
		if (!(v[n] = malloc(sz)))
			goto fail;
		memcpy(v[n++], e, sz);
	}
	closedir(d);
	if (compar && n)
		qsort(v, n, sizeof *v, (int (*)(const void *, const void *))compar);
	*list = v;
	return (int)n;
fail:
	while (n)
		free(v[--n]);
	free(v);
	closedir(d);
	errno = ENOMEM;
	return -1;
}

/* ---- File systems ---- */

struct l_statfs {
	long type, bsize, blocks, bfree, bavail, files, ffree;
	int fsid[2];
	long namelen, frsize, flags, spare[4];
};

static int to_statvfs(long r, const struct l_statfs *s, struct statvfs *v)
{
	if (__anuvad_ret(r) < 0)
		return -1;
	/* Darwin counts in 32 bits: grow the fragment size until they fit, as macOS does. */
	unsigned long frsize = (unsigned long)(s->frsize ? s->frsize : s->bsize);
	uint64_t blocks = (uint64_t)s->blocks, bfree = (uint64_t)s->bfree, bavail = (uint64_t)s->bavail;
	while (blocks > UINT_MAX) {
		blocks >>= 1;
		bfree >>= 1;
		bavail >>= 1;
		frsize <<= 1;
	}
	memset(v, 0, sizeof *v);
	v->f_bsize = (unsigned long)s->bsize;
	v->f_frsize = frsize;
	v->f_blocks = (fsblkcnt_t)blocks;
	v->f_bfree = (fsblkcnt_t)bfree;
	v->f_bavail = (fsblkcnt_t)bavail;
	uint64_t files = (uint64_t)s->files, ffree = (uint64_t)s->ffree;
	v->f_files = files > UINT_MAX ? UINT_MAX : (fsfilcnt_t)files;
	v->f_ffree = ffree > UINT_MAX ? UINT_MAX : (fsfilcnt_t)ffree;
	v->f_favail = v->f_ffree;
	v->f_fsid = (unsigned long)(unsigned)s->fsid[0];
	v->f_flag = (unsigned long)s->flags & (ST_RDONLY | ST_NOSUID);
	v->f_namemax = (unsigned long)s->namelen;
	return 0;
}

API int statvfs(const char *restrict path, struct statvfs *restrict v)
{
	struct l_statfs s;
	return to_statvfs(__sys2(L_statfs, path, &s), &s, v);
}

API int fstatvfs(int fd, struct statvfs *v)
{
	struct l_statfs s;
	return to_statvfs(__sys2(L_fstatfs, fd, &s), &s, v);
}

/* ---- realpath ---- */

/* Every part must exist, as on macOS; links are followed, up to 32. */
static char *resolve(const char *path, char *out)
{
	if (!path) {
		errno = EINVAL;
		return 0;
	}
	if (!*path) {
		errno = ENOENT;
		return 0;
	}
	char res[PATH_MAX], left[PATH_MAX], next[PATH_MAX], link[PATH_MAX];
	size_t rlen;
	int links = 0;
	if (*path == '/') {
		strcpy(res, "/");
		rlen = 1;
		if (strlcpy(left, path + 1, sizeof left) >= sizeof left)
			goto toolong;
	} else {
		if (!getcwd(res, sizeof res))
			return 0;
		rlen = strlen(res);
		if (strlcpy(left, path, sizeof left) >= sizeof left)
			goto toolong;
	}
	while (*left) {
		char *slash = strchr(left, '/');
		size_t n = slash ? (size_t)(slash - left) : strlen(left);
		memcpy(next, left, n);
		next[n] = 0;
		memmove(left, slash ? slash + 1 : left + n, strlen(slash ? slash + 1 : left + n) + 1);
		if (!n || !strcmp(next, "."))
			continue;
		if (!strcmp(next, "..")) {
			if (rlen > 1) {
				res[rlen - 1] = 0;
				char *q = strrchr(res, '/');
				rlen = (size_t)(q - res) + 1;
				res[rlen] = 0;
			}
			continue;
		}
		if (res[rlen - 1] != '/') {
			if (rlen + 1 >= sizeof res)
				goto toolong;
			res[rlen++] = '/';
			res[rlen] = 0;
		}
		if (rlen + n >= sizeof res)
			goto toolong;
		memcpy(res + rlen, next, n + 1);
		rlen += n;
		struct stat st;
		if (lstat(res, &st))
			return 0;
		if (S_ISLNK(st.st_mode)) {
			if (++links > 32) {
				errno = ELOOP;
				return 0;
			}
			ssize_t ln = readlink(res, link, sizeof link - 1);
			if (ln < 0)
				return 0;
			link[ln] = 0;
			if (*link == '/') {
				strcpy(res, "/");
				rlen = 1;
			} else {
				/* Back up to the link's directory. */
				char *q = strrchr(res, '/');
				rlen = (size_t)(q - res) + 1;
				res[rlen] = 0;
			}
			/* What's left goes after the link's target. */
			if (*left) {
				if (ln + 1 + strlen(left) >= sizeof link)
					goto toolong;
				link[ln] = '/';
				strcpy(link + ln + 1, left);
			}
			strcpy(left, link);
		} else if (!S_ISDIR(st.st_mode) && *left) {
			/* A file with more after it: only slashes may follow, as macOS allows. */
			const char *p = left;
			while (*p == '/')
				p++;
			if (*p) {
				errno = ENOTDIR;
				return 0;
			}
			*left = 0;
		}
	}
	if (rlen > 1 && res[rlen - 1] == '/')
		res[--rlen] = 0;
	if (!out && !(out = malloc(PATH_MAX)))
		return 0;
	memcpy(out, res, rlen + 1);
	return out;
toolong:
	errno = ENAMETOOLONG;
	return 0;
}

/* Apple's headers name this one realpath$DARWIN_EXTSN; the plain name is the old one, the same here. */
API char *realpath(const char *restrict path, char *restrict out) { return resolve(path, out); }
API char *__anuvad_realpath_plain(const char *path, char *out) __asm__("_realpath");
char *__anuvad_realpath_plain(const char *path, char *out) { return resolve(path, out); }

/* ---- copyfile ---- */

struct _copyfile_state {
	int unused;
};

API copyfile_state_t copyfile_state_alloc(void) { return calloc(1, sizeof(struct _copyfile_state)); }

API int copyfile_state_free(copyfile_state_t s)
{
	free(s);
	return 0;
}

API int fcopyfile(int from, int to, copyfile_state_t s, copyfile_flags_t flags)
{
	struct stat st;
	if (fstat(from, &st))
		return -1;
	if (flags & COPYFILE_DATA) {
		for (;;) {
			long n = __sys6(L_copy_file_range, from, 0, to, 0, 1 << 30, 0);
			if (n == 0)
				break;
			if (n > 0)
				continue;
			if (n != -18 /* EXDEV */ && n != -38 /* ENOSYS */ && n != -22 /* EINVAL */ && n != -95) {
				__anuvad_ret(n);
				return -1;
			}
			/* Not across these files: copy by hand. */
			char *buf = malloc(1 << 16);
			if (!buf) {
				errno = ENOMEM;
				return -1;
			}
			ssize_t r;
			while ((r = read(from, buf, 1 << 16)) > 0)
				for (ssize_t done = 0; done < r;) {
					ssize_t w = write(to, buf + done, (size_t)(r - done));
					if (w < 0) {
						free(buf);
						return -1;
					}
					done += w;
				}
			free(buf);
			if (r < 0)
				return -1;
			break;
		}
	}
	if (flags & COPYFILE_STAT) {
		fchmod(to, st.st_mode & 07777);
		struct timespec t[2] = {st.st_atimespec, st.st_mtimespec};
		futimens(to, t);
	}
	return 0;
}
