# Linux-PAM, as the meson driver builds it, with one change (ADR-0028):
# unix_chkpwd is setuid root. pam_unix runs it to check the password of a
# user who isn't root (Kalpa Browser confirming it's you before a passkey;
# a lock screen), since only root may read /etc/shadow. It checks only the
# calling user's own password.
meson setup "$BUILD" "$SRC" --prefix=/usr --libdir=lib --sysconfdir=/etc --localstatedir=/var \
  --buildtype=release --wrap-mode=nodownload -Db_pie=true \
  -Dvendordir=/usr/lib -Ddocs=disabled -Di18n=disabled -Dnis=disabled -Dselinux=disabled -Daudit=disabled \
  -Deconf=disabled -Dlogind=disabled -Delogind=disabled -Dpam_userdb=disabled -Dexamples=false -Dxtests=false \
  -Dpam_lastlog=disabled -Dopenssl=disabled -Dpwaccess=disabled
meson compile -C "$BUILD" -j "$KALPA_JOBS"
meson install -C "$BUILD" --no-rebuild --destdir "$DESTDIR"
chmod 4755 "$DESTDIR/usr/sbin/unix_chkpwd"
