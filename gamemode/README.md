# gamemode

Game Mode for handhelds, Phase 6B. Decisions: `docs/adr/0036-game-mode.md`,
`docs/adr/0038-controller-stack.md`, `docs/adr/0040-quick-access-overlay.md`,
`docs/adr/0042-refresh-rate-and-upscaling.md`, `docs/adr/0043-hdr-in-game-mode.md` and
`docs/adr/0044-buttons-and-gyro-in-quick-access.md`.

| Where | What |
|---|---|
| `kalpa-hw/` | The hardware daemon: power limit, fan curve, charge limit, lights, per-game profiles (`in.kalpa.Hardware1`) |
| `kalpa-pad/` | The controller daemon: one standard gamepad, back buttons, gyro, rumble, and a mouse on the desktop (`in.kalpa.Controller1`) |
| `../shell/src/bin/kalpa-library.rs` | The library, made for a controller |
| `../shell/src/bin/kalpa-quick.rs` | The Quick Access overlay and the performance overlay |
| `../compositor/src/game.rs` | Game Mode itself: a switch in the compositor, and its control socket |
| `../compositor/src/limiter.rs` | The frame limit |
| `../compositor/src/upscale.rs` | Filling the screen from a smaller picture: smooth, FSR 1, whole pixels |
| `../compositor/src/colour.rs`, `hdr.rs` | HDR: what a game's colours mean, and the screen's mode |
| `../recipes/gaming/` | Packages: the daemons, their services, D-Bus policy and udev rule, the Game Mode session |
| `../kernel/handheld.config` | The handhelds' drivers, in the PC kernel |
| `../images/handheld.toml` | The handheld image |

Not here yet: buttons and gyro in the overlay.

## Try it

In a Kalpa session, `Super+Shift+G` switches Game Mode on and off. From a terminal:

```sh
kalpa-compositor --ctl "mode game"      # or desktop, toggle
kalpa-compositor --ctl "fps 40"         # 0: no limit
kalpa-compositor --ctl "refresh 60"     # 0: to suit the frame limit
kalpa-compositor --ctl "height 720"     # what the game draws; 0: the screen's
kalpa-compositor --ctl "filter sharp"   # or smooth, pixel: how that fills the screen
kalpa-compositor --ctl "hdr off"        # on: for games that have it, on screens that do
kalpa-compositor --ctl quick            # the Quick Access overlay, open or closed
kalpa-compositor --ctl "hud 2"          # the performance overlay: 0 off, 1 the frame rate, 2 everything
kalpa-hw status                         # the device, what it can set, its readings
kalpa-hw set tdp 12                     # also fps, refresh, height, filter, hdr, brightness, own-profile
```

The controls:

```sh
kalpa-pad set button r5 key-e           # a back button as a key; "none", or a pad's button: a, lt, l4
kalpa-pad set buttons usual             # undo those
kalpa-pad set gyro mouse                # off, mouse or stick
kalpa-pad set gyro-hold lt              # "always", or the button to hold; also gyro-speed, gyro-invert-x, -y
kalpa-pad set own-profile on            # the running game's own settings
busctl introspect in.kalpa.Controller1 /in/kalpa/Controller1
```

They apply in games. In the library and the Quick Access overlay every button does its usual job.

On the desktop the right stick moves the pointer, the left one scrolls, the triggers click, A is
Return and B is Escape. A tap of Menu opens the launcher; holding it for 0.7 s gives the gamepad to
a game in a window, and back.

`cargo test` in `kalpa-hw/` and `kalpa-pad/` runs on any machine: the tests use copies of each
device's sysfs and events. `kalpa-pad/tests/uinput.rs` runs the daemon with real kernel input
devices; how is at the top of the file.
