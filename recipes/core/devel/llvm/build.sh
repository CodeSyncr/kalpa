# LLVM with clang, linked into libLLVM.so and libclang-cpp.so (ADR-0015).
cmake -S "$SRC/llvm" -B "$BUILD" -G Ninja \
  -DCMAKE_BUILD_TYPE=Release -DCMAKE_INSTALL_PREFIX=/usr -DLLVM_LIBDIR_SUFFIX= \
  -DLLVM_ENABLE_PROJECTS=clang \
  -DLLVM_TARGETS_TO_BUILD="X86;AArch64;ARM;AMDGPU" \
  -DLLVM_HOST_TRIPLE="$KALPA_TARGET" \
  -DLLVM_BUILD_LLVM_DYLIB=ON -DLLVM_LINK_LLVM_DYLIB=ON -DCLANG_LINK_CLANG_DYLIB=ON \
  -DLLVM_ENABLE_RTTI=ON -DLLVM_ENABLE_FFI=ON -DLLVM_ENABLE_ZLIB=FORCE_ON -DLLVM_ENABLE_ZSTD=FORCE_ON \
  -DLLVM_ENABLE_LIBXML2=OFF -DLLVM_ENABLE_LIBEDIT=OFF -DLLVM_ENABLE_TERMINFO=OFF \
  -DLLVM_INSTALL_UTILS=ON -DLLVM_INCLUDE_TESTS=OFF -DLLVM_INCLUDE_BENCHMARKS=OFF \
  -DLLVM_INCLUDE_EXAMPLES=OFF -DLLVM_INCLUDE_DOCS=OFF -DCLANG_INCLUDE_TESTS=OFF -DCLANG_INCLUDE_DOCS=OFF \
  -DLLVM_PARALLEL_LINK_JOBS=2 -DLLVM_ENABLE_BINDINGS=OFF
cmake --build "$BUILD" -j"$KALPA_JOBS"
DESTDIR="$DESTDIR" cmake --install "$BUILD"
rm -rf "$DESTDIR/usr/share/doc" "$DESTDIR/usr/share/man" "$DESTDIR/usr/share/clang" "$DESTDIR/usr/share/opt-viewer"
# The static component libraries stay: LLVM's CMake exports list every one of
# them, and find_package(LLVM) refuses an install with any missing. They live
# in this build package only; llvm-libs (what images ship) is shared objects.
