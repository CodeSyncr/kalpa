# shell-preview

Renders kalpa-shell's surfaces to PNG on the Mac, with no VM. It uses the same Slint software
renderer and the same fonts as the shell, over the Dawn wallpaper, and blurs behind glass about as
the compositor does (ADR-0022, ADR-0034, ADR-0035). Its clock is virtual, so an animation can be captured
frame by frame.

```sh
./fetch-fonts.sh                       # once: Geist, Inter, Fraunces, JetBrains Mono, Noto Sans Devanagari
cargo run --release -- out             # every scene into out/
cargo run --release -- out --scale 2   # at 2x, for a close look
cargo run --release -- out --only dock
cargo run --release -- --live          # a window to use, in real time
```

**`--live`** opens the desktop in a window on the Mac: the menu bar, widgets and dock, with your
time, time zone and battery. Point at the dock and click its tiles. Option+Space, the menu bar's
search button or Ask Kalpa opens the Kalpa Bar (type an app's name or a sum, ↑↓ and Return, Esc).
The menu bar's toggles button opens the control centre. Apps don't open, since this is only the
shell. `LIVE_SELFTEST=1` runs a scripted tour of those steps and quits.

`fetch-fonts.sh` checks each download against the sha256 in its font recipe.

| Scene | What it shows |
|---|---|
| `icons` | Every app icon at 128, 56 (the dock) and 36 px (the Kalpa Bar) |
| `icons-hover` | Each icon's hover motion, a row per moment, then back at rest |
| `desktop` | Menu bar, widgets and dock over the wallpaper |
| `launcher` | The Kalpa Bar, open |
| `control` | The control centre, open |
| `dock` | The dock as the pointer comes onto it and sweeps along (the tiles magnify and part), clicks a tile and leaves |
| `settings` | Settings' Desktop & Dock pane: the sidebar's tiles, switches and sliders |
| `apps` | Files and Text, to check the window lights and toolbars |
| `characters` | Kalpa, Surya and Chandra through their motions, and the desktop at dawn, noon, dusk and night |
| `calendar` | Calendar on December 2026, to check its grid of days |

The shell's own files are compiled straight from `shell/ui` and `shell/design-system`. A scene
places each surface as kalpa-shell, kalpa-launcher and kalpa-control place theirs, so if one of
those moves a surface, `src/scenes.rs` needs the same change.

This tool sits outside `shell/` because the kalpa-shell recipe copies all of `shell/` into its
build. It is for development only and is not part of Kalpa.
