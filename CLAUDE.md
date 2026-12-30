# Kalpa OS — Master Context for Claude Code

> Repo-root file. Claude Code reads it every session. Phase prompts are in `PHASES.md`.
> Run **one phase at a time** and stop at each gate.

## 1. What we are building

**Kalpa OS** (कल्प, "an era") is our own Linux-based operating system, built from source,
with its **own Wayland compositor and desktop shell**. It's designed to stand side by side
with macOS on polish, while beating it on openness, compatibility and cross-device continuity.
Sister project: **Megh OS** (microcontrollers). Both share the intent schema and mesh protocol.

### Targets

| Tier | Hardware | Status |
|---|---|---|
| **PC** | x86_64 UEFI desktops/laptops: Intel, AMD, NVIDIA (open kernel modules) | Phase 1+ |
| **Micro** | ARM64 SBCs: Raspberry Pi 5 (and 4), RK3588 boards (Orange Pi 5 / Radxa Rock 5) | Phase 1+ |
| **Handheld** | x86_64 gaming handhelds: Steam Deck, ROG Ally / Ally X, Legion Go | Phase 6B |
| **Mobile** | ARM64 phones with mainline kernels (e.g. OnePlus 6, Pixel 3a class) | Later (Phase 10) |

One codebase and one image builder. Each target gets its own **image flavour**, not a fork.

## 2. Pillars: where Kalpa beats macOS

1. **Built-in AI layer.** A system assistant with local models (on-device) and cloud fallback (Nimbus).
   Apps expose **intents** over D-Bus with the same schema as Megh OS. Spotlight-style bar = search + assistant.
2. **Run everything.** Native Linux apps (GTK/Qt/Flatpak), Windows apps and games (Proton/umu, Bottles),
   Android apps (Waydroid), and macOS apps through **Anuvad**, our own Mac compatibility layer (developed in a private repository; north star: Xcode). All in one OS, integrated into the launcher and the dock.
3. **Continuity everywhere.** PC, Pi, phone and Megh-powered glasses share clipboard, notifications,
   files and app handoff over an end-to-end-encrypted mesh.
4. **Unbreakable updates.** Image-based, signed, atomic A/B updates with automatic rollback.
   The OS can't be left half-updated.
5. **macOS-grade polish.** 120 Hz-capable compositor, fractional HiDPI, blur, rounded corners,
   physically based animations, consistent typography, a single design system everywhere.

## 3. Hard rules

- **"Our own" means:** our build system, recipe format, image composer, update system, init configuration,
  compositor, shell, settings, installer, AI daemon and continuity stack. We **build upstream components
  from source** (Linux kernel, glibc, GCC/LLVM, Mesa, systemd, PipeWire, etc.). We don't rebase on another distro's packages.
- **Fixed foundations** (decided, see ADR-0001):
  - **glibc**, not musl: Proton, Steam and most binaries require it.
  - **systemd**: logind, portals, Flatpak and Waydroid depend on it. Our policy and units sit on top.
  - **Wayland only** for the session; **Xwayland** for legacy X11 apps.
- **Languages:** compositor, shell, system daemons → **Rust**. Build tooling, update server, store backend → **Go**.
  Shell UI → **Slint** (Rust, GPU-accelerated, declarative; also runs on ESP32-P4, so we share the design system with Megh).
- **Compositor:** our own, in Rust, on **Smithay** (a Wayland building-blocks library, not an existing compositor).
  No wlroots, KWin, Mutter or Hyprland code.
- **User-facing base is read-only.** `/usr` is an immutable signed image. Users install apps via Flatpak/our store,
  Bottles or Waydroid, never by mutating the base.
- **Every phase ends at a verification gate.** Stop, show evidence, wait for my "go".
- **Decisions** → `docs/adr/NNNN-title.md`. Anything not covered here → propose an ADR and ask.
- **Anuvad is closed source.** Its files (`anuvad/`, `ANUVAD.md`, `recipes/compat/anuvad*`,
  `docs/gates/anuvad-*`, ADR-0031 and `tools/kalpa/cmd/kalpa/anuvad*.go`) belong to the private
  repository `CodeSyncr/anuvad`. A checkout that has them excludes them in `.git/info/exclude`
  (not `.gitignore`, which Anuvad's repository would read too). Commit them only there, never in
  this repository (no `git add -f`). A checkout without them builds and composes Kalpa without Anuvad.

## 4. Repository layout

```
kalpa/
├── tools/
│   └── kalpa/                 # Go CLI: build, compose, sign, publish, qemu, flash
│       ├── cmd/
│       └── internal/{recipe,builder,sandbox,repo,compose,sign,bootfmt}
├── recipes/                   # one dir per component: recipe.toml + patches/
│   ├── core/                  # toolchain, glibc, kernel, systemd, coreutils, ...
│   ├── graphics/              # mesa, libdrm, wayland, libinput, fonts, pipewire
│   ├── desktop/               # kalpa-compositor, kalpa-shell, apps
│   └── compat/                # flatpak, xwayland, umu/proton deps, waydroid, bottles runtime
├── images/                    # image definitions (TOML): pc.toml, rpi5.toml, rk3588.toml, phone-*.toml
├── kernel/                    # kconfig fragments per target + our patches
├── system/                    # systemd units, presets, tmpfiles, sysusers, udev rules, polkit
├── compositor/                # Rust crate: kalpa-compositor (Smithay)
│   └── src/{backend/{drm,winit},input,shell/{xdg,layer},render,xwayland,output,config}
├── shell/                     # Rust + Slint: menubar, dock, launcher, control-center, notifications,
│   └── ...                    #   overview (spaces), lock, greeter, settings, design-system/
├── daemons/
│   ├── kalpad/                # system daemon: settings, power, update client, D-Bus API
│   ├── aid/                   # AI daemon: model runtime manager, intent registry, assistant
│   └── setu/                  # continuity mesh (सेतु, "bridge"): pairing, clipboard, notifications, handoff
├── gamemode/                # handheld Game Mode session, controller input, TDP/fan/power daemon (kalpa-hw), quick-settings overlay
├── anuvad/                  # macOS compatibility layer: a private repository, git-ignored here
├── store/                     # app store: Slint frontend + Go backend (Flatpak remotes + curated catalog)
├── installer/                 # graphical installer (Slint) + disk/partition logic (Rust)
├── server/                    # Go: update server, catalog, Nimbus provider for AI + mesh relay
├── tests/                     # QEMU boot tests, compositor protocol tests, perf harness
└── docs/adr/
```

## 5. System architecture

### 5.1 Build & composition
- `recipe.toml` per component → hermetic builds in a sandbox (bubblewrap/containers) → signed
  internal packages (zstd tarball + metadata) → `kalpa compose images/<target>.toml` → disk image.
- Bootstrap: stage-0 cross toolchain built in a host container, then a self-hosting stage-1 for
  `x86_64` and `aarch64`. Builds are reproducible (record hashes, `SOURCE_DATE_EPOCH`).

### 5.2 Disk layout & updates (A/B)
- **PC:** GPT → ESP (systemd-boot + signed **UKIs**) · `usr-a` · `usr-b` (EROFS, dm-verity) · `var` (btrfs, user data + Flatpaks).
- **RPi 5:** firmware boot partition with **tryboot** A/B · same `usr-a/b` + `var`.
- **RK3588:** U-Boot (mainline) with boot counting · same layout.
- Update = download a signed delta → write the inactive slot → mark it pending → reboot → health checks pass → commit.
  Failure → automatic boot-counter rollback. `/etc` is a 3-way-merged overlay.

### 5.3 Graphics & session
- Kernel DRM/KMS → Mesa (radeonsi, iris, NVK/nouveau or the NVIDIA open module + driver, v3d for RPi, panfrost/panthor for RK3588)
  → **kalpa-compositor** (Smithay, GLES/Vulkan renderer, direct scanout, damage tracking, VRR, HDR later)
  → protocols: xdg-shell, layer-shell, xdg-decoration, fractional-scale, viewporter, presentation-time,
  linux-dmabuf, screencopy/portals, idle-inhibit, session-lock, foreign-toplevel, text-input/IME
  → **kalpa-shell** clients (Slint, layer-shell surfaces) + Xwayland.
- Audio: PipeWire + WirePlumber. Input: libinput. Login: our greeter on greetd.

### 5.4 Design system: "Kalpa Dawn" (shared with Megh)
- **Light mode is the default and primary theme.** Design, test and screenshot light first; dark is a supported variant.
- Typography: **Fraunces** (display: wordmark, clock, big headings), **Inter** (UI), **JetBrains Mono** (code, numbers). Scale 11/13/15/17/22/28/34/44.
- Light palette: base `#FAFAF7`, sidebar `#F0ECE4`, text `#1C1B19`, secondary `#6B675F`, hairline `rgba(28,27,25,0.06)`,
  accent **forest green `#2F6B4F`** (hover `#1F4A37`), success `#3E8E63`, warning `#B9603D` (clay).
- Dark palette (variant): base `#14130F`, surface `rgba(32,30,26,0.82)`, text `#ECE9E3`, secondary `#9A958B`, accent mint `#7CF0D4`.
- Game Mode (handheld) is always dark: base `#121016`, accent saffron `#E9C46A`.
- Default wallpaper "Dawn": layered hills (`#DDAA86`, `#C07A57`, `#6F8C6B`, `#2F5D46`) under a sun `#EBB07A` on `#F4ECE1`; the dark variant uses dusk tones.
- Radius 14 (windows), 10 (controls), 20–24 (panels, widgets, dock). Materials: translucent blur layers (dual Kawase) with vibrancy; light glass = `rgba(250,250,247,0.62–0.86)`.
- Motion: springs (stiffness 380, damping 32) for windows; 200 ms ease-out for fades.
- User-selectable accents: forest `#2F6B4F`, clay `#B9603D`, indigo `#2E5E8C`, plum `#7A4E9C`.
- Tokens live in `shell/design-system/tokens.json` and generate Slint globals + GTK/Qt theme files,
  so third-party apps match. Reference mockups: the "Kalpa OS — UI Design" canvas.

## 6. Contracts (exact schemas)

### 6.1 Recipe: `recipes/<group>/<name>/recipe.toml`

```toml
name        = "pipewire"
version     = "1.2.7"
release     = 1
license     = ["MIT"]
description = "Low-latency audio/video graph"
arch        = ["x86_64", "aarch64"]

[source]
url    = "https://gitlab.freedesktop.org/pipewire/pipewire/-/archive/${version}/pipewire-${version}.tar.gz"
sha256 = "<fill>"
patches = []

[deps]
build   = ["meson", "ninja", "pkgconf", "alsa-lib", "dbus", "systemd"]
runtime = ["alsa-lib", "dbus", "systemd-libs"]

[build]
system  = "meson"                       # meson | cmake | autotools | cargo | go | make | custom
configure_args = ["-Dsession-managers=[]", "-Dexamples=disabled"]
# script = "build.sh"                   # only when system = "custom"

[split]
"pipewire-libs" = ["usr/lib/libpipewire-*.so*"]
```

### 6.2 Image definition: `images/rpi5.toml`

```toml
name    = "kalpa-rpi5"
arch    = "aarch64"
kernel  = { recipe = "linux-rpi", config = ["kernel/common.config", "kernel/rpi5.config"] }
boot    = { method = "rpi-tryboot" }   # uefi-sdboot | rpi-tryboot | uboot-bootcount
rootfs  = { format = "erofs", verity = true, size_mb = 4096 }
var     = { fs = "btrfs", grow = true }
packages = ["@core", "@graphics", "@desktop", "@compat-lite"]   # compat-lite: no Proton on Pi
profile  = "micro"                     # pc | micro | handheld | mobile (shell + power defaults)
```

### 6.3 Intent schema (identical to Megh OS)

Apps register intents over D-Bus at `in.kalpa.Intents1`. Payload:

```json
{
  "$id": "kalpa://schema/intent-spec/v1",
  "type": "object",
  "required": ["app_id", "intents"],
  "properties": {
    "app_id":  { "type": "string", "description": "reverse-DNS, matches the .desktop / Flatpak id" },
    "intents": { "type": "array", "items": {
      "type": "object",
      "required": ["name", "description"],
      "properties": {
        "name":        { "type": "string", "pattern": "^[a-z]+(\\.[a-z_]+)+$" },
        "description": { "type": "string", "maxLength": 140 },
        "examples":    { "type": "array", "items": { "type": "string" }, "maxItems": 8 },
        "params":      { "type": "object", "description": "JSON Schema" },
        "permission":  { "enum": ["none", "ask_once", "ask_every_time"] }
      } } }
  }
}
```

Invocation envelope = the Megh intent envelope (`id, name, params, source, origin, target, confidence, ts, reply_to`),
with `source` values extended by `"keyboard"` and `"assistant"`.

### 6.4 Assistant system prompt (aid, verbatim)

```
You are the system assistant for Kalpa OS, a desktop and device operating system.
You can act only by emitting intents from the INSTALLED_INTENTS list, or by answering in text.

Return ONLY one JSON object:
{"intents":[{"name":string,"params":object,"confidence":number}],"reply":string|null,"clarify":string|null}

Rules:
- Use only installed intent names and params valid under their JSON Schema. Never invent capabilities.
- Prefer one intent. Chain intents only when the user clearly asked for multiple steps, in order.
- Destructive or external actions (delete, send, purchase, post, system settings) need confidence >= 0.8,
  otherwise ask with "clarify".
- If no intent fits, answer briefly in "reply" (max 280 characters on desktop, 80 on mobile/glasses).
- The user may write English, Hindi or Hinglish. Normalise params to the schema (24h time, metric, ISO dates).
- CONTEXT gives the device, focused app, selection and recent intents. Use it to resolve "this", "that" and "it".
```

User message template:

```
UTTERANCE: {{text}}
CONTEXT: {"device":"{{pc|micro|mobile}}","focused_app":"{{app_id}}","selection":{{json|null}},"time":"{{iso8601}}","recent":{{json_array}}}
INSTALLED_INTENTS: {{json_array}}
```

### 6.5 Continuity (setu)
- Same frame format, crypto and pairing as Megh mesh: Ed25519 device identity, X25519 + 6-digit pairing,
  ChaCha20-Poly1305, CBOR frames. Transports: mDNS + QUIC on LAN, BLE for discovery, Nimbus relay over the internet.
- Features: clipboard, notifications mirror, file drop, URL/app-state handoff, phone-as-webcam (later).

## 7. Performance budgets (measure, don't estimate)

| Metric | PC (mid-range) | RPi 5 |
|---|---|---|
| Power button → greeter | < 6 s | < 12 s |
| Login → usable desktop | < 1.5 s | < 3 s |
| Compositor frame latency (input → photon, 60 Hz) | < 20 ms | < 33 ms |
| Dropped frames during window open/close animation | 0 at 120/60 Hz | < 1% at 60 Hz |
| Idle RAM after login (shell + daemons) | < 900 MB | < 600 MB |
| Launcher open → first result | < 50 ms | < 120 ms |
| Update apply (download excluded) | < 60 s | < 120 s |

## 8. How to work

1. Do only the phase I name in `PHASES.md`.
2. Post a plan first: files, ADRs, risks, what you'll test.
3. Build, then run the gate and paste the evidence: logs, screenshots, QEMU output, perf numbers.
4. Stop. Report pass/fail. Wait for "go".
5. When a rule blocks you, propose an ADR. Never work around it silently.