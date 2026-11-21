site=$(python3 -c 'import sysconfig; print(sysconfig.get_path("purelib"))')
mkdir -p "$DESTDIR$site"
cp -r "$SRC/src/markupsafe" "$DESTDIR$site/"
rm -f "$DESTDIR$site"/markupsafe/_speedups.c
