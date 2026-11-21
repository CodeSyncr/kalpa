install -Dm644 "$SRC/cacert-2026-11-05.pem" "$DESTDIR/usr/share/ca-certificates/cacert.pem"
mkdir -p "$DESTDIR/etc/ssl/certs"
ln -s ../../../usr/share/ca-certificates/cacert.pem "$DESTDIR/etc/ssl/certs/ca-certificates.crt"
ln -s certs/ca-certificates.crt "$DESTDIR/etc/ssl/cert.pem"
