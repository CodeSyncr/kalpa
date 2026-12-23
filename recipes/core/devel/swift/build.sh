# Swift's compiler and its Linux standard library, by Swift's own
# build-script (ADR-A005). LLVM, Clang and the compiler's C++ are compiled by
# Kalpa's clang. The parts of the compiler written in Swift, and swift-syntax
# for macros, need a Swift compiler (--bootstrapping=hosttools, as Swift's
# Linux build does), so the compiler is built twice, as Rust's is:
#   stage 1: compiled by swift.org's prebuilt toolchain of the same release
#            (stage 0, in /build/extra), and installed in $BUILD/stage1;
#   stage 2: the Swift build again, compiled by stage 1. LLVM's build is
#            kept; this is what's packaged, so nothing of stage 0's ships.
#
# It installs under /usr/lib/swift-toolchain, a toolchain of its own: Swift
# brings its own Clang and LLVM, which would clash with Kalpa's in /usr/bin.
# swift, swiftc and swift-frontend are linked into /usr/bin.
set -e
prefix=/usr/lib/swift-toolchain
w="$BUILD/swift-project"

# build-script finds swift's siblings next to it, named as update-checkout names them.
if [ ! -d "$w/swift" ]; then
	mkdir -p "$w"
	cp -a "$SRC" "$w/swift"
	for p in llvm-project cmark swift-syntax swift-experimental-string-processing swift-corelibs-libdispatch; do
		mkdir -p "$w/$p"
		tar -xzf "/build/extra/$p.tar.gz" -C "$w/$p" --strip-components=1
	done
	# Kalpa's patches to them, in sibling-patches/<name>.
	for d in /build/recipe/sibling-patches/*/; do
		for f in "$d"*.patch; do
			patch -s -p1 -d "$w/$(basename "$d")" -i "$f"
		done
	done
fi
triple=$(gcc -dumpmachine)
if [ ! -x "$BUILD/stage0/usr/bin/swiftc" ]; then
	mkdir -p "$BUILD/stage0"
	tar -xzf /build/extra/stage0.tar.gz -C "$BUILD/stage0" --strip-components=1
	# Stage 0's own clang looks for GCC where Ubuntu keeps it; without it,
	# its swiftc links through Kalpa's clang instead.
	rm -f "$BUILD"/stage0/usr/bin/clang*
fi
# It was linked against Ubuntu's ncurses names; Kalpa's library is the wide one.
mkdir -p "$BUILD/stage0-libs"
ln -sf /usr/lib/libncursesw.so.6 "$BUILD/stage0-libs/libncurses.so.6"
ln -sf /usr/lib/libncursesw.so.6 "$BUILD/stage0-libs/libtinfo.so.6"
export LD_LIBRARY_PATH="$BUILD/stage0-libs"
# Swift asks clang for <cpu>-unknown-linux-gnu, but Kalpa's GCC (its crt
# files, libgcc and libstdc++'s target headers) sits under <cpu>-kalpa-linux-gnu.
# The clang this build makes looks there (sibling-patches/llvm-project); Kalpa's
# own clang, which compiles LLVM and the compiler's C++, is pointed there.
mkdir -p "$BUILD/hostbin"
for c in clang clang++; do
	printf '#!/bin/sh\nexec /usr/bin/%s --gcc-triple=%s "$@"\n' "$c" "$triple" > "$BUILD/hostbin/$c"
	chmod +x "$BUILD/hostbin/$c"
done
# So is the Clang inside stage 0's swiftc, which the compiler's Swift half
# imports LLVM's C++ headers through: without it swiftc finds no libstdc++ to
# give a module map, imports it textually, and LLVM's modules don't build.
# It only takes the pointer as an -Xcc flag (it reads no clang config files),
# so stage 0's swiftc becomes a script that adds one; frontend jobs, which the
# driver hands the flag to itself, go straight through.
s0="$BUILD/stage0/usr/bin"
rm -f "$s0/swiftc"
cat > "$s0/swiftc" <<EOF
#!/bin/sh
case "\$1" in -frontend | -modulewrap) exec "$s0/swift-frontend" "\$@" ;; esac
exec "$s0/swift-driver" --driver-mode=swiftc -Xcc --gcc-triple=$triple "\$@"
EOF
chmod +x "$s0/swiftc"

export SWIFT_SOURCE_ROOT="$w" SWIFT_BUILD_ROOT="$BUILD/out"
# CMake 4 refuses projects that still ask for CMake before 3.5 (cmark does).
export CMAKE_POLICY_VERSION_MINIMUM=3.5
path=$PATH

# build-script, with the host Swift compiler's bin ($1) last on PATH: its
# swiftc is the only one, but cmake, python and clang come from Kalpa. It
# installs under $2.
# Backtracing stays on, as in swift.org's builds: the host's swiftrt.o, which
# is linked into the compiler's Swift libraries, refers to the runtime's
# backtrace functions.
stage() {
PATH="$BUILD/hostbin:$path:$1" python3 "$w/swift/utils/build-script" \
	--release --no-assertions \
	--build-subdir=kalpa \
	--jobs="$KALPA_JOBS" \
	--host-cc="$BUILD/hostbin/clang" --host-cxx="$BUILD/hostbin/clang++" \
	--bootstrapping=hosttools \
	--skip-early-swift-driver \
	--llvm-targets-to-build="X86;AArch64" \
	--skip-build-benchmarks \
	--no-llvm-include-tests --extra-swift-cmake-options=-DSWIFT_INCLUDE_TESTS=OFF \
	--extra-swift-cmake-options=-DSWIFT_BUILD_SOURCEKIT=OFF \
	--extra-swift-cmake-options=-DSWIFT_STDLIB_BUILD_PRIVATE=OFF \
	--build-swift-libexec=0 --build-swift-remote-mirror=0 \
	--llvm-cmake-options=-DLLVM_PARALLEL_LINK_JOBS=2 \
	--llvm-cmake-options=-DLLVM_INCLUDE_BENCHMARKS=OFF \
	--llvm-cmake-options=-DCLANG_DEFAULT_LINKER=lld \
	--install-llvm --install-swift \
	--install-prefix="$prefix" --install-destdir="$2" \
	--llvm-install-components="llvm-ar;llvm-ranlib;llvm-nm;clang;clang-resource-headers;clang-features-file" \
	--swift-install-components="autolink-driver;compiler;clang-resource-dir-symlink;stdlib;sdk-overlay;license"
# Swift's concurrency library, which the compiler loads, links libdispatch:
# the build compiles it for the standard library but doesn't install it.
for l in libdispatch.so libBlocksRuntime.so; do
	install -m755 "$BUILD/out/kalpa/swift-linux-$(uname -m)/lib/swift/linux/$l" "$2$prefix/lib/swift/linux/$l"
done
}

# Each stage is skipped when a resumed build finds it done.
s1="$BUILD/stage1"
if [ ! -e "$BUILD/stage1-done" ]; then
	stage "$BUILD/stage0/usr/bin" "$s1"
	touch "$BUILD/stage1-done"
fi
# Stage 2 starts the Swift build afresh (once: a resumed stage 2 carries on).
if [ ! -e "$BUILD/stage2-started" ]; then
	rm -rf "$BUILD/out/kalpa/swift-linux-$(uname -m)"
	touch "$BUILD/stage2-started"
fi
stage "$s1$prefix/bin" "$DESTDIR"

mkdir -p "$DESTDIR/usr/bin"
for t in swift swiftc swift-frontend; do
	ln -sf "../lib/swift-toolchain/bin/$t" "$DESTDIR/usr/bin/$t"
done
