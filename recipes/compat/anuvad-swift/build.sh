# Swift's runtime for macOS (Runtimes/Core), as Mach-O for this computer's
# CPU, compiled by Kalpa's own Swift compiler against the Anuvad SDK and
# linked against Anuvad's libSystem, libc++ and libobjc (anuvad/swift).
set -e
case $(uname -m) in
	aarch64) arch=arm64 ;;
	x86_64) arch=x86_64 ;;
esac
s="$BUILD/swift"
mkdir -p "$s"
tar -xzf /build/extra/swift.tar.gz -C "$s" --strip-components=1
root=/usr/lib/anuvad/root
SWIFT="$s" SDK=/usr/lib/anuvad/sdk LIBDIR="$root/usr/lib" SWIFTC=swiftc CC=clang CXX=clang++ \
	OBJDIR="$BUILD/obj" JOBS="$KALPA_JOBS" sh ./build.sh "$arch" "$BUILD/root"
for l in libswiftCore.dylib libswiftSwiftOnoneSupport.dylib; do
	install -Dm644 "$BUILD/root/usr/lib/swift/$l" "$DESTDIR$root/usr/lib/swift/$l"
done
# Nothing may be left for the loader to miss.
if [ -s "$BUILD/root/missing-imports.txt" ]; then
	echo "anuvad-swift: the runtime imports what Anuvad's libraries don't have yet:" >&2
	cat "$BUILD/root/missing-imports.txt" >&2
	exit 1
fi
