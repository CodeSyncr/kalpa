# ADR-0020: Gate 4 in QEMU, hardware later

- Status: Accepted
- Date: 2026-12-15

Gate 4 names the test PC and the Raspberry Pi 5. As at Gates 1 and 3 (ADR-0017), the hardware runs are
deferred and the gate runs in QEMU (`kalpa gate4 aarch64|pc`) with these stand-ins:

| Gate item | In QEMU | Deferred to hardware |
|---|---|---|
| Runs as the session | `kalpa-compositor` on virtio-gpu's KMS, started by `kalpa-session` as on hardware | test PC (real DRM), Pi 5 (v3d) |
| Browser, GTK4, Qt6 and X11 apps, crisp at 150% | Kalpa Browser (ADR-0021, in place of Firefox), `gtk4-demo`, a Qt6 Widgets test app and `xterm` through Xwayland, on an output scaled to 150%. The gate checks each app maps a window and draws at the output's real resolution (the buffer is 1.5× the window's logical size, or the client draws at 2× and the compositor scales down for X11), and saves a screenshot of each | real panels |
| Frame-time histogram | The compositor's frame-timing log, recorded while a script opens, snaps, maximises and minimises windows; the gate saves the histogram | the pass mark (0 dropped at 60 Hz on PC, 120 Hz where the panel has it; < 1% on Pi 5). QEMU's frames are rendered in software on an emulated CPU, so the count there is recorded but not judged |
| Input-to-photon latency | — | camera or LDAT-style rig |
| Monitor hotplug | A second virtio-gpu head is connected and disconnected by writing to the connector's `status` in sysfs, which sends the same hotplug event a cable does; the session must keep running and move windows off the removed output | real cables, both machines |
| Suspend and resume | `rtcwake -m freeze` (suspend-to-idle with an RTC alarm); the session must keep running and draw again after wake | S3 / deep sleep on the test PC; the Pi 5's suspend |

The hardware rows are listed as open in `docs/gates/phase4.md` until they run.

On a Mac the gate runs QEMU natively (`hvf`), not in the build container: a desktop session with a
web engine needs the guest's CPU at full speed, which the container's emulated CPU is far from. The
guest's virtio-gpu has no 3D there, so the compositor and the pages render on the CPU. On a Linux
host the gate runs the same way under KVM. Either way frame counts are recorded, not judged.

## Update, 2026-12-21: what two of the stand-ins do

Two rows of the table don't work as written. The gate does this instead:

- **Monitor hotplug.** Writing to a connector's `status` reprobes it, but the kernel leaves the
  hotplug event to output polling, and virtio-gpu has none, so no event reaches the session. After
  each write the gate sends the event a cable's interrupt would: a `change` uevent on the card.
- **Suspend and resume.** QEMU's Arm machine has no RTC alarm (its only clock is `rtc-efi`), so
  `rtcwake` can't wake it. The gate suspends to idle with `pm_test=devices`: every device suspends,
  and the kernel resumes them after 5 seconds. No clock stops and logind isn't involved, so the
  compositor counts the kernel's suspends (`/sys/power/suspend_stats/success`) as well as watching
  the clocks.

  QEMU's virtio-gpu loses its buffers in the suspend; the kernel restores them only after
  hibernation. So "draws again" isn't enough: the screen stays black until the compositor makes new
  buffers. The gate compares grim's copy of the screen with QEMU's screendump after the resume.
