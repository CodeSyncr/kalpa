cd "$SRC"
make -j"$KALPA_JOBS" CC=gcc VERSION=2026f TOPDIR=/usr TZDIR=/usr/share/zoneinfo
make CC=gcc VERSION=2026f TOPDIR=/usr TZDIR=/usr/share/zoneinfo DESTDIR="$DESTDIR" install
rm -rf "$DESTDIR/etc" "$DESTDIR/usr/share/man"
