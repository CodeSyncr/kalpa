# Raspberry Pi 5 kernel: bcm2712_defconfig + kernel/ fragments, plus device trees.
KARCH=arm64 IMAGE=arch/arm64/boot/Image DEFCONFIG=bcm2712_defconfig FRAGMENTS="common.config rpi5.config"
. /build/recipe/kbuild.sh
make O="$BUILD" -j"$KALPA_JOBS" dtbs
make O="$BUILD" INSTALL_DTBS_PATH="$DESTDIR/usr/lib/modules/$kver/dtb" dtbs_install
