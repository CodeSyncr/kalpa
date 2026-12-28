# ADR-0049: Windows programs open like any other

- Status: Accepted
- Date: 2026-12-28
- Phase: 6 (Run everything) and 6B (Game Mode)
- Builds on: ADR-0011 (verified `/usr`), ADR-0030 (the games library), ADR-0046 (Kalpa Proton)

## Context

Kalpa Proton runs a Windows program with one command, in a container of its own libraries. People don't
type commands: they double-click a file, or pick a game with a controller. The container also has to get
onto the computer somehow. It is 994 MB unpacked.

## Decision

1. **The container is part of the image**, in `/usr/lib/kalpa-proton`. It is checked, updated and rolled
   back with the rest of `/usr`, and works without the internet. `kalpa compose` makes it from its lock
   file, so an image can't have another one than the repo says. An image asks for it with `containers`.
2. **Handhelds have it.** The PC image gets it when it gets a desktop; today it is a console. Images for
   ARM don't: that waits for FEX.
3. **Files runs `.exe` and `.msi` files** with `kalpa-run`. It sets the program up first
   (`kalpa-run --prepare`) and says so, because the first start takes a while. PHASES.md planned
   "Open with Bottles" here; Bottles stays an app one can install.
   The set-up has no screen: Wine would stop there and offer to download .NET support.
4. **Game Mode's library and the Games app list Windows programs** under "Windows": those that were run
   from their own folder, and for an installer what it put into the Start menu or on the desktop. Nothing
   has to be added by hand.
5. **One name for a game everywhere**, `kalpa:<prefix>`, with the program's name after it if an installer
   made the prefix. Frame limit, refresh rate and buttons go by it.

## Consequences

- The handheld image grows, and so does each update that changes Wine or Mesa.
- Two copies of Mesa: the system's, and the pinned one games use. A new graphics card needs both.
- Any Windows program that was run is in the library, not only games.
- Programs that need .NET (Wine Mono) or show web pages (Wine Gecko) don't work yet: the container has
  neither. Some game launchers need them.
- A game that is moved to another folder is a new game to Kalpa, with new settings and saves.
