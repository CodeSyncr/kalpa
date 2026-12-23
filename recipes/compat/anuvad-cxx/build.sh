# LLVM's libc++abi and libc++ as Mach-O for this computer's CPU, linked
# against Anuvad's libSystem (anuvad/cxx/build.sh).
set -e
case $(uname -m) in
	aarch64) arch=arm64 ;;
	x86_64) arch=x86_64 ;;
esac
s="$BUILD/sources"
mkdir -p "$s/llvm-project"
llvm=$(basename /build/extra/llvm-project-*.src.tar.xz .tar.xz)
tar -xJf "/build/extra/$llvm.tar.xz" -C "$s/llvm-project" --strip-components=1 \
	"$llvm/libcxx" "$llvm/libcxxabi" "$llvm/libc"
root=/usr/lib/anuvad/root
LLVM="$s/llvm-project" SDK=/usr/lib/anuvad/sdk LIBSYSTEM="$root/usr/lib/libSystem.B.dylib" CXX=clang++ \
	sh ./build.sh "$arch" "$BUILD/root"
for l in libc++abi.dylib libc++.1.dylib; do
	install -Dm644 "$BUILD/root/usr/lib/$l" "$DESTDIR$root/usr/lib/$l"
done
