cd "$BUILD"
"$SRC/configure" --prefix=/usr --libdir=/usr/lib --bindir=/usr/bin --sysconfdir=/etc \
  --with-openssl --with-xz --with-zstd --with-zlib --disable-manpages --disable-static
make -j"$KALPA_JOBS"
make DESTDIR="$DESTDIR" install
for t in depmod insmod modinfo modprobe rmmod lsmod; do ln -sf kmod "$DESTDIR/usr/bin/$t"; done
