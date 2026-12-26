# ADR-0038: The controller stack, kalpa-pad and a library for a controller

- Status: Accepted
- Date: 2026-12-26
- Builds on: ADR-0036 (Game Mode)

## Context

Phase 6B asks for the handhelds' built-in controls as standard devices, with back buttons and the
gyro as a mouse or a stick, and for a library that needs no mouse. The kernel (7.3.5) gets part of
the way, differently on each device:

| | Steam Deck | ROG Ally / Ally X | Legion Go |
|---|---|---|---|
| Gamepad | `hid-steam`, once its mouse mode is off | `xpad` / plain HID buttons, in an order of their own | `xpad` |
| Back buttons | On the gamepad | Keys on a keyboard, once the controller is told to send them | Only in a raw HID report |
| Home and quick-access buttons | On the gamepad | Keys on a keyboard | Only in the raw report |
| Gyro | An input device | The `bmi323` sensor | In the raw report, from the right controller |

## Decision

### A daemon makes one gamepad of it all

`kalpa-pad` (Rust, `gamemode/kalpa-pad`) takes the built-in devices for itself and creates an Xbox
Elite 2 pad, laid out as the kernel's `xpad` driver has it. Games know that pad, and it has four back
buttons. Rumble goes back to the real one. A udev rule hides the real pad from games, so that they
don't find two.

- **Other controllers aren't touched.** Games read those themselves.
- **It is its own daemon, not part of kalpa-hw.** It runs for every input report; a fault in it must
  not reach the fans, nor the other way round.
- **The gamepad outlives a short absence** (15 s) of the real one: the Ally's leaves the bus when the
  machine sleeps, and a game shouldn't notice.
- **It sleeps when nobody touches anything:** one wake-up a second, to look for new devices.

### The player's settings

`in.kalpa.Controller1`, for the `power` group, as kalpa-hw has it. Any button can be another button, a
key or a mouse button. The gyro is off, a mouse or the right stick; while a button is held (L2 at
first) or always. One default, and a profile per game that keeps what differs. The gyro's drift is
taken out whenever the device lies still.

### Two modes

The compositor tells it which (`kalpa-pad mode`). In Game Mode the controls are a gamepad. On the
desktop they are a mouse and the keys that matter most, because a handheld has neither; holding Menu
turns them into a gamepad there too, for a game in a window.

The home button opens the library, or goes back from it to the game. It and the quick-access button
never reach the game: they are the keys XF86Launch5 and XF86Launch6, which the compositor binds. The
second waits for the overlay.

### kalpa-library

A new app that Game Mode opens in place of Games. It shares Games' list of games. Any gamepad drives
it, built in or not, and so do a keyboard and a finger. It is dark with saffron (CLAUDE.md §5.4).

## What we took from elsewhere

The Legion Go's report layout and the commands for the Ally's back buttons aren't in the kernel. They
are facts about the hardware, checked against two open projects, InputPlumber (GPL-3.0) and Handheld
Daemon (LGPL-2.1). No code came from either.

## Consequences

- If `kalpa-pad` isn't running, games find no built-in gamepad.
- Steam talks to the Steam Deck's controller directly, and the kernel then takes the gamepad away. How
  the two share it belongs to the Steam work (Phase 6).
- The Legion Go S has other controllers: it gets a plain gamepad through the kernel and no more.
- Games that read motion sensors themselves don't get the gyro yet.
- A game's own profile is picked when it comes to the front: ADR-0040.

## To check on the real devices

None of this has met one. The likeliest to be wrong: the direction of the gyro's axes on the Ally and
the Legion Go (`invert` in the settings is the way out meanwhile), the Ally's back-button commands and
the Ally X's button order.
