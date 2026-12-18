# Built by hand rather than with Meson: Meson's build merges translations
# into the database, which needs gettext, and Kalpa has no gettext. The
# untranslated database is valid as it is (English names only).
#
# Root is read-only, so nothing can run update-mime-database on the
# installed system: the package carries the cache, built here from the
# freedesktop.org database. GLib (and so WebKit and the file manager) reads
# it to tell what a file is, such as that a .html file is a web page.
cd "$SRC"
printf '#define PACKAGE "shared-mime-info"\n#define VERSION "%s"\n#define HAVE_FDATASYNC 1\n' "$KALPA_VERSION" > src/config.h
c++ -std=c++17 $CFLAGS -Isrc -o update-mime-database src/update-mime-database.cpp \
    $(pkg-config --cflags --libs glib-2.0 libxml-2.0)
install -Dm755 update-mime-database "$DESTDIR/usr/bin/update-mime-database"
install -Dm644 data/freedesktop.org.xml.in "$DESTDIR/usr/share/mime/packages/freedesktop.org.xml"
install -Dm644 data/update-mime-database.1 "$DESTDIR/usr/share/man/man1/update-mime-database.1"
install -Dm644 COPYING "$DESTDIR/usr/share/licenses/$KALPA_NAME/COPYING"
./update-mime-database -V "$DESTDIR/usr/share/mime"
test -s "$DESTDIR/usr/share/mime/mime.cache" || { echo "no mime.cache" >&2; exit 1; }
mkdir -p "$DESTDIR/usr/share/pkgconfig"
sed -e "s|@prefix@|/usr|" -e "s|@VERSION@|$KALPA_VERSION|" shared-mime-info.pc.in > "$DESTDIR/usr/share/pkgconfig/shared-mime-info.pc"
