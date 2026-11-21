# Only device-mapper (libdevmapper + dmsetup): dm-verity needs nothing else
# from LVM. No udev sync: libudev comes from systemd, which itself links
# libcryptsetup -> libdevmapper, so that would be a dependency cycle. systemd's
# veritysetup waits for the device node itself.
cd "$SRC"
./configure --prefix=/usr --libdir=/usr/lib --sbindir=/usr/bin --sysconfdir=/etc --localstatedir=/var \
  --with-usrlibdir=/usr/lib --disable-static_link --disable-udev_sync --disable-udev-systemd-background-jobs \
  --disable-selinux --disable-readline --disable-nls --enable-pkgconfig --with-thin=none --with-cache=none \
  --with-vdo=none --with-writecache=none --with-integrity=none
make -j"$KALPA_JOBS" device-mapper
make DESTDIR="$DESTDIR" install_device-mapper
