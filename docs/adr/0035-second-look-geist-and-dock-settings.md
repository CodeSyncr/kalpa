# ADR-0035: The second look: Geist, one place for the window lights, and a dock you can set

- Status: Accepted (2026-12-24)
- Date: 2026-12-24
- Builds on: ADR-0024 (Kalpa's own apps), ADR-0034 (Kalpa Glass and the app icons)

## Context

ADR-0034 gave Kalpa glass and drawn icons, but the desktop still felt home-made next to a Mac:
- **Type:** a serif clock and the old warm palette.
- **The dock:** chunky, with a hover that jumped from tile to tile and nothing to set.
- **Settings:** labels in capitals.
- **Window buttons:** each app placed its own, so close, minimise and full screen sat at a
  slightly different height in Files, Text and Settings. The compositor drew 22 px grey circles
  on other apps' title bars.

## Decision

### Type and colour

- **Geist** (Vercel, OFL-1.1) is the system typeface, with Geist Mono for code and figures. Both
  come from the new `font-geist` package, as variable fonts. Fontconfig prefers them for
  `sans-serif` and `monospace` (`60-kalpa-fonts.conf`), and the compositor uses Geist for window
  titles. Inter stays installed as a fallback, and Fraunces is no longer pulled in by the shell.
- **The palette is neutral porcelain:**
  - white surfaces, `#F5F5F3` behind grouped content and `#F0EFED` sidebars;
  - text `#1D1D1F`, secondary `#6E6E73`, tertiary `#A1A1A6`;
  - one green accent, `#1F7A55`.

  Settings' section tiles take a small set of system colours (`tile-blue`, `tile-green`, and so
  on). The Dawn wallpaper is unchanged.
- **Labels are in sentence case** everywhere. Group titles are 13 px semibold; sidebar headings
  are 11 px semibold in the tertiary colour.
- **Standard widgets use Slint's `cupertino-light` style.** Text's page is our own: a white
  `TextInput` on a `Flickable`, so it has no form-field frame.

### One place for the window lights

**Every window has the lights in the same place:**
- close, minimise and full screen;
- 12 px circles in red `#F45F58`, amber `#F7BD3F` and green `#33C25A`, 20 px apart;
- the first 18 px in from the left, centred on a 52 px toolbar or sidebar head;
- their marks show while the pointer is near them.

`WindowControls` in `common.slint` is now a fixed 52 × 12 element that apps place at
`x: 18px; y: 20px`, never inside a stretching layout. That was the cause of the misalignment.
`AppBar` does this for the utility apps; Files, Text, Settings, System Info, Disks and Shortcuts
place it themselves.

**The compositor's title bar for other apps** draws the same lights in its shader:
- the bar is 32 px with corners of 12 px;
- the first light is centred 24 px in, the next two follow 20 px apart;
- each light is hit-tested 4 px beyond its edge;
- in a window in the background the lights turn grey until the pointer reaches them.

### The dock

**The dock's size follows one number, the tile size,** which defaults to 52 px:
- gaps are 13.5% of it and padding is 15%;
- the pill's corners are concentric with the tiles' (`0.225 × tile + padding`);
- the pill sits 6 px above the screen's edge.

**Magnification works the Mac's way:**
- The tile under the pointer grows by up to `magnified − tile`, and its neighbours less.
- The falloff is a raised cosine reaching two tiles to each side.
- Tiles grow from the dock's floor and push their neighbours aside, so the pill widens with them.
- The pill moves left by the growth on the pointer's left, so the point under the pointer stays
  under it as the pointer moves.
- Only the two tiles on each side of the pointer's tile can grow. That keeps the sums in
  `before(i)` to five terms, which Slint can express without loops.
- The pointer is read from a touch area that does not move with the tiles, so the layout never
  feeds back into it.

**Auto-hide** sinks the dock below the edge 350 ms after the pointer leaves, and brings it back
when the pointer touches the bottom 2 px. While hidden, the dock keeps no room at the screen's edge.

**What the dock tells the shell:** `kalpa-shell` reads the dock's pill and input rectangles and
its exclusive zone every frame:
- `platform.rs` has a per-surface `ShapeFn` (input region and exclusive zone);
- glass rectangles are re-checked before every frame;
- either change is sent with the next commit.

So the compositor's blur and the area that takes the pointer follow the pill as it grows and
hides.

**Right-clicking the dock** opens Settings ▸ Desktop & Dock.

### Desktop & Dock settings

Settings has a new section, Desktop & Dock, written to `~/.config/kalpa/shell.json` (`prefs.rs`):
- **Size:** 36–80 px.
- **Magnification:** on or off, and the magnified size, up to 128 px.
- **Auto-hide.**
- **Launch hop:** whether a tile hops when its app opens.
- **Indicators:** dots under open apps.
- **Widgets:** whether the desktop widgets show.

Switches save at once and sliders save when let go. The shell checks the file's modification
time every second and applies changes without restarting.

**Settings itself looks like System Settings:**
- a search field over the sidebar;
- each section on a small coloured tile;
- rows on white cards that can be a value, a switch or a slider.

### The rest of the desktop

- **Menu bar:** Kalpa's mark in the text colour, 13 px type and quieter status items.
- **Widgets:**
  - a clock card: the weekday in the accent, a light 50 px time and an analogue face with
    numerals and an orange second hand;
  - a month card with today in the accent;
  - Ask Kalpa as a light glass bar, in place of the green slab.
- **Kalpa Bar:** a Spotlight-like panel, 720 px wide, with a 22 px light field, 44 px rows and the
  selection in the accent. The key hints and the footer are gone.

## Consequences

- Apps that place `WindowControls` must use the fixed position above. A layout that stretches
  it brings the misalignment back.
- The dock's surface is wider than its pill, to leave room for magnification. Its input region,
  not its surface, decides where it takes the pointer.
- Window titles need `font-geist`, which the compositor now pulls in, with Inter as a fallback.
- Packages: `font-geist` 1.10.0-1 (new), `kalpa-session` 3, `kalpa-compositor` 9,
  `kalpa-shell` 11.
