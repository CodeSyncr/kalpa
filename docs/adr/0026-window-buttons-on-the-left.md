# ADR-0026: Window buttons on the left, and the third one is full screen

- Status: Accepted
- Date: 2026-12-18
- Changes: ADR-0019 (where the buttons sit), ADR-0023 (how to reach full screen)

## Context

Kalpa's title bars put minimize, maximize and close on the right, and the only ways into full
screen were an app asking for it or the browser's F11. Kalpa's look follows the Mac more than
Windows or GNOME, and people coming from a Mac expect the buttons on the left and a button for full
screen.

## Decision

**The buttons sit on the left, in the order close, minimize, full screen.** They keep Kalpa's own
look (26 px round buttons in the apps, 22 px in the compositor's bar and the browser, close turning
clay under the pointer). They do not take the Mac's red, yellow and green. The full-screen glyph is
two wedges in opposite corners.

- **Compositor title bars** (`compositor/src/deco.rs`): `button_x` places close, then minimize,
  then full screen from the left edge. The title is centred, kept clear of the buttons, and starts
  after them when the window is too narrow to centre it.
- **Kalpa's apps** (`WindowControls` in `shell/ui/common.slint`): at the top of the sidebar in
  Files, Settings, System Information, Disks and Shortcuts, and first in the toolbar in the apps
  without a sidebar (`AppBar`, Text).
- **Kalpa Browser**: at the left end of the tab strip, before the tabs.

**The third button is full screen, not maximize.** The window covers its whole screen, over the
menu bar and the dock, as in ADR-0023. Pressing it again, or Ctrl + Super + F, leaves full screen.
A double-click on a title bar or toolbar still maximizes, and in full screen it leaves full screen.
The apps get a separate `win-fullscreen` callback for this. `win-maximize` stays the double-click.

**Getting out of full screen.** A full-screen window under the compositor's title bar loses the
bar. Pointing at the top edge of the screen slides the bar down over the window (180 ms). It stays
while the pointer is on it and goes when the pointer moves 8 px below it. Kalpa's apps and the
browser draw their own buttons, so they keep them in full screen. A page's own full screen (a
video) still hides the browser's bars.

## Consequences

- Ctrl + Super + F is a new default binding, and `fullscreen` is an action name in
  `shortcuts.toml`.
- In the QEMU window on a Mac, macOS may take Ctrl + Cmd + F for its own full screen before Kalpa
  sees it. The button works there.
- GTK and Qt apps that draw their own title bars keep their own button layout. Kalpa does not yet
  tell them which side to use; that needs a settings portal (Phase 6).
- The compositor draws its title bar only for Wayland apps that ask for one through xdg-decoration,
  and for X11 windows that don't draw their own. An app without xdg-decoration, such as GTK, draws
  its own. Until 2026-12-21 every Wayland window got the compositor's bar by default, so GTK apps
  had two. Gate 4 now checks which bar each app has.
