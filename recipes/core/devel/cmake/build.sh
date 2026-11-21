# CMake builds itself with its bundled libraries (curl, libarchive, zstd, ...),
# so it needs nothing from us beyond a C++ compiler and OpenSSL for HTTPS.
cd "$BUILD"
"$SRC/bootstrap" --prefix=/usr --parallel="$KALPA_JOBS" --datadir=/share/cmake --docdir=/share/doc/cmake \
  --no-qt-gui -- -DBUILD_TESTING=OFF -DCMAKE_USE_OPENSSL=ON
make -j"$KALPA_JOBS"
make DESTDIR="$DESTDIR" install
rm -rf "$DESTDIR/usr/share/doc" "$DESTDIR/usr/share/emacs" "$DESTDIR/usr/share/vim" "$DESTDIR/usr/share/bash-completion"
