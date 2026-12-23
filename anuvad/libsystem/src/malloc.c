/* malloc and friends. Small blocks come from size classes carved out of
 * 1 MiB regions; big ones get their own mapping. Every block starts 16
 * bytes after a header, so blocks are 16-byte aligned as on macOS. */
#include "internal.h"

#define MAP_PRIVATE 0x02
#define MAP_ANONYMOUS 0x20
#define PROT_RW 3
#define REGION (1u << 20)
#define BIG_CLASS 0xffff
#define ALIGNED_CLASS 0xfffe
#define MAGIC 0xa11c

struct header {
	uint16_t cls;
	uint16_t magic;
	uint32_t back; /* aligned blocks: bytes back to the real block */
	size_t size;   /* usable size (big blocks: the whole mapping) */
};

struct free_block {
	struct free_block *next;
};

/* Classes: every 16 bytes up to 1 KiB, then powers of two up to 64 KiB. */
#define SMALL_STEP 16
#define SMALL_MAX 1024
#define NCLASSES (SMALL_MAX / SMALL_STEP + 6)

static struct free_block *lists[NCLASSES];
static char *region_next, *region_end;
static volatile int lock_word;

static void lock(void)
{
	while (__atomic_exchange_n(&lock_word, 1, __ATOMIC_ACQUIRE))
		__sys0(SYS_sched_yield);
}
static void unlock(void) { __atomic_store_n(&lock_word, 0, __ATOMIC_RELEASE); }

void *__anuvad_map(size_t len)
{
	long r = __sys6(SYS_mmap, 0, (long)len, PROT_RW, MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
	return (r < 0 && r > -4096) ? 0 : (void *)r;
}

void __anuvad_unmap(void *p, size_t len) { __sys2(SYS_munmap, p, len); }

static size_t class_size(unsigned c)
{
	if (c < SMALL_MAX / SMALL_STEP)
		return (c + 1) * SMALL_STEP;
	return (size_t)SMALL_MAX << (c - SMALL_MAX / SMALL_STEP + 1);
}

static int class_of(size_t n)
{
	if (n == 0)
		n = 1;
	if (n <= SMALL_MAX)
		return (int)((n + SMALL_STEP - 1) / SMALL_STEP) - 1;
	for (unsigned c = SMALL_MAX / SMALL_STEP; c < NCLASSES; c++)
		if (n <= class_size(c))
			return (int)c;
	return -1;
}

static size_t page_round(size_t n) { return (n + 16383) & ~(size_t)16383; }

API void *malloc(size_t n)
{
	if (n > ((size_t)1 << 47)) {
		errno = ENOMEM;
		return 0;
	}
	int c = class_of(n);
	struct header *h;
	if (c < 0) {
		size_t len = page_round(n + sizeof *h);
		h = __anuvad_map(len);
		if (!h) {
			errno = ENOMEM;
			return 0;
		}
		h->cls = BIG_CLASS;
		h->size = len;
	} else {
		size_t sz = class_size((unsigned)c) + sizeof *h;
		lock();
		if (lists[c]) {
			h = (struct header *)lists[c];
			lists[c] = lists[c]->next;
		} else {
			if (!region_next || region_end - region_next < (long)sz) {
				size_t len = sz > REGION ? page_round(sz) : REGION;
				char *r = __anuvad_map(len);
				if (!r) {
					unlock();
					errno = ENOMEM;
					return 0;
				}
				region_next = r;
				region_end = r + len;
			}
			h = (struct header *)region_next;
			region_next += sz;
		}
		unlock();
		h->cls = (uint16_t)c;
		h->size = class_size((unsigned)c);
	}
	h->magic = MAGIC;
	h->back = 0;
	return h + 1;
}

static struct header *header_of(void *p)
{
	struct header *h = (struct header *)p - 1;
	if (h->cls == ALIGNED_CLASS)
		h = (struct header *)((char *)p - h->back) - 1;
	return h;
}

static NORETURN void bad_free(void *p)
{
	static const char msg[] = "malloc: *** error: pointer being freed was not allocated\n";
	(void)p;
	__sys3(SYS_write, 2, msg, sizeof msg - 1);
	extern NORETURN void abort(void);
	abort();
}

API void free(void *p)
{
	if (!p)
		return;
	struct header *h = header_of(p);
	if (h->magic != MAGIC)
		bad_free(p);
	if (h->cls == BIG_CLASS) {
		__anuvad_unmap(h, h->size);
		return;
	}
	unsigned cls = h->cls;
	if (cls >= NCLASSES)
		bad_free(p);
	/* The link goes where the header was: read the class first. */
	struct free_block *b = (struct free_block *)h;
	lock();
	b->next = lists[cls];
	lists[cls] = b;
	unlock();
}

API size_t malloc_size(const void *p)
{
	if (!p)
		return 0;
	struct header *h = header_of((void *)p);
	if (h->magic != MAGIC)
		return 0;
	size_t usable = h->cls == BIG_CLASS ? h->size - sizeof *h : h->size;
	return usable - (size_t)((const char *)p - (const char *)(h + 1));
}

API size_t malloc_good_size(size_t n)
{
	int c = class_of(n);
	return c < 0 ? page_round(n + sizeof(struct header)) - sizeof(struct header) : class_size((unsigned)c);
}

API void *calloc(size_t n, size_t each)
{
	size_t total;
	if (__builtin_mul_overflow(n, each, &total)) {
		errno = ENOMEM;
		return 0;
	}
	void *p = malloc(total);
	if (p && header_of(p)->cls != BIG_CLASS)
		memset(p, 0, total);
	return p;
}

API void *realloc(void *p, size_t n)
{
	if (!p)
		return malloc(n);
	size_t have = malloc_size(p);
	if (n <= have && header_of(p)->cls != ALIGNED_CLASS)
		return p;
	void *q = malloc(n);
	if (!q)
		return 0;
	memcpy(q, p, have < n ? have : n);
	free(p);
	return q;
}

API void *reallocf(void *p, size_t n)
{
	void *q = realloc(p, n);
	if (!q && n)
		free(p);
	return q;
}

API int posix_memalign(void **out, size_t align, size_t n)
{
	if (align < sizeof(void *) || (align & (align - 1)))
		return EINVAL;
	if (align <= 16) {
		*out = malloc(n);
		return *out ? 0 : ENOMEM;
	}
	char *p = malloc(n + align + sizeof(struct header));
	if (!p)
		return ENOMEM;
	char *a = (char *)(((uintptr_t)p + sizeof(struct header) + align - 1) & ~(uintptr_t)(align - 1));
	struct header *h = (struct header *)a - 1;
	h->cls = ALIGNED_CLASS;
	h->magic = MAGIC;
	h->back = (uint32_t)(a - p);
	h->size = 0;
	*out = a;
	return 0;
}

API void *aligned_alloc(size_t align, size_t n)
{
	void *p;
	int e = posix_memalign(&p, align < sizeof(void *) ? sizeof(void *) : align, n);
	if (e) {
		errno = e;
		return 0;
	}
	return p;
}

API void *valloc(size_t n)
{
	return aligned_alloc(16384, n);
}
