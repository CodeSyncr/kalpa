# ADR-0036: Game Mode, one compositor with a switch, and kalpa-hw

- Status: Accepted
- Date: 2026-12-26
- Builds on: ADR-0023 (full screen and VRR), ADR-0030 (Games)

## Context

Phase 6B asks for a controller-first Game Mode on the Steam Deck, ROG Ally / Ally X and Legion Go,
with a frame limit, power limits and per-game profiles. "Switch to Desktop" must not lose the
running game.

SteamOS runs Game Mode as a session of its own, on a compositor of its own (gamescope). A Wayland
client can't move from one compositor to another, so with two of them the running game would have
to close. Our rules also keep other compositors' code out of Kalpa (CLAUDE.md §3).

## Decision

### Game Mode is a mode of kalpa-compositor

PHASES.md calls it a "sibling mode". We make it a switch in the running compositor:

- **On:** every app's main window is full screen and stays so. The menu bar and the dock aren't
  drawn and take no input. Minimise, snapping and spaces do nothing. When no app is open, the
  library starts (`game_library`, `kalpa-library`, ADR-0038).
- **Off:** windows go back to where they were, and nothing restarts. Turning it on again brings
  back the app that was in front.
- A library that can't stay open (three starts in a minute) sends the session to the desktop, so a
  broken one never leaves a black screen.

`--game-mode` starts in it, `Super+Shift+G` switches, and handhelds log in to
`kalpa-session --game-mode`. The overlay and scripts use a datagram socket in `$XDG_RUNTIME_DIR`
(`kalpa-compositor --ctl "mode desktop"`, `"fps 40"`, `"status"`). Only the user can reach it.

### The frame limit holds back frame callbacks

A vsynced app draws its next frame when the compositor sends its frame callback. Sending fewer slows
the game itself, so the GPU rests; dropping finished frames would save nothing. The schedule
averages out to the limit exactly. An app that ignores vsync isn't slowed.

On a fixed 60 Hz screen, 40 fps alternates one and two refreshes per frame. Even pacing needs VRR or
a 40 / 120 Hz mode; switching the refresh rate to suit the limit comes with the pacing work below.

### kalpa-hw: a root daemon on the system bus

`in.kalpa.Hardware1` owns the power limit, fan curve, charge limit, energy preference and lights,
with a default profile and one per game. Members of the `power` group may call it, the group that may
already restart the machine. It uses only mainline drivers, as they are in our kernel (7.3.5):

| | ROG Ally / Ally X | Legion Go | Steam Deck |
|---|---|---|---|
| Power limit | `asus-armoury` | `lenovo-wmi-other`, in the `custom` profile | amdgpu's caps, 3 to 15 W |
| Fan curve | `asus_custom_fan_curve` | None: the driver takes a fixed speed | None in mainline |
| Charge limit | Yes | None found | None in mainline |
| Stick lights | None found | Yes | No lights |

What a device can't do is left out of `Capabilities`; the overlay hides it.

- **The boosts follow the slider.** The slow and fast limits are set to the sustained one, or as near
  as the firmware goes (15 W on the Ally on battery), so "15 W" draws about 15 W.
- **Settings are applied again** after a sleep and when the charger goes in or out: firmware resets
  them, and the Ally's range changes with the charger.
- **Fan curves have a floor:** 40% from 80 °C and 70% from 90 °C.

### One x86_64 kernel

`kernel/handheld.config` goes into the PC kernel, as modules. `images/handheld.toml` differs from
`pc.toml` in its packages and profile only.

## Consequences

- Game Mode is on every Kalpa, so it can be built and tested without a handheld.
- The game and the desktop share one process: a compositor crash takes both. That is so today.
- The Steam Deck's fan and charge limit would need Valve's out-of-tree driver: a later decision.

## Left for later in Phase 6B

1. The controller stack: back buttons, gyro as mouse or stick, and a library made for a controller
   (ADR-0038).
2. The Quick Access overlay.
3. Refresh rate switching, FSR and integer upscaling, a resolution per game, HDR.
4. Steam. It needs Phase 6 (Flatpak, Proton), which isn't built.
5. Every row of Gate 6B: they all need the real devices.
