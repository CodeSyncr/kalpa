# glibc for the target, cross-compiled with cross-gcc-pass1. Installs to
# /usr with every library in /usr/lib; /lib and /lib64 are symlinks so the
# standard dynamic-loader paths (/lib64/ld-linux-x86-64.so.2,
# /lib/ld-linux-aarch64.so.1) resolve. (A filesystem package takes those
# symlinks over in Phase 1.)
cd "$BUILD"
echo "rootsbindir=/usr/sbin" > configparms
"$SRC/configure" \
  --prefix=/usr \
  --libdir=/usr/lib \
  --host="$KALPA_TARGET" \
  --build="$(gcc -dumpmachine)" \
  --with-headers=/sysroot/usr/include \
  --enable-stack-protector=strong \
  --disable-nscd --disable-werror \
  libc_cv_slibdir=/usr/lib
make -j"$KALPA_JOBS"
make DESTDIR="$DESTDIR" install
ln -s usr/lib "$DESTDIR/lib"
ln -s usr/lib "$DESTDIR/lib64"
rm -f "$DESTDIR/usr/share/info/dir"
