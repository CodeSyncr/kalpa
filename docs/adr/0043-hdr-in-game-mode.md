# ADR-0043: HDR in Game Mode

- Status: Accepted
- Date: 2026-12-26
- Builds on: ADR-0023 (full screen and VRR), ADR-0036 (Game Mode), ADR-0042 (Refresh rate and upscaling)

## Context

Phase 6B asks for HDR where the screen has it. HDR needs an agreement in three places: the game says
what its colours mean, the compositor keeps or converts them, and the screen is told what it is sent.
Get one wrong and the picture is grey, or white shines at full power. Smithay has nothing for it yet.

## Decision

### The screen is in HDR only while an HDR game is in front

Everything else Kalpa shows is ordinary (SDR), and most games are. So the screen stays in its usual mode
until the game in front, in Game Mode, shows an HDR picture, and goes back for the library, the
desktop, the lock screen and SDR games. The other way, HDR all the time as consoles do, would
convert every frame and change how the desktop looks on each screen that does HDR badly.

Entering means ten bits per colour, BT.2020, the PQ curve, and the game's own metadata (how bright it
gets), or the screen's if the game gives none. If any step fails, the screen goes back and that screen is
not tried again until it is plugged in anew.

A screen counts if its EDID lists PQ and BT.2020 as RGB, and the driver has both connector properties.

### Games say so through the Wayland protocol

`wp_color_manager_v1`, which Mesa's Vulkan driver speaks for games. We take HDR10 (PQ with BT.2020)
and Windows' scRGB, and tell apps that the screen prefers HDR only while it could be shown. ICC
profiles and custom curves are left out, and we say so in the protocol.

### Each picture is converted at most once

- An HDR10 game on an HDR screen is not touched, so it can still go straight to the screen.
- scRGB becomes PQ in the GPU.
- Whatever is in front of the game (pointer, Quick Access, performance overlay) is drawn as usual into a
  layer of its own, and that layer is converted. White there is 203 cd/m² (ITU-R BT.2408).
- An HDR picture on an SDR screen, in a window, or in a screenshot is brought down: ordinary brightness
  is kept and what is brighter shares the top quarter.
- FSR works on the PQ picture, in ten bits.

### On by default, and kept with the game

`hdr on|off` in the compositor and kalpa-hw, in the default profile or the game's own. The overlay has a
row for it on screens that have HDR.

## Consequences

- The screen may go black for a moment as a game enters or leaves HDR, and for one refresh the mode and
  the picture may not match.
- **X11 games get no HDR**: X11 can't say what colours mean. Windows games run through Proton are X11
  ones unless Proton's Wayland driver is turned on. That choice comes with Steam (Phase 6).
- With HDR on, glass in overlays has no blur behind it.
- A panel that has HDR but doesn't list it in its EDID stays in SDR.

## Not yet

HDR on the desktop, a brightness setting for SDR in HDR, HDR screenshots, ICC profiles.
