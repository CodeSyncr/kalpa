# Shared by the kernel recipes. Expects: DEFCONFIG, FRAGMENTS (names under
# kernel/), and KARCH/IMAGE set by the caller.
export ARCH="$KARCH" CROSS_COMPILE="$KALPA_TARGET-" \
       KBUILD_BUILD_TIMESTAMP="@$SOURCE_DATE_EPOCH" KBUILD_BUILD_USER=kalpa KBUILD_BUILD_HOST=kalpa
cd "$SRC"
make O="$BUILD" "$DEFCONFIG"
paths=""
for f in $FRAGMENTS; do paths="$paths /build/inputs/kernel/$f"; done
# shellcheck disable=SC2086
scripts/kconfig/merge_config.sh -m -O "$BUILD" "$BUILD/.config" $paths
make O="$BUILD" olddefconfig
# Every fragment line must survive olddefconfig, or a dependency is missing.
for f in $paths; do
  grep -E "^(CONFIG_[A-Z0-9_]+=|# CONFIG_[A-Z0-9_]+ is not set)" "$f" | while read -r line; do
    grep -qxF "$line" "$BUILD/.config" || echo "kernel config: \"$line\" from $(basename "$f") did not stick" >&2
  done
done
make O="$BUILD" -j"$KALPA_JOBS" all
kver=$(make -s O="$BUILD" kernelrelease)
make O="$BUILD" INSTALL_MOD_PATH="$DESTDIR/usr" INSTALL_MOD_STRIP=1 modules_install
mod="$DESTDIR/usr/lib/modules/$kver"
rm -f "$mod/build" "$mod/source"
install -Dm644 "$BUILD/$IMAGE" "$mod/vmlinuz"
install -Dm644 "$BUILD/.config" "$mod/config"
: > "$mod/kalpa-config-fragments"
for f in $FRAGMENTS; do
  echo "$(sha256sum "/build/inputs/kernel/$f" | cut -d" " -f1) kernel/$f" >> "$mod/kalpa-config-fragments"
done
