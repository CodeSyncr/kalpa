# ADR-0040: The Quick Access overlay, and settings that follow the game

- Status: Accepted
- Date: 2026-12-26
- Builds on: ADR-0036 (Game Mode), ADR-0038 (the controller stack)

## Context

Phase 6B asks for an overlay on the handheld's extra button with the power limit, a frame limit,
brightness, a performance readout and the battery. Gate 6B: a power change made there applies within
one second. The parts it sets were there already (kalpa-hw, the compositor's limiter); what was
missing is a way to reach them from inside a game, and anyone to say which game that is.

## Decision

### An app of its own, over the game

`kalpa-quick` (in `shell/`) is a layer surface on the overlay layer, like the control centre. The
compositor starts it on XF86Launch6 (kalpa-pad's quick-access button) and closes it on a second press,
a press outside it, or the library button. It isn't running the rest of the time, so it costs nothing
then. It shows only what the device can do: on a PC without kalpa-hw that is the frame limit and the
performance overlay.

### The pad is the overlay's while it is open

The overlay takes every gamepad for itself with evdev's `EVIOCGRAB`, built in or plugged in, and takes
the keyboard focus. The game hears nothing until it closes. It takes a pad only once nothing on it is
held: a game that never hears a stick let go would keep running that way.

The other way was a third mode in kalpa-pad. It would have covered only the built-in controls.

### The compositor knows the game

A window in Game Mode has an id: Proton's own (`steam_app_620` is `steam:620`), else the one the
library gave when it started it (`starting ID`, for the next new window within 90 s), else `app:` and
its app id. When another app has been in front for 0.3 s, the compositor runs `kalpa-hw game ID` and
`kalpa-pad game ID`; the library and the desktop are no game, and get the default settings. kalpa-hw
sends the game's frame limit back to the compositor.

"Settings for this game only" gives the running game its own power and frame limit in kalpa-hw,
starting from what is set now. Turning it off deletes them. Buttons and the gyro already keep a
profile per game (ADR-0038) but aren't in the overlay yet.

The frame limit now holds back only the game: not the library, nor windows on the desktop.

### The performance overlay

`kalpa-quick --hud`: off, the frame rate, or everything (power, temperature, fan, battery). The frame
rate is what the game draws, counted in the compositor from its new buffers, not what the screen
shows. It lasts until the next login and hides on the desktop.

### The command line between them

`kalpa-hw watch` prints everything as a line of JSON a second, and `kalpa-hw set` changes one thing.
The overlay uses those, not D-Bus, so the shell needs no D-Bus library.

### Brightness

In kalpa-hw, through `/sys/class/backlight`, on a scale that looks even to the eye (the square of the
percentage). Never fully dark. systemd already keeps it across a restart.

## Consequences

- A performance overlay on top of a game costs the direct path to the screen (ADR-0023) while it shows.
- A game that reads a pad through hidraw rather than evdev still hears it while the overlay is open.
  Steam Input does that with some pads: for the Steam work (Phase 6).
- With the gyro set to a mouse at all times, it still moves the pointer while the overlay is open.
- An app opened from outside the library, or a launcher that opens first, may take the id meant for
  the game. Its settings then go by that name; nothing else goes wrong.
- If kalpa-hw or kalpa-pad restarts during a game, it doesn't know the game until another app comes
  to the front.

## Not yet

Buttons and gyro, volume, and charge limit in the overlay.
