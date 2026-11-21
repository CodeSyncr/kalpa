cd "$SRC"
mkdir -p "$DESTDIR/usr/bin"
python3 packaging/create_zipapp.py --outfile "$DESTDIR/usr/bin/meson" --interpreter "/usr/bin/env python3" .
