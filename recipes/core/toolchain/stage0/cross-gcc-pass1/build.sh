# Stage 0, pass 1: a C-only cross compiler with no C library. Its only job is
# to build glibc. Uses the build host's GMP/MPFR/MPC.
. "$(dirname "$0")/gcc-common.sh"
cd "$BUILD"
"$SRC/configure" \
  --prefix=/tools \
  --target="$KALPA_TARGET" \
  --with-sysroot=/sysroot \
  --with-glibc-version=2.44 \
  --with-newlib --without-headers \
  --enable-default-pie --enable-default-ssp \
  --disable-nls --disable-shared --disable-multilib --disable-threads \
  --disable-libatomic --disable-libgomp --disable-libquadmath --disable-libssp \
  --disable-libvtv --disable-libstdcxx --disable-libsanitizer \
  --enable-languages=c \
  --without-isl --without-zstd --disable-werror
make -j"$KALPA_JOBS"
make DESTDIR="$DESTDIR" install
# Without a libc, GCC installs a partial limits.h. glibc needs the full one.
inc="$DESTDIR/tools/lib/gcc/$KALPA_TARGET/$KALPA_VERSION/include"
cat "$SRC/gcc/limitx.h" "$SRC/gcc/glimits.h" "$SRC/gcc/limity.h" > "$inc/limits.h"
rm -rf "$DESTDIR/tools/share/info" "$DESTDIR/tools/share/man"
