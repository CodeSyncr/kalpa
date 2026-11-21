cd "$SRC"
./autogen.sh
cd "$BUILD"
"$SRC/configure" --prefix=/usr --libdir=/usr/lib --enable-lz4 --enable-lzma --with-zlib --with-uuid
make -j"$KALPA_JOBS"
make DESTDIR="$DESTDIR" install
