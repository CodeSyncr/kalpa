# Shared by every GCC recipe: libraries go in lib/, not lib64/, on both arches
# (our layout is /usr/lib only; /lib and /lib64 are symlinks to it).
case "$KALPA_ARCH" in
  x86_64)  sed -e '/m64=/s/lib64/lib/' -i "$SRC/gcc/config/i386/t-linux64" ;;
  aarch64) sed -e '/mabi.lp64=/s/lib64/lib/' -i "$SRC/gcc/config/aarch64/t-aarch64-linux" ;;
esac
