# Compile the locales with our glibc's localedef (from /usr/share/i18n in the build root).
mkdir -p "$DESTDIR/usr/lib/locale"
localedef -c -i C -f UTF-8 "$DESTDIR/usr/lib/locale/C.UTF-8"
localedef -c -i en_US -f UTF-8 "$DESTDIR/usr/lib/locale/en_US.UTF-8"
