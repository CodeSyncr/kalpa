cd "$BUILD"
"$SRC/configure" --prefix=/usr --libdir=/usr/lib --disable-static --with-curses
make -j"$KALPA_JOBS" SHLIB_LIBS="-lncursesw"
make DESTDIR="$DESTDIR" SHLIB_LIBS="-lncursesw" install
