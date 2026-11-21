cd "$SRC"
make -j"$KALPA_JOBS" prefix=/usr lib=lib GOLANG=no PAM_CAP=no
make prefix=/usr lib=lib GOLANG=no PAM_CAP=no DESTDIR="$DESTDIR" install
rm -f "$DESTDIR"/usr/lib/libcap.a "$DESTDIR"/usr/lib/libpsx.a
