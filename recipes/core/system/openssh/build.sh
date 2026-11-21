cd "$BUILD"
"$SRC/configure" --prefix=/usr --libdir=/usr/lib --sysconfdir=/etc/ssh --libexecdir=/usr/lib/ssh \
  --with-privsep-path=/var/lib/sshd --with-privsep-user=sshd --with-pid-dir=/run \
  --with-default-path=/usr/bin --with-superuser-path=/usr/sbin:/usr/bin \
  --with-pam --with-ssl-engine=no --without-zlib-version-check
make -j"$KALPA_JOBS"
make DESTDIR="$DESTDIR" install-nokeys
R=/build/recipe
install -Dm644 $R/sshd.service "$DESTDIR/usr/lib/systemd/system/sshd.service"
install -Dm644 $R/sshd-keygen.service "$DESTDIR/usr/lib/systemd/system/sshd-keygen.service"
install -Dm644 $R/sshd.sysusers "$DESTDIR/usr/lib/sysusers.d/sshd.conf"
install -Dm644 $R/sshd.tmpfiles "$DESTDIR/usr/lib/tmpfiles.d/sshd.conf"
install -Dm644 $R/sshd.pam "$DESTDIR/usr/lib/pam.d/sshd"
rm -rf "$DESTDIR/var"
