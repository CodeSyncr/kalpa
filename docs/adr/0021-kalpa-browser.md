# ADR-0021: Kalpa Browser, our own browser on WPE WebKit

- Status: Accepted
- Date: 2026-12-15

Gate 4 asks for Firefox on the compositor, and later gates use it too (Hindi input at Gate 5, tab
handoff at Gate 8). Firefox would come as a Flatpak, which arrives only in Phase 6, or as a
multi-hour build of somebody else's browser. We want Kalpa's own browser instead: the window, tabs,
address bar and settings are ours and follow Kalpa Dawn, and a mature engine loads the pages.

## Decision

**Engine: WPE WebKit**, the WebKit port made for building browsers and devices on Linux, built from
the release tarballs on wpewebkit.org.

- We follow the **stable series** (2.54 now). Stable branches start every March and September, and
  point releases carry the security fixes (WebKit Security Advisories), so a new point release is
  rebuilt and shipped like a kernel fix.
- We use the **WPE 2.0 API with WPEPlatform** (`libWPEWebKit-2.0`, `wpe-platform-2.0`). The older
  libwpe API (and its `wpebackend-fdo`) is being retired from 2.54 on, so it is built off.
- Skia draws the pages, on the GPU through EGL where there is one, otherwise on the CPU.

**The browser: `browser/`**, a Rust crate that builds `kalpa-browser` (app id `org.kalpa.browser`).

- **Its own WPEPlatform.** WPEPlatform lets an app supply the "display", "view" and "toplevel"
  that WebKit draws into; WebKit's own headless platform does that in ~500 lines. Ours,
  `browser/src/wpe/kalpa-wpe.c`, receives each rendered frame (a DMA-BUF when the GPU renders, or
  shared memory when pages are drawn on the CPU) and hands it to the Rust side, which puts it on a
  Wayland subsurface below the browser's toolbar and sends the pointer and keyboard back to WebKit.
  The page and the browser's own UI are one window we fully control, with no toolkit in between.
- **That glue is C, an exception to "Kalpa's own code is Rust".** It is GObject subclasses of
  WebKit's C classes plus thin wrappers (about 600 lines); doing it from Rust would mean the
  `glib`/`gobject` binding crates and hand-written bindings for WPEPlatform, which has none. The
  rest of the browser (window, tabs, input, Wayland) is Rust. If WPEPlatform gets Rust bindings,
  the glue moves to Rust.
- **The main loop is GLib's**, which WebKit needs. The Wayland connection is an fd watched by it.
- **GPU or CPU pages.** WebKit renders pages on the GPU (and passes DMA-BUFs) only when the GPU's
  render node has a hardware OpenGL ES driver; a VM's virtio-gpu without 3D also has a render node,
  but only Mesa's CPU renderer behind it, and WebKit's own CPU path into shared memory is faster
  there. `KALPA_BROWSER_SOFTWARE=1` forces the CPU path.
- **The toolbar and tabs** are drawn with Slint, using Slint's platform API and software renderer
  into a shared-memory buffer, in Kalpa Dawn's tokens and type, like the rest of the shell. The
  tokens and the few icons it uses are copied into `browser/ui/theme.slint`, because a recipe
  builds from one repo folder.
- Version 0.1: tabs, an address bar that also searches (DuckDuckGo), back, forward, reload and
  stop, page zoom, a start page, a page for a crashed tab, and keyboard shortcuts (Ctrl+L, T, W,
  R, Tab, 1–9, +, −, 0; Alt+Left/Right). Find in page and downloads come next; history,
  bookmarks, private windows and settings follow in Phase 5 with the design system.

**Sandbox: on.** Web content runs in WebKit's bubblewrap sandbox with a seccomp filter, so
`bubblewrap`, `xdg-dbus-proxy` and `libseccomp` are built.

**Built off for now**, each to be turned on with its own recipes and an update here:

- Media (video, Web Audio, WebRTC, WebCodecs, MediaRecorder), which needs GStreamer and its codecs.
  Next after Gate 4.
- Accessibility (ATK and the AT-SPI bridge). Required before Kalpa Browser ships to users.
- Spell checking (Enchant), speech synthesis, gamepads, hyphenation, AVIF and JPEG XL images,
  GObject introspection and the API docs.

WPE's built-in Wayland platform is built too, for testing WebKit apart from our browser. Its DRM
platform is off.

## New recipes

Build tools: `ruby` (WebKit's generators and JavaScriptCore's assembler). Libraries: `icu`,
`libxml2`, `libxslt`, `sqlite`, `libpsl`, `nghttp2`, `brotli`, `libsoup` (3.x), `glib-networking`
(OpenSSL backend), `libgpg-error`, `libgcrypt`, `libtasn1`, `libjpeg-turbo`, `libwebp`, `libepoxy`,
`lcms2`, `libseccomp`, `bubblewrap`, `xdg-dbus-proxy`, then `wpewebkit`. HarfBuzz gains its ICU
library and FreeType gains Brotli (which gives WOFF2 fonts), both required by WebKit.

## Consequences

- PHASES.md's Firefox items mean Kalpa Browser. Users can still install Firefox from Flatpak once
  Phase 6 lands.
- WebKit is the largest thing Kalpa builds: hours on 8 cores and about 2 GB of memory per compile
  job, so its builds run with fewer jobs than cores.
- We own a browser's security story: shipping WebKit point releases promptly is release-blocking
  work.

## Update, 2026-12-16: version 0.2

Kalpa Browser on Kalpa now runs the same browser core and toolbar as the Mac build (ADR-0025):
`browser/src/browser.rs` holds the tabs, history, bookmarks, downloads, settings and session, and
talks to an `Engine`, which is WKWebView on the Mac and WPE WebKit here (`browser/src/linux/`). So
both get the same features: tabs with favicons and a strip that is also the title bar, an address
bar with suggestions from history and bookmarks, a ⋯ menu, a right-click menu for links, images,
video, text fields and selected text, find in page, downloads, history and bookmarks pages, private
windows, settings, tracker blocking (a WebKit content filter), video full screen, and restoring the
last session.

How it fits Kalpa:

- **Its own title bar.** The browser asks for client-side decorations and draws the round window
  buttons at the end of its tab strip, like Kalpa's own apps (ADR-0019). The compositor rounds and
  shadows such windows; it now also rounds a window's subsurfaces, so the page's bottom corners
  match the window's.
- **One process, many windows.** Every window and tab of a profile lives in one process. A second
  `kalpa-browser` hands its URLs (and `--new-window`, `--private`) to the running one over a socket in
  `$XDG_RUNTIME_DIR` and exits, so two processes never write the same profile files.
- **Menus and suggestions** are drawn as subsurfaces inside the window, above the page.
- **The clipboard** goes both ways between pages, the toolbar and other apps (wl_data_device).
- **Pages of its own** (history, bookmarks, downloads, settings) are served from a `kalpa://`
  scheme, which pages from the web can't load or script.

The C glue grew to about 1,300 lines with these features; it is still only GObject code around
WebKit's C API.

## Update, 2026-12-17: a page's questions and uploads

On Kalpa, `browser/src/linux/ask.rs` answers what a page asks the user, which WebKit hands over
through the C glue's `ask` callback:

- **alert, confirm, prompt and "leave this page?"** are a sheet over the top of the page, as on the
  Mac (where AppKit draws them). The sheet is the pop-up surface the menus use, drawn by Slint.
- **HTTP sign-in** (Basic, Digest, NTLM, Negotiate) is the same sheet with a user name and a
  password; the credentials last for the session. Client certificates are left to WebKit, which
  turns them down.
- **Permissions** ask "Allow example.com to use your camera?" and are remembered for the session.
  Only those that can do something are asked: camera, microphone and screen, and a site's cookies
  while on another site. Notifications, location, pointer lock, media key systems and XR are turned
  down without asking, because Kalpa has nothing behind them yet (no notification centre, no
  location service).
- **Uploads** open Files to choose a file (`kalpa-files --pick`), as a Mac app's open panel would.
  It prints the chosen path and exits; the next upload starts in the same folder. Files chooses one
  file at a time for now.

A question belongs to its tab. It waits while another tab is showing, blocks only its own page
(the toolbar and other tabs still work), and is cancelled when its tab closes.

Not yet: notifications and location (see above). Video, audio and the camera came later, with
WebKit built with GStreamer and FFmpeg's decoders (ADR-0027).

## Update, 2026-12-19: what pages are told about the computer

A browser that brings its own WPEPlatform must also describe the machine to WebKit, which passes it
on to pages. Ours left out several things, and WebKit's fallbacks were wrong for a desktop:

- **Screens.** With no `WPEScreen`, WebKit gives the page's own size as the screen's. The glue now
  has one for each Wayland output (place, size, scale, refresh rate), and each window knows which
  one it is on. WebKit reads a screen only when it is added, so a changed screen replaces the old
  one.
- **Mouse and keyboard.** WPEPlatform starts with no input devices, so pages were told there was no
  mouse (`hover` and `pointer: fine` were false). The glue now passes on what the Wayland seat has.
  Touch is not claimed, because the browser doesn't handle it yet.
- **The processor's name.** WebKit's user agent says `Linux aarch64`, which smart TVs also send:
  YouTube took Kalpa for a Hisense TV. Kalpa says `Linux arm64`, the same processor's other name.
  Nothing else in the user agent is changed, and it still names KalpaBrowser.
- **Late site icons.** WPE announces them on the view (`notify::page-icons`); the
  `favicon-changed` signal the glue waited for exists only in WebKitGTK.

`window.outerWidth` and `outerHeight` are still the page's size: WebKit's WPE port fills them in
itself.

`KALPA_BROWSER_CONSOLE=1` prints pages' console messages and every request, with its status, on
standard output.
