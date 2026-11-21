# Gate 0 evidence: build system and toolchain bootstrap

- Date: 2026-11-21
- Build host: Docker Desktop on an Apple M1 (arm64 Linux VM, 8 CPUs, 12 GB), data on an external SSD (ADR-0002)
- Builder image: `tools/builder` (Debian trixie + bubblewrap); every recipe built inside bubblewrap, no network after fetch
- Commands: `kalpa build --host-tools --force --arch <arch> @toolchain`, then `tests/toolchain/gate0.sh x86_64 aarch64`

## Checklist (PHASES.md, Gate 0)

| Check | Result |
|---|---|
| `kalpa build @toolchain` produces stage 1 GCC + glibc for both arches | **Pass**: GCC 16.2.0 and glibc 2.44 for x86_64 and aarch64 (10 packages each) |
| A hello world built with it runs under QEMU user mode for aarch64 | **Pass**: built by our stage 1 GCC inside a root made only of our packages; C and C++ both run under `qemu-aarch64` (and `qemu-x86_64` for x86_64) |
| Rebuilding the same recipe twice gives identical package hashes (5 recipes) | **Pass**: linux-headers, binutils, gmp, mpfr, mpc on both arches; `.kpk` and payload sha256 identical (10/10) |
| `kalpa graph @core` renders the DAG with no cycles | **Pass**: 10 recipes, no cycles; [phase0-core-graph.svg](phase0-core-graph.svg) |

Also checked: every GNU tarball matches its maintainer's GPG signature (GNU keyring); the kernel tarball matches kernel.org's signed sha256 list.

## Reproducibility (first build vs second build)

```
-- x86_64: first vs second (kpk sha256, payload sha256)
linux-headers  IDENTICAL  00bfc0ae19c004a9
binutils       IDENTICAL  8235999e463455de
gmp            IDENTICAL  4511413aa442597b
mpfr           IDENTICAL  2e560973b6777092
mpc            IDENTICAL  f73e02db91d01b0b
built  linux-headers-6.18.64-1.aarch64.kpk  kpk 7ffdda5eca7227d1d12ef74799520703ad42eca0943868896cca2675c6d59dd7  payload 577766afc1e805b0321f99160e63a0c878a510fa79c6f0e77a7e7b8f1b2d2d3c
built  binutils-2.47-1.aarch64.kpk  kpk cad6742726fdc25adee2e63cf1204124e8e41531366f4330d0ee3e176c2ded6c  payload 3ed463398cbd297c7bdcca11127a4333834901e1fee9e36c26cfd7f9d0718904
built  gmp-6.3.0-1.aarch64.kpk  kpk 1fcc5b23eb53d659b0b0a4e5b5f1117787a58d3a7442cc4759e1758c8e216699  payload f5d8601613b77aa5df99fc28df526c167a287ee14469c9ec0a3a4e295a564456
built  mpfr-4.2.2-1.aarch64.kpk  kpk 72a52bb275ad422fd7482c55e18a62154aef9530e89f09a8bbbf1600ca593640  payload 77faa87aa2e75530c737a483d9bea2b25188dae12d16ef388d3a2544a981fec7
built  mpc-1.4.1-1.aarch64.kpk  kpk 0c3fbad97cd195535c497bbba005df83b0fd59a314e0799d546d504c831fbc17  payload 83c35e4cc1ea8651a4320b69b9126648b397911ac0d691b995c9727fef1b21d6
-- aarch64: first vs second (kpk sha256, payload sha256)
linux-headers  IDENTICAL  7ffdda5eca7227d1
binutils       IDENTICAL  cad6742726fdc25a
gmp            IDENTICAL  1fcc5b23eb53d659
mpfr           IDENTICAL  72a52bb275ad422f
mpc            IDENTICAL  0c3fbad97cd19553
```

## Hello world

```
== GNU release signatures (cached sources vs ftp.gnu.org .sig, GNU keyring)
binutils-2.47.tar.xz     Good signature from "Nick Clifton (Chief Binutils Maintainer) <nickc@redhat.com>"
gcc-16.2.0.tar.xz        Good signature from "Richard Guenther <rguenth@tat.physik.uni-tuebingen.de>"
glibc-2.44.tar.xz        Good signature from "Andreas K. Huettel (at work) <mail@akhuettel.de>"
gmp-6.3.0.tar.xz         Good signature from "Niels Möller <nisse@lysator.liu.se>"
mpc-1.4.1.tar.xz         Good signature from "Andreas Enge <andreas.enge@inria.fr>"
mpfr-4.2.2.tar.xz        Good signature from "Vincent Lefevre <vincent@vinc17.net>"
binutils-2.47.tar.xz     Good signature from "Nick Clifton (Chief Binutils Maintainer) <nickc@redhat.com>"
gcc-16.2.0.tar.xz        Good signature from "Richard Guenther <rguenth@tat.physik.uni-tuebingen.de>"
gcc-16.2.0.tar.xz        Good signature from "Richard Guenther <rguenth@tat.physik.uni-tuebingen.de>"
== x86_64: stage 1 toolchain
Advanced Micro Devices X86-64
program interpreter: /lib64/ld-linux-x86-64.so.2
gcc (GCC) 16.2.0
compiled by stage 1 gcc inside the stage 1 root:
hello:   ELF 64-bit LSB pie executable, x86-64, version 1 (SYSV), dynamically linked, interpreter /lib64/ld-linux-x86-64.so.2, for GNU/Linux 3.2.0, not stripped
hello++: ELF 64-bit LSB pie executable, x86-64, version 1 (SYSV), dynamically linked, interpreter /lib64/ld-linux-x86-64.so.2, for GNU/Linux 3.2.0, not stripped
-- qemu-x86_64 (user mode):
hello from Kalpa, gcc 16.2.0
hello from Kalpa, C++
== aarch64: stage 1 toolchain
AArch64
program interpreter: /lib/ld-linux-aarch64.so.1
gcc (GCC) 16.2.0
compiled by stage 1 gcc inside the stage 1 root:
hello:   ELF 64-bit LSB pie executable, ARM aarch64, version 1 (SYSV), dynamically linked, interpreter /lib/ld-linux-aarch64.so.1, for GNU/Linux 3.7.0, not stripped
hello++: ELF 64-bit LSB pie executable, ARM aarch64, version 1 (SYSV), dynamically linked, interpreter /lib/ld-linux-aarch64.so.1, for GNU/Linux 3.7.0, not stripped
-- qemu-aarch64 (user mode):
hello from Kalpa, gcc 16.2.0
hello from Kalpa, C++
```

## Packages (sha256 of the .kpk, signed with dev key 98f7779085f1fd33)

```
062eab7301427f41c82b16ee50fa8920444b2aa8ffa3e3979228d183c67f36ae  cross-binutils-2.47-1.x86_64.kpk
5f96f6b96ca136adb99e870d98946e8d4d09e6c271c6008f98a8546406c12909  cross-gcc-pass1-16.2.0-1.x86_64.kpk
00bfc0ae19c004a98f6c7d9dbf3f25583f2a95873b9587e3069fed98f36adceb  linux-headers-6.18.64-1.x86_64.kpk
e56e034f79c1bd9f5c1d98a8a61bb7351293af2baf01d83caecd7cfeb831739e  glibc-2.44-1.x86_64.kpk
390c5e12783c285783c600fd9a61d9b0949a875391923dafa4c5a24c30905255  cross-gcc-16.2.0-1.x86_64.kpk
8235999e463455de463e7dd5eb5b61bd2ab1af1ee5134aa9b6ab3005cf3428d5  binutils-2.47-1.x86_64.kpk
4511413aa442597bd11ad8c4bd8ac7e117f04fe872cc3683c4e209437e01671b  gmp-6.3.0-1.x86_64.kpk
2e560973b67770926161600c102603c589db7613cfc451fa85243be8f104e616  mpfr-4.2.2-1.x86_64.kpk
f73e02db91d01b0bc4df406ff9bf9bba3310c78b820e50f2ebe3a20668f6539d  mpc-1.4.1-1.x86_64.kpk
fee85eed2e6ff01e427ecb208f302b59bf072c0b01abf467c2f32ee3eb236c30  gcc-16.2.0-1.x86_64.kpk
1f49572480bd34eb2aaae2b4f53b2829239e2b50bf21f8c625e7427d79b588f2  cross-binutils-2.47-1.aarch64.kpk
24b839ca07b7d1e299fba24060f0c38c61f3d634fb6b149e310294266e4820a7  cross-gcc-pass1-16.2.0-1.aarch64.kpk
7ffdda5eca7227d1d12ef74799520703ad42eca0943868896cca2675c6d59dd7  linux-headers-6.18.64-1.aarch64.kpk
e3450627e452172903f3443aa105d9716fefdcf8674b730c13d688ab8b0707f4  glibc-2.44-1.aarch64.kpk
38fc7ad6dfb90d02777cbe19da8d58b2574c3910657bca73b9557eeae7690d0d  cross-gcc-16.2.0-1.aarch64.kpk
cad6742726fdc25adee2e63cf1204124e8e41531366f4330d0ee3e176c2ded6c  binutils-2.47-1.aarch64.kpk
1fcc5b23eb53d659b0b0a4e5b5f1117787a58d3a7442cc4759e1758c8e216699  gmp-6.3.0-1.aarch64.kpk
72a52bb275ad422fd7482c55e18a62154aef9530e89f09a8bbbf1600ca593640  mpfr-4.2.2-1.aarch64.kpk
0c3fbad97cd195535c497bbba005df83b0fd59a314e0799d546d504c831fbc17  mpc-1.4.1-1.aarch64.kpk
d3f760b0122c1fb704995ece3e3fad0fad779085414f3d2a7fe707e15de643aa  gcc-16.2.0-1.aarch64.kpk
```

## Problems found and fixed on the way

1. **glibc picked up the host `g++`** for a C++ test helper (pass 1 is C only), producing aarch64 objects in an x86_64 build. Fixed: `CXX` names the target compiler, so glibc disables those helpers instead.
2. **GMP fell back to the host `gcc`** after its configure probe failed under GCC 16's C23 default. Fixed: GMP builds as `gnu17`; GMP/MPFR/MPC have `CC`/`CXX` pinned so a failed probe stops the build.
3. **binutils was not reproducible**: `kalpa` didn't restore archive mtimes, so `make` randomly regenerated `ldint.info` with the host `makeinfo`. Fixed in `internal/source` (with a test); all packages above were rebuilt after the fix.
4. **Test harness**: `qemu-aarch64 -L` used the build host's `/etc/ld.so.cache` and paired our ld.so with Debian's libc. Fixed: the test root gets its own cache from our `ldconfig`.

## Known gaps (not Gate 0 items)

- libstdc++'s C++ module (`import std;`) failed to build (missing `<cfenv>` declarations in the canadian-cross configure); ignored by the build. To fix before C++ module users arrive.
- glibc's own programs use `/usr/lib/ld-linux-*.so` as their loader path; GCC-built programs use the standard `/lib64/...` / `/lib/...` path. Both resolve through the `/lib`, `/lib64` → `usr/lib` symlinks.
- Stage 0 packages depend on the builder image's compiler; true self-hosting (rebuilding inside a root of only our packages) comes with `@core` in Phase 1 (ADR-0004).
