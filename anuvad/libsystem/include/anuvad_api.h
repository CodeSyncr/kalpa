/* What anuvad-dyld hands libSystem at startup (ADR-A003). The layout must
 * match struct Api in anuvad/dyld/src/api.rs. */
#ifndef ANUVAD_API_H
#define ANUVAD_API_H

#include <stddef.h>
#include <stdint.h>

#define ANUVAD_API_VERSION 2

struct anuvad_program_vars {
	const void *mh;
	int *NXArgcPtr;
	char ***NXArgvPtr;
	char ***environPtr;
	const char **__prognamePtr;
};

typedef struct {
	const char *dli_fname;
	void *dli_fbase;
	const char *dli_sname;
	void *dli_saddr;
} anuvad_dl_info;

struct anuvad_api {
	size_t version;
	long argc;
	char **argv;
	char **envp;
	char **apple;
	const void *main_header;
	const struct anuvad_program_vars *vars;
	void *(*dlopen)(const char *path, int mode);
	void *(*dlsym)(void *handle, const char *name);
	int (*dlclose)(void *handle);
	const char *(*dlerror)(void);
	int (*dladdr)(const void *addr, anuvad_dl_info *info);
	uint32_t (*image_count)(void);
	const void *(*image_header)(uint32_t i);
	const char *(*image_name)(uint32_t i);
	intptr_t (*image_slide)(uint32_t i);
	void (*add_image_callback)(void (*f)(const void *mh, intptr_t slide));
	void (*missing_called)(const char *name) __attribute__((noreturn));
	/* The kernel's AT_SECURE: started set-user-ID or set-group-ID. */
	long secure;
	/* The header of the image a dlopen handle stands for. */
	const void *(*handle_header)(void *handle);
	/* _dyld_objc_register_callbacks: a struct _dyld_objc_callbacks_v4. */
	void (*objc_register)(const void *callbacks);
};

#endif
