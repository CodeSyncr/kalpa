# Only libelf: elfutils' tools and libdw aren't used by anything here.
cd "$BUILD"
# -Wno-error: elfutils turns on -Werror, and each new GCC warns about more.
CFLAGS="$CFLAGS -Wno-error" "$SRC/configure" --prefix=/usr --libdir=/usr/lib --disable-nls \
  --disable-debuginfod --disable-libdebuginfod --with-zlib --with-zstd --without-bzlib --without-lzma
make -C lib -j "$KALPA_JOBS"
make -C libelf -j "$KALPA_JOBS"
make -C libelf DESTDIR="$DESTDIR" install
rm "$DESTDIR/usr/lib/libelf.a"
install -Dm644 config/libelf.pc "$DESTDIR/usr/lib/pkgconfig/libelf.pc"
