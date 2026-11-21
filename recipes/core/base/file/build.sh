# A host build of the same file version compiles the magic database.
cd "$BUILD"
mkdir host && (cd host && "$SRC/configure" --disable-bzlib --disable-libseccomp --disable-xzlib --disable-zlib --disable-zstdlib && make -j"$KALPA_JOBS")
# Cross-compiled by cross-gcc for $KALPA_TARGET against /sysroot.
# The tools are pinned so a failing configure check stops the build instead
# of falling back to the build host's compiler.
export CC="$KALPA_TARGET-gcc" CXX="$KALPA_TARGET-g++" AR="$KALPA_TARGET-ar" \
       RANLIB="$KALPA_TARGET-ranlib" STRIP="$KALPA_TARGET-strip"
mkdir target && cd target
"$SRC/configure" --prefix=/usr --libdir=/usr/lib --host="$KALPA_TARGET" --build="$(gcc -dumpmachine)" --disable-libseccomp
make -j"$KALPA_JOBS" FILE_COMPILE="$BUILD/host/src/file"
make DESTDIR="$DESTDIR" install
rm -f "$DESTDIR"/usr/lib/*.la
