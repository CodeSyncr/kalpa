# Cross-compiled by cross-gcc for $KALPA_TARGET against /sysroot.
# The tools are pinned so a failing configure check stops the build instead
# of falling back to the build host's compiler.
export CC="$KALPA_TARGET-gcc" CXX="$KALPA_TARGET-g++" AR="$KALPA_TARGET-ar" \
       RANLIB="$KALPA_TARGET-ranlib" STRIP="$KALPA_TARGET-strip"
cd "$SRC"
# The zstd tool handles .zst only; gz/xz/lz4 support would add link-time surprises.
make -j"$KALPA_JOBS" prefix=/usr HAVE_ZLIB=0 HAVE_LZMA=0 HAVE_LZ4=0
make prefix=/usr DESTDIR="$DESTDIR" HAVE_ZLIB=0 HAVE_LZMA=0 HAVE_LZ4=0 install
rm -f "$DESTDIR/usr/lib/libzstd.a"
