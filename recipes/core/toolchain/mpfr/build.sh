# mpfr for the target, cross-compiled with cross-gcc against /sysroot.
# CC/CXX are set so a failing configure check stops the build instead of
# falling back to the host compiler.
cd "$BUILD"
export CC="$KALPA_TARGET-gcc" CXX="$KALPA_TARGET-g++"
"$SRC/configure" \
  --prefix=/usr --libdir=/usr/lib \
  --host="$KALPA_TARGET" --build="$(gcc -dumpmachine)" \
  --disable-static 
make -j"$KALPA_JOBS"
make DESTDIR="$DESTDIR" install
# libtool archives record build paths and confuse later links.
rm -f "$DESTDIR"/usr/lib/*.la "$DESTDIR/usr/share/info/dir"
