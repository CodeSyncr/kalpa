/*
 * Linux event interfaces for libdispatch's epoll backend on Anuvad.
 *
 * Mac programs never see these: libdispatch is built into libSystem, and
 * the functions behind them (libsystem/src/linuxev.c) are hidden. Their
 * names carry an __anuvad_linux_ prefix so they can't clash with a Mac
 * program's own symbols. Flags and structures are the Linux kernel's;
 * signal numbers, signal sets and clock ids are the Mac's, which the
 * functions translate.
 */
#ifndef _ANUVAD_LINUX_H_
#define _ANUVAD_LINUX_H_

#include <stdint.h>
#include <signal.h>
#include <time.h>

#define __ANUVAD_LINUX __attribute__((visibility("hidden")))

/* O_CLOEXEC and O_NONBLOCK as Linux spells them, for the *_CLOEXEC and
 * *_NONBLOCK flags below. */
#define __ANUVAD_L_O_CLOEXEC  02000000
#define __ANUVAD_L_O_NONBLOCK 04000

#endif
