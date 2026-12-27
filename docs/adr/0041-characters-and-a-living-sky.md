# ADR-0041: Kalpa's characters, and a sky that follows the time

**Status:** Accepted · 2026-12-26

## Context

The second look (ADR-0035) is calm and tidy, but nothing in it is Kalpa's own. The owner asked for
animated characters that stand for Kalpa.

The name gives them. A *kalpa* is one age of the world, from its dawn to its night, and the
*kalpavriksha* is the tree that grants wishes. The wallpaper already had hills and a sun.

## Decision

Three characters, drawn for Kalpa in `shell/ui/characters.slint` on the app icons' 100-unit grid:

| Character | Is | Does |
|---|---|---|
| Kalpa | A small wish tree | Stands on the hills; breathes, blinks, watches the pointer; waves and greets when clicked and at login; sleeps at night |
| Surya | The sun | Crosses the sky from 6:00 to 18:30, rising and setting behind the hills; yawns in the last hour and a half |
| Chandra | The moon, in a nightcap | Crosses it at night, asleep; opens one eye when the pointer comes near |

**Elsewhere:** Kalpa's face is in Ask Kalpa and Kalpa Search, where it thinks as you type. Kalpa
stands in empty folders in Files, and hops in Clock's alarm window until it is answered.
The dock, the window lights and the menu bar have no characters.

**The sky:** the wallpaper is painted for the hour (`friends::sky`): warm around sunrise and sunset,
a light lavender with stars at night. Night stays light so the menu bar's dark text is readable.
Sunrise and sunset are fixed times, not the real ones for the place.

**Cheap to run.** A shell surface is redrawn whole on every frame, so:
- each character has a small surface of its own (`kalpa-friend`, `kalpa-sky`), never the screen's;
- they move in gestures of a second or two and rest in between, when nothing is drawn;
- while a window is active they only blink;
- the wallpaper is painted again only when its colours change a step (`Sky`, in twelfths).

**Behind the hills:** Surya's surface is above the wallpaper, so it draws the hills at its place over
itself (`wallpaper::hills_at`), with the same sums as the wallpaper.

**The pointer:** `platform.rs` has `on_pointer`, which tells the shell where the pointer is over its own
surfaces. Over an app's window the shell cannot see it, and the characters look ahead.

**Settings ▸ Desktop & Dock ▸ Show characters** puts them away and brings back plain Dawn.

## Consequences

- `wallpaper::paint` takes a `Sky`; `Sky::PLAIN` is the wallpaper as it was.
- `src/friends.rs` has no Wayland in it, so `tools/shell-preview` shares it and runs its tests.
- Fixed with this: Calendar's days were all in one column. Its cells had a fixed width of 0, which
  is also the most they could have; they now have a preferred width of 0.
- Package: `kalpa-shell` 12.
