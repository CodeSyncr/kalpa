# Windows headers, C runtime and C++ library for x86_64 and i686, in
# /usr/lib/mingw-w64/<target>, with <target>-clang and <target>-clang++ to
# use them. The Windows libraries are static, so programs carry them.
set -e
# The build tool's flags are for Linux programs.
unset LDFLAGS CPPFLAGS
export CFLAGS="-O2 -ffile-prefix-map=/build=." CXXFLAGS="-O2 -ffile-prefix-map=/build=."

major=$(basename "$(clang -print-resource-dir)")
root=/usr/lib/mingw-w64
s="$BUILD/llvm-project"
mkdir -p "$s"
llvm=$(basename /build/extra/llvm-project-*.src.tar.xz .tar.xz)
tar -xJf "/build/extra/$llvm.tar.xz" -C "$s" --strip-components=1 \
	"$llvm/cmake" "$llvm/runtimes" "$llvm/llvm/cmake" "$llvm/llvm/utils" "$llvm/compiler-rt" \
	"$llvm/libunwind" "$llvm/libcxxabi" "$llvm/libcxx" "$llvm/libc"

# wrapper TARGET SYSROOT FOLDER [clang option]
wrapper() {
	mkdir -p "$3"
	for c in clang clang++; do
		std=; [ $c = clang ] || std=" -stdlib=libc++"
		cat > "$3/$1-$c" <<-W
			#!/bin/sh
			exec /usr/bin/$c --target=$1 --sysroot=$2 --start-no-unused-arguments -fuse-ld=lld -rtlib=compiler-rt -unwindlib=libunwind$std${4:+ $4} --end-no-unused-arguments "\$@"
		W
		chmod 755 "$3/$1-$c"
	done
}

for t in x86_64-w64-mingw32 i686-w64-mingw32; do
	case $t in
		x86_64-*) crt="--enable-lib64 --disable-lib32" cpu=x86_64 rt=x86_64 machine=IMAGE_FILE_MACHINE_AMD64 ;;
		i686-*) crt="--enable-lib32 --disable-lib64" cpu=i686 rt=i386 machine=IMAGE_FILE_MACHINE_I386 ;;
	esac
	b="$BUILD/$t"
	sys="$DESTDIR$root"
	res="$b/resource"
	mkdir -p "$b/headers" "$b/crt" "$res"
	# While building, clang reads its own headers but this build's builtins.
	ln -s "$(clang -print-resource-dir)/include" "$res/include"
	wrapper $t "$sys" "$b/bin" "-resource-dir=$res"
	cc="$b/bin/$t-clang" cxx="$b/bin/$t-clang++"

	(cd "$b/headers" && "$SRC/mingw-w64-headers/configure" --host=$t --prefix="$root/$t" \
		--with-default-msvcrt=ucrt && make DESTDIR="$DESTDIR" install)
	# llvm-dlltool writes import libraries itself, so it needs no assembler (AS).
	(cd "$b/crt" && "$SRC/mingw-w64-crt/configure" --host=$t --prefix="$root/$t" $crt \
		--with-default-msvcrt=ucrt CC="$cc" CXX="$cxx" AS=: AR=llvm-ar RANLIB=llvm-ranlib DLLTOOL=llvm-dlltool \
		&& make -j"$KALPA_JOBS" && make DESTDIR="$DESTDIR" install)

	set -- -G Ninja -DCMAKE_BUILD_TYPE=Release -DCMAKE_SYSTEM_NAME=Windows -DCMAKE_SYSTEM_PROCESSOR=$cpu \
		-DCMAKE_C_COMPILER="$cc" -DCMAKE_CXX_COMPILER="$cxx" -DCMAKE_ASM_COMPILER="$cc" \
		-DCMAKE_C_COMPILER_TARGET=$t -DCMAKE_CXX_COMPILER_TARGET=$t -DCMAKE_ASM_COMPILER_TARGET=$t \
		-DCMAKE_C_COMPILER_WORKS=ON -DCMAKE_CXX_COMPILER_WORKS=ON \
		-DCMAKE_AR=/usr/bin/llvm-ar -DCMAKE_RANLIB=/usr/bin/llvm-ranlib \
		-DCMAKE_FIND_ROOT_PATH="$sys/$t" -DCMAKE_FIND_ROOT_PATH_MODE_PROGRAM=NEVER \
		-DCMAKE_FIND_ROOT_PATH_MODE_LIBRARY=ONLY -DCMAKE_FIND_ROOT_PATH_MODE_INCLUDE=ONLY

	cmake -S "$s/compiler-rt/lib/builtins" -B "$b/builtins" "$@" \
		-DCMAKE_TRY_COMPILE_TARGET_TYPE=STATIC_LIBRARY -DCOMPILER_RT_DEFAULT_TARGET_ONLY=ON \
		-DCOMPILER_RT_USE_BUILTINS_LIBRARY=ON -DLLVM_CMAKE_DIR="$s/llvm/cmake/modules"
	cmake --build "$b/builtins" -j"$KALPA_JOBS"
	lib=$(find "$b/builtins" -name "libclang_rt.builtins*.a" | head -1)
	[ -n "$lib" ] || { echo "no builtins library for $t"; exit 1; }
	install -Dm644 "$lib" "$res/lib/windows/libclang_rt.builtins-$rt.a"
	install -Dm644 "$lib" "$DESTDIR/usr/lib/clang/$major/lib/windows/libclang_rt.builtins-$rt.a"

	cmake -S "$s/runtimes" -B "$b/cxx" "$@" -DCMAKE_INSTALL_PREFIX="$root/$t" \
		-DLLVM_ENABLE_RUNTIMES="libunwind;libcxxabi;libcxx" -DLLVM_INCLUDE_TESTS=OFF \
		-DLIBUNWIND_ENABLE_SHARED=OFF -DLIBUNWIND_USE_COMPILER_RT=ON -DLIBUNWIND_INCLUDE_TESTS=OFF \
		-DLIBCXXABI_ENABLE_SHARED=OFF -DLIBCXXABI_USE_COMPILER_RT=ON -DLIBCXXABI_USE_LLVM_UNWINDER=ON \
		-DLIBCXXABI_HAS_WIN32_THREAD_API=ON -DLIBCXXABI_INCLUDE_TESTS=OFF \
		-DLIBCXX_ENABLE_SHARED=OFF -DLIBCXX_USE_COMPILER_RT=ON -DLIBCXX_CXX_ABI=libcxxabi \
		-DLIBCXX_ENABLE_STATIC_ABI_LIBRARY=ON -DLIBCXX_HAS_WIN32_THREAD_API=ON \
		-DLIBCXX_INCLUDE_TESTS=OFF -DLIBCXX_INCLUDE_BENCHMARKS=OFF
	cmake --build "$b/cxx" -j"$KALPA_JOBS"
	DESTDIR="$DESTDIR" cmake --install "$b/cxx"

	# What a package that uses this will do: link C, and C++ that throws.
	cat > "$b/c.c" <<-'P'
		#include <windows.h>
		#include <stdio.h>
		unsigned long long big(unsigned long long a, unsigned long long b) { return a / b; }
		int main(int argc, char **argv) { printf("%llu %lu\n", big(1ull << 40, argc + 2), GetCurrentProcessId()); return 0; }
	P
	cat > "$b/cxx.cc" <<-'P'
		#include <iostream>
		#include <mutex>
		#include <stdexcept>
		#include <thread>
		int main() {
			std::mutex m; int n = 0;
			std::thread t([&] { std::lock_guard<std::mutex> l(m); n++; }); t.join();
			try { throw std::runtime_error("caught"); } catch (const std::exception &e) { std::cout << e.what() << n << std::endl; }
		}
	P
	"$cc" -O2 -Wall -Werror -o "$b/c.exe" "$b/c.c"
	"$cxx" -O2 -Wall -Werror -static -o "$b/cxx.exe" "$b/cxx.cc"
	for e in c cxx; do
		llvm-readobj --file-headers "$b/$e.exe" | grep -q "$machine" || { echo "$t: $e.exe is for the wrong CPU"; exit 1; }
		# Only Windows' own DLLs: ours are linked in.
		dlls=$(llvm-readobj --coff-imports "$b/$e.exe" | sed -n 's/^ *Name: *//p' | sort -u)
		[ -n "$dlls" ] || { echo "$t: $e.exe imports nothing"; exit 1; }
		if echo "$dlls" | grep -viE '^(kernel32|api-ms-win-.*|ucrtbase|advapi32|ntdll)\.dll$'; then
			echo "$t: $e.exe needs the DLLs above"; exit 1
		fi
	done

	wrapper $t "$root" "$DESTDIR/usr/bin"
	# Names that configure scripts and Meson files look for.
	for tool in ar ranlib nm strip objcopy dlltool windres; do
		[ -x /usr/bin/llvm-$tool ] || { echo "the llvm package has no llvm-$tool"; exit 1; }
		ln -s llvm-$tool "$DESTDIR/usr/bin/$t-$tool"
	done
done

# widl compiles Windows interface files (VKD3D-Proton's). It runs on Kalpa.
mkdir -p "$BUILD/widl"
(cd "$BUILD/widl" && CFLAGS="-O2 -pipe" "$SRC/mingw-w64-tools/widl/configure" --prefix=/usr --target=x86_64-w64-mingw32 \
	--with-widl-includedir="$root/x86_64-w64-mingw32/include" \
	&& make -j"$KALPA_JOBS" && make DESTDIR="$DESTDIR" install)
rm -rf "$DESTDIR/usr/share/man"
