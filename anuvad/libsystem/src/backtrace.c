/* backtrace(3) and its symbols, as Libc's gen/backtrace.c gives them:
 * return addresses along the frame-pointer chain, within the thread's
 * stack, and one line per frame in the same layout. */
#include "internal.h"
#include <dlfcn.h>
#include <execinfo.h>
#include <pthread.h>
#include <sys/uio.h>

/* Frames from the caller's caller on: skip is how many to drop first. */
static __attribute__((noinline)) int walk(void **buffer, int size, int skip)
{
	pthread_t self = pthread_self();
	uintptr_t top = (uintptr_t)pthread_get_stackaddr_np(self);
	uintptr_t bottom = top - pthread_get_stacksize_np(self);
	uintptr_t *fp = __builtin_frame_address(0);
	int n = 0;
	while (n < size && fp && ((uintptr_t)fp & 7) == 0 && (uintptr_t)fp >= bottom && (uintptr_t)fp < top) {
		uintptr_t ret = fp[1];
		uintptr_t *next = (uintptr_t *)fp[0];
		if (!ret)
			break;
		if (skip > 0)
			skip--;
		else
			buffer[n++] = (void *)ret;
		if (next <= fp)
			break;
		fp = next;
	}
	return n;
}

API __attribute__((noinline, disable_tail_calls)) int backtrace(void **buffer, int size)
{
	return size > 0 ? walk(buffer, size, 1) : 0;
}

API __attribute__((noinline, disable_tail_calls)) int backtrace_from_fp(void *startfp, void **buffer, int size)
{
	int n = 0;
	for (uintptr_t *fp = startfp; n < size && fp && ((uintptr_t)fp & 7) == 0;) {
		uintptr_t ret = fp[1];
		uintptr_t *next = (uintptr_t *)fp[0];
		if (!ret)
			break;
		buffer[n++] = (void *)ret;
		if (next <= fp)
			break;
		fp = next;
	}
	return n;
}

#define FORMAT "%-4d%-35s 0x%016lx %s + %lu"

static int line(char *buf, size_t size, int frame, const void *addr, const Dl_info *info)
{
	char image[36], abuf[19];
	const char *img = "???", *sym = "0x0";
	uintptr_t off = 0;
	if (info->dli_fname) {
		const char *s = strrchr(info->dli_fname, '/');
		strlcpy(image, s ? s + 1 : info->dli_fname, sizeof image);
		img = image;
	}
	if (info->dli_sname) {
		sym = info->dli_sname;
		off = (uintptr_t)addr - (uintptr_t)info->dli_saddr;
	} else if (info->dli_fname) {
		sym = img;
		off = (uintptr_t)addr - (uintptr_t)info->dli_fbase;
	} else if (snprintf(abuf, sizeof abuf, "0x%lx", (unsigned long)(uintptr_t)info->dli_saddr) > 0) {
		sym = abuf;
		off = (uintptr_t)addr - (uintptr_t)info->dli_saddr;
	} else {
		off = (uintptr_t)addr;
	}
	return snprintf(buf, size, FORMAT, frame, img, (unsigned long)(uintptr_t)addr, sym, (unsigned long)off);
}

API char **backtrace_symbols(void *const *buffer, int size)
{
	if (size < 0)
		return 0;
	Dl_info *info = calloc((size_t)size ? (size_t)size : 1, sizeof *info);
	if (!info)
		return 0;
	size_t total = sizeof(char *) * (size_t)size;
	for (int i = 0; i < size; i++) {
		if (!dladdr(buffer[i], &info[i]))
			memset(&info[i], 0, sizeof info[i]);
		total += 83 + (info[i].dli_sname ? strlen(info[i].dli_sname) : 35 + 18);
	}
	char **out = malloc(total);
	if (!out) {
		free(info);
		return 0;
	}
	char *s = (char *)(out + size), *end = (char *)out + total;
	for (int i = 0; i < size; i++) {
		int n = line(s, (size_t)(end - s), i, buffer[i], &info[i]);
		if (n < 0) {
			free(info);
			free(out);
			return 0;
		}
		out[i] = s;
		s += n + 1;
	}
	free(info);
	return out;
}

API void backtrace_symbols_fd(void *const *buffer, int size, int fd)
{
	char buf[1024];
	for (int i = 0; i < size; i++) {
		Dl_info info;
		memset(&info, 0, sizeof info);
		dladdr(buffer[i], &info);
		int n = line(buf, sizeof buf, i, buffer[i], &info);
		if (n < 0)
			continue;
		if ((size_t)n >= sizeof buf)
			n = sizeof buf - 1;
		struct iovec iov[2] = {{buf, (size_t)n}, {"\n", 1}};
		writev(fd, iov, 2);
	}
}
