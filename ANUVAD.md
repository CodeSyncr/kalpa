# Anuvad — macOS compatibility layer for Kalpa OS

> अनुवाद, "translation". Kalpa's own "Wine for Mac": it runs macOS (Mach-O) apps directly on Linux,
> without a VM or emulator. The **north-star target is Xcode**.
> Sub-project of Kalpa OS. Read `CLAUDE.md` first; Kalpa's hard rules still apply.
> Phases here are prefixed **A** and can start once Kalpa Phase 3 has passed.

## 1. Goal & honest scope

| Milestone | What runs | Difficulty |
|---|---|---|
| A-CLI | macOS command-line tools: `clang`, `swiftc`, `ld64`, `xcodebuild` from a user-supplied Xcode | Hard (months) |
| A-Cocoa | Simple and medium AppKit apps (TextEdit-class, utilities) | Very hard |
| A-Metal | Apps and games using Metal | Very hard |
| **A-Xcode** | **Xcode.app GUI**: editor, build, Interface Builder previews, device deploy | Extreme (multi-year) |
| (out of scope v1) | iOS Simulator (needs Apple's CoreSimulator + runtime images) | n/a |

Xcode ships its **own private frameworks** inside the app bundle (DVT*, IDE*, SourceKit). Anuvad must
provide the **macOS system frameworks** those depend on: Foundation, AppKit, CoreGraphics, CoreText,
CoreAnimation/QuartzCore, Metal, Security, XPC, CoreData, Combine, SwiftUI, and so on.

## 2. Legal ground rules (ADR-A001)

- Anuvad is a **reimplementation**. That is legal to build and ship, like Wine and Darling.
- **Never ship Apple binaries** (frameworks, dylibs, SDKs, Xcode, macOS images). Users supply their own Xcode.
- Apple's open-source components may be used under their licenses: CF-Lite, `objc4`, `libdispatch`,
  `swift`, `swift-corelibs-foundation`, `swift-corelibs-xctest`, `ld64`, `dyld` (reference), `xnu` headers (APSL / Apache-2.0).
- Optional reuse (by ADR): **GNUstep** (LGPL) for AppKit/Foundation bootstrapping, **Darling** (GPLv3)
  as reference or a fork base. Record the license impact on Kalpa before using either.
- Note for users (show in the first-run sheet): Apple's Xcode and macOS SDK licence agreement limits use to
  Apple-branded hardware. Running them on Kalpa is the user's own decision. Anuvad doesn't bypass any licence checks or DRM.

## 3. Architecture

```
 Mach-O app (x86_64 or arm64)
        │
   anuvad-dyld ─── loads Mach-O, binds symbols, fat/universal slices, chained fixups, two-level namespace
        │
   ┌────┴─────────────────────────────────────────────────────────────┐
   │  Reimplemented system frameworks (Rust core + ObjC/Swift where needed)
   │  libSystem: libsystem_kernel (Darwin syscalls → Linux), libsystem_c, libsystem_pthread, malloc
   │  libobjc (objc4) · libdispatch · CoreFoundation · Foundation (swift-corelibs + ObjC bridge)
   │  CoreGraphics (on Skia) · CoreText (HarfBuzz + FreeType) · ImageIO
   │  QuartzCore/CoreAnimation (layer tree → Kalpa compositor surfaces)
   │  AppKit (NSApplication, NSWindow, NSView, controls, menus → Kalpa menu bar)
   │  Metal → Vulkan (MSL → SPIR-V via our translator) · IOSurface → dmabuf
   │  Security (keychain → Kalpa secret store), XPC, launchd semantics, CoreData (SQLite), Combine
   │  SwiftUI (reimplemented on our AppKit/CoreAnimation; last, largest)
   └────┬─────────────────────────────────────────────────────────────┘
        │
   anuvad-machd ─── userspace Mach server: ports, messages, bootstrap namespace, task/thread ports,
        │            notifications, XPC listener registry (Unix sockets + memfd for OOL memory)
   Linux kernel (no kernel module; userspace only)
```

- **Syscalls:** apps call our `libsystem_kernel`, which issues Linux syscalls. For raw-syscall binaries, add a seccomp-trap fallback (ADR).
- **Architectures:** run natively when the app's slice matches the CPU (x86_64 on PC, arm64 on RK3588/ARM laptops).
  Future Xcode releases may be arm64-only. On x86 PCs that would need an arm64→x86_64 binary translator: a separate, large effort (ADR-A010, plan only).
- **Filesystem:** a `~/Library`, `/Applications`, `/System/Library` virtual prefix per user, mapped into `~/.local/share/anuvad/`. Case-insensitive lookup layer.
- **Integration:** Mac apps appear in Kalpa's launcher and dock. The app menu maps to Kalpa's global menu bar, ⌘ maps to Super/Ctrl (configurable), and file dialogs go through Kalpa portals.

## 4. Repository layout (inside the Kalpa repo)

```
anuvad/
├── dyld/             # Rust: Mach-O loader, fixups, dyld shared-cache-free binding
├── machd/            # Rust: Mach IPC server
├── libsystem/        # C/Rust: libsystem_kernel/c/pthread/malloc/notify/info
├── frameworks/
│   ├── CoreFoundation/  Foundation/  libobjc/  libdispatch/
│   ├── CoreGraphics/    CoreText/    ImageIO/   QuartzCore/
│   ├── AppKit/          Metal/       IOSurface/ Security/  XPC/
│   ├── CoreData/        Combine/     SwiftUI/
│   └── Private/      # stubs only for system private frameworks Xcode loads
├── metal2spirv/      # MSL/AIR → SPIR-V translator + runtime on Vulkan
├── dmg/              # UDIF/APFS/HFS+ reader, mount via FUSE, .pkg (xar) extractor
├── tools/            # `anuvad run`, `anuvad trace` (symbol + Mach msg tracing), `anuvad missing` (unresolved-symbol report)
├── tests/            # per-framework conformance suites + app ladder (see §6)
└── docs/adr/
```

## 5. Phase prompts

Say **"Do Phase A<N> from ANUVAD.md."** Stop at each gate.

### A0 — .dmg / .pkg handling + tracing tools
- `dmg/`: read UDIF (zlib/bzip2/lzfse/ADC chunks), HFS+ and APFS (read-only), mount via FUSE. Extract `.pkg` (xar + pbzx + cpio).
- Kalpa integration: double-clicking a `.dmg` mounts it in Files. If the app has a Linux/Flatpak equivalent in the store, offer it first, then "Run with Anuvad (experimental)".
- `anuvad missing <binary>`: lists every imported symbol and framework, and which ones Anuvad lacks. This drives the priorities for everything after.
- **Gate:** mount 10 real-world .dmg files (incl. an Xcode .xip → expand) and list contents. Post the `anuvad missing` report for Xcode.app.

### A1 — dyld + libSystem: hello world
- Mach-O parser (fat, LC_DYLD_CHAINED_FIXUPS, LC_DYLD_INFO, two-level namespace, weak binding, TLV), loader, `@rpath/@loader_path`.
- libsystem_kernel syscall translation (file, process, mmap, signals, kqueue → epoll/io_uring shim, `sysctl`, `getattrlist`).
- **Gate:** C, ObjC and Swift hello-world binaries built **on a Mac** run on Kalpa (x86_64 PC, plus arm64 on RK3588).

### A2 — Mach IPC, libdispatch, CoreFoundation, Foundation
- `machd`: ports and rights, `mach_msg` (simple and complex, OOL memory), bootstrap lookup, notifications, task/thread self ports.
- libobjc (objc4), libdispatch, CF-Lite, Foundation (swift-corelibs-foundation + an ObjC NSObject bridge).
- **Gate:** Apple's open-source CF/Foundation test suites at ≥ 90% pass. A Mac-built Swift CLI using `URLSession` + `JSONDecoder` runs.

### A3 — Toolchain from a user-supplied Xcode (milestone A-CLI)
- Run Xcode's `clang`, `swift-frontend`, `ld`, `actool`, `ibtool` (stub if needed), and `xcodebuild` against the user's Xcode `.app` and SDKs.
- **Gate:** `xcodebuild -scheme Hello build` compiles and links a sample macOS app and a sample iOS app (device build, unsigned) on Kalpa.

### A4 — Graphics base: CoreGraphics, CoreText, ImageIO, QuartzCore
- CoreGraphics on Skia (paths, gradients, PDF contexts), CoreText on HarfBuzz/FreeType with font fallback, ImageIO (PNG/JPEG/HEIC via libheif).
- QuartzCore: CALayer tree, implicit animations, CATransaction, rendering via Vulkan into Kalpa compositor surfaces.
- **Gate:** pixel-diff tests vs macOS reference renders within tolerance for 200 drawing cases.

### A5 — AppKit (milestone A-Cocoa)
- NSApplication run loop on Kalpa's Wayland connection, NSWindow (+ the Kalpa title bar style), NSView hierarchy, responder chain,
  NSMenu → Kalpa global menu bar, standard controls, NSTableView/NSOutlineView, NSTextView (TextKit 1 first), NSDocument, drag and drop, pasteboard → Wayland clipboard.
- **App ladder gate:** TextEdit-like sample, a Cocoa calculator, and 3 open-source Mac apps (e.g. iTerm2-class complexity later) launch and are usable.

### A6 — Metal → Vulkan (milestone A-Metal)
- MTLDevice/queues/buffers/textures/pipelines on Vulkan, MSL/AIR → SPIR-V, argument buffers, IOSurface ↔ dmabuf.
- **Gate:** Apple's Metal sample code set (10 samples) renders correctly. A Metal game demo runs at a playable FPS.

### A7 — System services: Security, XPC, launchd, CoreData, Combine
- Keychain (backed by Kalpa's secret store), code-signature *parsing* (not enforcement bypass), XPC services inside app bundles, launchd agent semantics, CoreData on SQLite, Combine.
- **Gate:** a sample app with an XPC helper and CoreData persistence works. Xcode's helper XPC services start (log evidence).

### A8 — SwiftUI
- A reimplementation on Anuvad's AppKit + CoreAnimation: view graph, state/binding/observable, layout system, common views, navigation, previews host process.
- **Gate:** 30 SwiftUI sample views match macOS reference screenshots within tolerance.

### A9 — Xcode (milestone A-Xcode)
- Run `anuvad missing Xcode.app` again, then close the gaps iteratively. Priorities: launch → open project → source editor + SourceKit-LSP → build → run a macOS target → device deploy (libimobiledevice/usbmuxd) → Interface Builder → SwiftUI previews.
- **Gates, in order:**
  1. [ ] Xcode launches to the welcome window.
  2. [ ] Opens a project; the editor has syntax highlighting + code completion.
  3. [ ] ⌘B builds; ⌘R runs a macOS app target on Kalpa.
  4. [ ] Deploys to a physical iPhone with the user's developer account.
  5. [ ] Interface Builder renders a storyboard.
  6. [ ] SwiftUI previews render.

## 6. Tracking

- `docs/compat.md`: a table of tested apps (name, version, arch, status: crashes / launches / usable / perfect, blocking symbols).
- Every phase updates `anuvad missing` stats for Xcode.app (e.g. "Xcode: 4,812 → 3,950 unresolved symbols").