# Desktop preview

This is a first cut of the Kalpa desktop: the compositor, the shell (menu bar, dock, widgets, the Kalpa
Bar launcher and the control centre) and three of Kalpa's own apps (Files, Text and Settings), with foot
as the terminal. It runs in the aarch64 QEMU image on a Mac. ADR-0018 says what it covers and what it
leaves out.

## Build and run

```sh
kalpa build --arch aarch64 @desktop font-fraunces kalpa-test-autologin
kalpa compose aarch64 --root-password kalpa \
  --add @desktop,kalpa-test-autologin,kalpa-test-firstboot
kalpa qemu --native aarch64 -m 4096
```

A QEMU window opens. Kalpa's logo shows on black until the desktop is ready, about a minute on
the first boot, then the desktop fades in, logged in as `kalpa`. Boot messages and a login prompt go
to the terminal or log `kalpa qemu` runs in, not to the window (ADR-0019). Kalpa takes the Mac's time
zone, and sets its clock from `time.apple.com` so it catches up after the Mac sleeps.
`kalpa-test-autologin` belongs in test images only.

`kalpa qemu` picks the screen size to fit the Mac's main screen: the largest size the virtual GPU
offers that fits, at scale 1. On a screen of normal density the window shows it 1:1 (1440x900 on a
1920x1080 monitor). A Retina screen would show it at half size, so there the VM runs full screen,
scaled exactly 2x. `--screen WxH` picks a size yourself, from the sizes the virtual GPU offers;
`--fullscreen` runs full screen anywhere. Ctrl-Cmd-F leaves full screen.

The Mac window keeps suggesting its own size to the guest. So `kalpa qemu` pins the mode and scale
with `systemd.setenv=KALPA_MODE=… KALPA_SCALE=1` on the kernel command line. On real hardware the
compositor uses the screen's preferred mode, and picks the scale from its pixel density.

The VM's disk is a file in `out/work/`. If the Mac can't read or write it (the drive it is on slept or
went away), the VM pauses instead of passing the error to Kalpa, and carries on once the file answers
again. While the VM runs, the Mac doesn't go to sleep on its own (`caffeinate`); closing the lid still
sleeps it.

| Keys | Does |
|---|---|
| Option+Space (Alt+Space) or Super+Space | Kalpa Bar (apps, sums); Esc or a click outside closes it |
| Super+Return | Terminal (foot) |
| Super+Q | Close the window |
| Super+M | Minimise |
| Super+Up | Maximise or restore |
| Super+Left / Super+Right | Snap to the left or right half |
| Alt+Tab | Next window |
| Super+drag | Move a window from anywhere in it |
| Ctrl+Alt+Backspace | Quit the session (autologin starts it again) |

In the QEMU window, Super is the Mac's Command key, but only while the pointer is over the window, and
macOS keeps Cmd+Space for Spotlight. So use Option+Space for Kalpa Bar. Your own changes go in
`~/.config/kalpa/compositor.toml`; the stock file is `/usr/share/kalpa/compositor.toml`.

## What there is to use

- **Dock:** Files, Ask Kalpa (Kalpa Bar), Terminal, Text and Settings open apps. Browser, Store, Games
  and Setu say "not installed yet". Tiles magnify under the pointer; right-click the dock for
  Settings ▸ Desktop & Dock, which sets its size, magnification, hiding, launch hop and dots.
- **Windows:** Files, Text and Settings have no title bar. Their toolbar holds the window lights
  (close, minimise, full screen) at the same place as every other window's, dragging it moves the
  window, and double-clicking it maximises. The terminal keeps Kalpa's title bar, with the same
  lights (ADR-0035).
- **Files:** Favourites and Locations in the sidebar, folders as tiles (Ctrl+1) or a list (Ctrl+2).
  Double-click or Return opens a folder or text file, and Backspace goes up. The actions button (⋯)
  makes a folder (Ctrl+Shift+N), renames (F2), moves to the Trash (Delete), shows hidden files
  (Ctrl+H) and opens a terminal in the folder. Search is Ctrl+F.
- **Desktop:** the time and date, this month, and Ask Kalpa (Alt+Space opens Kalpa Bar). Kalpa stands
  on the hills and waves when clicked; Surya crosses the sky by day and Chandra by night (ADR-0041).
- **Dock:** drag a tile to move it; a right-click opens its settings.
- **Sound** plays through the Mac. The VM has no microphone.
- **Text:** a plain-text editor. Ctrl+S saves; a new document goes into Documents. Closing the window
  saves what was typed.
- **Settings:** About, Network, Display, Desktop & Dock (with Reduce motion), Keyboard (choose a layout), Date & Time,
  Storage and Power, with a search field over them.
- **Control centre** (the toggles button at the top right): network, Bluetooth and sound, plus Restart
  and Shut down. Click twice to confirm.

## Headless, for scripts

`kalpa qemu --native --headless aarch64` runs with no window. Its `out/work/qemu-<image>/` folder has
three sockets:

- `monitor.sock`, the QEMU monitor: `screendump shot.png -f png`.
- `qmp.sock`, QMP: `input-send-event` moves the pointer (absolute, 0–32767), clicks and presses keys.
- `serial.sock`, the serial console, with a root login prompt.

`--screen WxH` sets the virtual screen size. Headless, the default is 1680x1050.

## Debugging in the guest

```sh
journalctl -b -u kalpa-autologin       # the session: compositor and shell output
KALPA_LOG=debug kalpa-session          # by hand, from a VT, as the kalpa user
```

There is no 3D in the virtual GPU, so Mesa renders with llvmpipe. Animations are smooth at 1680x1050
on an M1, but frame times in the VM say nothing about real hardware.
