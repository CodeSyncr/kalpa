# Kalpa OS — Phase Prompts for Claude Code

Say: **"Do Phase N from PHASES.md."** One phase per run. Stop at the gate.
Bench: a build machine (Linux, 16+ cores, 64 GB RAM, 1 TB NVMe), an x86_64 test PC/laptop
(AMD or Intel iGPU first, an NVIDIA box later), a Raspberry Pi 5 (8 GB, NVMe HAT preferred),
an RK3588 board (optional, Phase 9), and QEMU for x86_64 + aarch64.

---

## Phase 0 — Build system, recipe format, toolchain bootstrap

**Build**
- Repo layout per CLAUDE.md §4. ADR-0001 "Foundations" (glibc, systemd, Wayland, Rust/Go/Slint, Smithay).
- `tools/kalpa` (Go): `kalpa build <recipe>`, `kalpa build @group`, `kalpa repo index`, `kalpa graph` (dependency DAG),
  hermetic sandbox (bubblewrap, no network after fetch), source cache, signed package output (`.kpk` = zstd tar + `meta.json` + Ed25519 sig).
- Recipe parser and validator for CLAUDE.md §6.1, with build-system drivers: meson, cmake, autotools, cargo, go, make, custom.
- Stage-0 cross toolchain (binutils, GCC, glibc, kernel headers) for `x86_64` and `aarch64`, built inside a host container.
  Then stage-1 self-hosted rebuild.

**Gate 0**
- [ ] `kalpa build @toolchain` produces stage-1 GCC + glibc for both arches. A hello-world built with it runs under QEMU user-mode for aarch64.
- [ ] Rebuilding the same recipe twice gives identical package hashes (reproducibility check on 5 recipes).
- [ ] `kalpa graph @core` renders the DAG with no cycles.

---

## Phase 1 — Minimal bootable base (PC + RPi 5)

**Build**
- Recipes for `@core`: linux (mainline + `linux-rpi` for Pi), systemd, util-linux, coreutils, bash, iproute2,
  iwd/NetworkManager (pick one via ADR), openssh, e2fsprogs, btrfs-progs, erofs-utils, ca-certificates, tzdata, kmod.
- Kernel config fragments: `kernel/common.config`, `pc.config`, `rpi5.config`.
- `kalpa compose images/pc.toml` and `images/rpi5.toml` → raw disk images with the CLAUDE.md §5.2 layout
  (single slot for now), systemd-boot + UKI on PC, RPi firmware boot on Pi.
- `kalpa qemu pc|aarch64` to boot images headless. `kalpa flash rpi5 /dev/sdX`.

**Gate 1**
- [ ] PC image boots in QEMU (OVMF) and on the real test PC to a TTY login, with networking up.
- [ ] RPi 5 image boots from SD/NVMe to TTY, Ethernet + Wi-Fi up, `uname -a` shows our kernel.
- [ ] Boot timing (`systemd-analyze`) posted for both.

---

## Phase 2 — Atomic A/B updates & rollback

**Build**
- `usr-a`/`usr-b` EROFS images with dm-verity, signed UKIs (PC) / tryboot (RPi 5), `/etc` 3-way overlay merge.
- `kalpad update` client: check → download a signed delta (zstd + bsdiff or casync-style chunks, choose via ADR) → write the inactive slot → set pending → reboot → health checks (`kalpa-health.target`) → commit.
- Automatic rollback via systemd-boot boot counting / tryboot.
- `server/` (Go, a Nimbus provider): update channels (`stable`, `beta`, `dev`), manifests, delta hosting, signing-key rotation.
- `kalpa publish` pushes images and deltas.

**Gate 2**
- [x] Update from build N to N+1 on both targets. The running slot flips and data in `/var` is untouched.
- [x] Publish a deliberately broken N+2 (failing health check) → the machine rolls back to N+1 on its own.
- [x] Pull the power mid-update → it still boots N+1.
- [x] Tampered image → refused by verity/signature.

---

## Phase 3 — Graphics, audio & input stack

**Build**
- `@graphics`: libdrm, Mesa (radeonsi, iris, crocus, nouveau/NVK, v3d/vc4, panfrost/panthor, llvmpipe fallback),
  vulkan-loader, wayland, wayland-protocols, libxkbcommon, libinput, seatd/logind integration, fontconfig, freetype, harfbuzz,
  fonts (Inter, JetBrains Mono, Noto incl. Devanagari, Noto Color Emoji), PipeWire + WirePlumber, BlueZ.
- Firmware packages (linux-firmware subset per target).

**Gate 3**
- [ ] `kmscube` runs at the display refresh rate on the test PC and the RPi 5 (log FPS).
- [ ] `vkcube` on the PC (and on the RPi 5 via v3dv).
- [ ] Audio plays through PipeWire. A Bluetooth headset pairs and plays.
- [ ] Hindi (Devanagari) text renders correctly in a test app.

---

## Phase 4 — kalpa-compositor (Rust + Smithay)

**Build**
- Backends: DRM/KMS + GBM + libinput (real hardware), winit (nested, for development).
- Renderer: GLES2 first (Vulkan later via ADR). Damage tracking, direct scanout for fullscreen, VRR, multi-monitor hotplug, fractional scaling.
- Protocols: everything in CLAUDE.md §5.3. Xwayland with proper scaling.
- Window management core: floating windows with snap zones (halves, quarters, maximize), spaces (virtual desktops), z-order, focus model, keyboard shortcuts (`config.toml`).
- Effects: blur behind (dual Kawase), rounded corners + shadows (SDF shader), spring-physics open/close/minimize animations.
- Developer tooling: `kalpa-compositor --nested`, frame-timing overlay, protocol logging.

**Gate 4**
- [ ] Runs as the session on the test PC (real DRM) and the RPi 5.
- [ ] Kalpa Browser (in place of Firefox, ADR-0021), a GTK4 app, a Qt6 app and an X11 app (xterm via Xwayland) all work, crisp at 150% scaling.
- [ ] Frame-time histogram during window animations: 0 dropped at 60 Hz on PC (and 120 Hz if the panel supports it), < 1% on RPi 5.
- [ ] Input-to-photon latency measured (high-speed phone video or an LDAT-style rig) vs budget.
- [ ] Monitor hotplug and suspend/resume don't crash the session.

---

## Phase 5 — kalpa-shell (Slint) & design system

**Build**
- `shell/design-system`: tokens.json → generated Slint globals + GTK4/libadwaita CSS + Qt/Kvantum theme, so third-party apps match.
- Components (layer-shell clients): **menu bar** (app menu, status items, clock, control-center toggle), **dock** (pinned + running, magnify, badges, downloads stack),
  **launcher** (⌘/Super+Space: apps, files, settings, calculator, and later the assistant), **control center** (Wi-Fi, Bluetooth, volume, brightness, focus modes),
  **notifications** (banners + center, grouped by app, actions), **overview** (all windows + spaces, like Mission Control), **lock screen**, **greeter** (greetd).
- **Settings app**: Display, Sound, Network, Bluetooth, Appearance (accent, light/dark, wallpaper), Keyboard (incl. Hindi input via IBus/fcitx5), Users, Updates, Privacy (per-app permissions), About.
- First-party apps: Files, Terminal, Text Editor, Image Viewer. Native Rust + Slint where reasonable; otherwise ADR.

**Gate 5**
- [ ] Light mode is the first-run default. Side-by-side screenshots (light) vs macOS for: desktop, launcher, control center, notifications, overview, settings. I'll review the polish.
- [ ] Launcher latency and idle RAM vs CLAUDE.md §7.
- [ ] Theme switch (light/dark + accent) applies live to shell, GTK and Qt apps without logout.
- [ ] Hindi input works in the text editor and in Kalpa Browser.

---

## Phase 6 — Run everything

**Build**
- Flatpak + xdg-desktop-portal (our portal backend for file chooser, screenshot, screencast, notifications, settings).
- **Store**: Slint frontend + Go backend; Flathub remote + curated Kalpa catalog; updates for apps shown next to OS updates.
- **Windows apps:** umu-launcher + Proton (PC only, x86_64), Bottles (Flatpak) integration. Double-clicking `.exe`/`.msi` offers "Open with Bottles".
  Steam via Flatpak.
- **Android apps:** Waydroid with our kernel config (binder, ashmem/memfd), launcher integration (Android apps appear in the launcher and the dock), clipboard sync.
- **macOS files:** `.dmg`/`.pkg` handling per ANUVAD.md Phase A0 (mount, store match first, "Run with Anuvad" second).
- ARM: Box64/FEX for x86 Linux apps on RPi 5 / RK3588 (ADR: pick one); Proton is off by default on `micro`.

**Gate 6**
- [ ] Install 3 Flatpaks from the store; they update from the Updates pane.
- [ ] A Windows game runs via Proton on the PC (FPS logged), and a Windows utility (e.g. Notepad++) runs via Bottles.
- [ ] An Android app installed through Waydroid launches from the dock and copy/paste works both ways.
- [ ] On RPi 5, an x86 Linux CLI tool runs via Box64/FEX.
- [ ] Double-clicking a `.dmg` for an app that has a Flatpak (e.g. VS Code) offers the Flatpak install first.

---

## Phase 6B — Handheld & Game Mode

**Build**
- `images/handheld.toml` (x86_64, `profile = "handheld"`), with kernel quirks for the Steam Deck, ROG Ally / Ally X and Legion Go: panel rotation, gyro (IMU), fan/TDP interfaces (asus-wmi, legion, Steam Deck EC), audio fixups.
- **Game Mode session** in kalpa-compositor's sibling mode: a fullscreen, controller-first session with frame pacing, an FPS limiter, VRR, HDR (when the panel supports it), integer/FSR upscaling, and a per-game resolution override. It boots straight into a launcher (Steam Big Picture + our own library view combining Steam, Heroic/Epic, Bottles and emulators). "Switch to Desktop" goes to the normal shell without rebooting.
- `kalpa-hw` daemon (Rust): TDP and power profiles, fan curves, charge limit, RGB, per-game profiles. D-Bus API + intents (`hw.tdp.set`, `hw.fan.curve`).
- Controller stack: built-in gamepads exposed as standard evdev/Steam Input devices, back buttons, gyro-as-mouse/joystick, and a **Quick Access overlay** on the device's extra button (TDP slider, FPS cap, brightness, performance HUD, battery).
- Suspend/resume reliability on all three devices. Battery-life tuning (CPU EPP, GPU clocks, display refresh switching 120 → 60 → 40 Hz).

**Gate 6B**
- [ ] Boots on the ROG Ally X straight into Game Mode. Every control works, including back buttons and gyro.
- [ ] A Proton game runs at a locked 40 FPS at 15 W and at 60 FPS at 25 W. Log FPS, watts and temperatures.
- [ ] 50 suspend/resume cycles mid-game with no crash, and the game resumes.
- [ ] TDP change from the Quick Access overlay applies within 1 s (verify with power readings).
- [ ] "Switch to Desktop" and back works without losing the running game.

---

## Phase 7 — AI layer (aid)

**Build**
- `aid` daemon (Rust): model runtime manager (llama.cpp server as a sandboxed child; ADR for alternatives), model catalog with
  hardware tiers (PC with GPU: 7–8B Q4; PC CPU-only: 3B; RPi 5: 1–1.5B), lazy load and unload on memory pressure.
- Intent registry on D-Bus `in.kalpa.Intents1` (CLAUDE.md §6.3). System intents for settings, files, windows, media, apps.
  A small helper SDK for GTK/Qt apps, and auto-generated intents from `.desktop` actions.
- Assistant: launcher integration (type or hold Super to speak), prompt per CLAUDE.md §6.4 verbatim, schema-validated output,
  permission prompts, a confirm sheet for destructive intents, an audit log in Settings → Privacy.
- Local STT (whisper.cpp) + TTS (Piper) with English + Hindi models; cloud fallback via the Nimbus provider (opt-in, toggle in Settings).
- Context: focused app + selection (via accessibility/AT-SPI, opt-in per app).

**Gate 7**
- [ ] "Dark mode on and open the Downloads folder" executes both intents on the PC, offline.
- [ ] "is screenshot ko Kalpa ke wallpaper bana do" works with an image selected in Files.
- [ ] A resolver output with an unknown intent is rejected. A destructive intent at confidence 0.7 shows the confirm sheet.
- [ ] Latency per hop and RAM per model tier logged on the PC and the RPi 5.

---

## Phase 8 — Continuity (setu)

**Build**
- `setu` daemon (Rust): device identity, pairing UI (6-digit code), LAN discovery (mDNS) + QUIC transport, BLE discovery,
  Nimbus relay fallback. Wire-compatible with Megh OS mesh frames.
- Features: universal clipboard, notification mirroring (with actions), AirDrop-style file drop (share sheet + drag to a device in the dock),
  handoff (browser URL, open document, media position), Megh glasses receive desktop notifications.
- Android companion out of scope; document the protocol (`docs/setu-protocol.md`) so an Android/iOS app can be built later.

**Gate 8**
- [ ] PC ⇄ RPi 5: copy on one, paste on the other in < 1 s. Drop a 1 GB file → throughput logged.
- [ ] Notification on the PC appears on a Megh OS device (or a Megh simulator) and dismissal syncs back.
- [ ] Handoff a Kalpa Browser tab PC → Pi with one click.
- [ ] Pairing keys survive an OS update; unpairing revokes access immediately.

---

## Phase 9 — Installer, hardware enablement, laptops

**Build**
- Graphical installer (Slint): disk selection, encryption (LUKS2 + TPM2 unlock on PC), user creation, keyboard/language (Hindi UI translation stub),
  dual-boot with Windows (shrink + boot entry), "try without installing" live mode.
- Laptop power: suspend/hibernate, battery stats, power profiles, lid/brightness keys, fingerprint (fprintd), touchpad gestures (3/4-finger swipe → spaces/overview).
- NVIDIA: open kernel modules + userspace driver as an optional image layer (ADR covering licensing and distribution).
- RK3588 image (mainline kernel, panthor), RPi 5 tuning (zram, GPU memory, NVMe boot).
- Localisation framework (gettext/Fluent; choose by ADR) with Hindi as the first non-English language.

**Gate 9**
- [ ] Clean install on the test laptop with LUKS + TPM unlock; dual-boot with Windows works.
- [ ] Laptop: 8+ hours idle-browsing battery test logged; suspend/resume 50 cycles with no failures.
- [ ] RK3588 boots to desktop with GPU acceleration.
- [ ] Full Hindi UI pass on shell + settings (screenshots).

---

## Phase 10 — Mobile (later; plan, then prototype)

**Build**
- ADR: target devices (mainline-kernel phones), modem stack (ModemManager + oFono-free path), calls/SMS app plan.
- Compositor `profile = "mobile"`: touch-first gestures (swipe-up home, edge back), on-screen keyboard (input-method protocol), rotation, a phone-sized shell layout from the same Slint components.
- Power: aggressive suspend, wake on modem/notifications.

**Gate 10**
- [ ] Boots on one supported phone to the Kalpa mobile shell with touch, rotation, Wi-Fi and the on-screen keyboard working.
- [ ] The same Files and Settings apps adapt to the phone layout without a separate codebase.