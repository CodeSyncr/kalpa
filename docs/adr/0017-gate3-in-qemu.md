# ADR-0017: Gate 3 in QEMU, hardware later

- Status: Accepted
- Date: 2026-11-22

Gate 3 names a test PC, a Raspberry Pi 5 and a Bluetooth headset. As at Gate 1, the hardware runs are
deferred and the gate runs in QEMU (`kalpa gate3 pc|aarch64`) with these stand-ins:

| Gate item | In QEMU | Deferred to hardware |
|---|---|---|
| `kmscube` at refresh rate | virtio-gpu with 3D (virgl), rendered by the build host's software OpenGL; FPS logged; screenshot | test PC, Pi 5 (v3d) |
| `vkcube` | virtio-gpu with Venus, Mesa's Vulkan-over-virtio driver, through VK_KHR_display; rendered by the host's lavapipe | real GPU; Pi 5 (v3dv) |
| PipeWire audio | a 440 Hz tone played with `pw-play`; QEMU records the sound card to a WAV; the gate measures the frequency | — |
| Bluetooth headset | bluetoothd sees a virtual controller (`hci_vhci`) and scans | pairing a real headset |
| Devanagari | `hb-shape` output for test words (conjuncts, reph, matras) matches a reference; `hb-view` PNG for a human | — |

The hardware rows are listed as open in `docs/gates/phase3.md` until they run.

lavapipe inside the guest cannot drive a display (it has no DRM device), so the Vulkan path to the screen
goes through virtio-gpu: the guest runs Mesa's virgl (OpenGL) and Venus (Vulkan) drivers, and QEMU in the
build container renders with its own Mesa (llvmpipe, lavapipe) through `-display egl-headless`. The build
container carries QEMU's OpenGL module and Mesa's Vulkan drivers for this; they are test tools, not part
of Kalpa. If the host side cannot run Venus, `vkcube` stays open as a hardware item and the gate records
`vulkaninfo` from the guest instead.
