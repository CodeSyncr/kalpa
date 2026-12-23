/* libdyld's part of libSystem: dlopen and the _dyld_ functions pass to
 * anuvad-dyld through its table (ADR-A003); what only reads an image's
 * load commands (getsectiondata, the unwind sections) is done here. */
#include "internal.h"
#include <dlfcn.h>
#include <mach-o/dyld.h>
#include <mach-o/dyld_priv.h>
#include <mach-o/getsect.h>
#include <mach-o/loader.h>

API void *dlopen(const char *path, int mode) { return __anuvad->dlopen(path, mode); }
API void *dlsym(void *h, const char *name) { return __anuvad->dlsym(h, name); }
API int dlclose(void *h) { return __anuvad->dlclose(h); }
API char *dlerror(void) { return (char *)__anuvad->dlerror(); }
API int dladdr(const void *addr, Dl_info *info) { return __anuvad->dladdr(addr, (anuvad_dl_info *)info); }

API uint32_t _dyld_image_count(void) { return __anuvad->image_count(); }
API const struct mach_header *_dyld_get_image_header(uint32_t i) { return __anuvad->image_header(i); }
API const char *_dyld_get_image_name(uint32_t i) { return __anuvad->image_name(i); }
API intptr_t _dyld_get_image_vmaddr_slide(uint32_t i) { return __anuvad->image_slide(i); }
API const struct mach_header *_dyld_get_prog_image_header(void) { return __anuvad->main_header; }

API void _dyld_register_func_for_add_image(void (*f)(const struct mach_header *, intptr_t))
{
	__anuvad->add_image_callback((void (*)(const void *, intptr_t))f);
}

/* Anuvad never unloads an image, so there is nothing to tell. */
API void _dyld_register_func_for_remove_image(void (*f)(const struct mach_header *, intptr_t)) {}

API int _NSGetExecutablePath(char *buf, uint32_t *size)
{
	const char *p = __anuvad->image_name(0);
	size_t n = strlen(p);
	if (n + 1 > *size) {
		*size = (uint32_t)(n + 1);
		return -1;
	}
	memcpy(buf, p, n + 1);
	return 0;
}

API uint32_t dyld_get_active_platform(void) { return 1; /* PLATFORM_MACOS */ }
API const void *_dyld_get_shared_cache_range(size_t *len)
{
	if (len)
		*len = 0;
	return 0;
}
API bool _dyld_shared_cache_contains_path(const char *path) { return false; }

/* ---- What a Mac's shared cache works out in advance ----
 * dyld can hand Swift and libobjc answers prepared when the shared cache or
 * a launch closure was built. Anuvad has neither, so it has none to give, and
 * they work the answers out themselves, as they do for any image outside the
 * shared cache. */
static struct _dyld_protocol_conformance_result conformance_not_found(void)
{
	return (struct _dyld_protocol_conformance_result){_dyld_protocol_conformance_result_kind_not_found, 0};
}

API bool _dyld_is_preoptimized_objc_image_loaded(uint16_t image_id) { return false; }
API uint32_t _dyld_swift_optimizations_version(void) { return 0; }
API bool _dyld_has_preoptimized_swift_protocol_conformances(const struct mach_header *mh) { return false; }
API struct _dyld_protocol_conformance_result _dyld_find_protocol_conformance(const void *protocol, const void *metadata,
									     const void *type)
{
	return conformance_not_found();
}
API struct _dyld_protocol_conformance_result _dyld_find_protocol_conformance_on_disk(const void *protocol,
										     const void *metadata, const void *type,
										     uint32_t flags)
{
	return conformance_not_found();
}
API struct _dyld_protocol_conformance_result _dyld_find_foreign_type_protocol_conformance(const void *protocol,
											  const char *name, size_t n)
{
	return conformance_not_found();
}
API struct _dyld_protocol_conformance_result
_dyld_find_foreign_type_protocol_conformance_on_disk(const void *protocol, const char *name, size_t n, uint32_t flags)
{
	return conformance_not_found();
}
API const void *_dyld_find_pointer_hash_table_entry(const void *table, const void *key, size_t n, const void **rest)
{
	return 0;
}
API const void *_dyld_get_swift_prespecialized_data(void) { return 0; }
API bool _dyld_is_objc_constant(DyldObjCConstantKind kind, const void *addr) { return false; }

/* ---- Reading an image's load commands ---- */

#define EACH_SEGMENT(h, seg)                                                                         \
	for (const struct load_command *lc_ = (const void *)((const struct mach_header_64 *)(h) + 1); \
	     lc_ != 0; lc_ = 0)                                                                      \
		for (uint32_t i_ = 0; i_ < ((const struct mach_header_64 *)(h))->ncmds;               \
		     i_++, lc_ = (const void *)((const char *)lc_ + lc_->cmdsize))                    \
			if (lc_->cmd == LC_SEGMENT_64 && ((seg) = (const void *)lc_))

static intptr_t slide_of(const struct mach_header_64 *h)
{
	const struct segment_command_64 *seg;
	EACH_SEGMENT(h, seg)
	if (!strncmp(seg->segname, "__TEXT", 16))
		return (intptr_t)h - (intptr_t)seg->vmaddr;
	return 0;
}

API const struct segment_command_64 *getsegbynamefromheader_64(const struct mach_header_64 *h, const char *segname);
API const struct segment_command_64 *getsegbynamefromheader_64(const struct mach_header_64 *h, const char *segname)
{
	const struct segment_command_64 *seg;
	EACH_SEGMENT(h, seg)
	if (!strncmp(seg->segname, segname, 16))
		return seg;
	return 0;
}

API const struct section_64 *getsectbynamefromheader_64(const struct mach_header_64 *h, const char *segname,
							 const char *sectname)
{
	const struct segment_command_64 *seg;
	EACH_SEGMENT(h, seg)
	{
		const struct section_64 *s = (const void *)(seg + 1);
		for (uint32_t j = 0; j < seg->nsects; j++, s++)
			if (!strncmp(s->segname, segname, 16) && !strncmp(s->sectname, sectname, 16))
				return s;
	}
	return 0;
}

API const struct section *getsectbynamefromheaderwithswap_64(struct mach_header_64 *h, const char *segname,
							      const char *sectname, int swap)
{
	return (const struct section *)getsectbynamefromheader_64(h, segname, sectname);
}

/* Where the section is in memory now. */
API uint8_t *getsectiondata(const struct mach_header_64 *h, const char *segname, const char *sectname,
			    unsigned long *size)
{
	const struct section_64 *s = getsectbynamefromheader_64(h, segname, sectname);
	if (!s)
		return 0;
	*size = (unsigned long)s->size;
	return (uint8_t *)(uintptr_t)(s->addr + (uint64_t)slide_of(h));
}

API uint8_t *getsegmentdata(const struct mach_header_64 *h, const char *segname, unsigned long *size)
{
	const struct segment_command_64 *seg = getsegbynamefromheader_64(h, segname);
	if (!seg)
		return 0;
	*size = (unsigned long)seg->vmsize;
	return (uint8_t *)(uintptr_t)(seg->vmaddr + (uint64_t)slide_of(h));
}

/* The older calls give the address the linker chose, not where it is now. */
API char *getsectdatafromheader_64(const struct mach_header_64 *h, const char *segname, const char *sectname,
				   uint64_t *size)
{
	const struct section_64 *s = getsectbynamefromheader_64(h, segname, sectname);
	if (!s) {
		*size = 0;
		return 0;
	}
	*size = s->size;
	return (char *)(uintptr_t)s->addr;
}

API char *getsectdata(const char *segname, const char *sectname, unsigned long *size)
{
	uint64_t n;
	char *p = getsectdatafromheader_64(__anuvad->main_header, segname, sectname, &n);
	*size = (unsigned long)n;
	return p;
}

API const struct section_64 *getsectbyname(const char *segname, const char *sectname)
{
	return getsectbynamefromheader_64(__anuvad->main_header, segname, sectname);
}

API const struct segment_command_64 *getsegbyname(const char *segname)
{
	return getsegbynamefromheader_64(__anuvad->main_header, segname);
}

/* ---- Finding the image an address is in ---- */

static const struct mach_header_64 *image_at(const void *addr)
{
	uintptr_t a = (uintptr_t)addr;
	uint32_t n = __anuvad->image_count();
	for (uint32_t i = 0; i < n; i++) {
		const struct mach_header_64 *h = __anuvad->image_header(i);
		intptr_t slide = __anuvad->image_slide(i);
		const struct segment_command_64 *seg;
		EACH_SEGMENT(h, seg)
		{
			uintptr_t lo = (uintptr_t)seg->vmaddr + (uintptr_t)slide;
			if (seg->vmsize && seg->initprot && a >= lo && a - lo < seg->vmsize)
				return h;
		}
	}
	return 0;
}

API const struct mach_header *dyld_image_header_containing_address(const void *addr)
{
	return (const struct mach_header *)image_at(addr);
}

API const char *dyld_image_path_containing_address(const void *addr)
{
	const struct mach_header_64 *h = image_at(addr);
	uint32_t n = __anuvad->image_count();
	for (uint32_t i = 0; h && i < n; i++)
		if (__anuvad->image_header(i) == h)
			return __anuvad->image_name(i);
	return 0;
}

/* What libunwind asks for each frame it steps through. */
API bool _dyld_find_unwind_sections(void *addr, struct dyld_unwind_sections *info)
{
	const struct mach_header_64 *h = image_at(addr);
	if (!h)
		return false;
	unsigned long n;
	info->mh = (const struct mach_header *)h;
	info->dwarf_section = getsectiondata(h, "__TEXT", "__eh_frame", &n);
	info->dwarf_section_length = info->dwarf_section ? n : 0;
	info->compact_unwind_section = getsectiondata(h, "__TEXT", "__unwind_info", &n);
	info->compact_unwind_section_length = info->compact_unwind_section ? n : 0;
	return true;
}

/* ---- What dyld offers the Objective-C runtime (mach-o/dyld_priv.h) ---- */

API void _dyld_objc_register_callbacks(const struct _dyld_objc_callbacks *cb) { __anuvad->objc_register(cb); }

static intptr_t slide_for(const struct mach_header *mh)
{
	uint32_t n = __anuvad->image_count();
	for (uint32_t i = 0; i < n; i++)
		if (__anuvad->image_header(i) == mh)
			return __anuvad->image_slide(i);
	return 0;
}

API intptr_t _dyld_get_image_slide(const struct mach_header *mh) { return slide_for(mh); }

API const struct mach_header *_dyld_get_dlopen_image_header(void *handle)
{
	return __anuvad->handle_header(handle);
}

API bool _dyld_get_image_uuid(const struct mach_header *mh, uuid_t uuid)
{
	const struct mach_header_64 *h = (const void *)mh;
	const struct load_command *lc = (const void *)(h + 1);
	for (uint32_t i = 0; i < h->ncmds; i++, lc = (const void *)((const char *)lc + lc->cmdsize))
		if (lc->cmd == LC_UUID) {
			memcpy(uuid, ((const struct uuid_command *)lc)->uuid, 16);
			return true;
		}
	return false;
}

/* The sections objc and Swift look up, by kind, as dyld finds them: in
 * __TEXT for Swift's, in any __DATA segment for objc's; the last of a name wins. */
static const char *const section_kinds[_dyld_section_location_count] = {
	[_dyld_section_location_text_swift5_protos] = "__swift5_protos",
	[_dyld_section_location_text_swift5_proto] = "__swift5_proto",
	[_dyld_section_location_text_swift5_types] = "__swift5_types",
	[_dyld_section_location_text_swift5_replace] = "__swift5_replace",
	[_dyld_section_location_text_swift5_replace2] = "__swift5_replac2",
	[_dyld_section_location_text_swift5_ac_funcs] = "__swift5_acfuncs",
	[_dyld_section_location_objc_image_info] = "__objc_imageinfo",
	[_dyld_section_location_data_sel_refs] = "__objc_selrefs",
	[_dyld_section_location_data_msg_refs] = "__objc_msgrefs",
	[_dyld_section_location_data_class_refs] = "__objc_classrefs",
	[_dyld_section_location_data_super_refs] = "__objc_superrefs",
	[_dyld_section_location_data_protocol_refs] = "__objc_protorefs",
	[_dyld_section_location_data_class_list] = "__objc_classlist",
	[_dyld_section_location_data_non_lazy_class_list] = "__objc_nlclslist",
	[_dyld_section_location_data_stub_list] = "__objc_stublist",
	[_dyld_section_location_data_category_list] = "__objc_catlist",
	[_dyld_section_location_data_category_list2] = "__objc_catlist2",
	[_dyld_section_location_data_non_lazy_category_list] = "__objc_nlcatlist",
	[_dyld_section_location_data_protocol_list] = "__objc_protolist",
	[_dyld_section_location_data_objc_fork_ok] = "__objc_fork_ok",
	[_dyld_section_location_data_raw_isa] = "__objc_rawisa",
};

API struct _dyld_section_info_result _dyld_lookup_section_info(const struct mach_header *mh,
							       _dyld_section_location_info_t where,
							       enum _dyld_section_location_kind kind)
{
	struct _dyld_section_info_result r = {0, 0};
	if ((unsigned)kind >= _dyld_section_location_count) {
		r.bufferSize = (size_t)-1;
		return r;
	}
	bool text = kind <= _dyld_section_location_text_swift5_ac_funcs;
	const struct mach_header_64 *h = (const void *)mh;
	intptr_t slide = slide_of(h);
	const struct segment_command_64 *seg;
	EACH_SEGMENT(h, seg)
	{
		if (text ? strncmp(seg->segname, "__TEXT", 16) : strncmp(seg->segname, "__DATA", 6))
			continue;
		const struct section_64 *s = (const void *)(seg + 1);
		for (uint32_t j = 0; j < seg->nsects; j++, s++)
			if (!strncmp(s->sectname, section_kinds[kind], 16)) {
				r.buffer = (void *)(uintptr_t)(s->addr + (uint64_t)slide);
				r.bufferSize = (size_t)s->size;
			}
	}
	return r;
}

/* True when the memory lies in an image's segment that is never written:
 * Anuvad never unloads an image, and a segment the file maps without
 * write permission stays that way. */
API bool _dyld_is_memory_immutable(const void *addr, size_t length)
{
	uintptr_t a = (uintptr_t)addr;
	uint32_t n = __anuvad->image_count();
	for (uint32_t i = 0; i < n; i++) {
		const struct mach_header_64 *h = __anuvad->image_header(i);
		intptr_t slide = __anuvad->image_slide(i);
		const struct segment_command_64 *seg;
		EACH_SEGMENT(h, seg)
		{
			uintptr_t lo = (uintptr_t)seg->vmaddr + (uintptr_t)slide;
			if (seg->vmsize && seg->initprot && a >= lo && a - lo < seg->vmsize)
				return !(seg->initprot & VM_PROT_WRITE) && length <= seg->vmsize - (a - lo);
		}
	}
	return false;
}

/* Anuvad has no shared cache: nothing in it, and nothing dyld optimized ahead. */
API const char *_dyld_get_objc_selector(const char *name) { return 0; }
API const void *_dyld_for_objc_header_opt_ro(void) { return 0; }
API void *_dyld_for_objc_header_opt_rw(void) { return 0; }
API uint32_t _dyld_objc_class_count(void) { return 0; }
API void _dyld_for_each_objc_class(const char *name, void (^f)(void *cls, bool loaded, bool *stop)) {}
API void _dyld_for_each_objc_protocol(const char *name, void (^f)(void *proto, bool loaded, bool *stop)) {}
API bool dyld_shared_cache_some_image_overridden(void) { return false; }

/* ---- Which SDK a program was built against ---- */

/* The program's platform and SDK, from LC_BUILD_VERSION or an older
 * LC_VERSION_MIN_ command; 0 if it has neither. */
static uint32_t build_version(const struct mach_header *mh, uint32_t *platform, uint32_t *minos)
{
	const struct mach_header_64 *h = (const void *)mh;
	const struct load_command *lc = (const void *)(h + 1);
	for (uint32_t i = 0; i < h->ncmds; i++, lc = (const void *)((const char *)lc + lc->cmdsize)) {
		if (lc->cmd == LC_BUILD_VERSION) {
			const struct build_version_command *b = (const void *)lc;
			*platform = b->platform;
			*minos = b->minos;
			return b->sdk;
		}
		if (lc->cmd == LC_VERSION_MIN_MACOSX) {
			const struct version_min_command *v = (const void *)lc;
			*platform = PLATFORM_MACOS;
			*minos = v->version;
			return v->sdk;
		}
	}
	*platform = 0;
	*minos = 0;
	return 0;
}

/* A version set (dyld_fall_2018_os_versions and the rest) as the macOS
 * release it means. Anuvad's own reading of its own values (sdk/availability):
 * an autumn's release is that year's major one; spring and summer are the
 * year before's .4 and .6. */
static uint32_t macos_for_set(uint32_t set)
{
	uint32_t year = set >> 16, month = (set >> 8) & 0xff;
	uint32_t y = month >= 9 ? year : year - 1;
	uint32_t major, minor;
	if (y <= 2019) {
		major = 10;
		minor = y - 2004;
	} else {
		major = y <= 2024 ? y - 2009 : y - 1999;
		minor = 0;
	}
	uint32_t point = month >= 9 ? 0 : month >= 6 ? 6 : 4;
	if (major == 10)
		return (10u << 16) | (minor << 8) | point;
	return (major << 16) | (point << 8);
}

static bool at_least(uint32_t have, uint32_t platform, dyld_build_version_t v)
{
	if (v.platform == 0xffffffff)
		return platform == PLATFORM_MACOS && have >= macos_for_set(v.version);
	return platform == v.platform && have >= v.version;
}

API bool dyld_sdk_at_least(const struct mach_header *mh, dyld_build_version_t v)
{
	uint32_t platform, minos, sdk = build_version(mh, &platform, &minos);
	return at_least(sdk, platform, v);
}

API bool dyld_minos_at_least(const struct mach_header *mh, dyld_build_version_t v)
{
	uint32_t platform, minos;
	build_version(mh, &platform, &minos);
	return at_least(minos, platform, v);
}

API bool dyld_program_sdk_at_least(dyld_build_version_t v) { return dyld_sdk_at_least(__anuvad->main_header, v); }
API bool dyld_program_minos_at_least(dyld_build_version_t v) { return dyld_minos_at_least(__anuvad->main_header, v); }

API uint32_t dyld_get_sdk_version(const struct mach_header *mh)
{
	uint32_t platform, minos;
	return build_version(mh, &platform, &minos);
}

API uint32_t dyld_get_program_sdk_version(void) { return dyld_get_sdk_version(__anuvad->main_header); }

API uint32_t dyld_get_min_os_version(const struct mach_header *mh)
{
	uint32_t platform, minos;
	build_version(mh, &platform, &minos);
	return minos;
}

API uint32_t dyld_get_program_min_os_version(void) { return dyld_get_min_os_version(__anuvad->main_header); }

/* ---- The macOS Anuvad answers as ----
 * Version checks hear macOS ANUVAD_MACOS: 13.0, the release Anuvad's own
 * libraries are built for (ADR-A003). Asked about 13.0 or earlier, a program
 * hears yes; asked about a later release, no, and it takes the code paths of
 * a macOS whose features Anuvad has. */
#define ANUVAD_MACOS ((13u << 16) | (0u << 8) | 0u)

/* @available (compiler-rt's os_version_check.c, which each program carries a
 * copy of) looks this up by name: yes if any of the versions given is this
 * platform's and not later than the one running. */
API bool _availability_version_check(uint32_t count, dyld_build_version_t versions[])
{
	for (uint32_t i = 0; i < count; i++)
		if (at_least(ANUVAD_MACOS, PLATFORM_MACOS, versions[i]))
			return true;
	return false;
}

/* compiler-rt's own entry points, for code that links against libSystem for
 * them instead of carrying a copy (Anuvad's Swift runtime, built here). */
static uint32_t version(uint32_t major, uint32_t minor, uint32_t subminor)
{
	return ((major & 0xffff) << 16) | ((minor & 0xff) << 8) | (subminor & 0xff);
}

API int32_t __isPlatformVersionAtLeast(uint32_t platform, uint32_t major, uint32_t minor, uint32_t subminor)
{
	dyld_build_version_t v = {platform, version(major, minor, subminor)};
	return _availability_version_check(1, &v);
}

API int32_t __isPlatformOrVariantPlatformVersionAtLeast(uint32_t platform, uint32_t major, uint32_t minor,
							 uint32_t subminor, uint32_t platform2, uint32_t major2,
							 uint32_t minor2, uint32_t subminor2)
{
	dyld_build_version_t v[2] = {{platform, version(major, minor, subminor)},
				     {platform2, version(major2, minor2, subminor2)}};
	return _availability_version_check(2, v);
}

API int32_t __isOSVersionAtLeast(int32_t major, int32_t minor, int32_t subminor)
{
	return __isPlatformVersionAtLeast(PLATFORM_MACOS, (uint32_t)major, (uint32_t)minor, (uint32_t)subminor);
}

/* libplatform's: the running release, as major, minor and patch. */
struct os_system_version_s {
	unsigned int major, minor, patch;
};
API int os_system_version_get_current_version(struct os_system_version_s *v)
{
	v->major = ANUVAD_MACOS >> 16;
	v->minor = (ANUVAD_MACOS >> 8) & 0xff;
	v->patch = ANUVAD_MACOS & 0xff;
	return 0;
}
