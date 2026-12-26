# ADR-0037: Kalpa Browser's new look, its own menu, and ad blocking

- Status: Accepted
- Date: 2026-12-26

## Context

Kalpa Browser's chrome still had its first look (ADR-0021): a warm palette and serif headings.
Next to Kalpa's second look (ADR-0035) and to current browsers, it looked dated.

- **The ⋮ menu.** On the Mac it was an NSMenu. That menu cannot show icons in our style or a zoom
  control. It runs its own event loop, and it looked different from the same menu on Kalpa.
- **Light only.** The toolbar was always light, even when the Mac was dark. The site-info pop-over
  forced the light appearance to match.
- **The traffic lights.** AppKit puts them in its 28-point title bar, so they sat above the middle
  of the taller tab strip.
- **No ad blocking.** The browser blocked trackers only.

## Decision

**Layout: two rows, refined.**
- **Tab strip:** 40 points tall. Tabs float with rounded tops. The active tab is joined to the
  toolbar under it by concave feet. Inactive tabs show a hover pill, with their close button
  fading in.
- **Toolbar:** 44 points tall, with back, forward and reload or stop. The home button went; its
  callback stays for the keyboard shortcut.
- **Address field:** a 34-point pill. At rest it shows the site, without "www.", followed by the
  rest of the address dimmed (`browser::display_address`). When focused it shows the whole
  address with an accent ring. Loading progress fills the pill softly from the left. The lock
  becomes a chip, and plain http shows a "Not secure" chip.
- **Bookmarks bar:** 30 points tall.
- **Fonts and colours:** Geist, with Kalpa's neutral porcelain colours (ADR-0035) instead of the
  warm palette. Icons are drawn with a 1.8-point stroke. Buttons are rounded squares, with hover,
  press and held states.

**Light and dark.**
- `Tokens` (ui/theme.slint) has a dark value for every colour and follows `Palette.color-scheme`,
  which tracks the system's appearance. Each window sets `Tokens.private`, so private windows
  get their own violet-dark palette.
- The browser's own pages (New Tab, History, Bookmarks, Downloads, Settings) take the same colours
  through `prefers-color-scheme`. Headings are sentence case, and the serif is gone.
- The Mac's site-info pop-over no longer forces light, and uses the system's green and orange.
- New Tab's shortcuts are fixed-width tiles, centred and wrapping, so a long page title can't
  widen them. Each shows the icon the browser saved for the site, drawn from its RGBA file into
  a canvas (the page has no other way to reach the profile's files), or the site's letter
  if none is saved. Its name is the title up to the first " | " or " - " when that is short,
  else the site's own name ("accounts.google.com" → "Google"). An icon of dark marks on a
  clear background gets a light tile in dark mode, and a white one a dark tile in light mode,
  so neither sinks into its tile; an icon that fills its square keeps the usual tile.

**One menu, drawn by the browser.**
- `browser::more_menu` builds the ⋮ menu for both platforms: icons, the platform's shortcuts,
  and a zoom row (− 100% + and full screen) that works without closing the menu.
- **Kalpa** shows it as before, in its own pop-up surface.
- **The Mac** shows the same Slint `MenuWindow` in a child window that never takes the keyboard
  (mac/more.rs). AppKit sends pointer moves only to the key window, so while the menu is open a
  local NSEvent monitor does the following:
  - hands the menu the pointer and its clicks;
  - handles Up, Down, Return and Escape;
  - closes the menu on a click anywhere else, without passing that click on, as NSMenu does;
  - for any other key, closes the menu and lets the key through, so shortcuts still work.

  The menu also closes when the browser stops being the front app, or when its window moves or
  resizes.

**The traffic lights are centred on the tab strip** (mac/lights.rs).
- This is Electron's trafficLightPosition technique. The title bar's container grows to 46 points
  and the buttons sit in its middle.
- AppKit lays them out again when the window resizes, comes back from full screen or changes its
  title. Each window watches the frame-changed notifications of its close button and that
  container, and puts the lights back in the same layout pass. Each tick checks them again, in
  case AppKit has made new buttons.

**Ad blocking, through WebKit's content blocker** (blocklist.rs).
- **One rule list for everything.** Trackers (`HOSTS`) and ads (`AD_HOSTS`, about 50 ad servers
  and exchanges) are both blocked only when another site loads them. `AD_SELECTORS` hides the
  slots that pages keep for ads with one `css-display-none` rule; its selectors name ad slots
  and nothing else.
- **Turning blocking off for a site** adds that site to an `ignore-previous-rules` rule with
  `if-domain`, which covers its subdomains. WebKit runs a list's rules in order, so this is the
  list's last rule.
- **Nothing per page.** WebKit compiles the list once and applies it in its own processes, as
  Safari's content blockers do. The browser does no work per page or per request, and injects
  no script.
- **Names and reuse.** A list is named after a hash of its JSON. WebKit keeps compiled lists
  across launches, so the same settings are only ever looked up again, never recompiled (as in
  ADR-0033). A new list replaces the old one only once it is ready, and older lists are deleted.
- **Engine API.** `Engine::set_blocking(Option<&Rules>)` replaces `set_tracker_blocking(bool)`,
  and `Engine::blocking_pending()` reports whether a new list is in place yet. A list that WebKit
  can't compile is not waited for, so the browser can't keep ticking fast for it. On Kalpa,
  `kalpa_set_content_filter` swaps lists by version too, and `kalpa_content_filter_pending`
  reports the same state.
- **Settings.** `block_ads` is on by default, next to `block_trackers`, and `unblocked_sites`
  lists the sites with blocking off. The Settings page has a "Block ads" switch and a list of
  those sites, each with "Block again".
- **The site-info pop-up** has a "Block ads and trackers" switch. Changing it saves the setting,
  gives WebKit the new list, and reloads the page once the list is in place.

## Consequences

- **The Mac and Kalpa now share one menu and one set of colours.** NSMenu's system look is gone
  from the ⋮ menu. The menu bar's menus are still AppKit's.
- **The ad blocker is deliberately small.**
  - It blocks hosts and hides known ad slots. It has no EasyList-scale filter list, no
    script-level ad-block circumvention, and no blocked-item counts.
  - Ad hosts that only some pages need, such as Google's IMA video SDK, are not blocked, so video
    players keep working.
  - Some ads served first-party or through unknown hosts get through. Turning blocking off for a
    site is the escape hatch when a site breaks.
- **Measured on the Mac with the screen locked** (2026-12-26), so frames were not being drawn:
  - Idle CPU was 0.1% and CPU while loading was under 1%, the same as the build before.
  - Memory footprint was 80 MB, also the same.
  - The ad list compiles once. After that, every launch only looks it up.
- **Tested in WKWebView with a test page.** Its third-party requests to an ad host and to a
  tracker were blocked, its ad slots were hidden, and other requests and content were untouched.
  With blocking off for the site, everything loaded; turned back on, the page was blocked again.
- **Kalpa's WebKit glue** (kalpa-wpe.c) changed with the new list swapping. On the Mac it was only
  type-checked, without being compiled against WPE, and it still needs a build on Kalpa.
- **Private windows' New Tab page** follows light or dark, not the private palette; the browser's
  pages don't know which window they are in.
