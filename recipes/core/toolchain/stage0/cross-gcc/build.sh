# Stage 0, final: C/C++ cross compiler built against our glibc in /sysroot.
# Every stage 1 package is compiled with it.
. "$(dirname "$0")/gcc-common.sh"
cd "$BUILD"
"$SRC/configure" \
  --prefix=/tools \
  --target="$KALPA_TARGET" \
  --with-sysroot=/sysroot \
  --with-glibc-version=2.44 \
  --enable-languages=c,c++ \
  --enable-default-pie --enable-default-ssp \
  --enable-shared --enable-threads=posix --enable-__cxa_atexit \
  --disable-nls --disable-multilib --disable-libsanitizer \
  --without-isl --without-zstd --disable-werror
make -j"$KALPA_JOBS"
make DESTDIR="$DESTDIR" install
rm -rf "$DESTDIR/tools/share/info" "$DESTDIR/tools/share/man"
