# Stage 1 binutils: runs on the target. Built by the stage 0 cross tools.
cd "$BUILD"
"$SRC/configure" \
  --prefix=/usr --libdir=/usr/lib \
  --build="$(gcc -dumpmachine)" --host="$KALPA_TARGET" --target="$KALPA_TARGET" \
  --enable-shared --enable-plugins --enable-64-bit-bfd \
  --enable-new-dtags --enable-default-hash-style=gnu \
  --enable-deterministic-archives \
  --disable-nls --disable-werror \
  --disable-gprofng --disable-gdb --disable-gdbserver --disable-sim
make -j"$KALPA_JOBS" tooldir=/usr
make DESTDIR="$DESTDIR" tooldir=/usr install
rm -f "$DESTDIR"/usr/lib/*.la "$DESTDIR/usr/share/info/dir"
