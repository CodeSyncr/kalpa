# Drivers per architecture (ADR-0015). Crates for the Rust compilers come from
# [[source.extra]] through meson's package cache.
case "$KALPA_ARCH" in
x86_64)
  gallium=radeonsi,iris,crocus,nouveau,zink,virgl,llvmpipe
  vulkan=amd,intel,intel_hasvk,nouveau,swrast,virtio ;;
aarch64)
  gallium=v3d,vc4,panfrost,zink,virgl,llvmpipe
  vulkan=broadcom,panfrost,swrast,virtio ;;
esac
mkdir -p subprojects/packagecache subprojects/venus-protocol-1.1.3
tar -xzf /build/extra/venus-protocol-1.1.3.tar.gz -C subprojects/venus-protocol-1.1.3 --strip-components=1
find /build/extra -name '*.tar.gz' ! -name 'venus-protocol-*' -exec cp {} subprojects/packagecache/ \;
meson setup "$BUILD" "$SRC" --prefix=/usr --libdir=lib --sysconfdir=/etc --localstatedir=/var \
  --buildtype=release --wrap-mode=nodownload -Db_pie=true -Db_ndebug=true \
  -Dplatforms=wayland -Dgallium-drivers=$gallium -Dvulkan-drivers=$vulkan \
  -Degl=enabled -Dgbm=enabled -Dgles1=disabled -Dgles2=enabled -Dopengl=true -Dglx=disabled \
  -Dllvm=enabled -Dshared-llvm=enabled -Dvalgrind=disabled -Dlibunwind=disabled -Dlmsensors=disabled \
  -Dbuild-tests=false -Dhtml-docs=disabled -Dvideo-codecs= -Dgallium-va=disabled -Dteflon=false \
  -Dvulkan-layers=device-select,overlay -Dzstd=enabled -Dexpat=enabled -Dxmlconfig=enabled \
  -Ddisplay-info=disabled -Dmicrosoft-clc=disabled -Dvenus-protocol:werror=false
meson compile -C "$BUILD" -j "$KALPA_JOBS"
meson install -C "$BUILD" --no-rebuild --destdir "$DESTDIR"
