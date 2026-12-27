// A Steam Deck's gamepad for a machine without one, made with uinput. The
// real keyboard's function keys press the buttons a keyboard doesn't have:
// F1 quick access, F2 the library, F5 to F8 the back buttons L4, R4, L5 and
// R5, F9 and F10 A and B. No modifier: it would count with the button too.
#include <fcntl.h>
#include <linux/uinput.h>
#include <poll.h>
#include <stdio.h>
#include <string.h>
#include <sys/ioctl.h>
#include <unistd.h>

static const struct { int key, button; } MAP[] = {
	{KEY_F1, 0x126}, {KEY_F2, 0x13c}, {KEY_F5, 0x224}, {KEY_F6, 0x225},
	{KEY_F7, 0x226}, {KEY_F8, 0x227}, {KEY_F9, 0x130}, {KEY_F10, 0x131},
};
#define MAPS (int)(sizeof MAP / sizeof *MAP)
#define NODES 32

static int deck(void) {
	int f = open("/dev/uinput", O_WRONLY | O_CLOEXEC);
	if (f < 0) return -1;
	ioctl(f, UI_SET_EVBIT, EV_KEY);
	ioctl(f, UI_SET_EVBIT, EV_ABS);
	for (int k = 0x130; k < 0x13f; k++) ioctl(f, UI_SET_KEYBIT, k);
	for (int k = 0x220; k < 0x228; k++) ioctl(f, UI_SET_KEYBIT, k);
	ioctl(f, UI_SET_KEYBIT, 0x121);
	ioctl(f, UI_SET_KEYBIT, 0x122);
	ioctl(f, UI_SET_KEYBIT, 0x126);
	static const int axes[] = {ABS_X, ABS_Y, ABS_RX, ABS_RY, ABS_HAT1X, ABS_HAT1Y, ABS_HAT2X, ABS_HAT2Y};
	for (int i = 0; i < 8; i++) {
		struct uinput_abs_setup a = {.code = axes[i], .absinfo = {.minimum = i < 6 ? -32767 : 0, .maximum = 32767}};
		ioctl(f, UI_SET_ABSBIT, axes[i]);
		ioctl(f, UI_ABS_SETUP, &a);
	}
	struct uinput_setup s = {.id = {.bustype = BUS_USB, .vendor = 0x28de, .product = 0x1205, .version = 1}, .name = "Steam Deck"};
	if (ioctl(f, UI_DEV_SETUP, &s) < 0 || ioctl(f, UI_DEV_CREATE) < 0) return -1;
	return f;
}

// A keyboard with letters, and not one of kalpa-pad's.
static int keyboard(int n) {
	char path[40], name[80] = "";
	unsigned char keys[KEY_MAX / 8 + 1] = {0};
	snprintf(path, sizeof path, "/dev/input/event%d", n);
	int f = open(path, O_RDONLY | O_NONBLOCK | O_CLOEXEC);
	if (f < 0) return -1;
	ioctl(f, EVIOCGNAME(sizeof name - 1), name);
	ioctl(f, EVIOCGBIT(EV_KEY, sizeof keys), keys);
	if (strstr(name, "Kalpa") || !(keys[KEY_Q / 8] >> KEY_Q % 8 & 1) || !(keys[KEY_F1 / 8] >> KEY_F1 % 8 & 1)) {
		close(f);
		return -1;
	}
	return f;
}

int main(void) {
	int out = deck(), held[MAPS] = {0};
	struct pollfd p[NODES];
	if (out < 0) {
		perror("fake-deck: /dev/uinput");
		return 1;
	}
	for (int i = 0; i < NODES; i++) p[i] = (struct pollfd){.fd = -1, .events = POLLIN};
	for (;;) {
		for (int i = 0; i < NODES; i++)
			if (p[i].fd < 0) p[i].fd = keyboard(i);
		poll(p, NODES, 2000);
		for (int i = 0; i < NODES; i++) {
			struct input_event e;
			if (p[i].fd < 0) continue;
			if (p[i].revents & (POLLHUP | POLLERR)) {
				close(p[i].fd);
				p[i].fd = -1;
				continue;
			}
			while (read(p[i].fd, &e, sizeof e) == sizeof e) {
				if (e.type != EV_KEY || e.value == 2) continue;
				for (int m = 0; m < MAPS; m++) {
					if (e.code != MAP[m].key || held[m] == e.value) continue;
					held[m] = e.value;
					struct input_event o[2] = {{.type = EV_KEY, .code = MAP[m].button, .value = e.value}, {.type = EV_SYN}};
					if (write(out, o, sizeof o) != sizeof o) return 1;
				}
			}
		}
	}
}
