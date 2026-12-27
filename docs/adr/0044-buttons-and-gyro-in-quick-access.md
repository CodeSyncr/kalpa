# ADR-0044: Buttons and gyro in the Quick Access overlay

- Status: Accepted
- Date: 2026-12-27
- Builds on: ADR-0038 (the controller stack), ADR-0040 (the Quick Access overlay)

## Context

kalpa-pad can make any button another button, a key or a mouse button, and the gyro a mouse or a
stick, for every game or one. The only way to say so was D-Bus. Phase 6B wants it in reach of a player
with nothing but the handheld in their hands.

## Decision

### Pages in the overlay

The overlay's last row, "Buttons and gyro", opens a page of its own; B goes back a page, and from the
first one to the game. The row is there only when the device has built-in controls. The page has the
gyro (off, mouse or right stick; when it works; its speed; which way), the back buttons, a page with
the buttons every pad has, a row that makes them all usual again, and a switch for this game only.
A button opens a list of what it can do, and left and right skip from group to group in it.

### In Kalpa's own screens every button does its usual job

A player may make A something else, or give the D-pad to the keyboard. With that in force in the
overlay, they could not undo it. So while the overlay is open, and in Game Mode's library, kalpa-pad
leaves out the changes and the gyro. A button held while that changes stays silent until it is let go:
the B that closes the overlay is no press in the game.

The overlay asks for it through `kalpa-pad watch`, which ends when the overlay does, however it ends.
The daemon also forgets it after three seconds unless told again. A crash can't leave a game without
the player's buttons.

### Two "per game" switches

One for power and picture (kalpa-hw), one for buttons and gyro (kalpa-pad). Wanting other buttons in
one game is no reason to give it a power limit of its own, and the daemons keep them apart anyway.

## Consequences

- If kalpa-pad doesn't know which game runs, the player's changes don't apply. It knows within a
  second of a game's coming to the front (ADR-0040).
- The list of what a button can do is in the overlay as well as in kalpa-pad; a test compares them.
- The gyro can't be tried out while its page is open.

## Not yet

Volume and the charge limit in the overlay; the trigger's own remapping; chords.
