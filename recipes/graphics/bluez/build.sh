# Autotools plus the btvirt controller emulator (Gate 3), packaged apart as bluez-test.
cd "$BUILD"
"$SRC/configure" --prefix=/usr --libdir=/usr/lib --sysconfdir=/etc --localstatedir=/var \
  --disable-static --disable-obex --disable-mesh --disable-cups --disable-manpages --disable-midi \
  --enable-library --enable-testing --with-systemdsystemunitdir=/usr/lib/systemd/system \
  --with-systemduserunitdir=/usr/lib/systemd/user --with-udevdir=/usr/lib/udev \
  --with-dbusconfdir=/usr/share --libexecdir=/usr/lib
make -j"$KALPA_JOBS"
make DESTDIR="$DESTDIR" install
install -Dm755 emulator/btvirt "$DESTDIR/usr/lib/bluez/btvirt"
