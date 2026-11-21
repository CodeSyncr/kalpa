# ADR-0015: Graphics, audio and input stack

- Status: Accepted
- Date: 2026-11-22

**Groups.** Everything a graphical session needs lives in `recipes/graphics/` (`@graphics`); build-only tools
(LLVM, SPIR-V tools, glslang, Python modules, bindgen) go in `recipes/core/devel/`. Test programs that are not
part of a normal system (`kmscube`, `vkcube`) live in `recipes/test/` and are added to an image only by a gate.

**Mesa** is built once per architecture with the drivers that architecture can carry:

| | Gallium (OpenGL) | Vulkan |
|---|---|---|
| x86_64 | radeonsi, iris, crocus, nouveau, zink, virgl, llvmpipe | radv, anv, hasvk, nvk, lavapipe |
| aarch64 | v3d, vc4, panfrost (incl. panthor), zink, virgl, llvmpipe | v3dv, panvk, lavapipe |

Only the Wayland platform is built, plus EGL/GBM for KMS. GLX and X11 come with Xwayland in a later phase.
LLVM is a system package (shared libLLVM, with clang and libclc) because llvmpipe, radeonsi and the OpenCL C
kernels that Intel and Panfrost drivers precompile need it. It is a separate build from the LLVM inside Rust
(ADR-0014); Rust keeps its own so the two can move independently.

**NVIDIA:** nouveau (OpenGL) and NVK (Vulkan) only. NVIDIA's open kernel module with its user-space driver is
a compatibility-phase decision.

**Seats** use systemd-logind through libseat (seatd's library); the seatd daemon is not run.

**Audio** is PipeWire with WirePlumber (Lua 5.4) as the session manager, ALSA's UCM profiles for real
hardware, and BlueZ with SBC for Bluetooth audio. PulseAudio and JACK clients are served by PipeWire.

**Meson subprojects** that a package needs (Mesa's Rust crates) are listed as `[[source.extra]]` files with
a `name` matching the wrap's `source_filename`; the meson build copies them into `subprojects/packagecache`
so `--wrap-mode=nodownload` still finds them. Their sha256 is checked twice: by us and by the wrap file.
