# gmp for the target, cross-compiled with cross-gcc against /sysroot.
cd "$BUILD"
"$SRC/configure" \
  --prefix=/usr --libdir=/usr/lib \
  --host="$KALPA_TARGET" --build="$(gcc -dumpmachine)" \
  --disable-static --enable-cxx
make -j"$KALPA_JOBS"
make DESTDIR="$DESTDIR" install
# libtool archives record build paths and confuse later links.
rm -f "$DESTDIR"/usr/lib/*.la "$DESTDIR/usr/share/info/dir"
