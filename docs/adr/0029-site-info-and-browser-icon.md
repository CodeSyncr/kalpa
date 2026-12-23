# ADR-0029: The lock's site-info pop-up, and Kalpa Browser's icon

- Status: Accepted
- Date: 2026-12-22
- Changes: ADR-0021 (the lock in the address field only showed), ADR-0025 (the Mac app's icon)

## Context

The address field shows a lock on https pages and "Not secure" on plain http, but clicking it
did nothing. People expect it to say whether the connection is private and to let them clear
what the site keeps.

The browser's icon was a white globe on a green square: the mark most browsers have used, so it
said nothing about Kalpa.

## Decision

**The lock opens a pop-up about the site.** browser.rs decides what it says (`SiteInfo`: the
host, whether the connection is secure, how many passkeys Kalpa Browser keeps for the site), so
both platforms say the same thing. The pop-up has two buttons:

- **Clear Cookies and Site Data**: everything WebKit keeps for the site's registrable domain
  (`google.com` for `accounts.google.com`, from the public suffix list), in normal and private
  windows. The page reloads once the data is gone, not before, so it can't send the old cookies
  again. A bar says it's done and goes away when the page leaves the site.
- **Settings**: opens `kalpa://settings`.

Pages that aren't on the web (`kalpa://`, `about:`, localhost) show the search glyph, which
does nothing when clicked.

- **On the Mac** it is an `NSPopover`, so it looks and behaves like the Mac's own: it closes when
  you click away, and it uses light mode to match the browser's light toolbar.
- **On Kalpa** it is a pop-up drawn by Slint (`SiteInfoWindow`), shown like a menu: a click
  outside, Escape, or the window losing focus closes it. Clicking the lock again closes it.

**The icon is a jharokha**, the arched window of an Indian palace. It is open on a saffron
sunrise over green hills, on a deep green tile. A browser is a window you look out of. The arch,
the sun and the hills come from Kalpa's own look: the green and saffron of its palette, and the
hills of its wallpaper.

- The Mac icon is drawn by `browser/macos/icon.swift` at build time.
- Kalpa's dock and launcher draw apps as line glyphs on a colored tile. The browser's glyph
  (`browser` in `shell/ui/icons.slint`) is the arch with a sunrise on its horizon and the sill
  under it, in sandstone on green.

## Consequences

- Site settings for each site (permissions, its passkeys listed and deleted) aren't in the
  pop-up yet. "Settings" opens the browser's settings, which don't have them either. They come
  with the passkey settings in ADR-0028's order of work.
- No certificate details: WebKit gives us whether a page is secure, and the pop-up says only that.
- Checked by:
  - the `the_lock_tells_about_the_site` test: what the pop-up says, its passkey count, which
    pages have no pop-up, and what is cleared;
  - the Mac app, driven: a cookie and local storage set by example.com were gone after
    "Clear Cookies and Site Data", and "Settings" opened `kalpa://settings`;
  - screenshots of both pop-ups.
