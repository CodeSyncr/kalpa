# Kalpa Code

A small, native code editor laid out like VS Code, with Claude Code built in. It is Rust drawn on the GPU:
no Electron, web view or Node. The reasons are in [ADR-0048](../docs/adr/0048-kalpa-code.md).
Ketu, a comet whose eyes are two text cursors, keeps you company.

## Run it

```sh
cd code
cargo run --release -- ~/some/project   # from source
macos/make-dmg.sh                       # Kalpa Code.app and a .dmg, in target/mac/
pc/make.sh                              # for Linux and Windows, with Docker: a .deb, a .tar.gz and an .exe
```

You need Rust and the Xcode command line tools. The app is signed ad hoc, so on another Mac the first
start needs right-click ▸ Open.

**Linux** (x86-64, glibc 2.35 or later) needs a Vulkan driver. It was tried on Debian 13 and Ubuntu 24.04 under X11, with a software
driver; Mesa 23.2's, which Ubuntu 22.04 has, left the window black. **Windows** (x86-64, 10 or later) is built from here too, and has
not been run on a Windows computer yet. On both, ⌘ is Ctrl, the menu is the button at the top left, new versions are downloaded from
the page, language tools aren't fetched for you, and there is no voice. On Windows, extensions that need what Node has don't run.

## What works

- **Workspaces:** one or several folders, `.code-workspace` files, session restore, recent folders.
- **Editing:** several cursors, folding, minimap, split editors, colours for about 260 languages, brackets coloured by depth. Find and replace, in one file or
  in all of them, take patterns and `$1`, `\n` or `\u$1` in the replacement as in VS Code.
- **Claude Code:** a panel that drives the `claude` program you have, with the look of Claude's own extension for VS Code. If that
  extension brings a newer `claude` than the one you installed, the newer one is used, for its models. You
  approve each edit, or only some of its changes, and can review and undo everything a conversation changed.
  Conversations open side by side in tabs (⇧⌘Esc) and can be renamed, grouped and archived. One that is open in several windows stays the same in all of them. `/` lists commands, models and modes; `@` and ⌥K mention files.
  The model and what Claude may do are in the message box; below it are how full the conversation is and how long the prompt cache lasts.
  Point at a message of yours to fork the session from there, or to rewind the session, the files Claude edited, or both.
- **Voice:** the microphone button dictates a message, and the one beside it is a voice chat: pause to send, and the answer is read
  out. It uses the speech recognition and voices of macOS. For another language than your Mac's, set `kalpa.voiceLanguage`, such as `en-IN`.
- **Languages:** suggestions with imports, errors, go to definition or to a name anywhere (⌘T), references, rename, quick fixes and parameter hints,
  from rust-analyzer, gopls, clangd and others when they are on the Mac. For TypeScript, JavaScript, Python and HTML the app
  offers to download the tool. CSS, SCSS and Less have suggestions built in, but no error checking.
- **Git:** status, stage, commit, amend, undo, branches, pull, push, stash and clone. History of a branch, every branch or one
  file, with cherry-pick and revert. Changes side by side or in one column, Accept Current / Incoming / Both on conflicts, and
  who wrote a line (`Git: Show Line Authors`).
- **Panel** with Problems, Output (Git, language servers and the app itself), Debug Console and Terminal.
- **Debugger** for Rust, C, C++, Swift, Go, Python, JavaScript and TypeScript. F5 starts the open file, project or a `.vscode/launch.json` entry; F9 or
  a click beside the line number sets a breakpoint, and a right-click there adds a condition or a log message. F10 steps over,
  F11 into and ⇧F11 out (macOS uses F11 for Show Desktop until that is turned off in its settings). Rust, C, C++ and Swift need
  Xcode's command line tools; for Go and Python the app offers to download a debugger.
  JavaScript and TypeScript run in your own Node or Deno, and nothing more is needed. Breakpoints also work in what Vite,
  webpack or Next.js makes of a file. Web pages, Bun and worker threads can't be debugged yet.
- **Tasks** from `.vscode/tasks.json` or a `.code-workspace` file, and ones found in Cargo, Go, Swift, make and npm projects.
  ⇧⌘B builds. They run in the terminal, and errors from the usual compilers go to Problems. `dependsOn`, inputs, variables,
  background tasks and `preLaunchTask` work. Tasks set to run when a folder opens don't start by themselves, and task types
  or `${command:…}` that come from an extension don't work.
- **Keyboard shortcuts** can be changed on their own page (⌘K ⌘S) or in `keybindings.json`, written as in VS Code. Of the
  `when` conditions only those about the editor and terminal having the keyboard are understood; the page lists lines it can't use.
- **Unsaved work** is copied aside as you type, and comes back after a crash or power cut, files without a name included.
- **Terminal, search across files, command palette, settings** with VS Code's names and shortcuts.
- **Big projects:** tried with VS Code's own source, about 22,000 files. A search through all of it takes about a second.

## Extensions

Extensions come from Kalpa's own library, [Open VSX](https://open-vsx.org), a `.vsix` file, or your VS Code folder (Import from VS Code).

Kalpa's library has Dart, Flutter, Lua, Markdown, Terraform and TOML. They have no code of their own: each says which programs of the
language Kalpa Code runs. They are listed in the Extensions panel and at https://kalpa.nimbusgo.space/code, and are kept up to date
(`extensions.autoUpdate`). How to make one is in [library/README.md](library/README.md).

Extensions made for [Zed](https://zed.dev/extensions) have a list of their own: choose **Zed** under the search box. Their themes, file
icons and snippets work, and are turned into the form that VS Code's have when you install them. Their languages and language servers
are WebAssembly programs, which Kalpa Code doesn't run, so an extension that has only those says Not supported.

| In the extension | Here |
| --- | --- |
| Color themes, file icons, snippets, grammars, language rules | Work |
| Language support that is a program of its own | Kalpa Code runs that program directly |
| JavaScript of indent-rainbow, TODO Highlight and Bracket Pair Colorization Toggler | Runs, without Node |
| JavaScript of Auto Rename Tag, Todo Tree, Tailwind CSS IntelliSense, ESLint and Prettier | Runs, without Node, once you allow it |
| Other JavaScript (GitLens, extensions' own debuggers…) | Doesn't run yet |

JavaScript runs on QuickJS, in a small process beside the app that starts only when an extension needs it. It can read files,
but not write any, start programs or use the network. An extension that hangs or takes too much memory is stopped and the
others go on; `Developer: Restart Extension Host` starts it again.

Some extensions need more than that. Kalpa Code asks once for each of them, and none of its code runs before you choose Allow.
From then on it can change files, start programs and use the network, as every extension can in VS Code. The page of the
extension has a button to change your answer, and uninstalling it forgets the answer.

Tailwind CSS IntelliSense works in projects that use Tailwind: class suggestions with their colors, the CSS of a class under the
pointer, warnings with fixes, and "Tailwind CSS: Sort Selection" in the command palette. The check that proposes shorter class names
is off, as it makes the start slow; `"tailwindCSS.lint.suggestCanonicalClasses": "suggestion"` in the settings turns it on.

ESLint works in projects that have ESLint 8 or later installed: marks, quick fixes, "ESLint: Fix all auto-fixable Problems", and fixes on
saving with `"editor.codeActionsOnSave": { "source.fixAll.eslint": "explicit" }`. It runs the ESLint of the project.

Prettier formats the languages it knows, with the project's own Prettier if it has one and its own copy otherwise, by the rules in
`.prettierrc`, `.editorconfig` and `.prettierignore`. "Format Document" and "Format Selection" use it, and saving does with
`"editor.formatOnSave": true`. Where a language server can format too, the extension goes first; `"editor.defaultFormatter"` decides
otherwise. Settings can be for one language: `"[css]": { "editor.formatOnSave": false }`.

An extension with a side panel, such as Todo Tree, has its icon under the others at the left, and its menus and buttons in the panel.
What it wants to find again, such as folders you closed, is kept in `extension-data` in the app's folder.

Commands of extensions are in the palette and can have shortcuts. Their settings go in `settings.json`, under the names they have in VS Code.

Each extension has a badge, Supported or Not supported, in the list and on its page. **Ask for support**, on the page of one that isn't,
opens a ticket for it on GitHub in your browser, for you to check and send. It has the extension's name and version, Kalpa Code's version
and your system in it. GitHub is asked first whether there is a ticket for that extension, and then you get that one.

## Fixing problems with Claude

While Claude Code is signed in, a file with errors or warnings has a card at its top right. **Fix line** fixes one and **Fix all issues**
fixes all of them, and one that is opened can be explained first. The changes are made in the open file, not saved, and one undo takes them back.
Nothing is sent before a button is pressed. Then Claude gets the text of that file, or of a large one the part around the problems, and
it counts toward your Claude usage. Claude can't use tools for this. `kalpa.problemsCard` turns the card off, and "Fix All Problems with Claude" is in the palette.

## Updates

Once a day Kalpa Code asks kalpa.nimbusgo.space for a new version of itself and of the extensions from its library, and nothing else is
sent. A new version is offered with what changed. It is downloaded when you choose Update, checked against Kalpa's signature, and
takes over when you quit or restart. If the connection drops, it goes on from where it stopped, also after a restart of the app; so do
extensions from the library and language tools. What has come waits in `downloads`, beside the settings. `kalpa.checkForUpdates` turns that off, and "Check for Updates…" looks at once.

To publish one: raise the version in `Cargo.toml`, say what changed in `CHANGES.md`, and run `macos/make-dmg.sh`, `pc/make.sh`,
`kalpa publish-code --app` and `../server/send-code.sh`. The signing key is `keys/kalpa-code.key`. Git ignores it, and without it no
Kalpa Code that is already installed can be updated, so keep a copy somewhere safe.

## Files

Settings are in `~/Library/Application Support/Kalpa Code/settings.json`, with `keybindings.json` and the copies of unsaved
work (`backups`) beside it. On Linux that folder is `~/.config/kalpa-code`, and on Windows `%APPDATA%\Kalpa Code`. Changes to settings and shortcuts count as soon as they are saved, whichever program saved them.
`KALPA_CODE_HOME` moves that folder.

## Tests

`cargo test`. To see the window without using the screen, build with `--features shot` and set `KALPA_CODE_SHOT`
to a list of steps (see the end of `src/main.rs`).
