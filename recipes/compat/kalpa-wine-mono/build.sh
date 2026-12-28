# Wine looks for "wine-mono" in its own data folder, whatever the version.
set -e
d="$DESTDIR/opt/kalpa-proton/share/wine/mono"
l="$DESTDIR/usr/share/licenses/$KALPA_NAME"
test -f "$SRC/lib/mono/4.5/mscorlib.dll" -a -f "$SRC/support/winemono-support.msi"
mkdir -p "$d/wine-mono-$KALPA_VERSION" "$l"
cp -a "$SRC/." "$d/wine-mono-$KALPA_VERSION/"
ln -s "wine-mono-$KALPA_VERSION" "$d/wine-mono"
cat > "$l/SOURCE" <<EOF
Wine Mono $KALPA_VERSION, unchanged from the Wine project's release.
Source and licences (COPYING):
https://github.com/wine-mono/wine-mono/releases/download/wine-mono-$KALPA_VERSION/wine-mono-$KALPA_VERSION-src.tar.xz
EOF
