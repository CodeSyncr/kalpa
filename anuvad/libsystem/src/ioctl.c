/* ioctl, with macOS's requests and structures turned into Linux's. The Mac
 * side's names come from Apple's headers (XNU's sys/ttycom.h, sys/filio.h,
 * sys/termios.h); Linux's numbers are from its asm-generic/ioctls.h and
 * termbits.h, which arm64 and x86_64 share. Swift's Darwin overlay imports
 * ioctl, and a Mac program reads and sets its terminal with
 * ioctl(TIOCGETA) and ioctl(TIOCSETA), which is what a Mac's tcgetattr and
 * tcsetattr do.
 *
 * A request this doesn't know fails with ENOTTY, as a driver that doesn't
 * know it would. Passing it on could mean something else to Linux, whose
 * numbers are different. */
#include "internal.h"
#include <sys/ioctl.h>
#include <termios.h>

/* Linux's requests. */
#define L_TCGETS2 0x802c542aul
#define L_TCSETS2 0x402c542bul
#define L_TCSETSW2 0x402c542cul
#define L_TCSETSF2 0x402c542dul
#define L_TCSBRK 0x5409
#define L_TCXONC 0x540a
#define L_TCFLSH 0x540b
#define L_TIOCEXCL 0x540c
#define L_TIOCNXCL 0x540d
#define L_TIOCSCTTY 0x540e
#define L_TIOCGPGRP 0x540f
#define L_TIOCSPGRP 0x5410
#define L_TIOCOUTQ 0x5411
#define L_TIOCSTI 0x5412
#define L_TIOCGWINSZ 0x5413
#define L_TIOCSWINSZ 0x5414
#define L_TIOCMGET 0x5415
#define L_TIOCMBIS 0x5416
#define L_TIOCMBIC 0x5417
#define L_TIOCMSET 0x5418
#define L_FIONREAD 0x541b
#define L_TIOCPKT 0x5420
#define L_FIONBIO 0x5421
#define L_TIOCNOTTY 0x5422
#define L_TIOCSBRK 0x5427
#define L_TIOCCBRK 0x5428
#define L_TIOCGPTN 0x80045430ul
#define L_TIOCSPTLCK 0x40045431ul
#define L_FIONCLEX 0x5450
#define L_FIOCLEX 0x5451
#define L_FIOASYNC 0x5452
#define L_F_SETOWN 8
#define L_F_GETOWN_EX 16

/* Linux's struct termios2: the kernel's own, with the speeds as numbers. */
struct l_termios {
	uint32_t c_iflag, c_oflag, c_cflag, c_lflag;
	uint8_t c_line;
	uint8_t c_cc[19];
	uint32_t c_ispeed, c_ospeed;
};
_Static_assert(sizeof(struct l_termios) == 44, "Linux's struct termios2");

/* Mac flag bits and the Linux bits that mean the same. */
struct bit { unsigned long mac; uint32_t linux; };

static const struct bit iflags[] = {
	{ IGNBRK, 0x1 }, { BRKINT, 0x2 }, { IGNPAR, 0x4 }, { PARMRK, 0x8 },
	{ INPCK, 0x10 }, { ISTRIP, 0x20 }, { INLCR, 0x40 }, { IGNCR, 0x80 },
	{ ICRNL, 0x100 }, { IXON, 0x400 }, { IXOFF, 0x1000 }, { IXANY, 0x800 },
	{ IMAXBEL, 0x2000 }, { IUTF8, 0x4000 },
};
static const struct bit oflags[] = {
	{ OPOST, 0x1 }, { ONLCR, 0x4 }, { OCRNL, 0x8 }, { ONOCR, 0x10 },
	{ ONLRET, 0x20 }, { OFILL, 0x40 }, { OFDEL, 0x80 }, { NL1, 0x100 },
	{ FF1, 0x8000 }, { BS1, 0x2000 }, { VT1, 0x4000 },
};
static const struct bit cflags[] = {
	{ CSTOPB, 0x40 }, { CREAD, 0x80 }, { PARENB, 0x100 }, { PARODD, 0x200 },
	{ HUPCL, 0x400 }, { CLOCAL, 0x800 },
};
static const struct bit lflags[] = {
	{ ECHOKE, 0x800 }, { ECHOE, 0x10 }, { ECHOK, 0x20 }, { ECHO, 0x8 },
	{ ECHONL, 0x40 }, { ECHOPRT, 0x400 }, { ECHOCTL, 0x200 }, { ISIG, 0x1 },
	{ ICANON, 0x2 }, { IEXTEN, 0x8000 }, { EXTPROC, 0x10000 }, { TOSTOP, 0x100 },
	{ FLUSHO, 0x1000 }, { PENDIN, 0x4000 }, { NOFLSH, 0x80 },
};
#define N(a) (sizeof(a) / sizeof((a)[0]))

/* Linux's multi-bit fields. */
#define L_TABDLY 0x1800
#define L_CRDLY 0x600
#define L_CSIZE 0x30
#define L_CRTSCTS 0x80000000u
#define L_CBAUD 0x100fu
#define L_CIBAUD 0x100f0000u
#define L_BOTHER 0x1000u

/* Each slot of a Mac's c_cc, and Linux's for it: NONE for VDSUSP and
 * VSTATUS, which Linux hasn't, so they read as disabled; SPARE for the two
 * slots a Mac leaves unused, which read as 0 there. */
#define NONE (-1)
#define SPARE (-2)
static const signed char cc_linux[NCCS] = {
	[VEOF] = 4, [VEOL] = 11, [VEOL2] = 16, [VERASE] = 2, [VWERASE] = 14,
	[VKILL] = 3, [VREPRINT] = 12, [7] = SPARE, [VINTR] = 0, [VQUIT] = 1,
	[VSUSP] = 10, [VDSUSP] = NONE, [VSTART] = 8, [VSTOP] = 9, [VLNEXT] = 15,
	[VDISCARD] = 13, [VMIN] = 6, [VTIME] = 5, [VSTATUS] = NONE, [19] = SPARE,
};

static unsigned long to_mac(const struct bit *t, size_t n, uint32_t l)
{
	unsigned long m = 0;
	for (size_t i = 0; i < n; i++)
		if (l & t[i].linux)
			m |= t[i].mac;
	return m;
}

/* The Linux word with the bits in t set from the Mac word; Linux's own
 * bits, which no Mac flag names, are kept as they were. */
static uint32_t to_linux(const struct bit *t, size_t n, unsigned long m, uint32_t was)
{
	for (size_t i = 0; i < n; i++)
		was = (m & t[i].mac) ? was | t[i].linux : was & ~t[i].linux;
	return was;
}

static void termios_to_mac(const struct l_termios *l, struct termios *t)
{
	memset(t, 0, sizeof *t);
	t->c_iflag = to_mac(iflags, N(iflags), l->c_iflag);

	t->c_oflag = to_mac(oflags, N(oflags), l->c_oflag);
	switch (l->c_oflag & L_TABDLY) {
	case 0x800: t->c_oflag |= TAB1; break;
	case 0x1000: t->c_oflag |= TAB2; break;
	case 0x1800: t->c_oflag |= TAB3; break;
	}
	t->c_oflag |= (unsigned long)((l->c_oflag & L_CRDLY) >> 9) << 12; /* CR1-CR3 */

	t->c_cflag = to_mac(cflags, N(cflags), l->c_cflag);
	t->c_cflag |= (unsigned long)(l->c_cflag & L_CSIZE) << 4; /* CS5-CS8 */
	if (l->c_cflag & L_CRTSCTS)
		t->c_cflag |= CRTSCTS;

	t->c_lflag = to_mac(lflags, N(lflags), l->c_lflag);

	for (int i = 0; i < NCCS; i++) {
		int j = cc_linux[i];
		if (j == SPARE)
			t->c_cc[i] = 0;
		else if (j == NONE)
			t->c_cc[i] = _POSIX_VDISABLE;
		else if (i == VMIN || i == VTIME)
			t->c_cc[i] = l->c_cc[j];
		else /* Linux's disabled character is 0, a Mac's 0xff */
			t->c_cc[i] = l->c_cc[j] ? l->c_cc[j] : _POSIX_VDISABLE;
	}
	t->c_ispeed = l->c_ispeed;
	t->c_ospeed = l->c_ospeed;
}

/* l holds the terminal's settings now and gets the Mac's. */
static void termios_to_linux(const struct termios *t, struct l_termios *l)
{
	l->c_iflag = to_linux(iflags, N(iflags), t->c_iflag, l->c_iflag);

	uint32_t o = to_linux(oflags, N(oflags), t->c_oflag, l->c_oflag) & ~(uint32_t)(L_TABDLY | L_CRDLY);
	if (t->c_oflag & OXTABS) /* TAB3 */
		o |= 0x1800;
	else if ((t->c_oflag & TABDLY) == TAB1)
		o |= 0x800;
	else if ((t->c_oflag & TABDLY) == TAB2)
		o |= 0x1000;
	o |= (uint32_t)((t->c_oflag & CRDLY) >> 12) << 9;
	l->c_oflag = o;

	/* CIGNORE (tcsetattr's TCSASOFT) leaves the control flags and speeds be. */
	if (!(t->c_cflag & CIGNORE)) {
		uint32_t c = to_linux(cflags, N(cflags), t->c_cflag, l->c_cflag);
		c = (c & ~(uint32_t)L_CSIZE) | (uint32_t)((t->c_cflag & CSIZE) >> 4);
		c = (t->c_cflag & CRTSCTS) ? c | L_CRTSCTS : c & ~L_CRTSCTS;
		/* A speed that changes is given as a number (BOTHER); 0 for the
		 * input speed means the output's, on both. */
		if (t->c_ospeed != l->c_ospeed || (t->c_ispeed && t->c_ispeed != l->c_ispeed)) {
			c = (c & ~(L_CBAUD | L_CIBAUD)) | L_BOTHER;
			l->c_ospeed = (uint32_t)t->c_ospeed;
			if (t->c_ispeed) {
				c |= L_BOTHER << 16;
				l->c_ispeed = (uint32_t)t->c_ispeed;
			}
		}
		l->c_cflag = c;
	}

	l->c_lflag = to_linux(lflags, N(lflags), t->c_lflag, l->c_lflag);

	for (int i = 0; i < NCCS; i++) {
		int j = cc_linux[i];
		if (j < 0)
			continue;
		if (i == VMIN || i == VTIME)
			l->c_cc[j] = t->c_cc[i];
		else
			l->c_cc[j] = t->c_cc[i] == _POSIX_VDISABLE ? 0 : t->c_cc[i];
	}
}

static int lioctl(int fd, unsigned long req, long arg)
{
	return (int)__anuvad_ret(__sys3(SYS_ioctl, fd, req, arg));
}

API int ioctl(int fd, unsigned long req, ...)
{
	va_list ap;
	va_start(ap, req);
	void *arg = va_arg(ap, void *);
	va_end(ap);

	switch (req) {
	/* The argument is laid out alike, or there is none. */
	case TIOCEXCL: return lioctl(fd, L_TIOCEXCL, 0);
	case TIOCNXCL: return lioctl(fd, L_TIOCNXCL, 0);
	case TIOCSBRK: return lioctl(fd, L_TIOCSBRK, 0);
	case TIOCCBRK: return lioctl(fd, L_TIOCCBRK, 0);
	case TIOCGPGRP: return lioctl(fd, L_TIOCGPGRP, (long)arg);
	case TIOCSPGRP: return lioctl(fd, L_TIOCSPGRP, (long)arg);
	case TIOCOUTQ: return lioctl(fd, L_TIOCOUTQ, (long)arg);
	case TIOCSTI: return lioctl(fd, L_TIOCSTI, (long)arg);
	case TIOCNOTTY: return lioctl(fd, L_TIOCNOTTY, 0);
	case TIOCPKT: return lioctl(fd, L_TIOCPKT, (long)arg); /* the packet bits are alike */
	case TIOCMSET: return lioctl(fd, L_TIOCMSET, (long)arg); /* and the modem bits */
	case TIOCMBIS: return lioctl(fd, L_TIOCMBIS, (long)arg);
	case TIOCMBIC: return lioctl(fd, L_TIOCMBIC, (long)arg);
	case TIOCMGET: return lioctl(fd, L_TIOCMGET, (long)arg);
	case TIOCGWINSZ: return lioctl(fd, L_TIOCGWINSZ, (long)arg);
	case TIOCSWINSZ: return lioctl(fd, L_TIOCSWINSZ, (long)arg);
	case TIOCSCTTY: return lioctl(fd, L_TIOCSCTTY, 0);
	case FIOCLEX: return lioctl(fd, L_FIOCLEX, 0);
	case FIONCLEX: return lioctl(fd, L_FIONCLEX, 0);
	case FIONREAD: return lioctl(fd, L_FIONREAD, (long)arg);
	case FIONBIO: return lioctl(fd, L_FIONBIO, (long)arg);
	case FIOASYNC: return lioctl(fd, L_FIOASYNC, (long)arg);

	/* Done another way on Linux. */
	case TIOCSDTR:
	case TIOCCDTR: {
		int dtr = TIOCM_DTR;
		return lioctl(fd, req == TIOCSDTR ? L_TIOCMBIS : L_TIOCMBIC, (long)&dtr);
	}
	case TIOCSTOP: return lioctl(fd, L_TCXONC, 0 /* TCOOFF */);
	case TIOCSTART: return lioctl(fd, L_TCXONC, 1 /* TCOON */);
	case TIOCDRAIN: return lioctl(fd, L_TCSBRK, 1); /* tcdrain */
	case TIOCFLUSH: {
		/* A Mac's FREAD and FWRITE bits, 0 for both; Linux's queue selector. */
		int which = arg ? *(int *)arg & 3 : 0;
		long sel = which == 1 ? 0 /* TCIFLUSH */ : which == 2 ? 1 /* TCOFLUSH */ : 2 /* TCIOFLUSH */;
		return lioctl(fd, L_TCFLSH, sel);
	}
	case FIOSETOWN: return (int)__anuvad_ret(__sys3(SYS_fcntl, fd, L_F_SETOWN, (long)*(int *)arg));
	case FIOGETOWN: {
		/* F_GETOWN gives a process group as a negative number Linux can
		 * mistake for an error; F_GETOWN_EX says which it is. */
		struct { int type; int pid; } own;
		if (__anuvad_ret(__sys3(SYS_fcntl, fd, L_F_GETOWN_EX, (long)&own)) < 0)
			return -1;
		*(int *)arg = own.type == 2 /* F_OWNER_PGRP */ ? -own.pid : own.pid;
		return 0;
	}

	/* The terminal's settings. */
	case TIOCGETA: {
		struct l_termios l;
		if (lioctl(fd, L_TCGETS2, (long)&l))
			return -1;
		termios_to_mac(&l, arg);
		return 0;
	}
	case TIOCSETA:
	case TIOCSETAW:
	case TIOCSETAF: {
		struct l_termios l;
		if (lioctl(fd, L_TCGETS2, (long)&l))
			return -1;
		termios_to_linux(arg, &l);
		unsigned long set = req == TIOCSETA ? L_TCSETS2 : req == TIOCSETAW ? L_TCSETSW2 : L_TCSETSF2;
		return lioctl(fd, set, (long)&l);
	}

	/* A pseudo-terminal's other end (grantpt, ptsname and unlockpt on a Mac). */
	case TIOCPTYGRANT: {
		/* devpts sets the other end's owner and mode itself. */
		unsigned n;
		return lioctl(fd, L_TIOCGPTN, (long)&n);
	}
	case TIOCPTYGNAME: {
		unsigned n;
		if (lioctl(fd, L_TIOCGPTN, (long)&n))
			return -1;
		snprintf(arg, 128, "/dev/pts/%u", n);
		return 0;
	}
	case TIOCPTYUNLK: {
		int unlock = 0;
		return lioctl(fd, L_TIOCSPTLCK, (long)&unlock);
	}
	}
	/* A closed descriptor is EBADF, whatever the request. */
	if (__sys3(SYS_fcntl, fd, 1 /* F_GETFD */, 0) < 0)
		errno = EBADF;
	else
		errno = ENOTTY;
	return -1;
}
