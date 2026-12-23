# objc4 with Anuvad's patches (anuvad/objc/patches), as Mach-O for this
# computer's CPU, linked against Anuvad's libSystem and libc++abi.
set -e
case $(uname -m) in
	aarch64) arch=arm64 ;;
	x86_64) arch=x86_64 ;;
esac
o="$BUILD/objc4"
mkdir -p "$o"
tar -xzf /build/extra/objc4-*.tar.gz -C "$o" --strip-components=1
for p in patches/*.patch; do
	patch -s -p1 -d "$o" < "$p"
done
root=/usr/lib/anuvad/root
OBJC4="$o" SDK=/usr/lib/anuvad/sdk LIBSYSTEM="$root/usr/lib/libSystem.B.dylib" CXXLIB="$root/usr/lib" CXX=clang++ \
	sh ./build.sh "$arch" "$BUILD/root"
install -Dm644 "$BUILD/root/usr/lib/libobjc.A.dylib" "$DESTDIR$root/usr/lib/libobjc.A.dylib"

# objc4's public headers, into the SDK as a Mac's has them (usr/include/objc):
# the ones its Xcode project marks Public, and the older ones a Mac SDK still
# ships. Code built for Anuvad (the Swift runtime, for one) includes them.
inc=$DESTDIR/usr/lib/anuvad/sdk/usr/include/objc
for h in NSObjCRuntime.h NSObject.h Object.h Protocol.h hashtable.h hashtable2.h message.h \
	objc-api.h objc-auto.h objc-class.h objc-exception.h objc-load.h objc-runtime.h objc-sync.h objc.h runtime.h; do
	install -Dm644 "$o/runtime/$h" "$inc/$h"
done
install -Dm644 "$o/runtime/OldClasses.subproj/List.h" "$inc/List.h"
