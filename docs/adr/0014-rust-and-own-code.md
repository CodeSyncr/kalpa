# ADR-0014: Rust toolchain, extra sources, building our own code

- Status: Accepted
- Date: 2026-11-21

**Rust from source:** `recipes/core/devel/rust` builds Rust 1.100.0 (rustc, std, cargo, clippy, rustfmt) with
its bundled LLVM (targets X86, AArch64, ARM, RISCV, WebAssembly), as a native build in a root of our packages.
Rust's bootstrap needs the previous release (stage 0). We take it from static.rust-lang.org at the versions and
sha256s listed in the source tree's `src/stage0`, the same trust step as building GCC with the host's compiler
in ADR-0004. A later Rust release can bootstrap from our own previous build instead. Targets use Rust's
`<arch>-unknown-linux-gnu` triples with our GCC as linker; no custom target spec.

**`[[source.extra]]`** (extends CLAUDE.md §6.1): extra files a build reads as they are, each with `url`, `sha256`
and an optional `arch`. They are fetched and checked like the main source, then bound read-only at
`/build/extra/<file name>`. Rust's stage 0 tarballs use it.

**Our own code** (`daemons/`, `compositor/`, `shell/`, ...) builds from the repo: `url = "repo:<path>"` copies
that folder into the build, and its contents count in the recipe hash, so a change rebuilds it. Rust crates and
Go modules download in the build's fetch step (the only networked step), pinned and checked by `Cargo.lock` /
`go.sum`.
