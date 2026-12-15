# ADR-0018: A desktop preview before Gate 3 closes

- Status: Accepted
- Date: 2026-12-11

Phase 3 is open: Gate 3 still fails on PipeWire audio and Bluetooth in QEMU, and its hardware rows are
deferred (ADR-0017). Asked to fast-track a UI that can be seen running, we build a first cut of
Phase 4 (compositor) and Phase 5 (shell) now, on the parts of Phase 3 that work. It runs in the aarch64
QEMU image on a Mac (`kalpa qemu --native aarch64`). This breaks the rule of working one phase at a
time, so we record it here.

## What the preview is

- **`compositor/` (kalpa-compositor):** our own compositor, on Smithay 0.7 (no wlroots, KWin or Mutter code).
  - DRM/KMS + GBM + libinput through libseat, rendering with GLES2. Floating windows with snap
    left/right and maximize, move and resize, click-to-focus, and Alt+Tab.
  - Server-side decorations drawn by SDF shaders: rounded windows with soft shadows, and the
    design's round minimize, maximize and close buttons with an Inter title.
  - A spring open animation.
  - Protocols: xdg-shell, layer-shell, xdg-decoration, wlr-foreign-toplevel, data-device,
    primary selection, data-control, fractional scale, viewporter, xdg-activation and dmabuf.
  - Key bindings come from `compositor.toml`.
- **`shell/` (kalpa-shell, kalpa-launcher):** Slint on wlr-layer-shell through our own Slint
  platform (software renderer into shared-memory buffers, no winit).
  - The Dawn wallpaper (procedural), the menu bar, the dock with pinned and running apps, and
    desktop widgets: a clock and a resource meter.
  - The Kalpa Bar launcher: app search and a calculator.
  - Colours, radii and type come from `shell/design-system/tokens.json`.
- **`foot`** stands in for Kalpa's own Terminal (a Phase 5 first-party app) so there are real windows.
- **`kalpa-desktop`** is the session package. **`kalpa-test-autologin`** logs a `kalpa` user into it
  on tty1, for test images only, until the greeter (Phase 5) exists.

## What it is not

None of Gate 4 or Gate 5 is claimed. Deferred to the phases themselves:

- the winit nested backend, Xwayland, spaces, blur, damage tracking, direct scanout, VRR and multi-monitor hotplug;
- notifications, overview, lock screen and greeter (the control centre and Settings came later; see the update below);
- the GTK and Qt themes.

Dock tiles for apps that do not exist yet (Browser, Store, Games, Setu) are drawn as in the design and
say "not installed yet". The resource widget stands in for the design's Setu batteries
card, because Setu does not exist yet.

## Consequences

- In QEMU on a Mac, virtio-gpu has no 3D, so Mesa renders the compositor with llvmpipe. That is fine for
  a preview. Its frame times say nothing about real GPUs.
- Gate 3 stays open, and its fixes continue alongside this work.
- When Phase 4 starts properly, this code is its starting point. The phase's build list and gate
  are unchanged.

## Update, 2026-12-14: something to use

The first cut could be looked at but not used: Files and Settings were empty tiles, and the QEMU window
showed the whole 1680x1050 desktop shrunk into 640x480. Added:

- **Files, Text and Settings** (`kalpa-files`, `kalpa-text`, `kalpa-settings`) and the **control centre**
  (`kalpa-control`), in the `shell/` crate so they share its Slint components and tokens.
  - The control centre is a layer-shell popup like Kalpa Bar.
  - The apps are ordinary windows through Slint's winit backend, with the Fluent light widgets for
    lists and the text editor, and app ids `org.kalpa.files`, `org.kalpa.text` and `org.kalpa.settings`.
  - Settings mostly shows how the machine is set up. It changes only the keyboard layout (in
    `~/.config/kalpa/compositor.toml`) and restarts or shuts down.
- **kalpa-power.socket**, a stand-in for kalpad's power API. Kalpa has no polkit, and logind lets only
  root power off without it. So the socket takes `reboot` or `poweroff` from members of the `power`
  group and runs `systemctl`. The test user is in that group. It goes when kalpad's D-Bus API
  (Phase 2's plan) gains power.
- **`kalpa qemu --native`:**
  - It picks a screen size that fits the Mac's screen and shows it 1:1, or full screen at 2x on
    Retina.
  - On a host I/O error the VM pauses instead of breaking its file systems, and it resumes when the
    disk file answers again.
  - The Mac stays awake while the VM runs. A run had died when the external drive holding the disk
    file dropped out during sleep.
- **Option+Space** opens Kalpa Bar as well as Super+Space, because macOS keeps Cmd+Space for Spotlight.
