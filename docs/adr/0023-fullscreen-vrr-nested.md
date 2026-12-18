# ADR-0023: Full screen, variable refresh, and the nested backend

- Status: Accepted
- Date: 2026-12-15

## Full screen

A window that asks for full screen (xdg_toplevel `set_fullscreen`, or `_NET_WM_STATE_FULLSCREEN`
from an X11 app) covers its whole output: no title bar, no rounded corners, no shadow, and above the
menu bar and the dock. The compositor remembers its rectangle and snap zone and puts it back when it
leaves full screen. A window that asks before it first shows goes full screen when it shows.

Only the window on top of its output's stack covers the shell. Switch to another window and the
menu bar and dock come back; switch back and they go again. A full-screen window is drawn as its
bare surface, so when it is opaque and covers the output the DRM compositor can scan its buffer out
directly, without a copy.

## Variable refresh

VRR is on while a full-screen window is on top of an output whose connector supports it without a
modeset, and off otherwise. Games and video get frames at their own pace; the desktop keeps a fixed
refresh, because panels can flicker at low refresh rates with mostly static content. A setting to
force it on or off can come with the settings app.

## `kalpa-compositor --nested`

For development, the compositor also runs in a window of another Wayland or X11 session (Smithay's
winit backend): the same state, protocols, effects and input as on hardware, with one output the
size of the window, no seat, and no DRM. It runs inside Kalpa's own session too. Protocol logging is
`--protocol-log` (`WAYLAND_DEBUG=server`); the frame-timing overlay is Super+Shift+T.
