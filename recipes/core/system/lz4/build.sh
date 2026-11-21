cd "$SRC"
make -j"$KALPA_JOBS" PREFIX=/usr
make PREFIX=/usr DESTDIR="$DESTDIR" install
rm -f "$DESTDIR/usr/lib/liblz4.a"
