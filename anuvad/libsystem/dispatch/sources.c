/*
 * Dispatch source types a Mac's libdispatch exports that the epoll backend
 * (event_epoll.c) has no events for: process, file system, memory pressure,
 * Mach ports and the rest. Mac programs link them by name, so each must
 * exist for the program to load. Until each gets a Linux mechanism (pidfd
 * for proc, inotify for vnode, PSI for memory pressure), creating a source
 * of one of these types fails as a bad request does on a Mac:
 * dispatch_source_create returns NULL.
 *
 * Built with libdispatch's own flags (build.sh), so its internal.h applies.
 */
#include "internal.h"

static dispatch_unote_t
_anuvad_unsupported_create(dispatch_source_type_t dst, uintptr_t handle,
		uintptr_t mask)
{
	(void)dst; (void)handle; (void)mask;
	return DISPATCH_UNOTE_NULL;
}

#define ANUVAD_UNSUPPORTED(name) \
	const dispatch_source_type_s _dispatch_source_type_##name = { \
		.dst_kind   = #name, \
		.dst_action = DISPATCH_UNOTE_ACTION_SOURCE_OR_FFLAGS, \
		.dst_size   = sizeof(struct dispatch_source_refs_s), \
		.dst_create = _anuvad_unsupported_create, \
	}

ANUVAD_UNSUPPORTED(proc);
ANUVAD_UNSUPPORTED(vnode);
ANUVAD_UNSUPPORTED(vfs);
ANUVAD_UNSUPPORTED(vm);
ANUVAD_UNSUPPORTED(memorypressure);
ANUVAD_UNSUPPORTED(sock);
ANUVAD_UNSUPPORTED(nw_channel);
ANUVAD_UNSUPPORTED(mach_send);
ANUVAD_UNSUPPORTED(mach_recv);
ANUVAD_UNSUPPORTED(exclaves_notification);
