cd "$BUILD"
"$SRC/config" --prefix=/usr --openssldir=/etc/ssl --libdir=lib shared zlib-dynamic no-docs
make -j"$KALPA_JOBS"
make DESTDIR="$DESTDIR" install_sw install_ssldirs
rm -f "$DESTDIR"/usr/lib/libcrypto.a "$DESTDIR"/usr/lib/libssl.a
