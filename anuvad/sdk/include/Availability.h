/*
 * Anuvad's Availability.h (ADR-A004). On a Mac this header comes from
 * Apple's AvailabilityVersions project, which the Anuvad SDK doesn't use.
 * It gives the same names, kept simple:
 *
 *  - the __MAC_ and __IPHONE_ release constants (AvailabilityVersions.h,
 *    generated from sdk/availability);
 *  - __MAC_OS_X_VERSION_MIN_REQUIRED from the compiler's target, and
 *    __MAC_OS_X_VERSION_MAX_ALLOWED as the newest macOS listed;
 *  - the availability markers. Anuvad builds only its own libraries with
 *    this SDK, and it provides every function they use, so only the macOS
 *    "introduced" and "unavailable" markers become attributes. Markers
 *    for other platforms, and deprecation markers, expand to nothing.
 */
#ifndef __AVAILABILITY__
#define __AVAILABILITY__

#include <AvailabilityVersions.h>

#if defined(__ENVIRONMENT_MAC_OS_X_VERSION_MIN_REQUIRED__)
#define __MAC_OS_X_VERSION_MIN_REQUIRED __ENVIRONMENT_MAC_OS_X_VERSION_MIN_REQUIRED__
#ifndef __MAC_OS_X_VERSION_MAX_ALLOWED
#define __MAC_OS_X_VERSION_MAX_ALLOWED __ANUVAD_MAC_LATEST
#endif
#elif defined(__ENVIRONMENT_IPHONE_OS_VERSION_MIN_REQUIRED__)
#error "The Anuvad SDK builds for macOS only."
#endif

/* Apply m to each argument: m##a for up to 16 arguments. */
#define __ANUVAD_NARG(...) __ANUVAD_NARG_(__VA_ARGS__, 16, 15, 14, 13, 12, 11, 10, 9, 8, 7, 6, 5, 4, 3, 2, 1, 0)
#define __ANUVAD_NARG_(_1, _2, _3, _4, _5, _6, _7, _8, _9, _10, _11, _12, _13, _14, _15, _16, N, ...) N
#define __ANUVAD_CAT(a, b) __ANUVAD_CAT_(a, b)
#define __ANUVAD_CAT_(a, b) a##b
#define __ANUVAD_EACH(m, ...) __ANUVAD_CAT(__ANUVAD_EACH_, __ANUVAD_NARG(__VA_ARGS__))(m, __VA_ARGS__)
#define __ANUVAD_EACH_1(m, a) m##a
#define __ANUVAD_EACH_2(m, a, ...) m##a __ANUVAD_EACH_1(m, __VA_ARGS__)
#define __ANUVAD_EACH_3(m, a, ...) m##a __ANUVAD_EACH_2(m, __VA_ARGS__)
#define __ANUVAD_EACH_4(m, a, ...) m##a __ANUVAD_EACH_3(m, __VA_ARGS__)
#define __ANUVAD_EACH_5(m, a, ...) m##a __ANUVAD_EACH_4(m, __VA_ARGS__)
#define __ANUVAD_EACH_6(m, a, ...) m##a __ANUVAD_EACH_5(m, __VA_ARGS__)
#define __ANUVAD_EACH_7(m, a, ...) m##a __ANUVAD_EACH_6(m, __VA_ARGS__)
#define __ANUVAD_EACH_8(m, a, ...) m##a __ANUVAD_EACH_7(m, __VA_ARGS__)
#define __ANUVAD_EACH_9(m, a, ...) m##a __ANUVAD_EACH_8(m, __VA_ARGS__)
#define __ANUVAD_EACH_10(m, a, ...) m##a __ANUVAD_EACH_9(m, __VA_ARGS__)
#define __ANUVAD_EACH_11(m, a, ...) m##a __ANUVAD_EACH_10(m, __VA_ARGS__)
#define __ANUVAD_EACH_12(m, a, ...) m##a __ANUVAD_EACH_11(m, __VA_ARGS__)
#define __ANUVAD_EACH_13(m, a, ...) m##a __ANUVAD_EACH_12(m, __VA_ARGS__)
#define __ANUVAD_EACH_14(m, a, ...) m##a __ANUVAD_EACH_13(m, __VA_ARGS__)
#define __ANUVAD_EACH_15(m, a, ...) m##a __ANUVAD_EACH_14(m, __VA_ARGS__)
#define __ANUVAD_EACH_16(m, a, ...) m##a __ANUVAD_EACH_15(m, __VA_ARGS__)

/* introduced: macos(10.12), ios(10.0), ... */
#define __ANUVAD_AV_macos(v) __attribute__((availability(macos, introduced = v)))
#define __ANUVAD_AV_macosx(v) __ANUVAD_AV_macos(v)
#define __ANUVAD_AV_ios(...)
#define __ANUVAD_AV_iosmac(...)
#define __ANUVAD_AV_maccatalyst(...)
#define __ANUVAD_AV_macCatalyst(...)
#define __ANUVAD_AV_tvos(...)
#define __ANUVAD_AV_watchos(...)
#define __ANUVAD_AV_bridgeos(...)
#define __ANUVAD_AV_driverkit(...)
#define __ANUVAD_AV_visionos(...)
#define __ANUVAD_AV_xros(...)
#define __ANUVAD_AV_kernelkit(...)
#define __ANUVAD_AV_exclavekit(...)
#define __ANUVAD_AV_exclavecore(...)
#define __ANUVAD_AV_swift(...)

/* unavailable: macos, ios, ... */
#define __ANUVAD_UN_macos __attribute__((availability(macos, unavailable)))
#define __ANUVAD_UN_macosx __ANUVAD_UN_macos
#define __ANUVAD_UN_ios
#define __ANUVAD_UN_iosmac
#define __ANUVAD_UN_maccatalyst
#define __ANUVAD_UN_macCatalyst
#define __ANUVAD_UN_tvos
#define __ANUVAD_UN_watchos
#define __ANUVAD_UN_bridgeos
#define __ANUVAD_UN_driverkit
#define __ANUVAD_UN_visionos
#define __ANUVAD_UN_xros
#define __ANUVAD_UN_kernelkit
#define __ANUVAD_UN_exclavekit
#define __ANUVAD_UN_exclavecore
#define __ANUVAD_UN_swift

#define __API_AVAILABLE(...) __ANUVAD_EACH(__ANUVAD_AV_, __VA_ARGS__)
#define __API_UNAVAILABLE(...) __ANUVAD_EACH(__ANUVAD_UN_, __VA_ARGS__)
#define __API_DEPRECATED(...)
#define __API_DEPRECATED_WITH_REPLACEMENT(...)
#define __API_OBSOLETED(...)
#define __API_OBSOLETED_WITH_REPLACEMENT(...)
#define __API_AVAILABLE_BEGIN(...)
#define __API_AVAILABLE_END
#define __API_UNAVAILABLE_BEGIN(...)
#define __API_UNAVAILABLE_END
#define __API_DEPRECATED_BEGIN(...)
#define __API_DEPRECATED_END
#define __API_DEPRECATED_WITH_REPLACEMENT_BEGIN(...)
#define __API_DEPRECATED_WITH_REPLACEMENT_END
#define __SPI_AVAILABLE(...) __API_AVAILABLE(__VA_ARGS__)
#define __SPI_UNAVAILABLE(...) __API_UNAVAILABLE(__VA_ARGS__)
#define __SPI_DEPRECATED(...)
#define __SPI_DEPRECATED_WITH_REPLACEMENT(...)
#define __SPI_AVAILABLE_BEGIN(...)
#define __SPI_AVAILABLE_END

#define __API_TO_BE_DEPRECATED 100000
#define __API_TO_BE_DEPRECATED_MACOS 100000
#define __API_TO_BE_DEPRECATED_IOS 100000
#define __API_TO_BE_DEPRECATED_MACCATALYST 100000
#define __API_TO_BE_DEPRECATED_TVOS 100000
#define __API_TO_BE_DEPRECATED_WATCHOS 100000
#define __API_TO_BE_DEPRECATED_BRIDGEOS 100000
#define __API_TO_BE_DEPRECATED_DRIVERKIT 100000
#define __API_TO_BE_DEPRECATED_VISIONOS 100000
#define __API_TO_BE_DEPRECATED_XROS 100000

/* The older, one-platform-at-a-time markers. */
#define __OS_AVAILABILITY(target, availability) __attribute__((availability(target, availability)))
/* Its messages are often split string literals, which clang won't take
 * in an attribute; it marks deprecations, which Anuvad drops anyway. */
#define __OS_AVAILABILITY_MSG(target, availability, msg)
#define __OSX_AVAILABLE_STARTING(_osx, _ios)
#define __OSX_AVAILABLE_BUT_DEPRECATED(_osxIntro, _osxDep, _iosIntro, _iosDep)
#define __OSX_AVAILABLE_BUT_DEPRECATED_MSG(_osxIntro, _osxDep, _iosIntro, _iosDep, _msg)
#define __OSX_AVAILABLE(v) __ANUVAD_AV_macos(v)
#define __OSX_UNAVAILABLE __ANUVAD_UN_macos
#define __OSX_DEPRECATED(...)
#define __OSX_EXTENSION_UNAVAILABLE(...)
#define __IOS_AVAILABLE(...)
#define __IOS_UNAVAILABLE
#define __IOS_PROHIBITED
#define __IOS_DEPRECATED(...)
#define __IOS_EXTENSION_UNAVAILABLE(...)
#define __TVOS_AVAILABLE(...)
#define __TVOS_UNAVAILABLE
#define __TVOS_PROHIBITED
#define __TVOS_DEPRECATED(...)
#define __WATCHOS_AVAILABLE(...)
#define __WATCHOS_UNAVAILABLE
#define __WATCHOS_PROHIBITED
#define __WATCHOS_DEPRECATED(...)
#define __BRIDGEOS_AVAILABLE(...)
#define __BRIDGEOS_UNAVAILABLE
#define __BRIDGEOS_DEPRECATED(...)
#define __DRIVERKIT_AVAILABLE(...)
#define __DRIVERKIT_UNAVAILABLE
#define __DRIVERKIT_DEPRECATED(...)
#define __OS_EXTENSION_UNAVAILABLE(...)
#define __swift_unavailable_from_async(msg)
#define __SWIFT_UNAVAILABLE
#define __SWIFT_UNAVAILABLE_MSG(msg)

/* Used by dyld's open-source mach-o/dyld.h, which doesn't define it. */
#ifndef DYLD_EXCLAVEKIT_UNAVAILABLE
#define DYLD_EXCLAVEKIT_UNAVAILABLE
#endif

/* Apple's own libraries' headers (libplatform's os/lock_private.h and
 * others) use the API_ and SPI_ names with only this header included; the
 * internal SDK they're built with gives them here. */
#include <os/availability.h>

#endif /* __AVAILABILITY__ */
