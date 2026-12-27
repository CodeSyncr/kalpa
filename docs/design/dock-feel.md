# How the dock should feel

The interaction spec for Kalpa's dock, and the rules other moving parts follow (ADR-0047).
The dock is Slint (`shell/ui/main.slint`, `Dock`); its glass is drawn by the compositor
(`compositor/src/blur.rs`). There is no web layer: where a web spec would say CSS or Pointer Events,
this says Slint and `TouchArea`.

## A. Feel audit

Scores are out of 5, from the code and preview renders. "Now" is after ADR-0047.

| | Before | Now | Why |
|---|---|---|---|
| Response | 3 | 4 | Icons already darkened on press. Sidebar rows waited for the release; they now answer the press. Launching still waits for the release, so a press can be taken back by sliding off |
| Directness | 4 | 5 | Tiles follow the pointer with no easing, and the point under it stays under it. A dragged tile stays under the point it was picked up by |
| Interruptibility | 2 | 4 | Leaving and returning restarted a timed curve. The spring carries on. The panels still use timed curves |
| Spring behaviour | 1 | 4 | There were no springs, and the launch bounced on a fixed curve |
| Spatial consistency | 4 | 4 | The dock hides and returns along one path. Kalpa Bar and the control centre open by their triggers, but close without a movement back |
| Materials | 2 | 4 | Two edges on every glass panel, and blur corners that didn't match the tint |
| Reduced motion | 0 | 4 | There was no such setting |

## B. The dock, step by step

**Happy path**
1. The pointer reaches the pill. The tiles swell over about 260 ms while already following the pointer.
2. Moving along it, each tile's size depends only on its distance from the pointer. No easing.
3. Press: the tile darkens in the same frame.
4. Release: a closed app's tile rises once and settles. An open app comes forward, with no hop.
5. The pointer leaves. The tiles settle over about 340 ms, around the place it left.

**Interrupted**
- Returning while the tiles settle: they swell again from their present size and speed.
- Returning while the dock hides: it turns round where it is. It waits 350 ms before it hides, so a
  slip off the edge costs nothing.
- Sliding off a pressed tile cancels the launch.

**Edges**
- Past the first or last tile, the swell falls away along the same cosine. There is no hard stop.
- Hidden, the dock leaves a 2 px strip at the screen's edge to catch the pointer.

**Dragging a tile to another place**
1. Press and move 10 px in any direction: the tile lifts by 6 px. Anything less is still a click.
2. It follows the pointer one to one, held by the point it was picked up by. The other tiles stop
   magnifying, and those it passes step one place aside.
3. Let go: the speed at release gives the place it was heading for (0.1 s of it), and it lands there
   at that speed. After a pause of 80 ms or more there is no speed, and it lands where it is.
4. Once everything has landed (500 ms), the order is saved.

- Pinned apps stay before the divider and other open apps after it. Past either end of its side the
  tile gives at most 0.6 of a tile, less and less. Upwards it gives at most 22 px.
- If the drag is taken away (a cancelled press), the tile goes back.
- Pressing another tile while one lands works: clicks go through, and a drag starts once it has landed.
- The dock does not hide during a drag. Windows that open or close meanwhile change it after the drop.
- The order is `dock.order` in `shell.json`. Apps that are closed keep their place in it.

**Reduce motion**
- No magnification: the name tag alone shows which tile is under the pointer.
- A dragged tile still follows the pointer; the others step aside, and it lands, at once.
- No hop. Hiding and returning happen at once. The name tag still fades.

## C. Motion spec

| Movement | Property | Response | Damping |
|---|---|---|---|
| Swell, pointer arriving | tile size, pill x and width | 260 ms | 1.0 |
| Swell, pointer leaving | the same | 340 ms | 1.0 |
| Hide and return | pill y | 320 ms | 1.0 |
| Launch hop | tile y, 0.3 of a tile high | 700 ms | 1.0, one push |
| Tiles stepping aside | x | 240 ms | 1.0 |
| Dropped tile landing | x, y | 250 ms | 1.0, at the speed of release |
| Dragged tile lifting | y, 6 px | 220 ms | 1.0 |
| Switch knob | x | 240 ms | 1.0 |

- **Formula:** `x(t) = goal + (d + (v + w·d)·t)·e^(-w·t)`, where `d` is the distance from the goal and
  `v` the speed when the move began, and `w = 2π / response`.
- **Handing on speed:** a new target takes the present `x` and its derivative as the new `d` and `v`.
- **Bounce:** none. Allow it, at 0.8 damping, only after a gesture let go at speed.
- **Never on a timed curve:** anything that can be turned round half way. Timed curves are for colour
  and opacity.
- **Size, not scale:** the software renderer cannot scale a surface, so tiles change size. That is
  why the compositor must not blur again for every frame.

## D. Materials

| Surface | Material | Shadow | Corner |
|---|---|---|---|
| Menu bar | Thin glass | None | Square |
| Dock, widgets | Regular glass | 18 px, resting | 20 (dock at 52 px tiles), 22 |
| Control centre, Kalpa Bar | Thick glass | 40 px, floating | 18, 20 |
| Apps, cards, fields | Solid | 2 px or none | 12, 8 |

- No scrim: the panels are for a moment and the desktop stays usable.
- Panels that open over other glass are thick, never regular, so text stays readable.

## E. Checklist

- [x] `Spring` with speed carried over, and nothing drawn once settled
- [x] Swell, hide, hop and switches on it
- [x] Reduce motion in Settings, applied without a restart to the dock, icons and characters
- [x] One glass edge, with matching corners in the compositor
- [x] Blurred area kept while the dock swells
- [x] Frame rate during a sweep in the VM: 60 fps with one window open, no frames dropped
  in 20 seconds (28 fps before)
- [ ] Frame rate during a sweep on a real computer
- [ ] Kalpa Bar and the control centre on `Spring`, closing the way they opened
- [x] Dragging tiles to reorder them
- [ ] Reordering from the keyboard, and by touch in the VM

## F. Do and don't

**Do**
1. Keep the point under the pointer still while the tiles around it grow.
2. Darken the tile on press, before anything else happens.
3. Start every movement from what is on the screen.
4. Keep the pill's glass, tint and edge on one outline at every size.
5. Try each change with Reduce motion on.

**Don't**
1. Don't ease the swell while the pointer is on the dock; it would lag behind.
2. Don't hop for an app that is already open.
3. Don't bounce after a click.
4. Don't put regular glass over regular glass.
5. Don't animate anything that makes the compositor blur again on every frame.
