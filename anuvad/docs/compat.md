# Tested Mac apps

ANUVAD.md §6. One row per app tried.

- **Image:** what its download is.
- **Unpacks:** whether Anuvad gets the app out of that image intact. "Signature valid" means the
  app, extracted on a Mac, passes `codesign --verify --deep --strict`. That only works if every
  file, link, permission and signed extended attribute came out exactly as the developer signed
  it.
- **Mounts:** whether the image, mounted read-only on Linux by `anuvad mount` as a normal user,
  matches that verified copy. That covers every file's contents, permissions and links, every
  extended attribute, and hard links.
- **Status:** crashes / launches / usable / perfect. After Phase A1 none of these apps loads yet:
  each links Apple frameworks (AppKit, Foundation, CoreFoundation and others), which come in A2
  and later.
- **Missing:** system symbols the arm64 app imports that Anuvad doesn't provide yet
  (`anuvad missing APP --arch arm64`), and the libraries it needs most.

Updated 2026-12-23, Phase A1 (Phase A0: every count was "all of them").

| App | Version | Arch | Image | Unpacks | Mounts | Status | Missing (arm64) | Needs most |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Alacritty | 0.17.0 | x86_64, arm64 | UDIF zlib, HFS+ | signature valid | identical | won't load: needs frameworks (A2 on) | 212 of 343 | libSystem.B 64; CoreFoundation 59 |
| Audacity 4 | 4.0.2 | arm64 | UDIF bzip2, HFS+ | signature valid | identical | won't load: needs frameworks (A2 on) | 1,252 of 1,880 | CoreFoundation 270; libSystem.B 250 |
| Claude | 18.19841.1 | x86_64, arm64 | UDIF LZFSE, HFS+ | signature valid | identical | won't load: needs frameworks (A2 on) | 4,350 of 5,995 | SwiftUI 578; libSystem.B 512 |
| Firefox | 162.0.2 | x86_64, arm64 | UDIF LZMA, HFS+ | signature valid | identical | won't load: needs frameworks (A2 on) | 1,789 of 2,392 | libSystem.B 326; CoreGraphics 208 |
| IINA | 1.5.2 | x86_64, arm64 | UDIF zlib, HFS+ | signature valid | identical | won't load: needs frameworks (A2 on) | 2,301 of 3,363 | libswiftFoundation 338; SwiftUI 314 |
| Kalpa Browser | 0.2.0 | arm64 | UDIF zlib, APFS | signature valid | identical | won't load: needs frameworks (A2 on) | 216 of 339 | AppKit 70; libSystem.B 45 |
| KeePassXC | 2.8.0 | arm64 | UDIF bzip2, HFS+ | signature valid | identical | won't load: needs frameworks (A2 on) | 1,120 of 1,549 | CoreFoundation 216; AppKit 192 |
| MacVim | 9.2.1252 | x86_64, arm64 | UDIF zlib, HFS+ | signature valid | identical | won't load: needs frameworks (A2 on) | 573 of 791 | libSystem.B 127; AppKit 123 |
| Rectangle | 2.0.6 | x86_64, arm64 | UDIF zlib, HFS+ | signature valid | identical | won't load: needs frameworks (A2 on) | 1,180 of 1,653 | SwiftUI 427; Foundation 200 |
| Stats | 3.1.5 | x86_64, arm64 | UDIF zlib, HFS+ | signature valid | identical | won't load: needs frameworks (A2 on) | 1,057 of 1,641 | libswiftFoundation 265; SwiftUI 121 |
| Transmission | 4.1.5 | x86_64, arm64 | UDIF bzip2, HFS+ | signature valid | identical | won't load: needs frameworks (A2 on) | 520 of 876 | AppKit 118; Foundation 91 |
| VLC | 3.0.24 | arm64 | UDIF bzip2, HFS+ | signature valid | identical | won't load: needs frameworks (A2 on) | 1,238 of 1,644 | libSystem.B 324; AppKit 165 |

## Xcode

`anuvad missing /Applications/Xcode.app --arch arm64`, Xcode 26.2 (the north star, ANUVAD.md §1):

- **Read:** 1,248 Mach-O files.
- **Not counted:**
  - 146 static libraries;
  - 155 files with no arm64 slice;
  - binaries for other platforms: 66 iOS, 43 iOS Simulator, 57 tvOS, 36 tvOS Simulator,
    25 visionOS, 37 visionOS Simulator, 23 watchOS and 35 watchOS Simulator.
- **Imports:** 35,858 system symbols from 394 system libraries and frameworks.
- **Anuvad provides** 4,142 of them (11.6%) after Phase A1; it provided none after A0.

| Library | Missing after A0 | Missing after A1 |
| --- | --- | --- |
| libSystem.B | 1,913 | 1,375 |
| libswiftCore | 3,096 | 87 |
| libc++.1 | 504 | 103 |
| libobjc.A | 179 | 0 |

Missing after A1, by kind:

| Kind | Libraries | Symbols |
| --- | --- | --- |
| Swift runtime | 37 | 1,617 |
| framework | 104 | 17,506 |
| library | 47 | 2,641 |
| private framework | 149 | 9,952 |

Most-needed:

| Library | Symbols |
| --- | --- |
| CoreRE | 3,928 |
| SwiftUI | 3,196 |
| Foundation | 2,170 |
| RealityFoundation | 2,093 |
| libSystem.B | 1,375 |
| AppKit | 1,273 |
| CoreGraphics | 1,007 |
| CoreRealityIO | 832 |

Other findings:

- 1,293 imports are flat-namespace lookups.
- Some imports are frameworks Xcode expects from outside the app bundle, so they aren't in the
  bundle: CoreDevice and CoreSimulator (`/Library/Developer/PrivateFrameworks`), and Python 3.
- For x86_64: 1,299 Mach-O files read and 36,347 system symbols imported; 32,197 missing after A1
  (4,150 provided, 11.4%).

Xcode: 35,858 → 31,716 unresolved symbols (Phase A1). Next to track: A2, with CoreFoundation,
Foundation and libdispatch.
