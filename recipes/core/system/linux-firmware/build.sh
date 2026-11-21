# Install the whole tree (with the symlinks WHENCE defines), then keep only
# the subset Phase 1 needs: Wi-Fi/Ethernet for the Pi 5 and common PCs.
cd "$SRC"
./copy-firmware.sh "$BUILD/all" >/dev/null
cd "$BUILD/all"
dst="$DESTDIR/usr/lib/firmware"
mkdir -p "$dst"
for p in brcm cypress rtl_nic rtw88 rtw89 iwlwifi-* intel/iwlwifi LICENCE.* LICENSE.* WHENCE; do
  for m in $p; do
    [ -e "$m" ] || [ -L "$m" ] || continue
    cp -a --parents "$m" "$dst/"
  done
done
