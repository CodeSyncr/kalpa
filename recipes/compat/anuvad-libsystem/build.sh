# Mach-O for this computer's CPU, by clang and lld's ld64.lld against the
# Anuvad SDK; LLVM's builtins, libunwind and libc math, libclosure's Blocks
# runtime and xnu's Mach error strings are compiled in, and on Intel musl's
# 80-bit math functions (anuvad/libsystem/build.sh).
set -e
case $(uname -m) in
	aarch64) arch=arm64 ;;
	x86_64) arch=x86_64 ;;
esac
s="$BUILD/sources"
mkdir -p "$s/llvm-project" "$s/libclosure" "$s/xnu"
llvm=$(basename /build/extra/llvm-project-*.src.tar.xz .tar.xz)
tar -xJf "/build/extra/$llvm.tar.xz" -C "$s/llvm-project" --strip-components=1 \
	"$llvm/compiler-rt/lib/builtins" "$llvm/libunwind" "$llvm/libc"
tar -xzf /build/extra/libclosure-*.tar.gz -C "$s/libclosure" --strip-components=1
tar -xzf /build/extra/xnu-*.tar.gz -C "$s/xnu" --strip-components=1 --wildcards '*/libsyscall/mach'
if [ "$arch" = x86_64 ]; then
	mkdir -p "$s/musl"
	tar -xzf /build/extra/musl-*.tar.gz -C "$s/musl" --strip-components=1 --wildcards '*/src/math' '*/src/internal' '*/arch/generic'
	export MUSL="$s/musl"
fi
SDK=/usr/lib/anuvad/sdk LLVM="$s/llvm-project" LIBCLOSURE="$s/libclosure" XNU="$s/xnu" CC=clang \
	sh ./build.sh "$arch" "$BUILD/root"
install -Dm644 "$BUILD/root/usr/lib/libSystem.B.dylib" "$DESTDIR/usr/lib/anuvad/root/usr/lib/libSystem.B.dylib"
