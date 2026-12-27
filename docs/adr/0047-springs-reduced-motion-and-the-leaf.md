# ADR-0047: Springs, Reduce motion, and the wish tree's leaf

**Status:** Accepted · 2026-12-27

## Context

An audit of the desktop, dock, Settings and Files found a design that mostly held together, with
twelve faults: glass drawn with two different edges, uneven alignment, pale text, and a four-pointed
sparkle that could belong to any product. Movement had one fault of its own: most of it ran on fixed
timed curves, which start again from a standstill when they are interrupted.

## Decision

**Direction.** Warm, unhurried, exact. The world is the hills at dawn. The bright parts are the sky
with its characters, and the dock's icons; everything around them is quiet.

**Signature.** The leaf of the wish tree (`IconPaths.leaf`) replaces the sparkle on Ask Kalpa, Store
and Shortcuts, and is the sprout on Kalpa's face. Stars remain only as wishes in Kalpa's leaves and
on Chandra's cap.

**Springs.** `Spring` in `shell/ui/motion.slint` is critically damped and worked out from the time
since the move began. When its target changes it carries on from its present value and speed. The
dock's magnification, hiding and launch, and every switch, use it. Nothing bounces: a click carries
no speed to spend. The numbers are in [docs/design/dock-feel.md](../design/dock-feel.md).

**Dragging** a dock tile moves it within its side of the divider. The items are moved only once the
tile has landed, when every tile is already drawn where it will be, so nothing jumps. The order is a
list of keys in `shell.json` (`dock.order`, `shell/src/dockorder.rs`).

**Reduce motion** is a switch in Settings ▸ Desktop & Dock (`desktop.reduce-motion` in
`shell.json`, off by default). Springs jump to their target, the dock stops magnifying, icons hold
still, panels fade in place and the characters only blink.

**Glass.**
- `Rim` drew its line scaled down, because Slint fits a path into its box less one stroke. On the
  dock the line ended about 5 px short of each end. Its viewbox is now the stroke's centre line.
- The compositor rounds glass as the shell draws it (`blur::corner`): from the dock's height, 18 for
  the control centre, 20 for Kalpa Bar and 22 for the rest.
- The compositor keeps the area it blurred while glass moves or grows inside it, so the dock does
  not need a new blur for every frame.

**Rules the audit set.**

| What | Rule |
|---|---|
| Text sizes | 11, 12, 13, 15, then 17 and up; no half sizes. 14 is for Kalpa Bar and body text |
| Text colours | `text`, `secondary`, `tertiary`, all at 4.5:1 or more; `disabled` only for what can't be used |
| Case | Sentence case, including the weekday |
| Hints and notes | One sentence has no full stop; two or more keep them |
| Sidebars | 224 px wide, 12 px at the sides (`SidebarMetrics`) |
| Settings | Headings, cards and notes start on one edge; rows 16 px in; every control ends on one edge |
| Folders | One colour, the sand of the hills |

## Consequences

- A sidebar row now answers the press instead of the release.
- The dock no longer bounces on launch as ADR-0035 had it.
- Folders no longer have a colour for each of Documents, Downloads and so on; their names and the
  sidebar's icons tell them apart.
- `kalpa qemu --native` gives the VM an output-only sound card. Clock's alarm was silent there
  because it had none.
- Packages: `kalpa-shell` 15, `kalpa-compositor` 11.
