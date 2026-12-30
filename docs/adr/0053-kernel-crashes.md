# ADR-0053: Kernel crashes: shown, saved and restarted

- Status: Proposed
- Date: 2026-12-30
- Phase: 6B (Game Mode)
- Builds on: ADR-0011 (boot counting), ADR-0019 (graphical boot)

## Context

With a graphical boot, the kernel's messages go to the serial port only. When the kernel crashed, the logo
or the last picture stayed on screen for good, with no reason and nothing saved. One start in 17 of the
handheld test image stopped like that in a virtual machine, and we couldn't tell why. It also defeated the
rollback in ADR-0011: a new release that crashes early never restarted, so its tries were never used up.

## Decision

All in the kernel's configuration. No code of ours.

1. **Shown:** `DRM_PANIC` draws the end of the kernel's log, whatever was on screen before.
2. **Saved:** pstore keeps the end of the log in the machine's UEFI variables. At the next start
   `systemd-pstore`, which is on already, moves it to `/var/lib/systemd/pstore` and frees them.
3. **Restarted** after 20 seconds: time to take a photo. `panic=0` on the kernel's command line waits instead.

## Consequences

- A crash writes about 10 KB or less to the machine's own firmware storage, even when Kalpa runs from a USB
  stick. It stays there if Kalpa isn't started on that machine again. Fedora and Arch do the same.
- A release that crashes at every start is given up after its three tries, if there is an older one. If
  there isn't, the machine keeps restarting until it is turned off.
- The screen depends on the graphics driver. Where one can't draw it, the picture stays, but the crash
  is still saved and the machine restarts.

## Not yet

- Machines that hang without a crash: a hardware watchdog would restart those.
- A plain message for owners in place of the log (`DRM_PANIC_SCREEN="user"`), before the first release.
- Telling the owner at the next start that there was a crash.
- The Raspberry Pi 5 has no UEFI variables, so it shows the crash and restarts, but saves nothing.
