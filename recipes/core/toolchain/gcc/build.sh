# Stage 1 GCC: a native compiler for the target (build != host == target).
# The host-side compiler is cross-gcc; target runtime libraries (libgcc,
# libstdc++, ...) are compiled by cross-gcc against /sysroot.
. "$(dirname "$0")/gcc-common.sh"
cd "$BUILD"
"$SRC/configure" \
  --prefix=/usr --libdir=/usr/lib \
  --build="$(gcc -dumpmachine)" --host="$KALPA_TARGET" --target="$KALPA_TARGET" \
  --with-build-sysroot=/sysroot \
  --enable-languages=c,c++ \
  --enable-default-pie --enable-default-ssp --enable-host-pie \
  --enable-shared --enable-threads=posix --enable-__cxa_atexit \
  --disable-nls --disable-multilib --disable-libsanitizer --disable-bootstrap \
  --without-isl --without-zstd --disable-werror
make -j"$KALPA_JOBS"
make DESTDIR="$DESTDIR" install
ln -s gcc "$DESTDIR/usr/bin/cc"
rm -f "$DESTDIR"/usr/lib/*.la "$DESTDIR/usr/share/info/dir"
