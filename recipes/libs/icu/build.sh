# The tarball keeps the build system in source/.
cd "$BUILD"
"$SRC/source/configure" --prefix=/usr --libdir=/usr/lib --sysconfdir=/etc \
  --disable-static --disable-samples --disable-tests
make -j"$KALPA_JOBS"
make DESTDIR="$DESTDIR" install
