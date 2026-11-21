# ADR-0005: Native builds after the bootstrap

- Status: Accepted
- Date: 2026-11-21

## Context

Phase 0 left us with a stage 1 toolchain (GCC, glibc, binutils) for both arches. Phase 1 needs ~70 more
packages, several of which (perl, python, systemd, openssl) are hard to cross-compile. ADR-0004 also promised
that from Phase 1 on, packages would be built without the build container's compilers.

## Decision

Repo policy lives in `kalpa.toml`, not in recipes (a recipe describes a component; the policy describes how this
repo builds and ships components):

- `build.host`: recipes cross-compiled with the build container's tools and our stage 0 compilers, with their
  in-repo deps at `/sysroot` and `/tools`. These are `@toolchain`, `@base` and `@kernel`.
- `build.host_tools`: dependency names host builds take from the container (`make`, `bison`, ...), even though
  recipes of the same name exist. They are not edges in the build graph.
- Everything else builds **natively**: the sandbox root is assembled only from our packages, so neither the
  container's compiler nor its libraries can leak in. On the M1 build host, aarch64 runs natively and x86_64
  runs through Rosetta.
- `build.base`: packages unpacked into every native root (shell, coreutils, make, compiler, ...), so recipes
  don't each list them. `@base` is the cross-compiled set that makes native builds possible.
- `build.inputs`: extra repo folders a recipe reads (the kernel config fragments in `kernel/`), bound at
  `/build/inputs/<folder>` and included in the recipe hash.
- `filesystem` is a build-root skeleton (`/bin` → `usr/bin`, a minimal `/etc`); images never contain it.
- Libtool `.la` files and `info/dir` are removed from every package automatically.

## Consequences

- `@base` packages are compiled by our toolchain but orchestrated by the container's `make`/`sed`. Rebuilding
  them natively (flip them out of `build.host`) is a cheap later independence check.
- x86_64 native builds are slower (emulated). Kernels stay cross-compiled, which is fast on either arch.
