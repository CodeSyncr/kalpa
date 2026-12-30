# ADR-0052: Wi-Fi in Game Mode, and an on-screen keyboard

- Status: Accepted
- Date: 2026-12-29
- Phase: 6B (Game Mode)
- Builds on: ADR-0036, ADR-0038 (controllers), ADR-0045 (downloads need a network)

## Context

A handheld has no keyboard, and Steam can't download until it is online. Joining a network took `iwctl`,
a USB keyboard and an account that iwd allows. Kalpa had no Wi-Fi screen and no on-screen keyboard.

## Decision

1. **A Wi-Fi screen in the library**: Menu ▸ Wi-Fi, and by itself when a download needs a network and
   there is none. The library's corner shows how strong the network is.
2. **iwd stays in charge.** It finds networks, joins them, keeps the passwords (readable by root only)
   and joins known ones by itself. We keep no copy.
3. **`kalpa-wifi` speaks to iwd**, not the library, as `kalpa-get` does for downloads: lines of JSON each
   way. A password goes through its input, because everyone can read a command line. Neither program
   prints it, and iwd gets it only for the network it was typed for.
4. **Who may**: members of `netdev`, the group iwd's own D-Bus policy asks for. `kalpa-gamemode` makes the
   group; whatever creates accounts puts the device's owner in it.
5. **The on-screen keyboard is a part of its own** (`shell/src/keyboard.rs`, `shell/ui/keyboard.slint`), for
   other screens to use. It types every character a Wi-Fi password may have. It isn't an input method:
   it doesn't type into other apps.
6. **For tests, a pretend radio** (`mac80211_hwsim`) is in the kernel package, as `hci_vhci` is for
   Bluetooth. Nothing loads it but a test. iwd itself can be the access point on a second one.

## Consequences

- X and Y are steps in Kalpa's own screens now (`Nav::X`, `Nav::Y`), beside A, B and Menu.
- The list is refreshed only while it is on screen: looking for networks slows the one in use.
- `kalpa-wifi` runs as long as the library does.

## Tested

In the ARM Game Mode VM on 2026-12-30, with one pretend radio joining two others that iwd ran as WPA2
access points, all by gamepad buttons: a wrong password refused, the right one joined with an address by
DHCP, a change of network, forgetting one, the screen opening for a download, and joining by itself after a
restart. The passwords typed were in neither the journal nor any process's command line or environment.
Not tested: a real Wi-Fi card, WPA3, open networks.

## Not yet

- Work and school networks (802.1X) and hidden ones. The screen says so for the first.
- Pages that hotels and cafés show before they let you online.
- Turning Wi-Fi off, and Wi-Fi in the desktop's Settings and control centre. Both can use `kalpa-wifi`.
- WEP: iwd doesn't have it, and it protects nothing.
- Typing into games and other apps with the on-screen keyboard.
