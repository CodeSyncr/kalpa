# lld on its own (ADR-A003): the llvm package's LLVM, this release's lld
# sources. The Mach-O port reads libunwind's compact-unwind header, found
# through LLVM_MAIN_SRC_DIR.
cmake -S "$SRC/lld" -B "$BUILD" -G Ninja \
  -DCMAKE_BUILD_TYPE=Release -DCMAKE_INSTALL_PREFIX=/usr \
  -DLLVM_DIR=/usr/lib/cmake/llvm -DLLVM_MAIN_SRC_DIR="$SRC/llvm" \
  -DLLVM_LINK_LLVM_DYLIB=ON -DLLVM_INCLUDE_TESTS=OFF -DLLVM_PARALLEL_LINK_JOBS=2
cmake --build "$BUILD" -j"$KALPA_JOBS"
DESTDIR="$DESTDIR" cmake --install "$BUILD"
# The linkers only: not liblld's headers, static libraries or CMake files.
rm -rf "$DESTDIR/usr/include" "$DESTDIR/usr/lib"
