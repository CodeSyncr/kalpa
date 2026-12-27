# ADR-0045: Steam downloads the first time it is opened

- Status: Accepted
- Date: 2026-12-27
- Phase: 6 (Flatpak) and 6B (Game Mode)
- Builds on: ADR-0030 (the games library), ADR-0036, ADR-0038

## Context

People expect a games handheld to have Steam. Kalpa has nothing to install it
with yet, and Game Mode gives no sign that it could be there. Steam is closed
source and x86 only, and it updates itself. Whether Valve's licence lets an
image include it hasn't been checked.

## Decision

1. **A tile from the first start, and no Steam in the image.** Game Mode's
   library shows Steam, and Heroic for Epic and GOG, after the games. Pressing
   A downloads the app where it is, as an iPhone's home screen does: the tile
   is dimmed, a ring fills, and it lights up when the app is there. A pauses
   and resumes; there is one download at a time and the others wait.
2. **`kalpa-get` does the download**, not the library. It says what can be had
   and how far it is, a line at a time (`shell/src/getapps.rs`). The library
   shows what `kalpa-get list` lists and nothing else, so an image without it,
   or a processor Steam doesn't run on, has no tile that can't work.
3. **It installs Flatpaks from Flathub, for the user**, with libflatpak. Steam
   on Flathub is packaged by volunteers, not by Valve.
4. **Xbox** has no app for Linux. A tile that opens Xbox Cloud Gaming in Kalpa
   Browser waits until that is known to work there.

## Consequences

- The first download needs the internet, and somewhere to join a Wi-Fi network
  from inside Game Mode.
- Pausing stops `kalpa-get`. It must keep what it has downloaded, and carry on
  from there.
- Going to the desktop pauses a download. Playing a game doesn't.
- Kalpa has to package Flatpak and what it needs: OSTree, libarchive, GPGME,
  libcurl, json-glib and AppStream among them. Apps are for one user, so polkit
  isn't needed. The kernel needs 32-bit support for Steam, on x86_64.

## Not yet

- Steam itself, on an x86_64 PC. `kalpa-get` and Flatpak are built and tested for
  ARM, with Heroic from Flathub.
- A portal backend (xdg-desktop-portal), which apps use to open files.
- Removing an app from the library.
