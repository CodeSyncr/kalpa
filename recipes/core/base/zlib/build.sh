# Cross-compiled by cross-gcc for $KALPA_TARGET against /sysroot.
# The tools are pinned so a failing configure check stops the build instead
# of falling back to the build host's compiler.
export CC="$KALPA_TARGET-gcc" CXX="$KALPA_TARGET-g++" AR="$KALPA_TARGET-ar" \
       RANLIB="$KALPA_TARGET-ranlib" STRIP="$KALPA_TARGET-strip"
cd "$SRC"
CHOST="$KALPA_TARGET" ./configure --prefix=/usr --libdir=/usr/lib
make -j"$KALPA_JOBS"
make DESTDIR="$DESTDIR" install
rm -f "$DESTDIR/usr/lib/libz.a"
