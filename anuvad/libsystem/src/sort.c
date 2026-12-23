/* Sorting and searching: qsort, qsort_r (Apple's argument order),
 * heapsort, mergesort, bsearch; and div and its kin. */
#include "internal.h"
#include <inttypes.h>

struct cmp {
	int (*plain)(const void *, const void *);
	int (*with)(void *, const void *, const void *);
	void *thunk;
};

static int call(const struct cmp *c, const void *a, const void *b)
{
	return c->plain ? c->plain(a, b) : c->with(c->thunk, a, b);
}

static void swap(char *a, char *b, size_t w)
{
	while (w--) {
		char t = *a;
		*a++ = *b;
		*b++ = t;
	}
}

static void sift(char *base, size_t root, size_t n, size_t w, const struct cmp *c)
{
	for (;;) {
		size_t child = 2 * root + 1;
		if (child >= n)
			return;
		if (child + 1 < n && call(c, base + child * w, base + (child + 1) * w) < 0)
			child++;
		if (call(c, base + root * w, base + child * w) >= 0)
			return;
		swap(base + root * w, base + child * w, w);
		root = child;
	}
}

static void heap(char *base, size_t n, size_t w, const struct cmp *c)
{
	if (n < 2)
		return;
	for (size_t i = n / 2; i-- > 0;)
		sift(base, i, n, w, c);
	for (size_t end = n - 1; end > 0; end--) {
		swap(base, base + end * w, w);
		sift(base, 0, end, w, c);
	}
}

/* Quicksort with a median of three, insertion sort for short runs and
 * heapsort when the splits go badly. */
static void intro(char *base, size_t n, size_t w, const struct cmp *c, int depth)
{
	while (n > 12) {
		if (!depth--) {
			heap(base, n, w, c);
			return;
		}
		char *lo = base, *mid = base + (n / 2) * w, *hi = base + (n - 1) * w;
		if (call(c, mid, lo) < 0)
			swap(mid, lo, w);
		if (call(c, hi, mid) < 0) {
			swap(hi, mid, w);
			if (call(c, mid, lo) < 0)
				swap(mid, lo, w);
		}
		/* The pivot goes to the front; Hoare partition of the rest. */
		swap(base, mid, w);
		char *i = base, *j = base + n * w;
		for (;;) {
			do
				i += w;
			while (i < base + n * w && call(c, i, base) < 0);
			do
				j -= w;
			while (call(c, j, base) > 0);
			if (i >= j)
				break;
			swap(i, j, w);
		}
		swap(base, j, w);
		size_t left = (size_t)(j - base) / w, right = n - left - 1;
		/* Recurse into the smaller side, loop on the larger. */
		if (left < right) {
			intro(base, left, w, c, depth);
			base = j + w;
			n = right;
		} else {
			intro(j + w, right, w, c, depth);
			n = left;
		}
	}
	for (size_t k = 1; k < n; k++)
		for (char *p = base + k * w; p > base && call(c, p - w, p) > 0; p -= w)
			swap(p - w, p, w);
}

static void sort(void *base, size_t n, size_t w, const struct cmp *c)
{
	if (n < 2 || !w)
		return;
	int depth = 0;
	for (size_t k = n; k; k >>= 1)
		depth += 2;
	intro(base, n, w, c, depth);
}

API void qsort(void *base, size_t n, size_t w, int (*f)(const void *, const void *))
{
	struct cmp c = {f, 0, 0};
	sort(base, n, w, &c);
}

API void qsort_r(void *base, size_t n, size_t w, void *thunk, int (*f)(void *, const void *, const void *))
{
	struct cmp c = {0, f, thunk};
	sort(base, n, w, &c);
}

API int heapsort(void *base, size_t n, size_t w, int (*f)(const void *, const void *))
{
	if (!w) {
		errno = EINVAL;
		return -1;
	}
	struct cmp c = {f, 0, 0};
	heap(base, n, w, &c);
	return 0;
}

/* Stable, as macOS's mergesort is. */
API int mergesort(void *base, size_t n, size_t w, int (*f)(const void *, const void *))
{
	if (w < sizeof(void *) / 2) {
		errno = EINVAL;
		return -1;
	}
	if (n < 2)
		return 0;
	char *a = base, *tmp = malloc(n * w);
	if (!tmp) {
		errno = ENOMEM;
		return -1;
	}
	for (size_t run = 1; run < n; run *= 2) {
		for (size_t lo = 0; lo < n - run; lo += 2 * run) {
			size_t mid = lo + run, hi = mid + run < n ? mid + run : n, i = lo, j = mid, k = 0;
			while (i < mid && j < hi) {
				if (f(a + j * w, a + i * w) < 0)
					memcpy(tmp + k++ * w, a + j++ * w, w);
				else
					memcpy(tmp + k++ * w, a + i++ * w, w);
			}
			while (i < mid)
				memcpy(tmp + k++ * w, a + i++ * w, w);
			while (j < hi)
				memcpy(tmp + k++ * w, a + j++ * w, w);
			memcpy(a + lo * w, tmp, k * w);
		}
	}
	free(tmp);
	return 0;
}

API void *bsearch(const void *key, const void *base, size_t n, size_t w, int (*f)(const void *, const void *))
{
	const char *lo = base;
	while (n) {
		const char *mid = lo + (n / 2) * w;
		int r = f(key, mid);
		if (!r)
			return (void *)mid;
		if (r > 0) {
			lo = mid + w;
			n -= n / 2 + 1;
		} else
			n /= 2;
	}
	return 0;
}

API div_t div(int a, int b) { return (div_t){a / b, a % b}; }
API ldiv_t ldiv(long a, long b) { return (ldiv_t){a / b, a % b}; }
API lldiv_t lldiv(long long a, long long b) { return (lldiv_t){a / b, a % b}; }
API imaxdiv_t imaxdiv(intmax_t a, intmax_t b) { return (imaxdiv_t){a / b, a % b}; }
API intmax_t imaxabs(intmax_t v) { return v < 0 ? -v : v; }
