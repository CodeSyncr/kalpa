# Swift's runtime for macOS (Runtimes/Core: Swift and _Concurrency) and the
# Mac's overlays (Darwin, ObjectiveC, Dispatch), as Mach-O for this
# computer's CPU, compiled by Kalpa's own Swift compiler against the Anuvad
# SDK and linked against Anuvad's libSystem, libc++ and libobjc
# (anuvad/swift: build.sh, then overlays.sh).
set -e
case $(uname -m) in
	aarch64) arch=arm64 ;;
	x86_64) arch=x86_64 ;;
esac
s="$BUILD/swift"
d="$BUILD/swift-6.2.3"
mkdir -p "$s" "$d" "$BUILD/objc4" "$BUILD/libdispatch"
tar -xzf /build/extra/swift.tar.gz -C "$s" --strip-components=1
tar -xzf /build/extra/swift-6.2.3.tar.gz -C "$d" --strip-components=1 --wildcards '*/stdlib/public/Platform'
tar -xzf /build/extra/objc4-*.tar.gz -C "$BUILD/objc4" --strip-components=1 --wildcards '*/runtime' '*/ObjectiveC'
tar -xzf /build/extra/libdispatch-*.tar.gz -C "$BUILD/libdispatch" --strip-components=1
root=/usr/lib/anuvad/root
SWIFT="$s" SDK=/usr/lib/anuvad/sdk LIBDIR="$root/usr/lib" SWIFTC=swiftc CC=clang CXX=clang++ \
	OBJDIR="$BUILD/obj" JOBS="$KALPA_JOBS" sh ./build.sh "$arch" "$BUILD/root"
CORE="$BUILD/obj/dest/usr/lib/swift" SWIFT="$s" DARWIN="$d" OBJC4="$BUILD/objc4" \
	LIBDISPATCH="$BUILD/libdispatch" SDK=/usr/lib/anuvad/sdk LIBDIR="$root/usr/lib" SWIFTC=swiftc \
	CC=clang CXX=clang++ NM=llvm-nm OBJDIR="$BUILD/overlays-obj" sh ./overlays.sh "$arch" "$BUILD/overlays"
for l in libswiftCore.dylib libswiftSwiftOnoneSupport.dylib libswift_Concurrency.dylib; do
	install -Dm644 "$BUILD/root/usr/lib/swift/$l" "$DESTDIR$root/usr/lib/swift/$l"
done
for l in "$BUILD"/overlays/usr/lib/swift/*.dylib; do
	install -Dm644 "$l" "$DESTDIR$root/usr/lib/swift/$(basename "$l")"
done
# Nothing may be left for the loader to miss.
for f in "$BUILD/root/missing-imports.txt" "$BUILD/overlays/missing-overlay-imports.txt"; do
	if [ -s "$f" ]; then
		echo "anuvad-swift: these import what Anuvad's libraries don't have yet ($f):" >&2
		cat "$f" >&2
		exit 1
	fi
done
