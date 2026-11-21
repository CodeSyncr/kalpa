mkdir -p "$DESTDIR/usr/share/alsa"
cp -r "$SRC/ucm2" "$DESTDIR/usr/share/alsa/"
[ -d "$SRC/ucm" ] && cp -r "$SRC/ucm" "$DESTDIR/usr/share/alsa/" || true
