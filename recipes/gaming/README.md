# @gaming

What a gaming handheld adds to `@desktop` (ADR-0036):

- `kalpa-hw`, our own code (`gamemode/kalpa-hw`): power limit, fans, charge limit, lights, per-game profiles;
- `kalpa-pad`, our own code (`gamemode/kalpa-pad`, ADR-0038): the built-in controls as one gamepad;
- `kalpa-get`, our own code (`gamemode/kalpa-get`, ADR-0045): downloads Steam and Heroic from Flathub;
- `kalpa-wifi`, our own code (`gamemode/kalpa-wifi`, ADR-0052): lists and joins Wi-Fi networks for the library's screen;
- `kalpa-gamemode`: their services, D-Bus policy and udev rule, and the session that starts in Game Mode.

Game Mode itself is part of `kalpa-compositor`, so every Kalpa has it (Super+Shift+G).
