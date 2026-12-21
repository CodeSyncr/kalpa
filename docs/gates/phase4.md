# Gate 4 evidence: the desktop session

- Date: 2026-12-21
- Host: an Apple M1 Mac. QEMU runs natively on the Mac's own CPU (`hvf`), not in the build container
  (ADR-0020). The guest's virtio-gpu has no 3D, so the compositor and the apps render on the CPU.
- Commit: see `git log docs/gates/phase4.md`
- Harness: `kalpa gate4 aarch64` (`tools/kalpa/cmd/kalpa/gate4.go`). One command runs the whole gate:
  - It composes a test image (`@desktop,kalpa-test-autologin,kalpa-test-firstboot,xterm,gtk4,qt6-hello,grim`).
  - It boots the image with a 1920x1200 virtio-gpu with two heads (the second starts disconnected),
    a USB keyboard and tablet, the session at 150% and the compositor's frame-timing log on.
  - It drives the guest over the serial console and QEMU's monitor.
- Decisions: ADR-0020 (Gate 4 in QEMU, hardware later, and its update of 2026-12-21), 0021 (Kalpa
  Browser in place of Firefox), 0023 (full screen), 0026 (window buttons, and who draws a title bar)

ADR-0020 sets the QEMU stand-ins. The hardware rows stay open below until they run on the test PC and
the Raspberry Pi 5.

## Checklist (PHASES.md, Gate 4)

| Check | In QEMU (ADR-0020) | aarch64 | PC (x86_64) |
|---|---|---|---|
| Runs as the session | `kalpa-session` starts `kalpa-compositor` on virtio-gpu's KMS, with `kalpa-shell` and Xwayland; grim's capture of the screen (wlr-screencopy) is compared with QEMU's screendump | **Pass**: on `/dev/dri/card0` at 150% (1280x800 logical); grim matches the screen exactly (0.00 per channel). Real DRM on the test PC and the Pi 5 is open | Not run |
| Kalpa Browser, GTK4, Qt6 and X11 apps, crisp at 150% | Each app maps a window whose buffer is 1.5x its surface. The browser loads `https://example.com/` over TLS, and its window takes the page's title. Each window has exactly one title bar | **Pass**: all four at 1.50x. The browser and GTK draw their own title bars; Qt and xterm get Kalpa's. [Screenshot](phase4-desktop.png) | Not run |
| Frame-time histogram during window animations | Recorded while the gate snaps, maximises and minimises windows; not judged in QEMU | **Recorded**: 312 frames (99 while animating), 864 dropped; render median 41.1 ms, 95th percentile 84.1 ms. The pass mark is open for hardware | Not run |
| Input-to-photon latency | None in QEMU | **Open** (camera or LDAT-style rig) | Not run |
| Monitor hotplug and suspend/resume don't crash the session | A second head connected and disconnected through sysfs, with the change event a cable sends. Suspend to idle with `pm_test=devices`; after the resume the screen must show what the compositor draws | **Pass**: the second screen came and went with the compositor running and every window on screen. After the resume the compositor kept running, and the screen matched grim exactly. Real cables and S3 are open | Not run |
| Total | | **PASS**, 11 of 11 QEMU checks in 3m29s; 4 items open for hardware | Not run |

```
==== gate 4 on kalpa-qemu-aarch64: PASS in 3m29s
  PASS  session: kalpa-compositor (pid 444) on /dev/dri/card0 from kalpa-session, with kalpa-shell and Xwayland; Virtual-1 1280x800 at 0,0 (01-desktop.png)
  PASS  capture: grim (wlr-screencopy) copied 480x300 pixels of the screen; they match QEMU's screendump to 0.00 per channel (02-capture-grim.png)
  PASS  Kalpa Browser: Wayland window 1240x626, buffer 1860x182 for a 1240x121 surface (1.50x) (02-kalpa-browser.png), its own title bar
  PASS  GTK 4 (gtk4-demo): Wayland window 800x600, buffer 1242x944 for a 828x629 surface (1.50x) (03-gtk4-demo.png), its own title bar
  PASS  Qt 6 (qt6-hello): Wayland window 420x260, buffer 630x390 for a 420x260 surface (1.50x) (04-qt6-hello.png), Kalpa's title bar
  PASS  X11 (xterm, Xwayland): X11 window 543x376, buffer 815x564 for a 543x376 surface (1.50x) (05-xterm.png), Kalpa's title bar
  PASS  window management: Super+arrows took XTerm through Left → Right → TopRight → BottomRight → Maximized, then minimised it; Super+2 and Super+1 switched spaces (4 windows, 3 after minimising)
  PASS  full screen: xterm -fullscreen covers the whole 1280x800 output, menu bar and dock included (07b-fullscreen.png)
  PASS  hotplug: card0-Virtual-2 connected (Virtual-1 1280x800 at 0,0 + Virtual-2 683x512 at 1280,0), then disconnected; compositor kept running (pid 444), 3 windows on Virtual-1 1280x800 at 0,0
  PASS  suspend: every device suspended and resumed (pm_test=devices, s2idle: PM: suspend entry (s2idle) PM: suspend exit); compositor kept running (pid 444), drew 15 frames after resume, and the screen shows them (grim matches QEMU's screendump to 0.00 per channel) (09-after-resume.png)
  PASS  frame timing: 312 frames, 99 while animating, 864 dropped; render median 41.1 ms, p95 84.1 ms (frame-histogram.txt; recorded, not judged in QEMU)
  OPEN  real DRM on the test PC and the Pi 5 (v3d), at the panels' own refresh rates
  OPEN  the frame-time pass mark (0 dropped at 60 Hz on the PC, < 1% on the Pi 5): QEMU renders on an emulated GPU
  OPEN  input-to-photon latency (camera or LDAT-style rig)
  OPEN  hotplug with real cables; S3 suspend on the test PC; the Pi 5's suspend
```

```
Frames presented: 312 (99 while animating), dropped while animating: 864

Frame interval while animating:
  ≤ 17 ms (60 Hz)      26  ███████████
  17–34 ms              6  ███
  34–50 ms              7  ███
  > 50 ms              60  █████████████████████████

Render time per frame (median 41.1 ms, 95th percentile 84.1 ms, max 483.0 ms):
  < 2 ms               24  ████
  2–4 ms                2  █
  4–8 ms                1  █
  8–16 ms               3  █
  > 16 ms             282  █████████████████████████████████████
```

The session at the end of the app checks: Kalpa Browser on example.com, GTK Demo with its own title bar,
and the Qt test app under Kalpa's.

![Kalpa Browser, GTK Demo and a Qt 6 app at 150%](phase4-desktop.png)

Kalpa Browser on its own, before the other apps open:

![Kalpa Browser showing example.com](phase4-browser.png)

## What it took to pass

The first run of this round failed two checks: the browser and hotplug. The screenshots of the
passing runs after it showed two more faults that the gate didn't check. Three of the four were
faults in Kalpa; the fourth was in the harness.

- **Kalpa Browser: the window never took the page's title.** On Kalpa the browser makes its own
  Wayland window around the Slint toolbar, and named it "Kalpa Browser" for good. The browser's core
  now hands the active page's title to the platform (`Engine::set_title`), and Kalpa's side renames
  the window when it changes. The dock and the window switcher show it. On the Mac the toolbar's
  window is the native window and already took the title. (kalpa-browser 0.2.0-13)
- **Hotplug: the harness.** Writing `on` to a connector's `status` reprobes it, but the kernel then
  leaves the hotplug event to output polling (`drm_helper_probe_single_connector_modes`), and
  virtio-gpu has none. So the compositor never heard of the second screen, and every earlier run
  failed this row. After each write the gate now sends the `change` uevent that a cable's interrupt
  sends. The compositor's own handling was right: Smithay passes the event on and the compositor
  rescans its connectors.
- **GTK apps had two title bars.** The compositor gave every Wayland window its own title bar unless
  the app asked otherwise through xdg-decoration. GTK has no xdg-decoration and always draws its own,
  so GTK Demo showed Kalpa's bar above GTK's. Now the compositor's bar goes only to apps that ask for
  it, and to X11 windows that don't draw their own. The gate checks which bar each app has
  (ADR-0026). (kalpa-compositor 0.2.0-6)
- **The screen stayed black after the resume.** The suspend check passed, but its screenshot read
  "Display output is not active."
  - QEMU's virtio-gpu loses all its buffers when the device resets in the suspend. The kernel driver
    restores them only after hibernation (`virtgpu_drv.c`), and every later scanout fails with
    `response 0x1203` (invalid resource).
  - The compositor's watchdog already makes new buffers after a resume, but it noticed a resume only
    by `CLOCK_BOOTTIME` − `CLOCK_MONOTONIC`, and `pm_test=devices` stops no clock. It now also
    counts the kernel's suspends (`/sys/power/suspend_stats/success`). (kalpa-compositor 0.2.0-7)
  - The check had counted frames drawn, which went on while the screen was black. It now compares
    grim with QEMU's screendump after the resume.

## Notes

- **The frame counts are not a judgement.** The compositor and the apps render on the CPU (llvmpipe)
  behind an emulated GPU, with a median of 41 ms a frame. The histogram shows that the frame-timing
  log and the tooling work end to end. The pass mark needs the test PC and the Pi 5.
- **virtio-gpu errors after the suspend.** The kernel logs `response 0x1203` for the frame that was
  on screen when the devices resumed, and once when the compositor frees its old buffers. It logs
  more at shutdown, when the console's old framebuffer is put back. All of them come from QEMU's
  virtio-gpu losing its buffers, and the screen is right in between.
- **The second screen** comes up at 1024x768 (683x512 at 150%), virtio-gpu's default for a head the
  host hasn't sized. QEMU's screendump shows only the first head, so `08-two-screens.png` shows one
  screen; the compositor's own list shows both.
- **GTK keeps its buttons on the right.** Kalpa can't tell GTK or Qt which side to use until the
  settings portal (Phase 6, ADR-0026).
- **Real sleep goes another way.** The stand-in writes to `/sys/power/state` itself, so logind isn't
  involved. A real suspend stops the clocks, and the watchdog sees that as well as the counter.
  Nothing in Kalpa listens for logind's `PrepareForSleep` yet, for example to lock the screen before
  sleep.

## Open

- **PC (x86_64):** not run. `@desktop` isn't built for x86_64 yet, and on a Mac the gate runs only
  the aarch64 image.
- **Hardware rows (ADR-0020):**
  - real DRM on the test PC and the Pi 5 (v3d), at the panels' own refresh rates;
  - the frame-time pass mark (0 dropped at 60 Hz on the PC, < 1% on the Pi 5);
  - input-to-photon latency, with a camera or an LDAT-style rig;
  - hotplug with real cables, S3 on the test PC and the Pi 5's suspend.

## Follow-ups

- Build `@desktop` for x86_64 and run `kalpa gate4 pc`.
- Listen for logind's `PrepareForSleep`: lock the screen before sleep, and have a second signal of a
  resume.
- Tell GTK and Qt to put their window buttons on the left (the settings portal, Phase 6).
