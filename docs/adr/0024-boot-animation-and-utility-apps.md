# ADR-0024: The boot animation and Kalpa's utility apps

- Status: Accepted
- Date: 2026-12-16

## Boot animation: "first light"

Kalpa's logo stays exactly where the firmware and the kernel drew it (ADR-0019). Under it, a thin
line appears with a soft glow travelling along it from left to right, like light along the horizon
before sunrise. When the desktop is ready the whole line lights up, then fades out with the logo.

It is drawn in two places from one file, `compositor/src/dawn.rs`:

- **`kalpa-splash`**, a small program started early in boot by `kalpa-splash.service`. It draws
  with the CPU into a KMS dumb buffer, so it needs no GPU driver. Starting the session stops it, and
  it leaves by itself after a while, so a machine that never starts a session shows its console.
- **The compositor's boot screen**, which keeps the animation going until the shell's first frame.

Both time the glow on `CLOCK_MONOTONIC`, so when one hands over to the other the glow is in the same
place and the handover can't be seen.

Alternatives: Plymouth (another daemon and theme format, and it would draw its own logo position);
showing nothing between the kernel and the desktop (a black gap of several seconds on slow disks).

## Utility apps

Kalpa ships its own small apps for everyday system tasks, written like Files, Text and Settings:
Rust with Slint, in `shell/`, each a binary of the `kalpa-shell` package with its own toolbar and
window buttons (ADR-0019). Shared parts (app bar, segmented control, graph, stat card, switch,
stepper, swatch, dialog) are in `shell/ui/kit.slint`.

| App | Binary | What it does |
|---|---|---|
| Activity | `kalpa-activity` | Processes with CPU and memory use, live graphs; quit or force-quit a process |
| System Information | `kalpa-sysinfo` | Processor, memory, screens, disks, network and software versions |
| Disks | `kalpa-disks` | Drives, their partitions and how full they are |
| Shortcuts | `kalpa-shortcuts` | Build shortcuts from actions and run them (below) |
| Calendar | `kalpa-calendar` | Month and week views with events |
| Calculator | `kalpa-calculator` | Basic and scientific keypads, a running answer and a tape |
| Clock | `kalpa-clock` | World clock, alarms, stopwatch and timer |

Each has an entry in `/usr/share/applications` (shipped by `kalpa-desktop`), so Kalpa Bar finds it,
with its own tile colour and icon.

Alarms ring whether or not Clock is open: the shell checks for due alarms every five seconds and
starts `kalpa-clock --ring ID`, which chimes until Stop or Snooze.

## Shortcuts

A shortcut is a named list of actions run in order. Each action's result is handed to the next, as
`{Result}` in its text fields; `{Input}` is the last answer to Ask for Input, `{Date}` and `{Time}`
are the current ones, and Set Variable stores values for later actions as `{Name}`. Continue If stops
the shortcut quietly unless the result matches.

The actions cover apps and the web (Open App, Open URL, Search the Web), text and numbers (Text,
Calculate, Change Case, Count, Replace Text, Current Date), scripting (Ask for Input, Show Result,
Set Variable, Continue If, Wait, Run Command), files (Save to File, Read File, Open File or Folder)
and the system (Take Screenshot, Set Volume, Restart or Shut Down). Taking screenshots uses `grim`,
so `kalpa-desktop` now depends on it.

Shortcuts are kept in `~/.local/share/kalpa/shortcuts.json`. A few starters are added on first use;
the gallery has more. A shortcut runs on its own thread, so Wait and long commands don't freeze the
window; Ask and Show open small dialogs. Kalpa Bar lists shortcuts by name and runs them with
`kalpa-shortcuts --run ID`, which has no window of its own.

Not yet: running a shortcut from a key combination (that needs user-defined bindings in the
compositor), Repeat and Otherwise blocks, and actions for the clipboard and notifications (Kalpa has
no clipboard tool or notification service yet).
