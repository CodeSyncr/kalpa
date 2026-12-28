# ADR-0050: .NET and web pages in Windows programs

- Status: Accepted
- Date: 2026-12-28
- Phase: 6 (Run everything)
- Builds on: ADR-0046 (Kalpa Proton), ADR-0049 (Windows programs in Kalpa)

## Context

Many Windows programs, game launchers above all, are written in .NET or show web pages in their windows.
On Windows both come with the system. Wine has its own: Wine Mono (.NET Framework) and Wine Gecko (an
old Firefox engine). Without them Wine offers a download when it sets a prefix up.

Kalpa is built from source (CLAUDE.md). These two are hard to build that way:

- Wine Mono compiles .NET with .NET: it needs Mono to exist first, and Wine to run.
- Wine Gecko 2.47.4 is a fork of a Firefox engine from years ago, with the compilers of its time.

Valve's Proton ships the Wine project's own builds of both.

## Decision

1. **Take the Wine project's builds**, at the versions in Valve's Proton 11.0-3: Mono 11.3.0 and Gecko
   2.47.4. The recipes pin their hashes and change nothing. This is an exception to "everything from
   source", for these two packages only.
2. **They are only in the Kalpa Proton container**, never in Kalpa's own `/usr`. They are Windows code that
   runs in a program's prefix.
3. **All prefixes share them**, from Wine's data folder. Nothing is downloaded or copied for each game.
4. Each package says where its source is, as the licences ask.

## Consequences

- We can't fix a bug in them ourselves, and trust the Wine project's builds.
- The container grows from 279 to 444 MB to download, and from 1.0 to 1.4 GB unpacked.
- Setting up a prefix takes longer, since Wine registers .NET in it.
- Gecko is old and gets few security fixes. It is for a launcher's own pages, not for browsing.
- Launchers that bring their own browser engine (most new ones do) don't use Gecko.
- This is .NET Framework, up to 4.8. Programs for .NET 5 and later bring their own or ask for it.
- If one of them has to change, we build it from source then.
