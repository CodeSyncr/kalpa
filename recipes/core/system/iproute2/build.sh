cd "$SRC"
make -j"$KALPA_JOBS" NETNS_RUN_DIR=/run/netns
make DESTDIR="$DESTDIR" SBINDIR=/usr/sbin install
rm -rf "$DESTDIR/usr/share/doc"
