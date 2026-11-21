# ADR-0004: Toolchain bootstrap

- Status: Accepted
- Date: 2026-11-21

## Context

Phase 0 asks for a stage 0 cross toolchain (binutils, GCC, glibc, kernel headers) for `x86_64` and `aarch64`,
built in a host container, then a stage 1 rebuild. Every later Kalpa package is compiled by this toolchain, so
it must come from our recipes and must not depend on the container's compilers after stage 0.

## Decision

Versions (latest stable on 2026-11-21): GCC 16.2.0, glibc 2.44, binutils 2.47, GMP 6.3.0, MPFR 4.2.2,
MPC 1.4.1, kernel headers from Linux 6.18.64 (long-term support). Target triples are `x86_64-kalpa-linux-gnu`
and `aarch64-kalpa-linux-gnu`.

All toolchain recipes build with `kalpa build --host-tools`: the container's `/usr` supplies `make`, `bison`,
`python3` and similar tools, and the packages of the recipe's in-repo build deps are unpacked into a deps tree
bound at `/sysroot`, with its `tools/` folder also at `/tools` (first on `PATH`).

| Order | Recipe | Built by | Installs to | Runs on |
|---|---|---|---|---|
| 1 | `cross-binutils` | container GCC | `/tools` | build host |
| 2 | `cross-gcc-pass1` (C only, no libc) | container GCC | `/tools` | build host |
| 3 | `linux-headers` | `make headers` | `/usr/include` | target |
| 4 | `glibc` | cross-gcc-pass1 | `/usr` | target |
| 5 | `cross-gcc` (C/C++, our glibc) | container GCC | `/tools` | build host |
| 6–9 | `binutils`, `gmp`, `mpfr`, `mpc` | cross-gcc | `/usr` | target |
| 10 | `gcc` (native, `build ≠ host = target`) | cross-gcc | `/usr` | target |

- **Stage 0** is rows 1, 2 and 5: cross tools for the build host. They're packaged so later builds can unpack
  them, but they never go into an image. Their package arch names the *target*; the binaries run on the build host.
- **Stage 1** is rows 3, 4 and 6–10: a native toolchain for the target, made only from our sources by our stage 0
  tools. This is what goes into images and what compiles everything from Phase 1 on.
- The cross compilers use the container's GMP/MPFR/MPC (they run there). The native GCC uses our target builds.
- Layout: every library goes in `/usr/lib`. GCC's `lib64` multilib name is patched to `lib` for both arches, and the
  glibc package carries `/lib` and `/lib64` symlinks to `usr/lib` so the standard dynamic-loader paths resolve.
  A `filesystem` package takes those symlinks over in Phase 1.
- Libtool `.la` files and `info/dir` are deleted (they hold build paths or change with install order).

## What "stage 1" does and doesn't prove

Gate 0 checks that stage 1 GCC + glibc exist for both arches and that a hello world built with them runs.
Building *inside* a root made only of our packages (true self-hosting) needs a shell, make and coreutils from
our recipes, which arrive with `@core` in Phase 1. That later rebuild is the real independence check.

## Consequences

- The container's compiler only affects stage 0. A change to the container image can change stage 0 packages
  but not the recipes of anything after it.
- `aarch64` stage 1 binaries run natively in the arm64 build container; `x86_64` ones need emulation to run
  (only the gate's tests run them).
