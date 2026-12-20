# FFmpeg, LGPL (no --enable-gpl): its own decoders for every common format,
# dav1d for AV1. Nothing is autodetected, so the build doesn't depend on what
# else happens to be in the sysroot; hardware decoding comes later (ADR-0027).
cd "$BUILD"
"$SRC/configure" \
    --prefix=/usr --libdir=/usr/lib --shlibdir=/usr/lib --incdir=/usr/include \
    --enable-shared --disable-static --enable-pic \
    --disable-autodetect --enable-zlib --enable-bzlib --enable-iconv \
    --enable-libdav1d \
    --disable-doc --disable-htmlpages --disable-manpages --disable-podpages --disable-txtpages \
    --disable-ffplay --disable-debug --disable-stripping \
    --extra-cflags="-ffile-prefix-map=/build=."
make -j"$KALPA_JOBS"
make DESTDIR="$DESTDIR" install
