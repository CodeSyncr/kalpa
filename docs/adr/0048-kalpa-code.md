# ADR-0048: Kalpa Code, a native code editor

**Status:** Accepted · 2026-12-28 · JavaScript extensions added 2026-12-31 · own library and updates added 2027-01-01

## Context

Kalpa needs its own code editor: laid out like VS Code, with workspaces, extensions and Claude Code built
in, and light on memory. It comes to the Mac first. The first plan was to put VS Code's own engine in a
native window. That keeps every extension, but it also keeps Node and a web view, which are where the
memory goes. The owner ruled it out: it must be purely Rust.

## Decision

**Native Rust on the GPU.** `code/` is one crate drawn with GPUI. Colours come from `irosashi`, a pure Rust
reader of VS Code's grammars and themes. The terminal is Alacritty's emulator. Text is held in a rope, and
colours are worked out only for lines that are shown.

**Extensions are data.** Themes, file icons, snippets, grammars and language rules are read from VS Code
extensions as they are. JavaScript is run only for extensions that were tried here (see below), and is dropped
when any other is unpacked. The registry is Open VSX, because Microsoft's marketplace is only for Microsoft's products; for the same reason `ms-*`
extensions aren't copied when importing from VS Code. Each extension is marked Supported or Not supported:
supported means that what it is mainly for works here, through its data or a language server. For one that isn't, the page
offers a ticket on GitHub. The app only fills it in, and the browser shows it before anything is sent, so the app needs no
GitHub account. It looks for an open ticket with the extension's name first, so that wishes gather in one place.

**Claude fixes problems by naming changes, not by making them.** The card over the text (`code/src/fixes.rs`) runs `claude -p` once,
without tools, MCP servers or project settings, and asks for a list of edits in a fixed shape. The app finds each edit's place in the text as it is by then, by whole lines,
and leaves out an answer that doesn't fit. So text in a file can't get Claude to do anything but suggest edits to that file, and typing meanwhile does no harm.
The card shows only if `claude auth status` says that somebody is signed in.

**JavaScript extensions run on QuickJS**, a small engine written in C. The owner allowed that on 2026-12-29: C may be used
inside, Node may not. V8, the engine inside Node, is faster but far bigger. The program starts itself a second time with a hidden
argument (`code/src/host.rs`), once for each window, and only if an installed extension has code that runs here. The `vscode`
module that extensions ask for was written for this (`code/assets/vscode.js`). It has what the ones tried so far need, and
most of what is near to that. Whether it is enough can't be told from outside, so an extension is tried first and then added
to the list in `code/src/extensions.rs`. In it now: indent-rainbow, TODO Highlight and Bracket Pair Colorization Toggler.
Before any of the code of these three runs, the process closes itself off with macOS's sandbox. It can read files, but not write any, start
programs or use the network, and extensions only get at files in the open folders. The rest the app does for them, such as
changing a setting it knows.
Typing never waits for an extension. The helper is sent what changed in a text, and only if some extension listens. What it
wants marked is meant for the text it knew, so the marks are first moved along with what was typed since. An extension that
takes ten seconds of processor time in one go, or fills 256 MB, is stopped and named, and the helper starts again without it.
Marks show over a selection and under what was searched for, as in VS Code.

**Extensions that need files, programs or the network run in a second process, once the user allows them.** VS Code gives all
that to every extension without a word. Here each such extension asks once, by name, and nothing of it runs before the answer.
The answer is kept in `state.json`, can be changed on the extension's page for all windows at once, and is forgotten when the
extension is uninstalled. The ones that need no leave stay in the closed process, so allowing one doesn't open the others.
Node's own modules were written for this, in JavaScript (`code/assets/node.js`) with the outside work in Rust
(`code/src/node.rs`): files, programs, sockets, web requests, streams, hashes, compression and so on. AWS's LLRT has many of them for
QuickJS, but in a beta that needs an older engine and an async runtime. Where an extension starts Node itself, as those with a language
server do, it gets this program in Node's place, with the same line for messages. Each module was compared with the real Node on
the same scripts. In this list now: Auto Rename Tag, language server included, Todo Tree, Tailwind CSS IntelliSense and ESLint. There may be 768 MB for these, as large
extensions need it.

**Side panels of extensions are drawn by the app.** (`code/src/views.rs`) The helper keeps what the rows of a tree stand for, and sends
the ones in sight as one flat list, only while someone looks at them. Clicks go back by a row's key. Icons, buttons and menus
come from the manifest, with their conditions (`code/src/when.rs`). Extensions look for `rg` in VS Code's folder, so they get one: this
program under that name, searching with ripgrep's own libraries (`code/src/rg.rs`). An option it doesn't have is refused by name.

**ESLint runs the same way.** (`code/src/eslint.rs`) The server of its extension loads the project's own ESLint, plugins and configuration,
which can be ES modules, so `require` loads those too. Its answers were compared with the real Node in projects with ESLint 8 and 9.

**The library has extensions that are only data.** (`code/library/`, `code/src/kit.rs`) Dart, Flutter and others come with a language server
and a debug adapter from their makers. Their VS Code extensions are mostly glue around those, tied to parts of VS Code that aren't here.
So a manifest says which programs to run, with what, and what to offer in the palette. It can start programs, so it is
trusted only when it came from the signed library; one from anywhere else asks first, as other extensions do. The names `kalpa.*` on
Open VSX are not shown, so nobody can pass for the library.

**What comes from Kalpa's server is signed, and the server isn't trusted.** (`code/src/library.rs`) `kalpa publish-code` writes two lists,
of extensions and of the app, signed with Ed25519 like Kalpa's releases (ADR-0010) but with a key of their own. They name every file by
its SHA-256. The public key is built into the app. A list that was changed counts as no list.

**The app replaces itself.** (`code/src/update.rs`) Sparkle, the usual way on the Mac, is a framework as large as what is needed of it is
small. The new version is unpacked beside the settings and checked while the old one runs. It then waits for the old one to end, takes
its place, and starts again if that was asked. If anything fails the old one stays. Where the app can't be replaced, such as on
the disk image, the download page opens instead.

**Downloads go on where they stopped.** (`code/src/resume.rs`) What has come is kept under the hash of the whole file, so a next try,
even after the app was closed, asks the server only for the rest. Lost connections are tried again a few times first. The file counts
only once its hash is right; a damaged beginning is thrown away and fetched again. This serves updates, the library and language tools,
whose hashes are known beforehand. Extensions from Open VSX have none, so they start over.

**Languages come from language servers** that are programs of their own, such as rust-analyzer, gopls and
clangd. One starts with the first file that needs it and stops when the last is closed.
TypeScript 7 (Go), ty and ruff (Rust) and SuperHTML (Zig) do TypeScript, JavaScript, Python and HTML without
Node. The app offers to download them, each at a version and SHA-256 fixed in `code/src/tools.rs`, so updating
one means changing it there. A `tsc` on the PATH is never used, since it may be an older one that needs Node.
No native server for CSS was found, so its suggestions come from data in the app.

**Tailwind's language server runs beside the file's own.** (`code/src/tailwind.rs`) Only the server of the Tailwind CSS IntelliSense
extension is run, by the editor itself and in the process for allowed extensions; the rest of the extension only passes messages on.
It starts when the extension is allowed and the project uses Tailwind (`package.json`, a `tailwind.*` file or a stylesheet says so).
Suggestions, hovers, warnings and fixes of both servers are put together. `tailwindCSS.lint.suggestCanonicalClasses` is off unless
the user turns it on: with it the first list took 17 seconds and 430 MB, without it 2 seconds and 180 MB.

**Debugging speaks the debug adapter protocol** to adapters that need no Node: Apple's `lldb-dap` from Xcode's
tools for Rust, C, C++ and Swift, Delve for Go and debugpy for Python. The last two are downloaded on request,
pinned like the language tools. `launch.json` is read as VS Code writes it, with
`preLaunchTask` and `postDebugTask`.

**JavaScript and TypeScript are debugged without an adapter.** The ones that exist need Node, but Node and Deno have
a debugger built in, which speaks the Chrome DevTools Protocol. `code/src/cdp.rs` turns that into the debug adapter
protocol, so the rest of the app sees one more adapter. Node loads a small file first (`code/assets/debug-boot.cjs`),
which opens the debugger in the program and in each one it starts. What runs is often not the file itself but what a
compiler or bundler made of it, and breakpoints have to be there before that runs. So the program is held for a moment
before a file with breakpoints runs, and before a module whose source map names one. Without breakpoints nothing is held.
`code/src/srcmap.rs` reads the maps. Steps pass through code that is in none of the reader's files. Who called what across
an `await` is only remembered while there is somewhere to stop, because it makes each `await` some twenty times slower;
`"showAsyncStacks": false` in `launch.json` turns it off. Deno waits to be told to go once it has loaded everything and
forgets being told before, so it is told until it first stops. Not yet: web pages, Bun (another protocol) and worker threads.

**Git is the installed `git` program.** Nothing here writes to a repository in any other way. Files are named to it
literally (`GIT_LITERAL_PATHSPECS`): to git `[id].ts` is a pattern that also fits `i.ts`, so discarding one would discard
both. Actions wait for the one before them, and for a moment if another program is at work in the repository.

**Finding and replacing** follow VS Code. A match stays within its line unless the pattern speaks of line ends (`\n`, `\r`
or `\W`), or replacing `\s+$` with nothing would join lines. Replacing in all files covers every match, also those that a
list cut at 5,000 doesn't show. In a file that is open with unsaved changes it happens in the editor and isn't saved.

**What other programs change** is watched for and told to the language servers, which don't look by themselves: Git, builds,
Claude and other editors change files all the time.

**Claude Code is a native panel** that drives the installed `claude` program over its JSON protocol. Every
edit it asks for is shown as a diff to allow or decline. It starts with the first message and is let go
after five idle minutes; the conversation resumes by its id.
It follows the layout and behaviour of Anthropic's own extension, but none of that extension's code, styles or
artwork is used: it is all rights reserved, and it needs a JavaScript engine and a web view. Sizes and shades were
measured from its pictures and mixed from the theme; the spark is Codicons' and the serif is one macOS has. Kalpa Code's own
character stays out of the panel. Of the `claude` programs on the Mac, its own and those inside the extensions of VS Code and
its relatives, the newest runs, because only a new one knows the new models; nothing is updated or changed. Allowing only part of
an edit sends the program a smaller edit, and a hook then tells Claude what was left out, or it would believe
all of it was made. A conversation's changes can be reviewed and undone from what each file held before its first
edit; what a shell command changed isn't known to it. Each open conversation is a `claude` process of its own.
**Going back to a message** uses the program's own means: it keeps files as they were at each message, and copies a
conversation up to an answer. A rewound session is such a copy, made only with its first message; the old one is archived then,
so nothing is lost. Shell commands' changes aren't tracked, which the question says, and a file with unsaved edits stops it.
A conversation's new name is written as Claude Code writes it, at the end of the conversation's own file, so its
terminal shows it too. Groups and the archive are ours alone, in `conversations.json`; archiving deletes nothing.
A terminal that has the conversation open writes back the name it started with, so the name chosen here is kept
there too, with the names it replaced: those lose to it, and any other name counts as a newer rename.
The figures below the message box come from the program itself: what fills the conversation and what is left of the plan
cost nothing to ask for, so it runs for half a minute when the panel first shows. The prompt cache lasts as long as each reply says it was
made for, five minutes or an hour, counted from the last reply. The model and effort chosen last hold for new conversations, before
those in the settings of Claude Code.

**Voice uses what macOS has**, through `code/src/voice.rs`: its speech recognition, on this Mac wherever the language allows
that, and its voices. The dictation in Anthropic's extension goes to a service of theirs that isn't open to other programs.
None of it is set up before it is first used. In a voice chat only one side has the word: the
microphone is closed while Claude works or speaks, so he never hears himself. Permissions and questions are announced,
but answered on the screen.

**One conversation in several windows** runs one `claude`, not one in each: two would write to the same saved
conversation and split it. The window that runs it sends the others what changed, and they pass on what is said,
answered or stopped there. If that window closes while Claude is at work, the program goes on in another one that
shows the conversation. A terminal, or another app, runs its own and isn't followed.

**Tasks** read `tasks.json` as VS Code writes it and run in the terminal. Problem matchers are patterns of our own
for the usual compilers, or the file's. They read all that a task says, not the terminal, which only keeps its newest
5,000 lines. A task marked to run when its folder opens is not started: opening a folder
someone else made should never run its commands.

**Keyboard shortcuts** use VS Code's command names and file format, so a person's own file can be brought over.
What can't be honoured is listed on the page rather than ignored in silence.

**Unsaved text** is written to a copy at most once a second while it changes. After two failed starts the copies are
set aside as plain files, so that a file which crashes the app can't keep it from opening.

**Ketu** is the character: a comet, named for the comets' place among the nine grahas, with two text cursors
for eyes. It streams while you type and circles while Claude thinks. It rests between gestures, so it costs
nothing when nothing happens. Reduce motion stills it, and panels then change at once (ADR-0047).

## Consequences

- With the Kalpa repository open the app holds about 60 MB on screen (macOS's own footprint figure, no
  language server running). Language servers and Claude are separate programs with memory of their own.
- rust-analyzer starts when a folder with a `Cargo.toml` opens and prepares at once, so the first suggestion
  is instant and not 12 seconds late. On Kalpa Code itself it peaks near 3 GB for a moment and settles at
  1.6 to 2.2 GB. Without preparing it peaks at 2.3 GB and settles at 1.6 GB once completion is used. It stops
  when the last Rust file closes.
- Files over 20 MB or 300,000 lines are not coloured, the same limits VS Code uses, and lines over 10,000
  characters are plain and always wrap. Drawing must never copy a whole line: a single 11 MB line once took 700 MB.
  Far down a big file colours are a guess from the indentation until everything above has been read. A guess can be
  wrong inside a long comment or text.
- Lists with thousands of rows (files, matches, problems, changes) draw only the rows that show.
- The helper for JavaScript extensions holds about 7 MB with an ordinary file open and 19 MB with one of 10,000 lines
  (three extensions running). Typing a letter there costs the app itself about 0.6 ms more. Without such an extension
  no helper runs.
- The process for allowed extensions holds 23 MB with Auto Rename Tag, and its language server 21 MB more, for each window.
- Todo Tree's process holds 32 MB in a small project, and 65 MB with 12,000 comments, which take it about 11 seconds to list. By its own default it stops at 200 KB of search results, some 2,000 comments;
  `todo-tree.ripgrep.ripgrepMaxBuffer` raises that. What it sets for a workspace goes into the user's settings, as there are no others here.
- Tailwind's server holds about 220 MB in the largest project tried, for each window with a Tailwind project, and is idle after 5 seconds.
- Tailwind's server gives as many suggestions as with the real Node in four projects (versions 3 and 4). It can't load
  `@tailwindcss/oxide`, a native add-on, so it doesn't work out by itself which files belong to which stylesheet.
  A change in a file that a Tailwind config imports is seen after a restart.
- Flutter was tried on macOS only, not on a phone, a simulator or the web. Terraform's own commands weren't tried, as it wasn't on the Mac. The library's
  Lua, Markdown, Terraform and TOML servers hold 17 to 88 MB each.
- The app is signed ad hoc, without a Developer ID. macOS blocks a copy that was downloaded in a browser until it is allowed in
  System Settings, and may ask again for the microphone after an update.
- A signed list has no date limit, so a server could go on showing an old one. The app never goes back to an older version for it.
- Panels of extensions show trees only. Those with web pages, views inside the Explorer, drag and drop and checkboxes are missing.
- ESLint's server holds about 140 MB in a small TypeScript project, and is idle after 2 seconds. An ESLint that is installed while the project is open is seen after "ESLint: Restart ESLint Server".
- GitLens and most other JavaScript extensions, their debuggers among them, don't work. They need more of the
  `vscode` module (suggestions, language servers, web pages), and to be tried.
- Missing from Node's modules: web servers, Brotli, encryption, worker threads and native add-ons. A program that an allowed extension starts
  on purpose to outlive it (`detached`) goes on after the app ends, as with Node.
- Auto Rename Tag can miss a letter when they come about 60 ms apart or closer: its server waits 20 ms, and it ignores
  what is typed meanwhile. That is in its own code.
- Settings of extensions are changed in `settings.json` only. Extensions that wait for a language or a file before they start
  (`onLanguage:`, `workspaceContains:`) aren't started for it yet; none of those that run here does.
- macOS asks for a password the first time a program is debugged with lldb or Delve, unless Developer mode is on
  (`sudo DevToolsSecurity -enable`). The app says so if starting takes long, and never turns it on itself.
- Codicons, Seti icons, themes and snippets come from VS Code (MIT and CC BY 4.0); see
  `code/assets/THIRD-PARTY.md`.
- The same crate runs on Linux, so it can come to Kalpa itself. It was used on Debian 13 and Ubuntu 24.04 under X11 with a software Vulkan
  driver. With Mesa 23.2's the window stays black. Wayland, a real graphics card and a HiDPI screen weren't tried.
- The helper is only closed off by the system on macOS. Elsewhere it has no functions to write files, start programs or use the network,
  but nothing else holds it back.
- Windows is built on Linux with `cargo-xwin`. The toolkit wants its shaders from Microsoft's `fxc.exe`, so they are kept ready-made in
  `code/pc/shaders`, tied to the toolkit's source by its hash. `node.rs` needs Unix, so extensions that were allowed more don't run there.
- Prettier's process holds 26 to 34 MB. Its results are the same as those of the real Node for nine kinds of files.
- Zed's extensions come from the list that Zed's own editor uses (`api.zed.dev/extensions`). It needs no sign-in, but Zed doesn't document it
  for others, and its terms forbid seeking access to non-public APIs. Ask Zed before a version with this list is released.
- `zed.rs` turns a Zed package into a VS Code-style extension when it is installed, so the rest of the app knows one form only. Of 1,631
  extensions found in the list in January 2027, 804 are only themes, icons or snippets. Of 190 packages tried, 183 could be converted; the others
  held only languages or nothing. None of Zed's code is used.
- Zed's languages (tree-sitter grammars) and language servers are WebAssembly. They would need a WebAssembly engine and a second way to
  colour text beside TextMate.
