# Copy the skeleton. Images never contain this package (kalpa.toml compose.never):
# systemd creates the top-level symlinks itself on a fresh root.
cp -a "$SRC/." "$DESTDIR/"
find "$DESTDIR" -name .keep -delete
