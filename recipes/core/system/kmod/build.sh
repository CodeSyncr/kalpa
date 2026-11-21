# kmod 34 builds with meson (the shipped configure script is stale).
meson setup "$BUILD" "$SRC" --prefix=/usr --libdir=lib --bindir=bin --sbindir=bin --sysconfdir=/etc \
  --buildtype=release -Dmanpages=false -Dzstd=enabled -Dxz=enabled -Dzlib=enabled -Dopenssl=enabled -Dtools=true
meson compile -C "$BUILD" -j "$KALPA_JOBS"
meson install -C "$BUILD" --no-rebuild --destdir "$DESTDIR"
for t in depmod insmod modinfo modprobe rmmod lsmod; do ln -sf kmod "$DESTDIR/usr/bin/$t"; done
