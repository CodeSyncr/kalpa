# Architecture decisions

One file per decision: `NNNN-title.md`, numbered in order, never renumbered.
A decision that changes is superseded by a new ADR, which links back.

| ADR | Title | Status |
|---|---|---|
| [0001](0001-foundations.md) | Foundations | Accepted |
| [0002](0002-build-host.md) | Build host | Accepted |
| [0003](0003-package-format.md) | Package format and reproducibility | Accepted |
| [0004](0004-toolchain-bootstrap.md) | Toolchain bootstrap | Accepted |
| [0005](0005-native-builds.md) | Native builds after the bootstrap | Accepted |
| [0006](0006-boot-and-layout.md) | Boot flow and disk layout | Accepted |
| [0007](0007-networking.md) | Networking stack | Accepted |
| [0008](0008-kernel.md) | Kernel sources | Accepted |
| [0009](0009-images.md) | Composing images | Accepted |
| [0010](0010-update-format.md) | Update format: content-defined chunks | Accepted |
| [0011](0011-slots-verity-boot-counting.md) | A/B slots, dm-verity and boot counting | Accepted |
| [0012](0012-signing.md) | Signing keys and Secure Boot | Accepted |
| [0013](0013-etc-merge.md) | Three-way merge of /etc | Accepted |
| [0014](0014-rust-and-own-code.md) | Rust toolchain, extra sources, building our own code | Accepted |
| [0015](0015-graphics-stack.md) | Graphics, audio and input stack | Accepted |
| [0016](0016-fonts.md) | Fonts from upstream release files | Accepted |
| [0017](0017-gate3-in-qemu.md) | Gate 3 in QEMU, hardware later | Accepted |
| [0018](0018-desktop-preview.md) | A desktop preview before Gate 3 closes | Accepted |
| [0019](0019-boot-and-window-look.md) | Logo-only boot; apps with their own toolbars | Accepted |
| [0020](0020-gate4-in-qemu.md) | Gate 4 in QEMU, hardware later | Accepted |
| [0021](0021-kalpa-browser.md) | Kalpa Browser, our own browser on WPE WebKit | Accepted |
| [0022](0022-glass-and-screen-capture.md) | Glass through ext-background-effect; screen capture through wlr-screencopy | Accepted |
| [0023](0023-fullscreen-vrr-nested.md) | Full screen, variable refresh, and the nested backend | Accepted |
| [0024](0024-boot-animation-and-utility-apps.md) | The boot animation and Kalpa's utility apps | Accepted |
| [0025](0025-kalpa-browser-on-the-mac.md) | Kalpa Browser on the Mac, and one browser core for both | Accepted |
| [0026](0026-window-buttons-on-the-left.md) | Window buttons on the left, and the third one is full screen | Accepted |
| [0027](0027-media-gstreamer-and-ffmpeg.md) | Media in Kalpa Browser: GStreamer with FFmpeg's decoders, every common format | Accepted |
| [0028](0028-passkeys.md) | Passkeys in Kalpa Browser | Accepted |
| [0029](0029-site-info-and-browser-icon.md) | The lock's site-info pop-up, and Kalpa Browser's icon | Accepted |
| [0030](0030-games.md) | Games, a library of installed games and Kalpa's own Chess | Accepted |
| 0031 | Mac disk images open in Files, through Anuvad and FUSE (kept with Anuvad, in its private repository) | Accepted |
| [0032](0032-go-toolchain.md) | Go as a Kalpa package | Accepted |
| [0033](0033-kalpa-browser-speed-and-memory.md) | Kalpa Browser's speed and memory on the Mac | Accepted |
| [0034](0034-kalpa-glass-and-app-icons.md) | Kalpa Glass, and an icon drawn for each of Kalpa's apps | Accepted |
| [0035](0035-second-look-geist-and-dock-settings.md) | The second look: Geist, one place for the window lights, and a dock you can set | Accepted |
| [0036](0036-game-mode.md) | Game Mode, one compositor with a switch, and kalpa-hw | Accepted |
| [0037](0037-kalpa-browser-look-menu-and-ad-blocking.md) | Kalpa Browser's new look, its own menu, and ad blocking | Accepted |
| [0038](0038-controller-stack.md) | The controller stack: kalpa-pad, and a library for a controller | Accepted |
| [0039](0039-easylist-and-ad-popups.md) | EasyList in Kalpa Browser, and no ad pop-ups | Accepted |
| [0040](0040-quick-access-overlay.md) | The Quick Access overlay, and settings that follow the game | Accepted |
| [0041](0041-characters-and-a-living-sky.md) | Kalpa's characters, and a sky that follows the time | Accepted |
| [0042](0042-refresh-rate-and-upscaling.md) | Refresh rate and upscaling in Game Mode | Accepted |
| [0043](0043-hdr-in-game-mode.md) | HDR in Game Mode | Accepted |
| [0044](0044-buttons-and-gyro-in-quick-access.md) | Buttons and gyro in the Quick Access overlay | Accepted |
| [0045](0045-steam-downloads-on-first-open.md) | Steam downloads the first time it is opened | Accepted |
| [0046](0046-kalpa-proton.md) | Kalpa Proton, our own build of the Windows layer | Accepted |
| [0047](0047-springs-reduced-motion-and-the-leaf.md) | Springs, Reduce motion, and the wish tree's leaf | Accepted |
| [0048](0048-kalpa-code.md) | Kalpa Code, a native code editor | Accepted |
| [0049](0049-windows-programs-in-kalpa.md) | Windows programs open like any other | Accepted |
| [0050](0050-wine-mono-and-gecko.md) | .NET and web pages in Windows programs | Accepted |
| [0051](0051-frame-pacing-explicit-sync-and-tearing.md) | Frame pacing, explicit sync and tearing | Accepted |
| [0052](0052-wifi-in-game-mode.md) | Wi-Fi in Game Mode, and an on-screen keyboard | Accepted |
| [0053](0053-kernel-crashes.md) | Kernel crashes: shown, saved and restarted | Proposed |
| [0054](0054-reports-and-automatic-updates.md) | Problem reports, and updates that install themselves | Proposed |
