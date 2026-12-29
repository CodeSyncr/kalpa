# ADR-0051: Frame pacing, explicit sync and tearing

- Status: Accepted
- Date: 2026-12-29
- Builds on: ADR-0023 (full screen and VRR), ADR-0036 (Game Mode), ADR-0042 (refresh rate), ADR-0046 (Kalpa Proton)

## Context

Games present their frames through Vulkan, and its Wayland side wants three protocols that
kalpa-compositor didn't have:

- **`fifo-v1`**: every frame is shown, in order, one per refresh. Without it Mesa waits for frame
  callbacks, keeps one more frame in its queue, and a game that is out of sight stops.
- **`linux-drm-syncobj-v1`** (explicit sync): the app and the compositor tell each other when a buffer
  is drawn and when it is free. NVIDIA's driver has no other way, and flickers without it.
- **`tearing-control-v1`**: a game with vsync off may have its frame shown in the middle of a refresh.

## Decision

### fifo, tied to the frame limit

A game that uses fifo asks for no frame callbacks, and holding those back is how our frame limit works.
So the barrier is held back in the same place, by the same limiter. Barriers are cleared once a frame is
on its way to the screen. When none is (the app is covered, or showed the same picture again) a clock
clears them once per refresh, so that no app hangs and none runs flat out. Apps on another space or
minimised go on at that pace too.

### Explicit sync

Offered if the GPU's driver can wait on a sync point without blocking us (`syncobj_eventfd`). A frame that
isn't drawn yet waits by itself, and the rest of the screen goes on. The buffers a frame was drawn
from are given back when that frame is on screen. Smithay gives them back as soon as the app sends its
next one, when our GPU work may still be reading them.

### Tearing, for a full-screen window that asks

Only for the full-screen window in front, only if it asks, not on the lock screen, and only where the
driver says it can: on others the protocol isn't offered, so that a game doesn't list a mode that does
nothing. If the kernel refuses one flip (the pointer moved, the format changed), that frame waits for
the refresh as usual. `tearing = false` in `compositor.toml` turns it off.

### Our own copy of Smithay

Smithay 0.7.0 never asks the kernel for a tearing flip, and a compositor can't do it from outside. The
source is now in `compositor/vendor/smithay`, without its examples and benches (3.8 MB, MIT), with four
small changes listed in its `KALPA.md`: tearing flips, whether the last flip tore, whether a buffer uses
explicit sync, and a fix for games that make a second swapchain on one window.

Against it: we must carry the changes over when we update. For it: the alternative is a fork on a server of its
own, which hides the changes and has to stay up for Kalpa to build.

## Consequences

- With vsync off and tearing, the compositor draws as often as the game does. That is what the player
  asked for, and it costs power.
- The frame limit doesn't slow a game that has vsync off, as before.
- Mesa lists Vulkan's "immediate" mode only where the GPU can tear.

## Not yet

`commit-timing-v1` (frames for a given moment), a switch for tearing in Quick Access, and a toplevel icon.
