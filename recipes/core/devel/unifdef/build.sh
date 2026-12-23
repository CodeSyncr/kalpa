# unifdef and unifdefall, built in place (the Makefile has no out-of-tree build).
# As C17: unifdef 2.12 has a variable named constexpr, a keyword in C23.
set -e
cd "$SRC"
make -j"$KALPA_JOBS" CFLAGS="-O2 -std=gnu17" unifdef
install -Dm755 unifdef "$DESTDIR/usr/bin/unifdef"
install -Dm755 unifdefall.sh "$DESTDIR/usr/bin/unifdefall"
install -Dm644 unifdef.1 "$DESTDIR/usr/share/man/man1/unifdef.1"
