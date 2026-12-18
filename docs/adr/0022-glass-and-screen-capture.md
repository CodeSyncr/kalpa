# ADR-0022: Glass through ext-background-effect; screen capture through wlr-screencopy

- Status: Accepted
- Date: 2026-12-15

## Glass (blur)

Kalpa Dawn's panels are glass: translucent, with what is behind them blurred (dual Kawase) and a
little more saturated. The compositor does the blur; the client says where, with
**ext-background-effect-v1** (wayland-protocols staging): a blur region per surface,
double-buffered and applied on commit. It is the standard protocol for this, so GTK, Qt and other
toolkits can use the same request when they add it, and the shell needs nothing private.

The protocol carries rectangles only, no corner radius. The compositor rounds each rectangle with
Kalpa Dawn's radii: 24 for the dock (`kalpa-dock`), 22 for every other panel, never more than half
the rectangle's width or height, and square where a corner meets the edge of the screen (the menu
bar). A region made of thin strips keeps its own shape. This puts one piece of the design system in
the compositor; the alternative, a private protocol with a radius, would need its own bindings in
every client for one number.

How it is drawn:

- The glass element sits right behind its surface in the output's element list. What is behind it
  (the elements further back, over the glass plus 64 pixels around it) is drawn into an offscreen
  texture, halved four times and brought back up to half size with the dual Kawase shaders, then
  drawn clipped to the rounded rectangle. The client draws its own tint on top.
- The blur is redone only when something under the glass changed: each glass rectangle keeps the
  id, commit counter and place of every element it saw.
- A surface may have up to 8 glass rectangles, kept inside the surface.
- Layer surfaces (the shell) get glass now; windows can follow when an app asks for it.

The shell's menu bar, dock, launcher and control centre ask for glass and use the `glass` token as
their fill; without a compositor that blurs, the same fill is still readable.

## Screen capture

Screenshot and recording tools use **wlr-screencopy-unstable-v1** (grim, wf-recorder, OBS's
wlroots capture). Each copy draws the output again offscreen from the same elements as the screen,
so it matches what is shown (the lock screen while locked) and the client chooses whether the pointer
is in it. `copy_with_damage` waits for the output's next frame that changed something. Only wl_shm
buffers (XRGB8888); copies into dma-bufs can come later.

Every client may capture for now. Sandboxed apps arrive with Flatpak in Phase 6; they will capture
through the screenshot and screencast portal, which asks the user, and the compositor will hide this
global from them (security-context-v1). Gate 4 checks capture with grim against QEMU's own
screendump.
