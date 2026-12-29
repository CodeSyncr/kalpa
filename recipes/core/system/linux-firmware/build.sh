# Install the whole tree (with the symlinks WHENCE defines), then keep only
# what Kalpa's machines need: it is over 2 GB.
cd "$SRC"
./copy-firmware.sh "$BUILD/all" >/dev/null
cd "$BUILD/all"
dst="$DESTDIR/usr/lib/firmware"
mkdir -p "$dst"
keep() {
  for m in "$@"; do
    [ -e "$m" ] || [ -L "$m" ] || continue
    cp -a --parents "$m" "$dst/"
  done
}
# Wi-Fi and Ethernet for the Pi 5 and common PCs
keep brcm cypress rtl_nic rtw88 rtw89 iwlwifi-* intel/iwlwifi LICENCE.* LICENSE.* WHENCE
if [ "$KALPA_ARCH" = x86_64 ]; then
  # Graphics: AMD shows nothing without it; Intel
  keep amdgpu i915 xe
  # Handhelds (kernel/handheld.config). Wi-Fi and Bluetooth: Steam Deck OLED, Ally and
  # Legion Go, Steam Deck LCD (its Bluetooth settings are a link to another chip's)
  keep ath11k/WCN6855 qca/hp* mediatek/*MT7922* mediatek/mt7925 rtl_bt/rtl8822cu* rtl_bt/rtl8761bu*
  # Speakers: Ally, Ally X
  keep cirrus/cs35l41* ti/audio/tas2781 TAS2XXX* TIAS*
  # A machine that needs one of these is no use without it: fail here, not there.
  for f in amdgpu/vangogh_pfp.bin amdgpu/gc_11_0_1_pfp.bin amdgpu/gc_11_5_0_pfp.bin \
           ath11k/WCN6855/hw2.1/amss.bin mediatek/WIFI_RAM_CODE_MT7922_1.bin \
           mediatek/mt7925/WIFI_RAM_CODE_MT7925_1_1.bin rtw88/rtw8822c_fw.bin \
           rtl_bt/rtl8822cu_config.bin cirrus/cs35l41-dsp1-spk-prot-104317f3-spkid0-l0.bin; do
    [ -s "$dst/$f" ] || { echo "linux-firmware: $f is missing" >&2; exit 1; }
  done
fi
