# btrfs-progs only builds in its source tree (its Makefile isn't generated in a build directory).
cd "$SRC"
./configure --prefix=/usr --libdir=/usr/lib --bindir=/usr/bin "$@"
make -j"$KALPA_JOBS"
make DESTDIR="$DESTDIR" install
rm -f "$DESTDIR"/usr/lib/libbtrfs.a "$DESTDIR"/usr/lib/libbtrfsutil.a
