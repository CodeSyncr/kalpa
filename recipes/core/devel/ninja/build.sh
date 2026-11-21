cd "$SRC"
python3 configure.py --bootstrap
install -Dm755 ninja "$DESTDIR/usr/bin/ninja"
