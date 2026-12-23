# ADR-0032: Go as a Kalpa package

- Status: Accepted (2026-12-22)
- Date: 2026-12-22

## Context

Kalpa's build tooling, update server and store backend are written in Go (CLAUDE.md §3).
Recipes already list `go` as a build system. Until now, though, Go only ran on the build host:
`tools/kalpa` is built there, and no package needed Go inside a build.

Anuvad's SDK changes that. Its assembly (`anuvad/sdk/assemble.sh`) builds `sdk/mig`, a Go program
that turns Mach interface definitions into headers. Anuvad's Mach-O libraries are built from
that SDK as Kalpa packages, so their builds need Go in the build root. Developers on Kalpa will
want Go as well.

Go's compiler is written in Go, so building it needs an earlier Go release first.

## Decision

**`recipes/core/devel/go`** builds Go from its source release, starting at 1.27.5, with
`make.bash`.
- It installs to `/usr/lib/go`, with `go` and `gofmt` linked into `/usr/bin`.

**Stage 0 is go.dev's prebuilt Linux release of the previous minor version**, 1.26.12, for the
build's CPU.
- It is fetched as a `[[source.extra]]` with go.dev's published sha256, used only inside the
  build, and not shipped.
- This is the same trust step as Rust's stage 0 (ADR-0014) and Swift's (ADR-A005).
- Once Kalpa has a `go` package, a later Go release can bootstrap from it instead.

**Builds stay offline.** Inside a build `GOTOOLCHAIN=local`, so a `go` line in a module never
downloads another toolchain. Go modules come in through the build's fetch step, as ADR-0014
already says.

**`unifdef`** (BSD) joins it in `recipes/core/devel`: the SDK passes xnu's headers through it, as
xnu's own install does.

## Consequences

- The Anuvad SDK, and the Mach-O libraries built on it, can be built as Kalpa packages.
- Kalpa ships a Go toolchain that developers can use.
- The `go` build system named in CLAUDE.md §6.1 now has a compiler for recipes that use it.
