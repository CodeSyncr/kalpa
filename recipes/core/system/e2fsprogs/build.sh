cd "$BUILD"
"$SRC/configure" --prefix=/usr --libdir=/usr/lib --sbindir=/usr/sbin --sysconfdir=/etc --enable-elf-shlibs \
  --disable-libblkid --disable-libuuid --disable-uuidd --disable-fsck --disable-nls \
  --with-systemd-unit-dir=/usr/lib/systemd/system --with-udev-rules-dir=/usr/lib/udev/rules.d
make -j"$KALPA_JOBS"
make DESTDIR="$DESTDIR" install
rm -f "$DESTDIR"/usr/lib/libcom_err.a "$DESTDIR"/usr/lib/libe2p.a "$DESTDIR"/usr/lib/libext2fs.a "$DESTDIR"/usr/lib/libss.a
