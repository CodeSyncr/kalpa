/* Temporary names: mkstemp, mkdtemp and the rest, as macOS makes them
 * (Libc's stdio/FreeBSD/mktemp.c): the trailing X's become random letters
 * and digits; on a clash the name counts on through every combination
 * from there, then fails with EEXIST. The directory part must exist. */
#include "internal.h"
#include <sys/param.h>
#include <sys/stat.h>

#define MKOSTEMP_FLAGS (O_APPEND | O_SHLOCK | O_EXLOCK | O_CLOEXEC)

static const char padchar[] = "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";

enum { DONE, NEXT, FAIL };

/* What each function does with a name: 0 to try another one. */
struct want {
	enum { W_FILE, W_DIR, W_NAME } kind;
	int flags; /* W_FILE: open's extra flags */
	int fd;
};

static int attempt(int dfd, const char *path, struct want *w)
{
	struct stat st;
	switch (w->kind) {
	case W_FILE:
		w->fd = openat(dfd, path, O_CREAT | O_EXCL | O_RDWR | w->flags, 0600);
		if (w->fd >= 0)
			return DONE;
		return errno == EEXIST ? NEXT : FAIL;
	case W_DIR:
		if (mkdirat(dfd, path, 0700) == 0)
			return DONE;
		return errno == EEXIST ? NEXT : FAIL;
	default:
		/* mktemp: a name nothing has yet. */
		if (fstatat(dfd, path, &st, AT_SYMLINK_NOFOLLOW))
			return errno == ENOENT ? DONE : FAIL;
		return NEXT;
	}
}

/* 1 when done, 0 with errno set when not. */
static int find_temp_path(int dfd, char *path, int slen, int stat_base_dir, struct want *w)
{
	char first[MAXPATHLEN];
	if (slen < 0) {
		errno = EINVAL;
		return 0;
	}
	char *end = path + strlen(path);
	if (end - path >= MAXPATHLEN) {
		errno = ENAMETOOLONG;
		return 0;
	}
	char *suffix = end - slen, *p = suffix - 1;
	if (p < path || strchr(suffix, '/')) {
		errno = EINVAL;
		return 0;
	}
	while (p >= path && *p == 'X')
		*p-- = padchar[arc4random_uniform(sizeof padchar - 1)];
	char *start = p + 1;
	memcpy(first, start, (size_t)(suffix - start));
	if (stat_base_dir)
		for (; p > path; --p)
			if (*p == '/') {
				struct stat st;
				*p = '\0';
				int r = fstatat(dfd, path, &st, 0);
				*p = '/';
				if (r != 0)
					return 0;
				if (!S_ISDIR(st.st_mode)) {
					errno = ENOTDIR;
					return 0;
				}
				break;
			}
	for (;;) {
		switch (attempt(dfd, path, w)) {
		case DONE:
			return 1;
		case FAIL:
			return 0;
		}
		/* The next name: count on from the first one tried, carrying left to right. */
		for (char *t = start, *c = first;; ++t, ++c) {
			if (t == suffix) {
				errno = EEXIST;
				return 0;
			}
			const char *pad = strchr(padchar, *t);
			if (!pad) {
				errno = EIO;
				return 0;
			}
			*t = *++pad ? *pad : padchar[0];
			if (*t != *c)
				break;
		}
	}
}

static int file_temp(int dfd, char *path, int slen, int flags, int check_flags)
{
	if (check_flags && (flags & ~MKOSTEMP_FLAGS)) {
		errno = EINVAL;
		return -1;
	}
	struct want w = {W_FILE, flags, -1};
	return find_temp_path(dfd, path, slen, 1, &w) ? w.fd : -1;
}

API int mkostemps(char *path, int slen, int flags) { return file_temp(AT_FDCWD, path, slen, flags, 1); }
API int mkostempsat_np(int dfd, char *path, int slen, int flags) { return file_temp(dfd, path, slen, flags, 1); }
API int mkstemps(char *path, int slen) { return file_temp(AT_FDCWD, path, slen, 0, 0); }
API int mkstempsat_np(int dfd, char *path, int slen) { return file_temp(dfd, path, slen, 0, 0); }
API int mkostemp(char *path, int flags) { return file_temp(AT_FDCWD, path, 0, flags, 1); }
API int mkstemp(char *path) { return file_temp(AT_FDCWD, path, 0, 0, 0); }

API char *mkdtempat_np(int dfd, char *path)
{
	struct want w = {W_DIR, 0, -1};
	return find_temp_path(dfd, path, 0, 1, &w) ? path : 0;
}

API char *mkdtemp(char *path) { return mkdtempat_np(AT_FDCWD, path); }

API char *mktemp(char *path)
{
	struct want w = {W_NAME, 0, -1};
	return find_temp_path(AT_FDCWD, path, 0, 0, &w) ? path : 0;
}
