# Kalpa Code

A small, native code editor laid out like VS Code, with Claude Code built in. It is Rust drawn on the GPU:
no Electron, web view or Node. The reasons are in [ADR-0048](../docs/adr/0048-kalpa-code.md).
Ketu, a comet whose eyes are two text cursors, keeps you company.

## Run it

```sh
cd code
cargo run --release -- ~/some/project   # from source
macos/make-dmg.sh                       # Kalpa Code.app and a .dmg, in target/mac/
```

You need Rust and the Xcode command line tools. The app is signed ad hoc, so on another Mac the first
start needs right-click ▸ Open.

## What works

- **Workspaces:** one or several folders, `.code-workspace` files, session restore, recent folders.
- **Editing:** several cursors, folding, find and replace, minimap, split editors, colours for about 260 languages.
- **Claude Code:** a panel that drives the `claude` program you have, with diffs and approval for each change.
- **Languages:** suggestions with imports, errors, go to definition, references, rename, quick fixes and parameter hints,
  from rust-analyzer, gopls, clangd and others when they are on the Mac. For TypeScript, JavaScript, Python and HTML the app
  offers to download the tool. CSS, SCSS and Less have suggestions built in, but no error checking.
- **Git:** status, stage, commit, branches, pull, push, and changed lines beside the text.
- **Panel** with Problems, Output (Git, language servers and the app itself), Debug Console and Terminal. There is no debugger yet.
- **Terminal, search across files, command palette, settings** with VS Code's names and shortcuts.

## Extensions

Extensions come from [Open VSX](https://open-vsx.org), a `.vsix` file, or your VS Code folder (Import from VS Code).

| In the extension | Here |
| --- | --- |
| Color themes, file icons, snippets, grammars, language rules | Work |
| Language support that is a program of its own | Kalpa Code runs that program directly |
| JavaScript (ESLint, GitLens, Prettier, debuggers…) | Doesn't run |

Each extension has a badge, Supported or Not supported, in the list and on its page.

## Files

Settings are in `~/Library/Application Support/Kalpa Code/settings.json`. `KALPA_CODE_HOME` moves that folder.

## Tests

`cargo test`. To see the window without using the screen, build with `--features shot` and set `KALPA_CODE_SHOT`
to a list of steps (see the end of `src/main.rs`).
