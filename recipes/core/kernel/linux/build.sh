# Mainline kernel, cross-compiled. Config: upstream defconfig + kernel/ fragments.
case "$KALPA_ARCH" in
  x86_64)  KARCH=x86;   IMAGE=arch/x86/boot/bzImage; DEFCONFIG=x86_64_defconfig; FRAGMENTS="common.config pc.config graphics.config graphics-pc.config handheld.config" ;;
  aarch64) KARCH=arm64; IMAGE=arch/arm64/boot/Image; DEFCONFIG=defconfig;         FRAGMENTS="common.config arm64.config graphics.config graphics-arm64.config" ;;
esac
. /build/recipe/kbuild.sh
