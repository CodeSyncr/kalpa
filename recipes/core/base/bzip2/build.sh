# Cross-compiled by cross-gcc for $KALPA_TARGET against /sysroot.
# The tools are pinned so a failing configure check stops the build instead
# of falling back to the build host's compiler.
export CC="$KALPA_TARGET-gcc" CXX="$KALPA_TARGET-g++" AR="$KALPA_TARGET-ar" \
       RANLIB="$KALPA_TARGET-ranlib" STRIP="$KALPA_TARGET-strip"
cd "$SRC"
sed -i 's@\(ln -s -f \)$(PREFIX)/bin/@\1@' Makefile
sed -i 's@(PREFIX)/man@(PREFIX)/share/man@g' Makefile
make -f Makefile-libbz2_so CC="$CC"
make clean
make CC="$CC" AR="$AR" RANLIB="$RANLIB" libbz2.a bzip2 bzip2recover
make PREFIX="$DESTDIR/usr" CC="$CC" AR="$AR" RANLIB="$RANLIB" install
cp -a libbz2.so.* "$DESTDIR/usr/lib/"
ln -sf libbz2.so.1.0.8 "$DESTDIR/usr/lib/libbz2.so"
cp bzip2-shared "$DESTDIR/usr/bin/bzip2"
for i in bzcat bunzip2; do ln -sf bzip2 "$DESTDIR/usr/bin/$i"; done
rm -f "$DESTDIR/usr/lib/libbz2.a"
