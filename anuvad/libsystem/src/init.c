/* libSystem's start: what anuvad-dyld calls before any other initializer,
 * the program's arguments and environment, and errno. */
#include "internal.h"
#include <dlfcn.h>

const struct anuvad_api *__anuvad;

API int NXArgc;
API char **NXArgv;
API char **environ;
API const char *__progname;

API int *__error(void)
{
	return &__anuvad_self()->err;
}

API void __anuvad_libsystem_init(const struct anuvad_api *api)
{
	extern uintptr_t __stack_chk_guard;
	__anuvad = api;
	__anuvad_threads_init();
	__anuvad_crash_init();
	arc4random_buf(&__stack_chk_guard, sizeof __stack_chk_guard);
	NXArgc = (int)api->argc;
	NXArgv = api->argv;
	environ = api->envp;
	if (api->argc > 0 && api->argv[0]) {
		const char *p = api->argv[0], *base = p;
		for (; *p; p++)
			if (*p == '/')
				base = p + 1;
		__progname = base;
	}
	__anuvad_stdio_init();
	__anuvad_tlv_init();
	/* Start the Objective-C runtime, if the program has one, as libdispatch's
	 * initializer does on a Mac (_os_object_init calls _objc_init). */
	void (*objc_init)(void) = (void (*)(void))__anuvad->dlsym(RTLD_DEFAULT, "_objc_init");
	if (objc_init)
		objc_init();
	else
		__anuvad->dlerror(); /* the program's first dlerror() isn't about this */
}

API int *_NSGetArgc(void) { return &NXArgc; }
API char ***_NSGetArgv(void) { return &NXArgv; }
API char ***_NSGetEnviron(void) { return &environ; }
API const char **_NSGetProgname(void) { return &__progname; }
API const void *_NSGetMachExecuteHeader(void) { return __anuvad->main_header; }

API const char *getprogname(void) { return __progname; }
API void setprogname(const char *name)
{
	const char *p = name, *base = name;
	for (; *p; p++)
		if (*p == '/')
			base = p + 1;
	__progname = base;
}

/* Linux error numbers 0-133 as macOS numbers them (0: no equivalent, EIO is used). */
static const unsigned char errnos[134] = {
	[1] = 1, [2] = 2, [3] = 3, [4] = 4, [5] = 5, [6] = 6, [7] = 7, [8] = 8, [9] = 9, [10] = 10,
	[11] = 35, [12] = 12, [13] = 13, [14] = 14, [15] = 15, [16] = 16, [17] = 17, [18] = 18,
	[19] = 19, [20] = 20, [21] = 21, [22] = 22, [23] = 23, [24] = 24, [25] = 25, [26] = 26,
	[27] = 27, [28] = 28, [29] = 29, [30] = 30, [31] = 31, [32] = 32, [33] = 33, [34] = 34,
	[35] = 11, [36] = 63, [37] = 77, [38] = 78, [39] = 66, [40] = 62, [42] = 91, [43] = 90,
	[60] = 99 /* ENOSTR */, [61] = 96, [62] = 101, [63] = 98 /* ENOSR */, [67] = 97 /* ENOLINK */,
	[71] = 100, [72] = 95 /* EMULTIHOP */, [74] = 94, [75] = 84, [84] = 92, [87] = 68 /* EUSERS */,
	[88] = 38, [89] = 39, [90] = 40, [91] = 41, [92] = 42, [93] = 43, [94] = 44, [95] = 102,
	[96] = 46, [97] = 47, [98] = 48, [99] = 49, [100] = 50, [101] = 51, [102] = 52, [103] = 53,
	[104] = 54, [105] = 55, [106] = 56, [107] = 57, [108] = 58, [109] = 59, [110] = 60,
	[111] = 61, [112] = 64, [113] = 65, [114] = 37, [115] = 36, [116] = 70, [122] = 69,
	[125] = 89, [130] = 105, [131] = 104,
};

int __anuvad_errno(long e)
{
	if (e > 0 && e < (long)sizeof errnos && errnos[e])
		return errnos[e];
	return EIO;
}

long __anuvad_ret(long r)
{
	if (r < 0 && r > -4096) {
		errno = __anuvad_errno(-r);
		return -1;
	}
	return r;
}
