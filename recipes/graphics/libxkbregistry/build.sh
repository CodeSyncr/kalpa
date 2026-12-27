# All of libxkbcommon is built; only the registry library is kept.
set -e
meson setup "$BUILD" "$SRC" --prefix=/usr --libdir=lib --sysconfdir=/etc --localstatedir=/var \
	--buildtype=release --wrap-mode=nodownload -Denable-xkbregistry=true \
	-Denable-x11=false -Denable-wayland=false -Denable-tools=false -Denable-docs=false -Denable-bash-completion=false
meson compile -C "$BUILD" -j "$KALPA_JOBS"
meson install -C "$BUILD" --no-rebuild --destdir "$BUILD/all"
cd "$BUILD/all/usr"
install -d "$DESTDIR/usr/lib/pkgconfig" "$DESTDIR/usr/include/xkbcommon"
cp -a lib/libxkbregistry.so* "$DESTDIR/usr/lib/"
cp -a lib/pkgconfig/xkbregistry.pc "$DESTDIR/usr/lib/pkgconfig/"
cp -a include/xkbcommon/xkbregistry.h "$DESTDIR/usr/include/xkbcommon/"
