/* Linux's signalfd, for libdispatch on Anuvad (see sys/anuvad_linux.h).
 * The set holds Mac signal numbers. */
#ifndef _ANUVAD_SYS_SIGNALFD_H_
#define _ANUVAD_SYS_SIGNALFD_H_

#include <sys/anuvad_linux.h>

#define SFD_CLOEXEC __ANUVAD_L_O_CLOEXEC
#define SFD_NONBLOCK __ANUVAD_L_O_NONBLOCK

/* Linux's, 128 bytes; ssi_signo is a Linux signal number. */
struct signalfd_siginfo {
	uint32_t ssi_signo;
	int32_t ssi_errno;
	int32_t ssi_code;
	uint32_t ssi_pid;
	uint32_t ssi_uid;
	int32_t ssi_fd;
	uint32_t ssi_tid;
	uint32_t ssi_band;
	uint32_t ssi_overrun;
	uint32_t ssi_trapno;
	int32_t ssi_status;
	int32_t ssi_int;
	uint64_t ssi_ptr;
	uint64_t ssi_utime;
	uint64_t ssi_stime;
	uint64_t ssi_addr;
	uint16_t ssi_addr_lsb;
	uint16_t __pad2;
	int32_t ssi_syscall;
	uint64_t ssi_call_addr;
	uint32_t ssi_arch;
	uint8_t __pad[28];
};

#define signalfd __anuvad_linux_signalfd
__ANUVAD_LINUX int signalfd(int fd, const sigset_t *mask, int flags);

#endif
