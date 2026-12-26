# ADR-0042: Refresh rate and upscaling in Game Mode

- Status: Accepted
- Date: 2026-12-26
- Builds on: ADR-0023 (full screen and VRR), ADR-0036 (Game Mode), ADR-0040 (Quick Access)

## Context

A 40 fps limit on a 60 Hz screen shows frames for one refresh, then two: it stutters though the game
is steady. And a handheld's GPU often can't fill its own screen at a good rate. Phase 6B asks for
refresh switching (120, 60, 40 Hz), integer and FSR upscaling, and a resolution per game.

## Decision

### The refresh rate follows the frame limit

With a game in front, the compositor picks the slowest mode, of the screen's usual size, that the
limit divides evenly: on a 60/120 Hz screen, 60 for a limit of 30 or 60, and 120 for 40. If none does,
the fastest. No mode under 39 Hz: the pointer and the overlay would move in jumps. Without a limit,
and for the library and the desktop, the usual mode. The player can fix a rate instead.

The switch waits 0.6 s, so that stepping through the limits doesn't blink at each one.

**Only modes the screen itself offers.** Some handheld screens run at rates they don't list, and other
systems make up timings for them. A wrong timing can leave the screen black, and we have no device to
try one on. So on a screen that lists 60 Hz alone, 40 fps stays uneven unless it has variable refresh.

### The game draws less, the compositor enlarges it

`height` asks the game in front for a smaller window, in the screen's shape. A window smaller than the
screen is then drawn across it, and the pointer is mapped back. This also fills the screen with games
that open small by themselves. What isn't the screen's shape gets black beside it.

Three ways to fill it:

| | How | Cost |
|---|---|---|
| Smooth (usual) | The GPU's own filter, or the screen's scaler | Least |
| Sharp | FSR 1: edge-adaptive upsampling, then sharpening | Two passes over the screen |
| Whole pixels | Each pixel 2 × 2, 3 × 3, …, in the middle | Little |

FSR 1 is AMD's, under the MIT licence; ours is a port of its two shaders to OpenGL ES 2, with the
notice in `compositor/src/upscale.rs`. FSR 2 and later need motion data from inside the game.

A game that already has the screen's size is drawn as before, so it can still go straight to the screen.

### Kept with the game

kalpa-hw stores the three with the frame limit, in the default profile or the game's own, and the
overlay has a row for each. The library names a game to the daemons before starting it, so its
first window opens at its own size.

## Consequences

- Sharp and whole pixels rule out the direct path to the screen (ADR-0023).
- A game may ignore the size it is asked for, as many do that have a resolution of their own in their
  settings. If that is smaller than the screen, it is still enlarged.
- Changing the mode may blink on some screens.
- A window that closes in Game Mode does so at once, without its animation.

## Not yet

Rates a screen doesn't list, and FSR's strength as a setting. HDR is ADR-0043.
