# kalpa

Kalpa OS's build tool (Go). Phase 0 covers recipes, the dependency graph, sandboxed builds and signed packages.

```sh
cd tools/kalpa && go build -o ../../out/kalpa ./cmd/kalpa

kalpa check [target...]          # validate recipes + graph (any OS)
kalpa graph @core | dot -Tsvg > core.svg
kalpa graph --format order @core # build order
kalpa keygen                     # keys/kalpa-dev.key + .pub
kalpa build [--arch aarch64] [--host-tools] [--force] [--keep-work] @toolchain   # Linux only
kalpa verify out/packages/x86_64/*.kpk
kalpa repo index --arch x86_64
```

A target is a recipe name or `@group`; every folder under `recipes/` is a group.

| Package | Job |
|---|---|
| `internal/recipe` | parse and validate `recipe.toml`, load the tree, groups, graph, cycles, DOT |
| `internal/builder` | one driver per build system → commands with fixed sandbox paths |
| `internal/sandbox` | bubblewrap backend; no network except fetch steps |
| `internal/source` | sha256-addressed source cache, safe unpacking (gz, bz2, xz, zst) |
| `internal/build` | fetch → unpack → sysroot → build → split → package |
| `internal/repo` | `.kpk` writer/reader, `index.json` |
| `internal/sign` | Ed25519 keys and detached signatures |

Formats and rules: [ADR-0003](../../docs/adr/0003-package-format.md). Why builds need Linux: [ADR-0002](../../docs/adr/0002-build-host.md).

```sh
go test ./...
```
