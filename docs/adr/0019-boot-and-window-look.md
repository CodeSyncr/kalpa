# ADR-0019: Kalpa's look from power-on to desktop: a logo-only boot, apps with their own toolbars

- Status: Accepted
- Date: 2026-12-15

The desktop preview (ADR-0018) worked, but it still felt like a Linux distribution:

- The screen showed firmware text, the systemd-boot menu, Tux and scrolling kernel and systemd
  messages before the desktop.
- Every window had two bars: the compositor's title bar, then the app's own toolbar under it.
- Files was a details list with Unix paths (`~/Downloads`), and the desktop showed memory, disk and
  load meters.
- Settings talked about the kernel version and erofs.

The design ("Kalpa OS — UI Design") has none of these. This ADR records how we close the gap.

## A logo-only boot

The screen shows one thing from the firmware to the desktop: the wordmark कल्प in Noto Sans
Devanagari Bold, in Dawn's paper colour `#F4ECE1`, centred on black. Three copies of the same
pixels, all made by `tools/brand/bootlogo.swift`, take turns:

1. **The firmware:** systemd-stub draws the UKI's `.splash` section, centred on black, before the
   kernel starts.
2. **The kernel:** virtio-gpu and the real GPU drivers replace the firmware framebuffer within a
   fraction of a second, so the kernel draws the logo again. It is fbcon's boot logo
   (`CONFIG_LOGO_LINUX_CLUT224_FILE`, in `kernel/graphics.config`), centred
   (`fbcon=logo-pos:center,logo-count:1`) with no text cursor (`vt.global_cursor_default=0`).
3. **The compositor:** `compositor/src/boot.rs` draws the logo on black. When the shell's
   wallpaper, menu bar and dock have drawn, the logo fades out and the desktop fades in. It gives up
   waiting after 12 seconds. It opens the GPU without turning the screens off
   (`DrmDevice::new(fd, false)`), so the kernel's logo stays up until the compositor's first frame
   replaces it, with no blank screen between them.

All three centre with the same integer arithmetic, so the logo doesn't move between them.

A package asks for this by shipping `/usr/lib/kalpa/boot/cmdline` (kernel arguments) and
`/usr/lib/kalpa/boot/splash.bmp`; `kalpa-desktop` ships both. `kalpa compose` reads them; nothing
reads them at run time. When `cmdline` is present:

- The screen is not a console (`console=tty0` is left out). Kernel messages, systemd's status and
  the login prompt go to the serial port only, so the gates and `kalpa qemu` logs still see
  everything.
- The systemd-boot menu is hidden (`timeout menu-hidden`). Holding a key at power-on shows it.
- `.splash` goes into both slots' UKIs.

Images without the files (the gate images, servers) boot as before: a 2-second menu and text on
the screen.

`kalpa qemu --native` no longer forces `console=tty0` either. It passes first-boot answers as
credentials, with the Mac's time zone, so nothing waits on a console nobody can see. The test
images pin `/etc/localtime` to UTC and firstboot never replaces an existing link, so it also
passes a `tmpfiles.extra` credential that points `/etc/localtime` at the Mac's zone on every
boot. The clock then matches the host.

The VM's clock also stops while the Mac sleeps, and nothing moved it on afterwards: Kalpa builds in
no time server (ADR-0007) and QEMU's network names none. So the same credential gives
systemd-timesyncd the server the Mac uses (`time.apple.com`), polled every minute, in a drop-in
under `/run`. This is for the Mac VM only. Which server installed systems use is still ADR-0007's
call, and it needs making before a desktop image ships: without one, the clock is never set from the
network unless DHCP offers a server.

**Costs and follow-ups:**

- A failed boot or an emergency shell on a desktop machine shows on the serial port, not the
  screen. Before a desktop image ships to people (Phase 9), the boot menu gets a recovery entry
  that boots with the screen as the console.
- The logo is drawn in device pixels: on a 2× screen it is half the size. HiDPI copies come with the
  greeter.
- The firmware may run its own screen at a different resolution from the desktop, so the logo
  can shift once in QEMU. Real PC firmware usually keeps the panel's native mode.
- The test autologin no longer resets or clears tty1, so the kernel's logo stays up until the
  compositor draws its own.

## Kalpa's apps draw their own window chrome

Files, Text and Settings set Slint's `no-frame`. That asks for client-side decorations through
xdg-decoration; the compositor grants them, and adds no title bar. Each app's toolbar instead carries:

- **The window buttons:** `WindowControls` in `shell/ui/common.slint`, the design's three 26px
  round buttons. Close turns clay on hover, as in the compositor's own bar.
- **A drag handle:** `MoveArea`. A drag past 3 px calls winit's `drag_window()` (xdg_toplevel.move,
  through `slint::winit_030`), and a double-click maximises. Minimise and maximise use Slint's
  window API.

The sidebar runs the window's full height, as in the design. Third-party apps (foot today, GTK and
Qt later) keep the compositor's title bar.

The compositor now rounds and shadows every window. It used to do this only for windows under its
own title bar. Windows that draw their own chrome get all four corners rounded (`top_round`).

## Words and widgets

- **Files** opens in a tile view: the design's coloured folders, and documents with their type on
  a band.
  - The list view is one click (or Ctrl+2) away.
  - The sidebar has Favourites and Locations.
  - The toolbar has back, forward, the folder's name, the view switch, an actions menu and search.
  - No Unix paths. The root of the file system is not a sidebar place.
- **The desktop widgets** are the time (Fraunces) with the date and city, a month calendar, and
  Ask Kalpa (Alt + Space). The calendar replaces the resource meters.
- **Settings and the control centre** say "4-core ARM processor", "4 GB", "Ethernet · Connected"
  and "Preview · 23 November 2026". They no longer show the kernel version, the /usr file system,
  interface names, IPv6 link-local addresses or config-file paths.
