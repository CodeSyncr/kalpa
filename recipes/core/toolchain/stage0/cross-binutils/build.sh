# Stage 0 cross binutils: runs on the build host, targets $KALPA_TARGET,
# installs under /tools, and looks for target libraries in /sysroot.
cd "$BUILD"
"$SRC/configure" \
  --prefix=/tools \
  --target="$KALPA_TARGET" \
  --with-sysroot=/sysroot \
  --disable-nls --disable-werror \
  --enable-deterministic-archives \
  --enable-new-dtags --enable-default-hash-style=gnu \
  --disable-gprofng --disable-gdb --disable-gdbserver --disable-sim
make -j"$KALPA_JOBS"
make DESTDIR="$DESTDIR" install
rm -rf "$DESTDIR/tools/share/info" "$DESTDIR/tools/share/man"
