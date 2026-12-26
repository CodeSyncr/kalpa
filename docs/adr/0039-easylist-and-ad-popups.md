# ADR-0039: EasyList in Kalpa Browser, and no ad pop-ups

- Status: Accepted
- Date: 2026-12-26
- Changes ADR-0037: "It has no EasyList-scale filter list" no longer holds on the Mac.

## Context

ADR-0037's ad blocker knew about 130 hosts. Sites that use many small or short-lived ad domains
still showed ads. The browser also gave a tab to every window a page opened, ads included.

## Decision

**EasyList, converted to WebKit's rules** (easylist.rs, lists/easylist.txt).
- The list is in the repository, unmodified, and built into the Mac app. `lists/update.sh` fetches
  a new one. The browser doesn't update it by itself yet.
- It makes about 59,000 blocking rules, 6,000 hiding rules and 800 exceptions, in one list with
  ADR-0037's own rules. WebKit's limit is 150,000.
- A filter that WebKit's rules can't express exactly is left out, never widened: regex filters,
  `$csp`, `$rewrite`, scripts, and selectors that aren't CSS.
- Rules never match a page the user goes to, only what pages load and the frames in them.
- EasyList's exceptions come after every blocking rule, ours too. The sites where blocking is off
  still come last.
- Google's IMA video SDK is still not blocked, so that video players keep working (ADR-0037).

**Rules are made only when needed.** A list's name is now a hash of the settings and of the files the
rules come from (build.rs), not of its JSON. The 11 MB of JSON is made, off the main thread, only
when WebKit has no compiled list by that name.

**Ad pop-ups** (delegate.rs, `Rules::is_ad_popup`).
- A window that a page opens at a host EasyList lists for pop-ups gets no tab. One that a script
  opens at a listed ad server gets none either; a link to one works, since people do follow those.
- A window opened empty, or at another address, is watched for 15 seconds or until the user follows
  a link in it. If it is sent to such a host, it is closed.
- Turning blocking off for a site, or "Block ads" off, turns this off too.

**Licence.** EasyList is dual licensed, GPL v3 or CC BY-SA 3.0. Kalpa uses it under CC BY-SA, credits
its authors in Settings and keeps the notice in lists/README.md.

## Consequences

- **Measured on the Mac** (release build, 2026-12-26): the first launch with a new list, or switching
  blocking for a site, takes about 3 to 5 seconds to compile, with the browser at 400-600 MB of
  memory just after (about 100-120 MB on later launches). Later launches have the list in under half a second.
- Until that first compile is done, pages load without blocking.
- **More sites can break.** The lock's switch turns blocking off for one.
- **Some ads still get through:** domains newer than the list, ads from the site itself, and a page
  that sends its own tab to an ad.
- **Kalpa (Linux) keeps ADR-0037's short list** until WPE has been tried with a list this long and
  its glue asks about pop-ups.
