# kalpa-shell

The desktop shell: Rust + Slint on wlr-layer-shell. Phase 5. A preview is running now (ADR-0018).
`docs/desktop-preview.md` says how to try it.

- `kalpa-shell` draws the Dawn wallpaper, the menu bar, the dock and the desktop widgets.
- `kalpa-launcher` is the Kalpa Bar (Super+Space or Option+Space): it finds apps and works out sums.
- `kalpa-control` is the control centre under the menu bar's toggles button: network, Bluetooth, sound,
  Restart and Shut down.
- `kalpa-files`, `kalpa-text` and `kalpa-settings` are Kalpa's own Files, Text and Settings apps:
  ordinary windows through Slint's winit backend, built from the same components and tokens.
- The look is ADR-0035: Geist, a neutral palette, the window lights in one place in every window,
  and a dock whose size, magnification and hiding are set in Settings ▸ Desktop & Dock.

| Path | What it is |
|---|---|
| `design-system/tokens.json` | Colours (the Kalpa Glass materials among them), radii, type and motion |
| `design-system/gen.rs` | Turns the tokens into the Slint global `Tokens`, for `build.rs` and for `tools/shell-preview` |
| `ui/main.slint`, `ui/icons.slint` | The shell's components and Kalpa's line icons |
| `ui/appicons.slint` | Kalpa's app icons: a drawing for each of its own apps, each with its own hover motion (ADR-0034) |
| `ui/common.slint` | Pieces the shell and the apps share: Kalpa Glass (`GlassPanel`, `GlassChip`, `Rim`), buttons, keycaps, sidebar rows, cards, fields, a slider, the window lights (`WindowControls`, always at x 18, y 20) and the toolbar drag area |
| `ui/control.slint`, `ui/files.slint`, `ui/text.slint`, `ui/settings.slint` | The control centre and the apps |
| `src/platform.rs` | A Slint platform whose windows are layer surfaces (software renderer into shared memory); a surface's glass, input region and reserved edge can follow it frame by frame |
| `src/prefs.rs` | Settings ▸ Desktop & Dock: `~/.config/kalpa/shell.json`, which kalpa-shell applies as it changes |
| `ui/motion.slint` | `Spring`, and the Reduce motion switch (ADR-0047) |
| `ui/characters.slint`, `src/friends.rs` | Kalpa, Surya and Chandra, and where they are by the time of day (ADR-0041) |
| `src/toplevels.rs` | The open windows, from wlr-foreign-toplevel |
| `src/wallpaper.rs` | Dawn, drawn procedurally at any size |
| `src/apps.rs` | Installed apps, from `.desktop` files |
| `src/chrome.rs` | The apps' own window chrome: moving, maximising and minimising through the compositor (ADR-0019) |
| `src/popup.rs` | One popup at a time, and a second click on its button closes it |
| `src/sysinfo.rs` | What the control centre and Settings show about the machine, and power requests |

`tools/shell-preview` renders these surfaces to PNG on a Mac, without a VM, to check a change to the
look before building Kalpa.

Still to come in Phase 5: notifications, overview, lock screen and greeter, the rest of Settings,
plus GTK and Qt themes generated from the tokens.
