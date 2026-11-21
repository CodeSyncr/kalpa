# Rust 1.100 from source with its bundled LLVM, bootstrapped from the 1.99
# stage0 tarballs in /build/extra (ADR-0014). Offline: crates are vendored in
# the source tarball, and bootstrap finds stage0 in build/cache by checksum.
set -e
case "$KALPA_ARCH" in
  x86_64)  triple=x86_64-unknown-linux-gnu ;;
  aarch64) triple=aarch64-unknown-linux-gnu ;;
esac
cd "$SRC"
date=$(sed -n 's/^compiler_date=//p' src/stage0)
mkdir -p "build/cache/$date"
cp /build/extra/*.tar.xz "build/cache/$date/"

cat > bootstrap.toml <<EOT
change-id = "ignore"

[llvm]
download-ci-llvm = false
targets = "X86;AArch64;ARM;RISCV;WebAssembly"
experimental-targets = ""
ninja = true
link-shared = true
static-libstdcpp = false

[build]
build = "$triple"
host = ["$triple"]
target = ["$triple"]
docs = false
compiler-docs = false
extended = true
tools = ["cargo", "clippy", "rustfmt", "src"]
vendor = true
locked-deps = true
submodules = false
python = "python3"
jobs = $KALPA_JOBS
description = "Kalpa OS"

[install]
prefix = "/usr"
sysconfdir = "/etc"

[rust]
channel = "stable"
debuginfo-level = 0
lld = false
rpath = false
deny-warnings = false
jemalloc = false
codegen-tests = false

[target.$triple]
cc = "gcc"
cxx = "g++"
ar = "ar"
ranlib = "ranlib"
linker = "gcc"

[dist]
compression-formats = ["xz"]
EOT

export CARGO_HOME="$HOME/cargo"
python3 x.py build --stage 2
DESTDIR="$DESTDIR" python3 x.py install
# Installer leftovers and docs.
rm -rf "$DESTDIR/usr/share/doc" "$DESTDIR/usr/lib/rustlib/uninstall.sh" "$DESTDIR/etc/bash_completion.d"
rm -f "$DESTDIR"/usr/lib/rustlib/install.log "$DESTDIR"/usr/lib/rustlib/manifest-*
