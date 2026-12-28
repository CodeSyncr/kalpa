# The steps are in wine.mk, so that they are the same by hand.
set -e
# The build tool sets PREFIX=/usr. Wine gets a folder of its own.
prefix=/opt/kalpa-proton
wine() {
	make -f /build/recipe/wine.mk PREFIX=$prefix WINE_SRC="$SRC" OBJ="$BUILD" DESTDIR="$DESTDIR" JOBS="$KALPA_JOBS" \
		VK_XML=/build/extra/vk.xml VIDEO_XML=/build/extra/video.xml "$@"
}
wine configured
# What configure found, in the log.
grep -E "^#define (HAVE_LINUX_NTSYNC_H|SONAME_LIB[A-Z0-9_]+) " "$BUILD/include/config.h"
for d in HAVE_LINUX_NTSYNC_H SONAME_LIBEGL SONAME_LIBVULKAN SONAME_LIBX11 SONAME_LIBFREETYPE SONAME_LIBFONTCONFIG SONAME_LIBGNUTLS SONAME_LIBSDL2 HAVE_LIBWAYLAND_EGL; do
	grep -q "^#define $d " "$BUILD/include/config.h" || { echo "Wine was configured without $d"; exit 1; }
done
wine all
wine install
root="$DESTDIR$prefix"
for f in bin/wine bin/wineserver lib/wine/x86_64-unix/ntdll.so lib/wine/x86_64-windows/ntdll.dll lib/wine/i386-windows/ntdll.dll \
	lib/wine/x86_64-unix/winevulkan.so lib/wine/x86_64-unix/winex11.so lib/wine/x86_64-unix/winewayland.so lib/wine/x86_64-unix/winepulse.so; do
	[ -e "$root/$f" ] || { echo "Wine was built without $f"; exit 1; }
done

# Wine looks in its own folder before WINEDLLPATH, so its Direct3D would win
# over DXVK's and VKD3D-Proton's. In a folder of its own, it comes last.
for a in x86_64 i386; do
	mkdir -p "$root/lib/wined3d/$a-windows"
	for d in d3d8 d3d9 d3d10core d3d11 dxgi d3d12 d3d12core; do
		mv "$root/lib/wine/$a-windows/$d.dll" "$root/lib/wined3d/$a-windows/"
	done
done
