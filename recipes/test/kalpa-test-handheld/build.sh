cp -a "$SRC/usr" "$DESTDIR/"
mkdir -p "$DESTDIR/usr/lib/kalpa-test"
${CC:-gcc} ${CFLAGS:--O2} -Wall -Werror "$SRC/src/fake-deck.c" ${LDFLAGS:-} -o "$DESTDIR/usr/lib/kalpa-test/fake-deck"
