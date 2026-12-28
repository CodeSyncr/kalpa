# Wine looks for these folder names in its own data folder.
set -e
d="$DESTDIR/opt/kalpa-proton/share/wine/gecko"
l="$DESTDIR/usr/share/licenses/$KALPA_NAME"
mkdir -p "$d/wine-gecko-$KALPA_VERSION-x86_64" "$l"
cp -a "$SRC/." "$d/wine-gecko-$KALPA_VERSION-x86_64/"
tar --no-same-owner -xJf "/build/extra/wine-gecko-$KALPA_VERSION-x86.tar.xz" -C "$d"
for a in x86 x86_64; do
	test "$(cat "$d/wine-gecko-$KALPA_VERSION-$a/VERSION")" = "Wine Gecko $KALPA_VERSION"
	test -f "$d/wine-gecko-$KALPA_VERSION-$a/xul.dll"
done
cat > "$l/SOURCE" <<EOF
Wine Gecko $KALPA_VERSION, unchanged from the Wine project's release. Mozilla Public License 2.0.
Source: https://dl.winehq.org/wine/wine-gecko/$KALPA_VERSION/wine-gecko-$KALPA_VERSION-src.tar.xz
EOF
