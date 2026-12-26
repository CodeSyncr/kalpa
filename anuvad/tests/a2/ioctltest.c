/*
 * ioctltest: ioctl with a Mac's request numbers, which Swift's Darwin overlay
 * imports: a pseudo-terminal's settings (TIOCGETA and TIOCSETA, what a Mac's
 * tcgetattr and tcsetattr do), its window size and its other end's name,
 * and the file requests on a pipe. Built on a Mac (build-on-mac.sh); on
 * Kalpa its output must match.
 *
 * The slots VDSUSP and VSTATUS are set disabled: Linux has neither, so
 * Anuvad reports them disabled.
 */
#include <errno.h>
#include <fcntl.h>
#include <stdio.h>
#include <string.h>
#include <sys/ioctl.h>
#include <termios.h>
#include <unistd.h>

static const char *err(int e) {
	switch (e) {
	case 0: return "ok";
	case ENOTTY: return "ENOTTY";
	case EINVAL: return "EINVAL";
	case EBADF: return "EBADF";
	default: return strerror(e);
	}
}

static const char *result(int r) { return r ? err(errno) : "ok"; }

static void show(const char *what, int fd) {
	struct termios t;
	memset(&t, 0x5a, sizeof t);
	if (ioctl(fd, TIOCGETA, &t)) {
		printf("%s: TIOCGETA %s\n", what, err(errno));
		return;
	}
	printf("%s: iflag %#lx oflag %#lx cflag %#lx lflag %#lx speeds %lu %lu\n", what,
	       (unsigned long)t.c_iflag, (unsigned long)t.c_oflag, (unsigned long)t.c_cflag,
	       (unsigned long)t.c_lflag, (unsigned long)t.c_ispeed, (unsigned long)t.c_ospeed);
	printf("%s: cc", what);
	for (int i = 0; i < NCCS; i++)
		printf(" %02x", t.c_cc[i]);
	printf("\n");
}

int main(void) {
	int m = open("/dev/ptmx", O_RDWR | O_NOCTTY);
	if (m < 0) {
		printf("open /dev/ptmx: %s\n", err(errno));
		return 1;
	}
	printf("grant: %s\n", result(ioctl(m, TIOCPTYGRANT)));
	printf("unlock: %s\n", result(ioctl(m, TIOCPTYUNLK)));
	char name[128] = "";
	printf("name: %s, under /dev: %s\n", result(ioctl(m, TIOCPTYGNAME, name)),
	       strncmp(name, "/dev/", 5) == 0 ? "yes" : "no");
	int s = open(name, O_RDWR | O_NOCTTY);
	printf("open the other end: %s, a terminal: %s\n", s < 0 ? err(errno) : "ok", isatty(s) ? "yes" : "no");
	if (s < 0)
		return 1;

	struct winsize w = { 33, 101, 0, 0 }, r;
	memset(&r, 0, sizeof r);
	printf("set the window size: %s\n", result(ioctl(m, TIOCSWINSZ, &w)));
	printf("window size: %s, %d rows, %d columns\n", result(ioctl(s, TIOCGWINSZ, &r)), r.ws_row, r.ws_col);

	struct termios t;
	memset(&t, 0, sizeof t);
	t.c_iflag = BRKINT | ICRNL | IXON | IMAXBEL | IUTF8;
	t.c_oflag = OPOST | ONLCR;
	t.c_cflag = CS8 | CREAD | HUPCL;
	t.c_lflag = ECHOKE | ECHOE | ECHOK | ECHO | ECHOCTL | ISIG | ICANON | IEXTEN;
	t.c_cc[VEOF] = 4; t.c_cc[VEOL] = _POSIX_VDISABLE; t.c_cc[VEOL2] = _POSIX_VDISABLE;
	t.c_cc[VERASE] = 0x7f; t.c_cc[VWERASE] = 0x17; t.c_cc[VKILL] = 0x15;
	t.c_cc[VREPRINT] = 0x12; t.c_cc[VINTR] = 3; t.c_cc[VQUIT] = 0x1c; t.c_cc[VSUSP] = 0x1a;
	t.c_cc[VDSUSP] = _POSIX_VDISABLE; t.c_cc[VSTART] = 0x11; t.c_cc[VSTOP] = 0x13;
	t.c_cc[VLNEXT] = 0x16; t.c_cc[VDISCARD] = 0x0f; t.c_cc[VSTATUS] = _POSIX_VDISABLE;
	t.c_cc[VMIN] = 1; t.c_cc[VTIME] = 0;
	t.c_ispeed = t.c_ospeed = 9600;
	printf("set a cooked terminal: %s\n", result(ioctl(s, TIOCSETA, &t)));
	show("cooked", s);

	/* cfmakeraw's changes. */
	t.c_iflag &= ~(tcflag_t)(IMAXBEL | IXOFF | INPCK | BRKINT | PARMRK | ISTRIP | INLCR | IGNCR | ICRNL | IXON | IGNPAR);
	t.c_iflag |= IGNBRK;
	t.c_oflag &= ~(tcflag_t)OPOST;
	t.c_cflag &= ~(tcflag_t)(CSIZE | PARENB);
	t.c_cflag |= CS8 | CREAD;
	t.c_lflag &= ~(tcflag_t)(ECHO | ECHOE | ECHOK | ECHONL | ICANON | ISIG | IEXTEN | NOFLSH | TOSTOP | PENDIN);
	t.c_cc[VMIN] = 1;
	t.c_cc[VTIME] = 0;
	printf("set it raw, flushing: %s\n", result(ioctl(s, TIOCSETAF, &t)));
	show("raw", s);

	/* tcsetattr's TCSASOFT: the control flags and speeds stay as they are. */
	t.c_cflag = CIGNORE | CS7 | PARENB;
	t.c_ispeed = t.c_ospeed = 300;
	t.c_lflag |= ECHO;
	printf("set with CIGNORE: %s\n", result(ioctl(s, TIOCSETAW, &t)));
	show("CIGNORE", s);

	int n = -1;
	printf("output queue: %s, %d\n", result(ioctl(s, TIOCOUTQ, &n)), n);
	printf("process group of a terminal not ours: %s\n", result(ioctl(s, TIOCGPGRP, &n)));
	printf("flush both queues: %s\n", result(ioctl(s, TIOCFLUSH, &(int){ 0 })));
	printf("drain: %s\n", result(ioctl(s, TIOCDRAIN)));

	int p[2];
	pipe(p);
	write(p[1], "hello", 5);
	n = -1;
	printf("bytes waiting in a pipe: %s, %d\n", result(ioctl(p[0], FIONREAD, &n)), n);
	printf("non-blocking on: %s, ", result(ioctl(p[0], FIONBIO, &(int){ 1 })));
	printf("O_NONBLOCK: %s\n", fcntl(p[0], F_GETFL) & O_NONBLOCK ? "set" : "clear");
	printf("non-blocking off: %s, ", result(ioctl(p[0], FIONBIO, &(int){ 0 })));
	printf("O_NONBLOCK: %s\n", fcntl(p[0], F_GETFL) & O_NONBLOCK ? "set" : "clear");
	printf("close-on-exec: %s, ", result(ioctl(p[0], FIOCLEX)));
	printf("FD_CLOEXEC: %s\n", fcntl(p[0], F_GETFD) & FD_CLOEXEC ? "set" : "clear");
	printf("not close-on-exec: %s, ", result(ioctl(p[0], FIONCLEX)));
	printf("FD_CLOEXEC: %s\n", fcntl(p[0], F_GETFD) & FD_CLOEXEC ? "set" : "clear");
	struct termios pt;
	printf("terminal settings of a pipe: %s\n", result(ioctl(p[0], TIOCGETA, &pt)));
	printf("a request nobody knows: %s\n", result(ioctl(p[0], _IO('z', 1))));
	printf("a closed descriptor: %s\n", result(ioctl(99, FIONREAD, &n)));
	printf("a pipe is a terminal: %s\n", isatty(p[0]) ? "yes" : "no");
	return 0;
}
