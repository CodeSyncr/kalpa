# Kalpa Code's extension library

One folder for each extension, named `kalpa.<name>`. `kalpa publish-code` packs and signs them, `server/send-code.sh` sends them, and Kalpa Code finds them at https://kalpa.nimbusgo.space/code.

An extension here has no code. Its `package.json` is a VS Code one with one more part, `kalpa`, that says which programs the editor should run:

| In `kalpa` | What it says |
|---|---|
| `servers` | Language servers: `name`, `run` (the program and what it is given), `languages`, `marks` (files that say where a project begins), `init` |
| `tools` | Programs that Kalpa Code can download: `name`, `about`, `mb`, `version`, and for `arm` and `intel` the `url`, its `sha256`, and `bin`, the program inside. A `.zip`, `.tar.gz` or `.gz`, or the bare program, whose `bin` is then the tool's `name` |
| `needs` | What has to be on the Mac already: `program`, `languages`, `say`, `url` |
| `debuggers` | Debug adapters: `type`, `run`, `languages`, `marks`, `if` (`file` that `has` a word), `app` (runs `program` rather than the open file), `first` (a choice to make before the first run), `args`, `test` (`ends`, `run`, and `over`, the event after the last test), `saved` (`ask` the adapter for this after a file is saved, unless `setting` is off) |
| `commands` | For the command palette: `title` with `run` and `marks`, or `ask` and `type` (something to ask the debugger), or `choose` |
| `choices` | Lists to choose from: `title`, `wait`, `run` (prints JSON), and which of its fields are the `name`, `detail` and `value` |

A server or a tool with the name of one that Kalpa Code knows, such as `lua-language-server`, is used for that language. A server that has to be downloaded has the name of its tool. Settings go in `contributes.configuration`, as in VS Code, and servers are told of those that begin with the part of the settings they ask for.

`README.md` is what its page shows. `tested.json` lists the VS Code extensions from elsewhere that were tried and run; it must name the same ones as `extensions.rs`.

Before publishing one:

1. Open a project in Kalpa Code and try everything the readme says.
2. Take checksums from the maker's release page and compare them with the file.
3. Give it a new version. Two different packages never have the same one.
