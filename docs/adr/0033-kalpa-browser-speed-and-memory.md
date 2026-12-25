# ADR-0033: Kalpa Browser's speed and memory on the Mac

- Status: Accepted
- Date: 2026-12-24

## Context

Kalpa Browser on the Mac (ADR-0025) was slow and stalled under load.

- While a page loaded, the browser's own process used about 25% of a CPU. Pages were not the
  cause: the toolbar was.
- Slint's software renderer, through softbuffer's CoreGraphics backend, has no buffer age. Every
  frame was a full-window repaint into a freshly allocated buffer, and CoreAnimation then
  colour-converted the whole image on the main thread. The loading spinner (`animation-tick()`)
  and the animated progress bar asked for 60 such frames a second, and the window drew them even
  when it was hidden.
- Every 60 ms tick rebuilt the tab strip, bookmarks bar and site-info rows from new models, so
  Slint threw away and recreated their widgets, even when nothing had changed.
- Each tab kept its own WebContent process alive for as long as the tab existed, so twenty tabs
  meant twenty pages in memory. Nothing let go when the Mac ran short.
- Saving history encoded the whole file on the main thread (34 ms at 20,000 visits). Address-field
  suggestions allocated a lower-cased copy of every visit on every keystroke.

## Decision

**The toolbar is drawn by Skia on the GPU (Metal).**
- Slint's `renderer-skia` is enabled on the Mac; it draws through wgpu on Metal and keeps
  transparent windows, so the tabs still sit beside the traffic lights.
- `KALPA_BROWSER_RENDERER=software` brings back the software renderer, as a fallback.
- FemtoVG was measured too. It used more CPU than Skia (7.7% against 2.7% while loading) and more
  memory, and was dropped.
- On Kalpa the toolbar stays on Slint's software renderer, drawn into a Wayland surface
  (ADR-0021).

**The toolbar changes only what changed.**
- `browser::update_model` updates the tab, bookmark and site-info models row by row: only the rows
  that differ are set, and rows are added or removed only at the end. The models are made once per
  window.
- The spinner turns in steps from one `Timer` in `ChromeBar` (20° every 50 ms) that runs only while
  a tab is loading, instead of `animation-tick()` on every tab.
- Progress reaches the toolbar only in steps of 5%, when it goes back, or when it reaches 100%.

**The browser looks at pages only as often as needed.** Page state is still read rather than
observed (ADR-0025), but not at a fixed 60 ms:
- 60 ms while something is happening: for 1.5 s after any input or WebKit callback, and while a
  page is loading, a download runs, the address field is focused, find is open, or the
  suggestions are shown.
- 250 ms when the app is in front and nothing is happening, and 1 s when it is in the background.
- Each tick reads only the tabs that are shown or loading; all tabs are read every eighth tick.

**Tabs can be unloaded and come back.**
- A tab is unloaded by swapping its `WKWebView` for a fresh one. Its WebContent process then ends.
  Before the swap the old view's `interactionState` (history and scroll position, macOS 12+) is
  kept. When the tab is next selected, `setInteractionState:` restores it.
- **Memory saver** is on by default (Settings → Performance). It unloads tabs that have not been
  looked at for 30 minutes.
- The browser reads the Mac's memory pressure (`kern.memorystatus_vm_pressure_level`). At *warn*
  it unloads tabs hidden for 5 minutes, if memory saver is on. At *critical* it unloads every
  hidden tab, whatever the setting.
- A tab is never unloaded if it is shown, loading, crashed, waiting on a passkey, playing sound, or
  using the camera or microphone.
- Leaving the New Tab page for a site keeps the same view. A fresh view would save the New Tab
  page's process, which WebKit keeps for Back, but it shows an empty page until the site draws.
  WebKit empties that back/forward cache itself when memory runs short.

**Profile writes are off the main thread.** One writer thread writes settings, history, bookmarks
and site icons, in order. History is encoded on that thread. When the browser quits it waits up to
5 s for the writer to finish.

**Site icons are decoded where they are downloaded**, on NSURLSession's thread; only the pixels
come to the main thread.

**Tracker rules are compiled once.** WebKit keeps compiled rule lists on disk. At launch the browser
looks its list up by name (the name carries a hash of the rules), and compiles only when the rules
have changed. It then removes lists compiled from older rules.

**Suggestions match without allocating.** ASCII text is compared case-insensitively in place, and
other text falls back to lower-casing. Visits are scored by reference, and `Suggestion`s are built
only for the rows that are shown.

## Consequences

Measured on an M-series Mac, against the build before this change. CPU is the browser's own
process, memory is its WebKit processes, and times are on the browser's main thread.

| Case | Before | After |
|---|---|---|
| Loading a slow page | 23–26% | 1–5% |
| Opening 9 tabs | 11.5–12.9% | 8.8–9.9% |
| Switching tabs | 5.7–6.0% | 1.7–4.6% |
| A single-page app updating | 4.5–7.0% | 2.1–3.8% |
| 15 heavy tabs (40 MB each), critical pressure | 850 MB, 17 processes | 76 MB, 3 processes |
| Saving history (20k visits), main thread | 34 ms | 1 ms |
| 7 keystrokes of suggestions (20k visits) | 75 ms | 15 ms |

- Skia costs memory: GPU surfaces and caches add about 11–20 MB to the browser's own process, and
  the app is about 10 MB larger on disk. Tab unloading saves far more than that.
- An unloaded tab reloads when it is selected. Form text typed but not submitted is lost, as in
  other browsers' memory savers.
- Kalpa's engine (`src/linux/`) does not implement `replace_view` yet, so on Kalpa tabs are never
  unloaded. The other changes are in the shared core and apply there too.
- This replaces ADR-0025's "software renderer" and "read every 60 ms".
