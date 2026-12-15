# Gate 3 evidence: graphics, audio and input stack

- Date: 2026-12-15
- Build host: Docker Desktop on an Apple M1 (ADR-0002). The guest is fully emulated in QEMU (`-cpu max`, no KVM).
- Commit: see `git log docs/gates/phase3.md`
- Harness: `kalpa gate3 aarch64` (`tools/kalpa/cmd/kalpa/gate3.go`). One command runs the whole gate:
  - It composes a test image (`kalpa-test-firstboot,@graphics,kmscube,vulkan-tools,bluez-test`) and boots it in QEMU with a 3D virtio-gpu, a virtio sound card recording to a WAV, and an SDL window on a virtual X server.
  - It then drives the guest over the serial console.
- Decisions: ADR-0015 (graphics stack), 0016 (fonts), 0017 (Gate 3 in QEMU, hardware later)

ADR-0017 sets the QEMU stand-ins. The hardware rows stay open below until they run on the test PC, the
Raspberry Pi 5 and a headset.

## Checklist (PHASES.md, Gate 3)

| Check | In QEMU (ADR-0017) | aarch64 | PC (x86_64) |
|---|---|---|---|
| `kmscube` at the display refresh rate, FPS logged | kmscube on virtio-gpu with virgl, rendered by the build host's llvmpipe | **Pass**: 5,572 frames in 132.5 s, 42.1 fps (software rendering, so not a refresh-rate figure); [screenshot](phase3-kmscube.png) | Not run |
| `vkcube` | through Venus (Vulkan over virtio-gpu) | **Open**: the build container's QEMU can't run Venus. The guest's Vulkan device is lavapipe, which can't drive a display | Not run |
| Audio plays through PipeWire | a 440 Hz tone played with `pw-play` by an ordinary user; QEMU records the card; the gate measures it | **Pass**: 439.9 Hz over 3.00 s, peak 11,999 of 12,000, no gaps | Not run |
| A Bluetooth headset pairs and plays | bluetoothd on two virtual controllers (btvirt over `hci_vhci`): power on, scan, find the other | **Pass**: both controllers powered; `00:AA:01:00:00:00` scanned and found `00:AA:01:01:00:01`. Pairing a real headset is open | Not run |
| Hindi (Devanagari) renders correctly | fontconfig's choice for `lang=hi`; `hb-shape` of test words against an independent HarfBuzz; `hb-view` render | **Pass**: Noto Sans Devanagari; all 7 words shape identically; [render](phase3-hindi.png) | Not run |
| Total | | **PASS**, 4 of 4 QEMU checks in 3m4s; 2 items open for hardware | Not run |

```
==== gate 3 on kalpa-qemu-aarch64: PASS in 3m4s
  PASS  Devanagari: fontconfig picks NotoSansDevanagari[wdth,wght].ttf; 7 test words shape exactly as an independent HarfBuzz does; rendered to hindi.png
  PASS  kmscube: 5572 frames in 132.5 s, 42.1 fps (virgl (LLVMPIPE (LLVM 19.1.7, 128 bits))); screenshot kmscube.png
  PASS  bluetooth: bluetoothd powered two virtual controllers (btvirt); 00:AA:01:00:00:00 scanned and found 00:AA:01:01:00:01
  PASS  audio: pw-play through PipeWire; QEMU's sound card recorded 439.9 Hz (sent 440 Hz) over 3.00 s, peak 11999 of 12000, no gaps
  OPEN  vkcube: no Venus device in the guest (deviceName = llvmpipe (LLVM 23.1.6, 128 bits) driverName = llvmpipe); Vulkan on a display needs real hardware
  OPEN  bluetooth: pairing and playing to a real headset
```

The test words are नमस्ते, क्षत्रिय, हिन्दी, श्रीमान्, उद्धरण, कार्य and भारत. Between them they cover conjuncts (क्ष, त्र, द्ध,
श्र), the reph (र्क), the pre-base ि matra and a final halant. The render shows the first four:

![Hindi test words rendered by hb-view](phase3-hindi.png)

## What it took to pass

Earlier runs failed on Bluetooth and audio. Only Bluetooth was a fault in Kalpa itself. The rest were in the harness.

- **Bluetooth: a kernel bug.** Linux 7.3 reads the reply to LE Read Connection Interval (Bluetooth 6's
  Shorter Connection Intervals) without its Minimum_Supported_Connection_Interval octet. It takes that
  octet as the number of groups, finds the reply too short (`Invalid response length for 0x20a3`) and
  fails the controller's setup, so bluetoothd never sees it. That hit both btvirt controllers, and it
  would hit real controllers with the feature. The kernel now carries the fix from bluetooth-next
  (`recipes/core/kernel/linux/patches/bluetooth-le-read-conn-interval.patch`, linux 7.3.5-3).
- **Bluetooth: the harness.** `bluetoothctl select` lasts only for one bluetoothctl session. Separate calls
  therefore powered the default controller twice, and the second controller was never discoverable. Each
  controller now gets one session, and the check fails unless the scan finds the peer.
- **Audio: the harness.**
  - It waited a fixed 5 s for the card. WirePlumber can take longer to add it, so the gate now waits up to 90 s for a default sink (3 s in this run).
  - WirePlumber starts new sinks at 40% on its cubic scale, which is 6% of the signal and below the silence check, so the gate turns the sink up to 100%.
  - The pitch is now measured over the parts of the tone with sound, and gaps are reported separately. The run before this one had a single 85 ms gap 0.26 s in, an underrun as the stream started. Counted as part of the tone, that gap read as 427.8 Hz. A tone more than 10% gaps still fails.
- **Screenshots.** QEMU's `screendump` can't read back a GL display (`Error: no surface`). The gate now takes
  QEMU's window from the virtual X screen, which Xvfb keeps as a file (`-fbdir`), and converts it to PNG. The
  window sits partly off that screen, so the screenshot shows the left of the guest's screen.

Fixes from the first runs, in 0763f2d:

- Mesa's venus-protocol headers come from a tarball.
- spirv-llvm-translator is pinned to 23.1.2.
- kmscube reads from a FIFO, so it isn't stopped by the next command.
- The tone plays as an ordinary user, since PipeWire refuses root.
- fontconfig prefers Noto Sans Devanagari for Hindi.

## Notes

- **The FPS is not a refresh-rate measurement.** kmscube renders through virgl into the build host's software
  OpenGL, under full emulation. The figure shows the KMS path works end to end. The refresh-rate check needs the test PC and the Pi 5.
- **Pairing two btvirt controllers fails** with `org.bluez.Error.AuthenticationFailed` after the link connects.
  This wasn't investigated: the gate's stand-in is power, scan and discovery (ADR-0017), and pairing is a hardware row.
- **RTKit isn't in the image.** PipeWire and WirePlumber log that they can't get realtime priority and run
  without it. It doesn't matter in QEMU; on hardware it may matter for low-latency audio (Phase 8 tuning).

## Open

- **PC (x86_64):** not run. Mesa, PipeWire and the rest of `@graphics` aren't built for x86_64 yet, and building them on this Mac means emulating x86.
- **Hardware rows (ADR-0017):**
  - `kmscube` at refresh rate on the test PC and the Pi 5;
  - `vkcube` on the PC and on the Pi 5 (v3dv);
  - a Bluetooth headset pairing and playing.
- **Raspberry Pi 5:** still set aside at the user's request.

## Follow-ups

- Build `@graphics` for x86_64 and run `kalpa gate3 pc`.
- Drop the Bluetooth kernel patch once a 7.3 stable release carries the fix.
- Decide on RTKit (or another way to give PipeWire realtime priority) before audio tuning.
