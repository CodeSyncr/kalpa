# ADR-0025: Kalpa Browser on the Mac, and one browser core for both

- Status: Accepted
- Date: 2026-12-16

Kalpa Browser (ADR-0021) only ran inside Kalpa, so trying it meant booting the OS in a VM. We want
people to be able to use it day to day on a Mac too, and we want it to grow into a full browser
(tabs that behave like Chrome's, history, bookmarks, downloads, find, private windows, tracker
blocking) without writing every feature twice.

## Decision

**One browser, two engines.** `browser/src/browser.rs` is the browser: windows and tabs, navigation,
the address field and its suggestions, history, bookmarks, downloads, find, zoom, the saved session,
site icons, and what the browser's own `kalpa://` pages ask for. It drives an `Engine` trait, which
each platform implements for its WebKit:

- **Kalpa:** WPE WebKit through `src/wpe/kalpa-wpe.c` (ADR-0021).
- **Mac:** Apple's WebKit, `WKWebView`, in `src/mac/`. WPE does not run on macOS, and the system
  WebKit is the same engine family, kept current by macOS security updates.

The toolbar is the same Slint component on both (`ui/chrome.slint`, `ChromeBar`). The browser's own
pages (`kalpa://newtab`, `history`, `bookmarks`, `downloads`, `settings`) are the same HTML, served
by a URL scheme handler on each engine; they talk to the browser through one message channel, which
the browser accepts only from those pages' top frame. Tracker blocking is one list
(`src/blocklist.rs`) compiled to WebKit's content-blocker JSON, which both engines take.

**On the Mac:**

- The window is a winit window from Slint (drawn by Skia since ADR-0033) with a transparent, full-size title
  bar, so the tabs sit beside the traffic lights. The pages are `WKWebView`s in a view laid over the
  window under the toolbar; `ChromeBar.bar-height` says where.
- Everything WebKit and AppKit report goes through one queue, so the browser is never re-entered
  while it is working. Page state (title, address, progress) is read every 60 ms rather than through
  key-value observing (how often: ADR-0033).
- The menu bar has the usual Mac shortcuts; Edit (copy, paste) goes to whichever of the toolbar or
  the page has the keyboard. Alerts, file pickers and downloads are AppKit's and WebKit's own.
- Pages are told the browser is Safari-compatible (`Version/26.0 Safari/605.1.15` after WebKit's
  own user agent), as other WebKit browsers on the Mac do.
- `browser/macos/make-dmg.sh` builds `Kalpa Browser.app` and a `.dmg`. The app is signed ad hoc;
  a Developer ID and notarisation come when we publish builds.

**Not now:** Chrome extensions (WebKit can't run them; `WKWebExtension` on macOS 15.4+ runs Safari
web extensions and is the way in later), password autofill, sync.

## Consequences

- `linux.rs` moves onto the same core and toolbar, and the C glue gains what the core needs that it
  lacks (find, scripts, downloads, the `kalpa://` scheme, content filters).
- A feature is written once in `browser.rs`; an engine only has to provide its primitives.
- `KALPA_BROWSER_DEBUG=<dir>` lets tests drive the Mac build and save its toolbar and page as images.
