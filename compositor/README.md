# kalpa-compositor

Kalpa's Wayland compositor: Rust, on Smithay. Phase 4. A preview is running now (ADR-0018).
`docs/desktop-preview.md` says how to try it.

| File | What it does |
|---|---|
| `src/backend.rs` | DRM/KMS + GBM + libinput through libseat, GLES rendering, the frame loop |
| `src/render.rs` | What goes on screen, in order: layers, windows (with their decorations), the cursor; the open animation |
| `src/deco.rs` | Server-side decorations: SDF shaders for shadows, title bars, buttons and rounded corners |
| `src/boot.rs` | The boot screen: the logo on black where the kernel left it, then a fade into the desktop (ADR-0019) |
| `assets/boot-logo.a8` | The logo's pixels, made by `tools/brand/bootlogo.swift` |
| `src/input.rs` | Key bindings, pointer, title bars, buttons, resize edges, Super+drag |
| `src/grabs.rs` | Interactive move and resize |
| `src/handlers.rs` | Wayland protocol handlers |
| `src/foreign.rs` | wlr-foreign-toplevel, for the dock and menu bar |
| `src/ghost.rs` | The close and minimise animations: a snapshot of the window that shrinks and fades, or slides to the dock |
| `src/blur.rs` | Glass: ext-background-effect-v1 and the dual Kawase blur behind it (ADR-0022) |
| `src/screencopy.rs` | wlr-screencopy, for screenshot and recording tools (ADR-0022) |
| `src/game.rs` | Game Mode, and the socket that controls it (ADR-0036) |
| `src/limiter.rs` | The frame limit for games |
| `src/pacing.rs` | When an app's next frame may come: fifo-v1 and explicit sync (ADR-0051) |
| `src/tearing.rs` | Frames that don't wait for the refresh (ADR-0051) |
| `src/upscale.rs` | Upscaling for games: FSR 1 and whole pixels (ADR-0042) |
| `src/colour.rs` | The colour-management protocol, and converting HDR and SDR pictures (ADR-0043) |
| `src/hdr.rs` | A screen's HDR: its EDID, and the switch (ADR-0043) |
| `src/nested.rs` | `--nested`: the compositor in a window of another session, for development (ADR-0023) |
| `src/config.rs` | `compositor.toml`: scale, autostart, keyboard, bindings |

`vendor/smithay` is Smithay 0.7.0 with a few changes of ours, listed in its `KALPA.md`.

The packaged build is `recipes/desktop/kalpa-compositor`.
