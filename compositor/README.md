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
| `src/config.rs` | `compositor.toml`: scale, autostart, keyboard, bindings |

The packaged build is `recipes/desktop/kalpa-compositor`.
