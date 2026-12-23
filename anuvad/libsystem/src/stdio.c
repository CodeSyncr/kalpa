/* <stdio.h>. FILE has macOS's layout, because programs built on a Mac
 * reach into it: the SDK's putc and getc macros update _p, _w and _r
 * themselves and call __swbuf and __srget only when the buffer runs out. */
#include "internal.h"

/* FILE, its flags, EOF and BUFSIZ are the SDK's (<stdio.h>, <_stdio.h>). */
_Static_assert(sizeof(FILE) == 152, "FILE must match macOS");

/* The SDK makes these macros over __sgetc and __sputc; libSystem also
 * exports them as functions, as a Mac's does. */
#undef getc_unlocked
#undef getchar_unlocked
#undef putc_unlocked
#undef putchar_unlocked
#undef getc
#undef putc
#undef getchar
#undef putchar
#undef feof
#undef ferror
#undef clearerr
#undef fileno
#undef feof_unlocked
#undef ferror_unlocked
#undef clearerr_unlocked
#undef fileno_unlocked

API FILE __sF[3];
API FILE *__stdinp = &__sF[0];
API FILE *__stdoutp = &__sF[1];
API FILE *__stderrp = &__sF[2];

static unsigned char inbuf[BUFSIZ * 4], outbuf[BUFSIZ * 4];

#define MAX_OPEN 256
static FILE *open_files[MAX_OPEN];

static int is_tty(int fd)
{
	unsigned char termios[64];
	return __sys3(SYS_ioctl, fd, 0x5401 /* TCGETS */, termios) == 0;
}

void __anuvad_stdio_init(void)
{
	__sF[0] = (FILE){._flags = __SRD, ._file = 0, ._bf = {inbuf, sizeof inbuf}, ._p = inbuf};
	__sF[1] = (FILE){._flags = __SWR, ._file = 1, ._bf = {outbuf, sizeof outbuf}, ._p = outbuf};
	__sF[2] = (FILE){._flags = __SWR | __SNBF, ._file = 2, ._bf = {__sF[2]._nbuf, 1}};
	__sF[2]._p = __sF[2]._nbuf;
	__sF[2]._bf._base = __sF[2]._nbuf;
	if (is_tty(1)) {
		__sF[1]._flags |= __SLBF;
		__sF[1]._lbfsize = -(int)sizeof outbuf;
	} else {
		__sF[1]._w = sizeof outbuf;
	}
}

/* Writes the buffer out; leaves it empty and ready for more. */
static int sflush(FILE *fp)
{
	if (!(fp->_flags & (__SWR | __SRW)) || !fp->_bf._base)
		return 0;
	unsigned char *p = fp->_bf._base;
	long n = fp->_p - p;
	fp->_p = p;
	fp->_w = (fp->_flags & (__SLBF | __SNBF)) ? 0 : fp->_bf._size;
	while (n > 0) {
		long w;
		if (fp->_write)
			w = fp->_write(fp->_cookie, (const char *)p, (int)n);
		else
			w = __anuvad_ret(__sys3(SYS_write, fp->_file, p, n));
		if (w <= 0) {
			if (w < 0 && errno == EINTR)
				continue;
			fp->_flags |= __SERR;
			return EOF;
		}
		p += w;
		n -= w;
	}
	return 0;
}

static int can_write(FILE *fp)
{
	if (fp->_flags & __SRD) {
		if (!(fp->_flags & __SRW)) {
			errno = EBADF;
			fp->_flags |= __SERR;
			return 0;
		}
		/* Switching from reading to writing. */
		fp->_flags &= ~(__SRD | __SEOF);
		fp->_r = 0;
		fp->_p = fp->_bf._base;
		fp->_flags |= __SWR;
	}
	if (!fp->_bf._base) {
		unsigned char *b = malloc(BUFSIZ);
		if (b) {
			fp->_bf._base = b;
			fp->_bf._size = BUFSIZ;
			fp->_flags |= __SMBF;
		} else {
			fp->_flags |= __SNBF;
			fp->_bf._base = fp->_nbuf;
			fp->_bf._size = 1;
		}
		fp->_p = fp->_bf._base;
		if (fp->_flags & __SLBF)
			fp->_lbfsize = -fp->_bf._size;
	}
	fp->_flags |= __SWR;
	return 1;
}

/* The slow path of putc: called when the buffer is full, at a newline on a
 * line-buffered stream, or on every character of an unbuffered one. */
API int __swbuf(int c, FILE *fp)
{
	fp->_w = fp->_lbfsize;
	if (!can_write(fp))
		return EOF;
	c = (unsigned char)c;
	long n = fp->_p - fp->_bf._base;
	if (n >= fp->_bf._size) {
		if (sflush(fp))
			return EOF;
		n = 0;
	}
	fp->_w--;
	*fp->_p++ = (unsigned char)c;
	if (++n == fp->_bf._size || ((fp->_flags & __SLBF) && c == '\n'))
		if (sflush(fp))
			return EOF;
	return c;
}

API int fflush(FILE *fp)
{
	if (!fp) {
		__anuvad_stdio_flush_all();
		return 0;
	}
	if (fp->_flags & __SWR)
		return sflush(fp);
	return 0;
}

void __anuvad_stdio_flush_all(void)
{
	for (int i = 0; i < 3; i++)
		if (__sF[i]._flags & __SWR)
			sflush(&__sF[i]);
	for (int i = 0; i < MAX_OPEN; i++)
		if (open_files[i] && (open_files[i]->_flags & __SWR))
			sflush(open_files[i]);
}

/* Writes n bytes through the buffer. */
static size_t swrite(FILE *fp, const void *data, size_t n)
{
	const unsigned char *s = data;
	if (!can_write(fp))
		return 0;
	size_t done = 0;
	if (fp->_flags & __SNBF) {
		if (sflush(fp))
			return 0;
		while (done < n) {
			long w = fp->_write ? fp->_write(fp->_cookie, (const char *)s + done, (int)(n - done))
					    : __anuvad_ret(__sys3(SYS_write, fp->_file, s + done, n - done));
			if (w <= 0) {
				if (w < 0 && errno == EINTR)
					continue;
				fp->_flags |= __SERR;
				break;
			}
			done += (size_t)w;
		}
		return done;
	}
	while (done < n) {
		long room = fp->_bf._size - (fp->_p - fp->_bf._base);
		if (room <= 0) {
			if (sflush(fp))
				return done;
			continue;
		}
		size_t k = n - done < (size_t)room ? n - done : (size_t)room;
		memcpy(fp->_p, s + done, k);
		fp->_p += k;
		done += k;
		/* putc's macro counts _w down: the room left, or on a line-buffered
		   stream minus what's waiting in the buffer. */
		if (fp->_flags & __SLBF)
			fp->_w = -(int)(fp->_p - fp->_bf._base);
		else
			fp->_w -= (int)k;
	}
	if (fp->_flags & __SLBF) {
		for (size_t i = n; i > 0; i--)
			if (s[i - 1] == '\n') {
				if (sflush(fp))
					return done;
				break;
			}
	}
	return done;
}

API size_t fwrite(const void *p, size_t size, size_t count, FILE *fp)
{
	size_t total;
	if (!size || !count || __builtin_mul_overflow(size, count, &total))
		return 0;
	return swrite(fp, p, total) / size;
}

API int fputc(int c, FILE *fp)
{
	unsigned char ch = (unsigned char)c;
	return swrite(fp, &ch, 1) == 1 ? ch : EOF;
}

API int putc(int c, FILE *fp) { return fputc(c, fp); }
API int putc_unlocked(int c, FILE *fp) { return fputc(c, fp); }
API int putchar(int c) { return fputc(c, __stdoutp); }
API int putchar_unlocked(int c) { return fputc(c, __stdoutp); }

API int fputs(const char *s, FILE *fp)
{
	size_t n = strlen(s);
	return swrite(fp, s, n) == n ? 0 : EOF;
}

API int puts(const char *s)
{
	size_t n = strlen(s);
	if (swrite(__stdoutp, s, n) != n || swrite(__stdoutp, "\n", 1) != 1)
		return EOF;
	return 0;
}

/* ---- Reading ---- */

static int can_read(FILE *fp)
{
	if (fp->_flags & __SWR) {
		if (!(fp->_flags & __SRW)) {
			errno = EBADF;
			fp->_flags |= __SERR;
			return 0;
		}
		if (sflush(fp))
			return 0;
		fp->_flags &= ~__SWR;
		fp->_w = 0;
		fp->_lbfsize = 0;
	}
	if (!fp->_bf._base) {
		unsigned char *b = malloc(BUFSIZ);
		if (b) {
			fp->_bf._base = b;
			fp->_bf._size = BUFSIZ;
			fp->_flags |= __SMBF;
		} else {
			fp->_bf._base = fp->_nbuf;
			fp->_bf._size = 1;
		}
	}
	fp->_flags |= __SRD;
	return 1;
}

/* Fills the buffer; returns 0, or EOF at the end or on an error. */
static int srefill(FILE *fp)
{
	fp->_r = 0;
	if (fp->_flags & __SEOF)
		return EOF;
	if (!can_read(fp))
		return EOF;
	/* Reading from a terminal shows what's waiting on stdout first. */
	if (fp == __stdinp && (__stdoutp->_flags & (__SLBF | __SNBF)) && (__stdoutp->_flags & __SWR))
		sflush(__stdoutp);
	long n;
	for (;;) {
		n = fp->_read ? fp->_read(fp->_cookie, (char *)fp->_bf._base, fp->_bf._size)
			      : __anuvad_ret(__sys3(SYS_read, fp->_file, fp->_bf._base, fp->_bf._size));
		if (n < 0 && errno == EINTR)
			continue;
		break;
	}
	fp->_p = fp->_bf._base;
	if (n <= 0) {
		fp->_flags |= n == 0 ? __SEOF : __SERR;
		return EOF;
	}
	fp->_r = (int)n;
	return 0;
}

API int __srget(FILE *fp)
{
	if (srefill(fp) == 0) {
		fp->_r--;
		return *fp->_p++;
	}
	return EOF;
}

API int fgetc(FILE *fp)
{
	if (fp->_r > 0 && (fp->_flags & __SRD)) {
		fp->_r--;
		return *fp->_p++;
	}
	return __srget(fp);
}

API int getc(FILE *fp) { return fgetc(fp); }
API int getc_unlocked(FILE *fp) { return fgetc(fp); }
API int getchar(void) { return fgetc(__stdinp); }
API int getchar_unlocked(void) { return fgetc(__stdinp); }

API int ungetc(int c, FILE *fp)
{
	if (c == EOF || !(fp->_flags & __SRD) || fp->_p <= fp->_bf._base)
		return EOF;
	fp->_flags &= ~__SEOF;
	*--fp->_p = (unsigned char)c;
	fp->_r++;
	return (unsigned char)c;
}

API size_t fread(void *p, size_t size, size_t count, FILE *fp)
{
	size_t total;
	if (!size || !count || __builtin_mul_overflow(size, count, &total))
		return 0;
	unsigned char *d = p;
	size_t done = 0;
	if (!(fp->_flags & __SRD) && !can_read(fp))
		return 0;
	while (done < total) {
		if (fp->_r <= 0 && srefill(fp))
			break;
		size_t k = total - done < (size_t)fp->_r ? total - done : (size_t)fp->_r;
		memcpy(d + done, fp->_p, k);
		fp->_p += k;
		fp->_r -= (int)k;
		done += k;
	}
	return done / size;
}

API char *fgets(char *s, int n, FILE *fp)
{
	if (n <= 0)
		return 0;
	int i = 0;
	while (i < n - 1) {
		int c = fgetc(fp);
		if (c == EOF)
			break;
		s[i++] = (char)c;
		if (c == '\n')
			break;
	}
	if (i == 0)
		return 0;
	s[i] = 0;
	return s;
}

API ssize_t getdelim(char **line, size_t *cap, int delim, FILE *fp)
{
	size_t n = 0;
	for (;;) {
		int c = fgetc(fp);
		if (c == EOF)
			break;
		if (!*line || n + 2 > *cap) {
			size_t nc = *cap ? *cap * 2 : 128;
			char *nl = malloc(nc);
			if (!nl)
				return -1;
			if (*line) {
				memcpy(nl, *line, n);
				free(*line);
			}
			*line = nl;
			*cap = nc;
		}
		(*line)[n++] = (char)c;
		if (c == delim)
			break;
	}
	if (n == 0)
		return -1;
	(*line)[n] = 0;
	return (ssize_t)n;
}

API ssize_t getline(char **line, size_t *cap, FILE *fp) { return getdelim(line, cap, '\n', fp); }

/* ---- Status ---- */

API int feof(FILE *fp) { return (fp->_flags & __SEOF) != 0; }
API int ferror(FILE *fp) { return (fp->_flags & __SERR) != 0; }
API void clearerr(FILE *fp) { fp->_flags &= ~(__SERR | __SEOF); }
API int fileno(FILE *fp) { return fp->_file; }
API void flockfile(FILE *fp) { (void)fp; }
API void funlockfile(FILE *fp) { (void)fp; }
API int ftrylockfile(FILE *fp) { (void)fp; return 0; }

API int setvbuf(FILE *fp, char *buf, int mode, size_t size)
{
	/* _IOFBF 0, _IOLBF 1, _IONBF 2 */
	sflush(fp);
	if (fp->_flags & __SMBF)
		free(fp->_bf._base);
	fp->_flags &= ~(__SLBF | __SNBF | __SMBF);
	fp->_lbfsize = 0;
	fp->_w = 0;
	if (mode == 2) {
		fp->_flags |= __SNBF;
		fp->_bf._base = fp->_nbuf;
		fp->_bf._size = 1;
	} else {
		if (!buf) {
			if (!size)
				size = BUFSIZ;
			buf = malloc(size);
			if (!buf)
				return EOF;
			fp->_flags |= __SMBF;
		}
		fp->_bf._base = (unsigned char *)buf;
		fp->_bf._size = (int)size;
		if (mode == 1) {
			fp->_flags |= __SLBF;
			fp->_lbfsize = -(int)size;
		} else if (fp->_flags & __SWR) {
			fp->_w = (int)size;
		}
	}
	fp->_p = fp->_bf._base;
	return 0;
}

API void setbuf(FILE *fp, char *buf) { setvbuf(fp, buf, buf ? 0 : 2, BUFSIZ); }
API int setlinebuf(FILE *fp) { return setvbuf(fp, 0, _IOLBF, 0); }

/* ---- Opening files (macOS's open flags, turned into Linux's) ---- */

int __anuvad_open_flags(int mac);

static int mode_flags(const char *mode, short *flags)
{
	int o;
	switch (*mode++) {
	case 'r': *flags = __SRD; o = 0; break;
	case 'w': *flags = __SWR; o = 0x1 | 0x200 | 0x400; break; /* O_WRONLY|O_CREAT|O_TRUNC */
	case 'a': *flags = __SWR | __SAPP; o = 0x1 | 0x200 | 0x8; break; /* O_WRONLY|O_CREAT|O_APPEND */
	default: errno = EINVAL; return -1;
	}
	for (; *mode; mode++) {
		if (*mode == '+') {
			*flags = (short)((*flags & ~(__SRD | __SWR)) | __SRW);
			o = (o & ~0x3) | 0x2;
		} else if (*mode == 'x') {
			o |= 0x800; /* O_EXCL */
		} else if (*mode == 'e') {
			o |= 0x1000000; /* O_CLOEXEC */
		}
	}
	return o;
}

API FILE *fdopen(int fd, const char *mode)
{
	short flags;
	if (mode_flags(mode, &flags) < 0)
		return 0;
	FILE *fp = malloc(sizeof *fp);
	if (!fp)
		return 0;
	memset(fp, 0, sizeof *fp);
	fp->_flags = flags;
	fp->_file = (short)fd;
	for (int i = 0; i < MAX_OPEN; i++)
		if (!__atomic_load_n(&open_files[i], __ATOMIC_ACQUIRE)) {
			FILE *none = 0;
			if (__atomic_compare_exchange_n(&open_files[i], &none, fp, 0, __ATOMIC_ACQ_REL, __ATOMIC_ACQUIRE))
				break;
		}
	return fp;
}

API FILE *fopen(const char *path, const char *mode)
{
	short flags;
	int o = mode_flags(mode, &flags);
	if (o < 0)
		return 0;
	extern int open(const char *, int, ...);
	int fd = open(path, o, 0666);
	if (fd < 0)
		return 0;
	FILE *fp = fdopen(fd, mode);
	if (!fp)
		__sys1(SYS_close, fd);
	return fp;
}

API int fclose(FILE *fp)
{
	int r = fflush(fp);
	if (fp->_close)
		r |= fp->_close(fp->_cookie);
	else if (__anuvad_ret(__sys1(SYS_close, fp->_file)) < 0)
		r = EOF;
	if (fp->_flags & __SMBF)
		free(fp->_bf._base);
	for (int i = 0; i < MAX_OPEN; i++)
		if (open_files[i] == fp)
			open_files[i] = 0;
	if (fp >= __sF && fp < __sF + 3)
		fp->_flags = 0;
	else
		free(fp);
	return r;
}

API int fseeko(FILE *fp, off_t off, int whence)
{
	if (fp->_flags & __SWR && sflush(fp))
		return -1;
	if (whence == 1 /* SEEK_CUR */ && (fp->_flags & __SRD))
		off -= fp->_r;
	long r = fp->_seek ? fp->_seek(fp->_cookie, off, whence) : __anuvad_ret(__sys3(SYS_lseek, fp->_file, off, whence));
	if (r < 0)
		return -1;
	fp->_r = 0;
	fp->_p = fp->_bf._base;
	fp->_flags &= ~__SEOF;
	return 0;
}

API int fseek(FILE *fp, long off, int whence) { return fseeko(fp, off, whence); }

API off_t ftello(FILE *fp)
{
	long r = fp->_seek ? fp->_seek(fp->_cookie, 0, 1) : __anuvad_ret(__sys3(SYS_lseek, fp->_file, 0, 1));
	if (r < 0)
		return -1;
	if (fp->_flags & __SRD)
		return r - fp->_r;
	if (fp->_flags & __SWR)
		return r + (fp->_p - fp->_bf._base);
	return r;
}

API long ftell(FILE *fp) { return (long)ftello(fp); }
API void rewind(FILE *fp)
{
	fseeko(fp, 0, 0);
	clearerr(fp);
}

API void perror(const char *s)
{
	extern char *strerror(int);
	const char *m = strerror(errno);
	if (s && *s) {
		fputs(s, __stderrp);
		fputs(": ", __stderrp);
	}
	fputs(m, __stderrp);
	fputs("\n", __stderrp);
}

/* ---- Formatted output ---- */

struct file_sink {
	anuvad_sink s;
	FILE *fp;
};

static int file_write(anuvad_sink *s, const char *p, size_t n)
{
	struct file_sink *fs = (struct file_sink *)s;
	return swrite(fs->fp, p, n) == n ? 0 : -1;
}

API int vfprintf(FILE *fp, const char *fmt, va_list ap)
{
	struct file_sink fs = {{file_write, 0, 0}, fp};
	int r = __anuvad_vformat(&fs.s, fmt, ap);
	return fs.s.failed ? -1 : r;
}

API int fprintf(FILE *fp, const char *fmt, ...)
{
	va_list ap;
	va_start(ap, fmt);
	int r = vfprintf(fp, fmt, ap);
	va_end(ap);
	return r;
}

API int vprintf(const char *fmt, va_list ap) { return vfprintf(__stdoutp, fmt, ap); }

API int printf(const char *fmt, ...)
{
	va_list ap;
	va_start(ap, fmt);
	int r = vfprintf(__stdoutp, fmt, ap);
	va_end(ap);
	return r;
}

struct fd_sink {
	anuvad_sink s;
	int fd;
};

static int fd_write(anuvad_sink *s, const char *p, size_t n)
{
	struct fd_sink *f = (struct fd_sink *)s;
	while (n) {
		long w = __anuvad_ret(__sys3(SYS_write, f->fd, p, n));
		if (w < 0 && errno == EINTR)
			continue;
		if (w <= 0)
			return -1;
		p += w;
		n -= (size_t)w;
	}
	return 0;
}

API int vdprintf(int fd, const char *fmt, va_list ap)
{
	struct fd_sink f = {{fd_write, 0, 0}, fd};
	int r = __anuvad_vformat(&f.s, fmt, ap);
	return f.s.failed ? -1 : r;
}

API int dprintf(int fd, const char *fmt, ...)
{
	va_list ap;
	va_start(ap, fmt);
	int r = vdprintf(fd, fmt, ap);
	va_end(ap);
	return r;
}

struct buf_sink {
	anuvad_sink s;
	char *buf;
	size_t cap; /* room for characters, not counting the NUL */
	size_t used;
};

static int buf_write(anuvad_sink *s, const char *p, size_t n)
{
	struct buf_sink *b = (struct buf_sink *)s;
	if (b->used < b->cap) {
		size_t k = b->cap - b->used < n ? b->cap - b->used : n;
		memcpy(b->buf + b->used, p, k);
		b->used += k;
	}
	return 0;
}

API int vsnprintf(char *buf, size_t size, const char *fmt, va_list ap)
{
	struct buf_sink b = {{buf_write, 0, 0}, buf, size ? size - 1 : 0, 0};
	int r = __anuvad_vformat(&b.s, fmt, ap);
	if (size)
		buf[b.used] = 0;
	return r;
}

API int snprintf(char *buf, size_t size, const char *fmt, ...)
{
	va_list ap;
	va_start(ap, fmt);
	int r = vsnprintf(buf, size, fmt, ap);
	va_end(ap);
	return r;
}

API int vsprintf(char *buf, const char *fmt, va_list ap) { return vsnprintf(buf, (size_t)-1 >> 1, fmt, ap); }

API int sprintf(char *buf, const char *fmt, ...)
{
	va_list ap;
	va_start(ap, fmt);
	int r = vsprintf(buf, fmt, ap);
	va_end(ap);
	return r;
}

struct grow_sink {
	anuvad_sink s;
	char *buf;
	size_t cap, used;
};

static int grow_write(anuvad_sink *s, const char *p, size_t n)
{
	struct grow_sink *g = (struct grow_sink *)s;
	if (g->used + n + 1 > g->cap) {
		size_t nc = (g->cap ? g->cap : 64);
		while (g->used + n + 1 > nc)
			nc *= 2;
		char *nb = realloc(g->buf, nc);
		if (!nb)
			return -1;
		g->buf = nb;
		g->cap = nc;
	}
	memcpy(g->buf + g->used, p, n);
	g->used += n;
	return 0;
}

API int vasprintf(char **out, const char *fmt, va_list ap)
{
	struct grow_sink g = {{grow_write, 0, 0}, 0, 0, 0};
	int r = __anuvad_vformat(&g.s, fmt, ap);
	if (g.s.failed || grow_write(&g.s, "", 0)) {
		free(g.buf);
		*out = 0;
		return -1;
	}
	g.buf[g.used] = 0;
	*out = g.buf;
	return r;
}

API int asprintf(char **out, const char *fmt, ...)
{
	va_list ap;
	va_start(ap, fmt);
	int r = vasprintf(out, fmt, ap);
	va_end(ap);
	return r;
}

/* _FORTIFY_SOURCE versions. */
API int __sprintf_chk(char *buf, int flag, size_t size, const char *fmt, ...)
{
	(void)flag;
	va_list ap;
	va_start(ap, fmt);
	int r = vsnprintf(buf, size, fmt, ap);
	va_end(ap);
	if (r >= 0 && (size_t)r >= size) {
		extern NORETURN void abort(void);
		abort();
	}
	return r;
}

API int __snprintf_chk(char *buf, size_t max, int flag, size_t size, const char *fmt, ...)
{
	(void)flag;
	(void)size;
	va_list ap;
	va_start(ap, fmt);
	int r = vsnprintf(buf, max, fmt, ap);
	va_end(ap);
	return r;
}

API int __vsnprintf_chk(char *buf, size_t max, int flag, size_t size, const char *fmt, va_list ap)
{
	(void)flag;
	(void)size;
	return vsnprintf(buf, max, fmt, ap);
}

API int __vsprintf_chk(char *buf, int flag, size_t size, const char *fmt, va_list ap)
{
	(void)flag;
	return vsnprintf(buf, size, fmt, ap);
}
