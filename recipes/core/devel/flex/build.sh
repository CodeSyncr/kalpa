cd "$BUILD"
"$SRC/configure" --prefix=/usr --libdir=/usr/lib --disable-static --disable-nls
make -j"$KALPA_JOBS"
make DESTDIR="$DESTDIR" install
ln -s flex "$DESTDIR/usr/bin/lex"
