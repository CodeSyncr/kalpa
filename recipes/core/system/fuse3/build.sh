# libfuse, as the meson driver builds it, with one change (ADR-0031):
# fusermount3 is setuid root. Only root may call mount(2); fusermount3 mounts
# a FUSE file system for the user who runs it, on a folder that user owns,
# always with nosuid and nodev, and unmounts only that user's own mounts.
meson setup "$BUILD" "$SRC" --prefix=/usr --libdir=lib --sysconfdir=/etc --localstatedir=/var \
  --buildtype=release --wrap-mode=nodownload -Db_pie=true \
  -Dexamples=false -Dtests=false -Duseroot=false -Denable-io-uring=false \
  -Dinitscriptdir= -Dudevrulesdir=/usr/lib/udev/rules.d
meson compile -C "$BUILD" -j "$KALPA_JOBS"
meson install -C "$BUILD" --no-rebuild --destdir "$DESTDIR"
chmod 4755 "$DESTDIR/usr/bin/fusermount3"
