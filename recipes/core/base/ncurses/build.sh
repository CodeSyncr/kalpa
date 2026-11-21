# A host tic compiles the terminfo database during install.
cd "$BUILD"
mkdir host && (cd host && "$SRC/configure" AWK=gawk && make -C include && make -C progs tic)
# Cross-compiled by cross-gcc for $KALPA_TARGET against /sysroot.
# The tools are pinned so a failing configure check stops the build instead
# of falling back to the build host's compiler.
export CC="$KALPA_TARGET-gcc" CXX="$KALPA_TARGET-g++" AR="$KALPA_TARGET-ar" \
       RANLIB="$KALPA_TARGET-ranlib" STRIP="$KALPA_TARGET-strip"
"$SRC/configure" --prefix=/usr --libdir=/usr/lib --mandir=/usr/share/man \
  --host="$KALPA_TARGET" --build="$(gcc -dumpmachine)" \
  --with-manpage-format=normal --with-shared --without-normal --with-cxx-shared \
  --without-debug --without-ada --disable-stripping \
  --enable-pc-files --with-pkg-config-libdir=/usr/lib/pkgconfig
make -j"$KALPA_JOBS"
make DESTDIR="$DESTDIR" TIC_PATH="$BUILD/host/progs/tic" install
# Programs asking for the narrow names get the wide-character libraries.
for lib in ncurses form panel menu; do
  ln -sf "lib${lib}w.so" "$DESTDIR/usr/lib/lib${lib}.so"
  ln -sf "${lib}w.pc" "$DESTDIR/usr/lib/pkgconfig/${lib}.pc"
done
ln -sf libncursesw.so "$DESTDIR/usr/lib/libcurses.so"
sed -e 's/^#if.*XOPEN.*$/#if 1/' -i "$DESTDIR/usr/include/curses.h"
