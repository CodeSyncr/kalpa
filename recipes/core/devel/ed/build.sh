# GNU ed's configure is its own (not autoconf); it builds in the folder it's run from.
set -e
cd "$BUILD"
"$SRC/configure" --prefix=/usr --mandir=/usr/share/man --infodir=/usr/share/info
make -j"$KALPA_JOBS"
make DESTDIR="$DESTDIR" install
rm -rf "$DESTDIR/usr/share/info"
