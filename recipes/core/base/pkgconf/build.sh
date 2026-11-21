# Cross-compiled by cross-gcc for $KALPA_TARGET against /sysroot.
# The tools are pinned so a failing configure check stops the build instead
# of falling back to the build host's compiler.
export CC="$KALPA_TARGET-gcc" CXX="$KALPA_TARGET-g++" AR="$KALPA_TARGET-ar" \
       RANLIB="$KALPA_TARGET-ranlib" STRIP="$KALPA_TARGET-strip"
cd "$BUILD"
"$SRC/configure" --prefix=/usr --libdir=/usr/lib --sysconfdir=/etc --localstatedir=/var \
  --host="$KALPA_TARGET" --build="$(gcc -dumpmachine)" --disable-nls "$@"
make -j"$KALPA_JOBS"
make DESTDIR="$DESTDIR" install
rm -f "$DESTDIR"/usr/lib/*.la "$DESTDIR/usr/share/info/dir"
ln -s pkgconf "$DESTDIR/usr/bin/pkg-config"
