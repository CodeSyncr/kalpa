# ADR-0034: Kalpa Glass, and an icon drawn for each of Kalpa's apps

- Status: Accepted (2026-12-24)
- Date: 2026-12-24
- Builds on: ADR-0022 (the compositor's blur), ADR-0029 (Kalpa Browser's icon)

## Context

The shell's panels already had the compositor's blur behind them (ADR-0022), but each one was a
single flat tint with a one-colour border. Apps were line glyphs on coloured squares in the dock
and the Kalpa Bar. Kalpa should feel as finished as the Mac and iOS: glass you can see the
light catch on, icons with real detail, and motion that answers the pointer.

The shell draws with Slint's software renderer, and two of its limits shape everything here.
It cannot rotate or scale an element, and it draws a border in one colour only, whatever
gradient it is given. Paths, though, can be filled and stroked with gradients, and drop shadows,
rounded clips and radial and conic gradients all work.

## Decision

### Kalpa Glass

**A glass panel is few layers**, from the bottom up:
- one soft shadow, wider for a floating panel than for a resting one;
- the compositor's blur, unchanged from ADR-0022;
- one flat tint;
- the panel's contents;
- a **rim**: a stroked path just inside the edge, brightest along the top, as light catches a
  pane of glass;
- a faint outline outside it, so the panel holds its edge on a pale wallpaper.

Restraint is the point. A first version stacked a second shadow, a gradient tint and a sheen
over the top, and the panels read as plastic rather than glass.

**There are three thicknesses.** Thin is for the menu bar, regular for the dock and the desktop
widgets, and thick for the Kalpa Bar and the control centre. Those two open over other glass,
and light glass on light glass loses its text.

- The pieces are in `shell/ui/common.slint`: `GlassPanel` (with `material` 0 to 2 and
  `elevation` 0 to 2), `GlassChip` for the frosted pills and tiles on top of glass, `Rim`,
  and `Keycap`.
- The colours are tokens in `shell/design-system/tokens.json` (`glass-*`, `rim-*`,
  `shadow-*`). `shell/design-system/gen.rs` turns them into the Slint global `Tokens`.
- The rim is a path, never a border, so it can be a gradient. The same goes for every other
  edge that changes colour along its length.
- The compositor still rounds the blur with 24 for the dock and 22 for everything else
  (ADR-0022). The panels use those radii, so the blur and the tint meet exactly.
- **The desktop widgets are glass now**: two glass rectangles, the clock card and the month card,
  read from the `Widgets` component's own layout. They are sent again when the month needs one
  week more or fewer.

The apps' own windows stay opaque. Only their shared controls were redone: buttons with a soft
top light and an inset rim, sidebar rows with a growing green marker, fields with a focus ring
that spreads, and cards with a whisper of shadow.

### The app icons

**Each of Kalpa's own apps has a drawing**, in `shell/ui/appicons.slint`, on a 100-unit grid
scaled to whatever size the icon is shown at. The drawings follow one set of rules, as the
Mac's do:

- **One bold symbol per tile**, filling about two thirds of it: a folder, a sparkle, a prompt,
  a bag, a controller, a bridge, a gear, four keys, a dial, a date, a trace, a chip, a stack of
  platters, two steps. Nothing that stops reading at the dock's 56 px.
- **A tile of smooth colour, lit from above**: two stops, lighter at the top, from Kalpa's
  palette (forest, saffron, clay, sky, sage) and its neutrals.
- **No gloss, no rim.** The tile rests on one soft shadow of its own, which deepens as the
  dock lifts it, and a hairline keeps the pale tiles' edges on pale glass. A press dims the
  tile at once and lets go gently, so the press is felt before the click.
- **Large type is tracked in.** Calendar's date is Inter Light with negative letter-spacing.
- **Two icons are live.** Clock shows the time and Calendar today's date and weekday. Each
  window has its own copy of the `IconTime` global, so kalpa-shell sets the dock's and the
  widgets' copy every second, and kalpa-launcher sets its own when it opens.
- **The browser's icon is ADR-0029's jharokha**, a sandstone arch open on a saffron sunrise on
  a deep green tile. Its points are taken from `browser/macos/icon.swift`, so the Mac and Kalpa
  show the same icon.
- **Each icon moves when the pointer is on it**, briefly and in a way that belongs to the app:
  the folder's sheet rises, the sparkle swells, the browser's sun rises, the Terminal's cursor
  blinks, Text writes on, the Store's bag lifts off its shadow, the gear turns a sixth, the
  equals key lights, a light crosses Setu's bridge and runs along Activity's trace, the chip's
  pins brighten, the disk's light flickers, the two steps spread. Motion settles without
  overshoot (a spring-like ease-out). Only a launch, which has momentum, bounces.
  Since nothing can rotate, the turning gear is a path whose teeth are recomputed from an
  angle (`IconPaths`). The few icons that need a clock run their `Timer` only while hovered,
  so an idle dock costs nothing.
- **Any other app** gets a gradient tile of its colour with its glyph or initial.

`DockItem` and `LaunchResult` carry the drawing's `kind`; `apps::own_tile` gives it for Kalpa's
own apps. The line glyphs in `shell/ui/icons.slint` stay for the apps' own toolbars and
sidebars. The cog among them was redrawn with eight proper teeth.

### Motion

Motion uses the token durations: `quick` (140 ms) for hovers, `glide` (220 ms) for selections,
`lift` (260 ms) for panels, `fade` (200 ms), and `spin` (900 ms) for the gears.

- **The dock** swells a little under the pointer. The tile under it grows by 10 px from the
  dock's floor and its neighbours by less, on a raised cosine a tile and a half wide that
  follows the pointer itself, so sweeping along the dock is continuous. The swell eases in as
  the pointer arrives and out as it leaves. At most 7.5 px of the 8 px gap is taken, so tiles
  never touch. A first version grew tiles in steps by index (14 px, and 6 px for neighbours),
  and it felt clumsy: the sizes lagged behind the pointer, and tiles pushed into each other
  and past the pill. A second had no magnification at all, and the dock felt dead. The dock
  has one plain frosted name tag. It fades in when the pointer comes onto the dock, then jumps
  from tile to tile with it. A press dims the tile. Only a launch hops it, once, landing with
  a bounce, while the tag steps aside; a click on a running app just brings it forward. Apps
  that are open but not pinned sit after a thin divider, and a running app has a small dot.
  An app that isn't installed yet keeps its full colour: its name tag says so.
- **The Kalpa Bar** slides down as it opens, and its selection glides from row to row.
- **The control centre** drops in. Its switches are round and its sound level is a capsule
  with a grip.
- **The menu bar** shows the battery's level, in clay at 20% and below, and green with a bolt
  while charging.

### The preview tool

**`tools/shell-preview` renders the shell's surfaces to PNG on the Mac**, with the same
software renderer, the same fonts (fetched by `fetch-fonts.sh` and checked against the font
recipes' sha256) and a blur close to the compositor's. Its clock is virtual, so any moment of
an animation can be rendered. With `--live` it opens the desktop in a window instead, in real
time, with the pointer and keyboard going to the surface under them. It lives outside `shell/` because the kalpa-shell recipe copies
all of `shell/` into its build. It is a development tool and is not shipped.

## Consequences

- The shell looks the same with and without a blurring compositor, only less frosted without.
- Motion showed up a compositor bug. Window shadows updated their shader uniforms on every
  frame, and that marks the whole shadow damaged, so every window was redrawn in full whenever
  anything moved, even a dock tile. In the VM, which renders with llvmpipe, the desktop ran at
  4 fps with two windows open and 35 fps with none, and the shell's motion showed as jumps. The
  shadow now updates only when its size, focus, fade or scale change, as the title bar already
  did (kalpa-compositor 0.2.0-8): 60 fps with three windows open while the dock swells.
- Icons are drawn, not loaded, so they are sharp at any scale and cost no files. A new app of
  Kalpa's own needs a drawing in `appicons.slint`, or it shows as a lettered tile.
- Installed apps' icons from their `.desktop` files are not drawn yet, so a third-party app is
  still a lettered tile. Loading their own images, on the same tile and shadow, comes
  later.
- The GTK and Qt themes generated from the tokens (Phase 5) should take the new glass and rim
  colours, so other toolkits' menus and pop-overs match.
- If Slint's software renderer gains rotation, the gears and the Clock's hands can turn as
  elements rather than as recomputed paths.
