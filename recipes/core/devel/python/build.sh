cd "$BUILD"
"$SRC/configure" --prefix=/usr --libdir=/usr/lib --enable-shared --with-system-expat \
  --with-ensurepip=no --without-static-libpython
make -j"$KALPA_JOBS"
make DESTDIR="$DESTDIR" install
ln -s python3 "$DESTDIR/usr/bin/python"
