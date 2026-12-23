# ADR-0030: Games, a library of installed games and Kalpa's own Chess

- Status: Accepted
- Date: 2026-12-22
- Changes: ADR-0024 (the shell's own apps gain Games)

## Context

The dock has had a Games entry (`org.kalpa.games`, `kalpa-games`) since the desktop preview, but
nothing behind it. The roadmap's gaming phase (Phase 6) brings Steam, Proton, Heroic and Bottles
to Kalpa. Until then a launcher alone would open on an empty page.

People keep games in several stores at once, and each store has its own launcher. Lutris and
Heroic already gather games from different stores, but each still shows only what it installed
itself.

## Decision

**One app, two parts.** `kalpa-games` (shell/src/bin/kalpa-games.rs, ui/games.slint) is part of
the kalpa-shell package, like the other utility apps (ADR-0024). It has a Library tab and a Chess
tab.

**The library finds games, it doesn't install them.** `shell/src/gamelib.rs` reads what the
stores leave on disk. It finds each store whether installed natively or from Flathub:

| Source | What it reads | How a game starts |
| --- | --- | --- |
| Steam | `libraryfolders.vdf`, then each library's `appmanifest_*.acf`; covers from `appcache/librarycache` | `steam steam://rungameid/<id>` |
| Heroic | Epic (legendary `installed.json`), GOG (`gog_store/installed.json`, titles from its library cache), side-loaded apps | `xdg-open heroic://launch/<runner>/<app>` |
| Lutris | `lutris --list-games --installed --json` | `lutris lutris:rungameid/<id>` |
| Bottles | each bottle's `bottle.yml`, its External Programs | `bottles-cli run -b <bottle> -p <name>` |
| RetroArch | `playlists/*.lpl`, box art from `thumbnails` | `retroarch -L <core> <rom>` |
| Kalpa | desktop entries in the Game category | the entry's `Exec` |

Steam's runtimes and Proton versions aren't games, so they're left out. So are the stores'
own entries, and the shortcuts a store puts in the menu for its games, which would otherwise
appear twice. The stores' own entries become "Open Steam" buttons on an empty library.
Games played lately come first, then A to Z. There's a search field, and filter chips appear
once games come from more than one store. A game with no cover gets one made from its icon,
on the icon's own colour, or from its initials.

**Chess is Kalpa's own, engine and all.** Chess is a traditional game, so it's ours to make.
`shell/src/chess.rs` is a complete engine with no dependencies. It covers legal moves with
castling, en passant and promotion, and the endings: checkmate, stalemate, threefold
repetition, the fifty-move rule and insufficient material. Moves are shown in SAN, and
positions read and written as FEN. It is checked against the standard perft counts. Kalpa
searches with alpha-beta and a transposition table, and plays at five levels:

| Level | Search | Randomness |
| --- | --- | --- |
| Beginner | 1 ply | a lot |
| Casual | 2 ply | some |
| Club | 3 ply | a little |
| Strong | 1.3 s | none |
| Master | 3.5 s | none |

You play Kalpa (as White, Black or either), or a friend on the same screen. Pieces move by
dragging or by two clicks and slide between squares. The app offers a hint, undo (both your
move and Kalpa's reply), flipping the board, and resigning (two clicks, so one stray click
can't end a game). Kalpa thinks on its own thread, so the window never stops answering.
The pieces are Kalpa's own drawings (ui/chess-art.slint).

**It remembers.** The game in progress, when each game was last played, and the last New Game
choices are kept in `~/.local/share/kalpa/games.json`, written atomically. Closing the window
mid-game and coming back continues the game, and the library's Chess card says so.

## Consequences

- Games is useful on day one, and fills up by itself as stores arrive in Phase 6, with no
  change to the app.
- The library depends on file formats the stores don't document (`.acf`, Heroic's JSON). When a
  store changes them, the scanner needs updating. Each reader is tested against sample files
  in `gamelib.rs`.
- Kalpa's Chess is strong enough for most players at Strong and Master, but it isn't a
  tournament engine. It has no opening book and no endgame tables.
- Only Chess is built in. More of Kalpa's own games can be added as tabs alongside it later.
