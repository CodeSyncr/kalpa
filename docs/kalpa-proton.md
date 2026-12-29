# Kalpa Proton

Runs Windows programs on Kalpa, without Windows. Decisions are in ADR-0046. This page says
how the parts fit, and what exists today.

| Part | State |
|---|---|
| `kalpa-run` (`proton/kalpa-run`) | Built for x86_64 (`recipes/compat/kalpa-run`). In QEMU, on a system without Wine, it starts programs in the container; they can't see the user's files or write to the system |
| `ntsync` in the PC kernel | Built (linux 7.3.5-7) and booted in QEMU; Wine uses it |
| Windows compiler | Built (`recipes/core/devel/mingw-w64`) |
| Wine | Built (`recipes/compat/kalpa-wine`). In QEMU, 32- and 64-bit test programs pass: threads, files, registry, a TLS hello, AES, and a virtual Xbox controller |
| DXVK | Built for x86_64 (`recipes/compat/kalpa-dxvk`). In QEMU, a Direct3D 11 triangle draws right in memory and in a window under `kalpa-compositor` (Wayland), 32- and 64-bit, with Mesa's software driver. Not tested: Direct3D 8 to 10, a real GPU, a real game |
| VKD3D-Proton | Built for x86_64 (`recipes/compat/kalpa-vkd3d-proton`). In QEMU, a Direct3D 12 triangle draws right in memory and in a window (Wayland), 32- and 64-bit, with Mesa's software driver, and saved shaders are loaded on the next run. Not tested: newer Direct3D 12 features (ray tracing, mesh shaders), a real GPU, a real game |
| Container | Built (`kalpa container`, `proton/container`): 105 packages, 444 MB, 1.4 GB unpacked. Two builds give the same digest, and every test above passes inside it. The handheld image has it (`containers` in `images/handheld.toml`) |
| On the desktop and in Game Mode | Files opens `.exe` and `.msi` files, and the library lists what was run or installed (ADR-0049). In QEMU, on the handheld image: a double-click runs a small installer, the library shows the game from its Start-menu shortcut, and Game Mode plays it full screen under its own name. Not tested: a real installer, `.msi` |
| .NET and web pages | Wine Mono 11.3.0 and Wine Gecko 2.47.4, the Wine project's own builds (ADR-0050). In QEMU, on the handheld image, 32- and 64-bit: a .NET 4 program and a page with a script run; a .NET window with a web page in it draws right. Not tested: a real launcher, WPF, XNA, pages from the internet |
| Sound and movies | In QEMU, on the handheld image, 32- and 64-bit: waveOut, DirectSound, XAudio2 and WASAPI each play the right note, checked in a recording of the VM's speaker. MP4, Windows Media, VP9, AV1, MPEG-1, Xvid and Cinepak files play (section 4), and a broken file gives an error, not a crash. Not tested: a real game's cutscene, surround sound, microphones |
| Our Wine patches | Nine small ones so it builds, runs, draws and plays movies on Kalpa. |

## 1. The stack

```
game.exe
  │  calls kernel32, user32, d3d11, d3d12, xaudio2 …
  ▼
Wine's DLLs            d3d8–11.dll, dxgi.dll        d3d12.dll, d3d12core.dll
(Windows code)         from DXVK (Windows code)     from VKD3D-Proton (Windows code)
  │                          └────────────┬──────────────┘
  │ system call                           ▼
  ▼                               winevulkan ──► libvulkan ──► Mesa driver
ntdll.so ◄──► wineserver                 (Linux code)              │
  │  files, memory, threads                                        │
  ▼                                                                ▼
glibc ─────────────────────────► Linux kernel ◄──────────── /dev/dri, /dev/ntsync

Windows and pictures: winewayland or winex11 + Xwayland ──► kalpa-compositor ──► screen
```

Everything above the kernel line, except the compositor, comes from the container.

## 2. How a Windows call becomes a Linux one

Nothing is emulated: an x86-64 game's own code runs on the processor. What changes is what it calls.

1. Wine's loader maps the `.exe` and connects its imports to Wine's DLLs. These are real Windows DLLs,
   compiled from Wine's C code.
2. Most calls stay inside those DLLs. Those that need the system end in ntdll, which crosses to
   `ntdll.so`, ordinary Linux code. A game that makes Windows system calls directly is caught and sent
   the same way.
3. `ntdll.so` uses glibc and the kernel: `NtCreateFile` becomes `openat`, `NtAllocateVirtualMemory`
   becomes `mmap`.
4. What processes share (handles, windows, the registry) is kept by `wineserver`, one for each prefix.

**32-bit programs** use the new WoW64: their calls are widened to 64 bits inside Wine, so the container
has no 32-bit Linux libraries.

### Thread sync

Windows programs wait on several objects at once, which Linux had no exact match for. Three answers
have been used:

| Method | How | In Proton 11 |
|---|---|---|
| esync | An eventfd for each object | Gone from ntdll |
| fsync | Futexes in shared memory | The fallback |
| ntsync | `/dev/ntsync`: the kernel does what Windows does | The default |

Checked in Valve's `proton_11.0` Wine branch (`server/inproc_sync.c`; `dlls/ntdll/unix/esync.c` no
longer exists). eventfd can't wait for *all* of several objects in one step, and uses a file descriptor
for each. Putting it back would mean carrying a large patch to be slower and less exact. So we need no
sync patch: only `CONFIG_NTSYNC`, and `/dev/ntsync` in the container.

### Files

| Windows | Kalpa |
|---|---|
| `C:\` | `~/.kalpa/pfx/<id>/drive_c` |
| `C:\users\<name>\Documents`, `Saved Games`, `AppData` | Folders in the prefix |
| `Z:\` | The container's `/`: the game's folder, and an empty home |

Wine already does this with links in `<prefix>/dosdevices`, so no C code is needed. Wine links Documents
and the like to the real home when it finds them there. In the container the home is empty, so it makes
folders in the prefix instead, and needs no patch. `~/.kalpa` is on `/var`, the writable partition;
`/usr` is never written to.

### The registry

It is three text files in the prefix, written by `wineserver`. Kalpa's settings (fonts, the graphics
driver order, dark mode) go in Wine's own set-up file, `wine.inf`, and reach a prefix when it is made or
updated. No shim in C is needed.

## 3. Graphics

**Which DLL wins.** The build marks DXVK's and VKD3D-Proton's DLLs as Wine's own. Wine looks in its own
`lib/wine` first and only then in `WINEDLLPATH`, so the recipe moves Wine's Direct3D to `lib/wined3d`, and
`kalpa-run` names the folders in this order: `dxvk`, `vkd3d-proton`, `wined3d`. A game's own copy beside its
`.exe` isn't used unless asked for with `WINEDLLOVERRIDES`.

**Instance and device.** DXVK and VKD3D-Proton call `vulkan-1.dll`. Wine's `winevulkan` passes this to
the container's `libvulkan`, and swaps `VK_KHR_win32_surface` for the Wayland or X11 one. The loader
finds the driver from the container's `icd.d`. DXVK and VKD3D-Proton choose the device; the game's
shaders are translated to SPIR-V.

**Saved shaders** stay in the game's prefix, so a game starts smoother the second time. DXVK picks a
folder there itself. VKD3D-Proton would use the game's own folder, which may be read-only, so
`kalpa-run` sends it to `C:\ProgramData`. VKD3D-Proton throws them away when its build number changes,
so our build takes that number from the source and patches.

**Swapchain to screen.**

| | Wayland (first) | Xwayland (later, if games need it) |
|---|---|---|
| Window | `winewayland.drv` | `winex11.drv` |
| Surface | `VK_KHR_wayland_surface` | `VK_KHR_xlib_surface` / `xcb` |
| HDR | Yes, through color-management (ADR-0043) | No |

Both give kalpa-compositor a dmabuf. It then does what gamescope does on SteamOS: full screen, direct
scanout, the frame limit, refresh rate, FSR 1 and HDR.

**Why Wayland first** (decided 2026-12-28). Kalpa's Mesa and Vulkan loader are built for Wayland only,
without X11 surfaces or GLX, so a game under `winex11.drv` can open windows but Direct3D and OpenGL can't
draw in them. Wayland needs no rebuild and carries HDR. The cost: Wine's Wayland driver is newer, and most
games are tested on X11. If too many misbehave, Mesa and the loader gain X11 (ADR-0015 left it for later).

**Frame timing.** The compositor has the three protocols games want (ADR-0051): `fifo-v1` (every frame
shown in turn, kept to Game Mode's frame limit), `linux-drm-syncobj-v1` (explicit sync, needed for NVIDIA)
and `tearing-control-v1`, which is offered only where the GPU's driver can tear. Tested in QEMU with a
test client, not yet with a game or a real GPU; real tearing hasn't been seen at all.

**Which game is it?** `kalpa-run` tells the compositor `starting kalpa:<id>`, as the library does, so
per-game power, buttons and gyro work. A program an installer put into a prefix has its own name after
that, `kalpa:<id>:<program>`.

## 4. Sound and movies

**Sound.** Every Windows sound API ends in Wine's `winepulse.drv`, which plays through Kalpa's PipeWire.

**Movies.** Games open them three ways: Media Foundation, Windows Media (`wmvcore`) and DirectShow. In Wine
all three go through `winegstreamer` to GStreamer, and FFmpeg decodes. Kalpa needed:

- `gst-plugins-ugly`, for its reader of Windows Media files. Only that part of it is built;
- `capssetter`, from the `debugutils` part of `gst-plugins-good`. Without it, Windows Media movies hang;
- four Wine patches: the Windows Media sound decoder says which types it has; Valve's converter, which
  plays movies that Steam converted beforehand, is left out when there are none; video isn't converted
  with OpenGL through X11, which Kalpa's GStreamer doesn't have; and VP9 doesn't go to a decoder that
  only takes transparent video.

Not supported, as Wine has no decoder for it: MPEG-4 part 2 (`MP4S`) pictures through Media
Foundation. DirectShow plays them.

## 5. The container

An OCI image (image-spec 1.1) with one layer, made from Kalpa's own packages. Each package is pinned by
hash, so the same inputs give the same image digest.

| In it | Why |
|---|---|
| glibc, gcc-libs | Wine and the drivers match them |
| libvulkan, Mesa's drivers | The Vulkan version a game sees doesn't change with an OS update |
| GStreamer, FFmpeg | Cutscenes, from Kalpa's own packages, so there is one FFmpeg to patch |
| PipeWire and PulseAudio clients, fonts, X11 and Wayland clients | Sound, text, windows |
| `/opt/kalpa-proton` | Wine, DXVK, VKD3D-Proton, Wine Mono (.NET Framework) and Wine Gecko (web pages) |

Unpacked, it is `/usr/lib/kalpa-proton/{version,rootfs}`. `kalpa-run` starts it with Bubblewrap:

- `/usr`, `/opt` and `/etc` are read-only; `/tmp` and the home are empty and in memory;
- writable: the prefix, and the folder the game is in. If that folder holds the user's whole home, only
  the `.exe` is shown, read-only;
- the prefix also holds what Mesa, fontconfig and GStreamer cache (`XDG_CACHE_HOME`), since the home is
  gone when the game ends;
- the environment is cleared, then only the display, language and game settings are let in;
- empty files for `/etc/resolv.conf`, `hosts`, `localtime` and `machine-id` must be in the image, as the
  real ones are laid over them.

`make -C proton container` makes it, with `kalpa container`. It checks each package's signature and its
hash in the lock file, leaves out what only a build or a login needs, and stops if anything left can't
find a library. `UPDATE=--update` pins the newest built packages. The version is Wine's plus the start of
the contents' hash, so a changed container always sets its prefixes up again.

It is there to pin libraries. **It isn't a wall against malware:** a program still has the network, the
screen and the graphics driver.

Pinned drivers also have a cost: a new graphics card needs a new container, even if the OS already
supports it. `KALPA_PROTON=<folder>` picks another container.

## 6. Building it

```
proton/
├── Makefile            fetch, patch, build, install, image
├── wine/               submodule: ValveSoftware/wine
├── dxvk/               submodule: doitsujin/dxvk
├── vkd3d-proton/       submodule: HansKristian-Work/vkd3d-proton
├── (Mono, Gecko)       not built here: recipes/compat/kalpa-wine-{mono,gecko}
├── (Wine patches)      ours, in recipes/compat/kalpa-wine/patches
├── container/          the package list, and the lock file that pins each package
└── kalpa-run/
```

- `make -C proton sources` fetches the submodules, at the commits Valve's `proton-11.0-3` uses. A clone
  of Kalpa skips them, even with `--recurse-submodules`, because Wine alone is 400 MB.
- The Makefile calls `kalpa build`. Each part's steps sit with its recipe in `recipes/compat/`.
- **The Windows compiler** is Kalpa's Clang and LLD, with mingw-w64's headers and runtime.
- **Licences:** Wine and VKD3D-Proton are LGPL-2.1-or-later, DXVK is zlib, our code is MIT or Apache-2.0,
  and our Wine patches are LGPL like Wine.

## 7. Steps, each with a gate

| Step | Done when |
|---|---|
| P0 `kalpa-run` | Unit tests pass, and it starts a stand-in container on Linux |
| P1 Compiler and Wine | A small 64-bit and a 32-bit test program run in QEMU, and `ntsync` is in use |
| P2 DXVK, VKD3D-Proton | A D3D11 and a D3D12 test draw a picture (Mesa's software driver, then a real GPU) |
| P3 Container | Two builds give the same digest; P1 and P2 pass inside it |
| P4 Kalpa | `.exe` files open with it, and per-game settings work in Game Mode |
| P5 A real game | Gate 6: a Windows game on an x86_64 PC, with its frame rate logged |

P5 needs an Intel or AMD PC. Nothing on the Mac can stand in for it.

**Known limits:** games whose anti-cheat refuses Linux won't run, and Arm needs FEX. .NET is the
Framework, up to 4.8; web pages inside programs use an old engine (ADR-0050).
