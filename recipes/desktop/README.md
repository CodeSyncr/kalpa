# @desktop

The desktop session:

- `kalpa-compositor` and `kalpa-shell` (which also holds Files, Text and Settings), our own code;
- `foot`, the terminal until Kalpa's own;
- `kalpa-desktop`: the session launcher, stock config, the apps' `.desktop` entries,
  `kalpa-power.socket` (Restart and Shut down for the `power` group, until kalpad does it), and
  `/usr/lib/kalpa/boot/` (the logo-only boot that `kalpa compose` builds in, ADR-0019).

`kalpa-test-autologin` (in `recipes/test`) logs into this session on test images. See
`docs/desktop-preview.md` and `recipes/README.md`.
