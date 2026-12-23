/* malloc zones. libSystem has one heap, so it has one zone: the default
 * zone, whose functions are malloc's own. malloc_create_zone gives that
 * zone too, as an allocator with no zones of its own would; destroying it
 * does nothing. A zone a program makes itself (its own malloc_zone_t) is
 * honoured: the malloc_zone_* calls go through its function pointers. */
#include "internal.h"
#include <malloc/malloc.h>

void *memset(void *, int, size_t);

static size_t z_size(malloc_zone_t *z, const void *p) { (void)z; return malloc_size(p); }
static void *z_malloc(malloc_zone_t *z, size_t n) { (void)z; return malloc(n); }
static void *z_calloc(malloc_zone_t *z, size_t n, size_t each) { (void)z; return calloc(n, each); }
static void *z_valloc(malloc_zone_t *z, size_t n) { (void)z; return valloc(n); }
static void z_free(malloc_zone_t *z, void *p) { (void)z; free(p); }
static void *z_realloc(malloc_zone_t *z, void *p, size_t n) { (void)z; return realloc(p, n); }
static void z_destroy(malloc_zone_t *z) { (void)z; }

static unsigned z_batch_malloc(malloc_zone_t *z, size_t n, void **out, unsigned want)
{
	(void)z;
	unsigned got = 0;
	while (got < want && (out[got] = malloc(n)))
		got++;
	return got;
}

static void z_batch_free(malloc_zone_t *z, void **ps, unsigned count)
{
	(void)z;
	for (unsigned i = 0; i < count; i++)
		free(ps[i]);
}

static void *z_memalign(malloc_zone_t *z, size_t align, size_t n)
{
	(void)z;
	void *p;
	return posix_memalign(&p, align < sizeof(void *) ? sizeof(void *) : align, n) ? 0 : p;
}

static void z_free_definite_size(malloc_zone_t *z, void *p, size_t n) { (void)z; (void)n; free(p); }
static size_t z_pressure_relief(malloc_zone_t *z, size_t goal) { (void)z; (void)goal; return 0; }
static boolean_t z_claimed_address(malloc_zone_t *z, void *p) { (void)z; return malloc_size(p) != 0; }

static void *z_malloc_with_options(malloc_zone_t *z, size_t align, size_t n, uint64_t opts)
{
	void *p = align <= 16 ? malloc(n) : z_memalign(z, align, n);
	if (p && (opts & MALLOC_ZONE_MALLOC_OPTION_CLEAR))
		memset(p, 0, n);
	return p;
}

static malloc_zone_t default_zone = {
	.size = z_size,
	.malloc = z_malloc,
	.calloc = z_calloc,
	.valloc = z_valloc,
	.free = z_free,
	.realloc = z_realloc,
	.destroy = z_destroy,
	.zone_name = "DefaultMallocZone",
	.batch_malloc = z_batch_malloc,
	.batch_free = z_batch_free,
	.version = 15,
	.memalign = z_memalign,
	.free_definite_size = z_free_definite_size,
	.pressure_relief = z_pressure_relief,
	.claimed_address = z_claimed_address,
	.malloc_with_options = z_malloc_with_options,
};

static malloc_zone_t *zone_or_default(malloc_zone_t *z) { return z ? z : &default_zone; }

API malloc_zone_t *malloc_default_zone(void) { return &default_zone; }
API malloc_zone_t *malloc_default_purgeable_zone(void) { return &default_zone; }

API malloc_zone_t *malloc_create_zone(vm_size_t start, unsigned flags)
{
	(void)start;
	(void)flags;
	return &default_zone;
}

API void malloc_destroy_zone(malloc_zone_t *z)
{
	if (z && z != &default_zone && z->destroy)
		z->destroy(z);
}

API void *malloc_zone_malloc(malloc_zone_t *z, size_t n)
{
	z = zone_or_default(z);
	return z->malloc(z, n);
}

API void *malloc_zone_calloc(malloc_zone_t *z, size_t n, size_t each)
{
	z = zone_or_default(z);
	return z->calloc(z, n, each);
}

API void *malloc_zone_valloc(malloc_zone_t *z, size_t n)
{
	z = zone_or_default(z);
	return z->valloc(z, n);
}

API void malloc_zone_free(malloc_zone_t *z, void *p)
{
	z = zone_or_default(z);
	z->free(z, p);
}

API void *malloc_zone_realloc(malloc_zone_t *z, void *p, size_t n)
{
	z = zone_or_default(z);
	return z->realloc(z, p, n);
}

API void *malloc_zone_memalign(malloc_zone_t *z, size_t align, size_t n)
{
	z = zone_or_default(z);
	if (z->version < 5 || !z->memalign)
		return 0;
	return z->memalign(z, align, n);
}

/* As in libmalloc: align must be a power of two and n a multiple of it. */
API void *malloc_zone_malloc_with_options(malloc_zone_t *z, size_t align, size_t n, malloc_zone_malloc_options_t opts)
{
	if (align & (align - 1) || (align && n % align)) {
		errno = EINVAL;
		return 0;
	}
	z = zone_or_default(z);
	if (z->version >= 15 && z->malloc_with_options)
		return z->malloc_with_options(z, align, n, opts);
	void *p = align <= 16 ? z->malloc(z, n) : malloc_zone_memalign(z, align, n);
	if (p && (opts & MALLOC_ZONE_MALLOC_OPTION_CLEAR))
		memset(p, 0, n);
	return p;
}

API unsigned malloc_zone_batch_malloc(malloc_zone_t *z, size_t n, void **out, unsigned want)
{
	z = zone_or_default(z);
	return z->batch_malloc ? z->batch_malloc(z, n, out, want) : 0;
}

API void malloc_zone_batch_free(malloc_zone_t *z, void **ps, unsigned count)
{
	z = zone_or_default(z);
	if (z->batch_free) {
		z->batch_free(z, ps, count);
		return;
	}
	for (unsigned i = 0; i < count; i++)
		z->free(z, ps[i]);
}

API malloc_zone_t *malloc_zone_from_ptr(const void *p)
{
	return p && malloc_size(p) ? &default_zone : 0;
}

API size_t malloc_zone_pressure_relief(malloc_zone_t *z, size_t goal)
{
	(void)z;
	(void)goal;
	return 0;
}

API void malloc_zone_register(malloc_zone_t *z) { (void)z; }
API void malloc_zone_unregister(malloc_zone_t *z) { (void)z; }

API void malloc_set_zone_name(malloc_zone_t *z, const char *name)
{
	if (z && z != &default_zone)
		z->zone_name = name;
}

API const char *malloc_get_zone_name(malloc_zone_t *z) { return zone_or_default(z)->zone_name; }

API void malloc_make_purgeable(void *p) { (void)p; }
API int malloc_make_nonpurgeable(void *p) { (void)p; return 0; }
