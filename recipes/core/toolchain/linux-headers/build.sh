# Sanitised kernel headers for userspace, installed to /usr/include.
case "$KALPA_ARCH" in
  x86_64)  karch=x86 ;;
  aarch64) karch=arm64 ;;
esac
make mrproper
make ARCH="$karch" headers
find usr/include -type f ! -name '*.h' -delete
mkdir -p "$DESTDIR/usr"
cp -r usr/include "$DESTDIR/usr/"
