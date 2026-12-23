#!/bin/sh
# Builds a Mac's C++ runtime for one CPU from LLVM's sources (ADR-A004):
# /usr/lib/libc++abi.dylib and /usr/lib/libc++.1.dylib, as LLVM's CMake
# builds them for Apple (libcxxabi/src/CMakeLists.txt, libcxx/src/...).
#
#   build.sh arm64|x86_64 OUTDIR
#
# LLVM       llvm-project sources (libcxx, libcxxabi, and libc's shared
#            code, which libc++ uses to read floating-point numbers)
# SDK        the Anuvad SDK (sdk/assemble.sh), holding usr/include
# LIBSYSTEM  Anuvad's libSystem.B.dylib for this CPU, to link against
# CXX        clang++ (default), with ld64.lld on PATH
#
# Differences from Apple's build, because lld lacks the ld64 options:
#  - libc++ re-exports all of libc++abi (-reexport_library), not the
#    lists in libcxxabi/lib (-reexported_symbols_list). That re-exports
#    symbols-not-reexported.exp too.
#  - libcxx/lib/weak.exp and notweak.exp aren't applied.
#  - Symbols libSystem doesn't have yet are left to be found when the
#    library loads (-undefined dynamic_lookup); missing-imports.txt in
#    OUTDIR lists them.
set -eu
arch=$1
mkdir -p "$2/usr/lib"
out=$(cd "$2" && pwd)
: "${LLVM:?set LLVM to the llvm-project sources}"
: "${SDK:?set SDK to the Anuvad SDK}"
: "${LIBSYSTEM:?set LIBSYSTEM to libSystem.B.dylib}"
CXX=${CXX:-clang++}
case $arch in arm64 | x86_64) ;; *) echo "build.sh: arm64 or x86_64, not $arch" >&2; exit 2 ;; esac

res=$($CXX -print-resource-dir)
inc=$SDK/usr/include
obj=$(mktemp -d)
trap 'rm -rf "$obj"' EXIT
target="-target $arch-apple-macos13"
flags="$target -nostdinc -nostdinc++ -isystem $inc/c++/v1 -isystem $res/include -isystem $inc
	-std=c++26 -O2 -g -fPIC -funwind-tables -fvisibility=hidden -fvisibility-inlines-hidden
	-fsized-deallocation -D_LIBCPP_BUILDING_LIBRARY -D_LIBCPP_REMOVE_TRANSITIVE_INCLUDES
	-Wall -Wno-unused-parameter -Wno-user-defined-literals -Wno-reserved-module-identifier
	-Wno-pragma-clang-attribute -Wno-ignored-attributes"
link="$target -fuse-ld=lld -nostdlib -dynamiclib -Wl,-Z -Wl,-fixup_chains
	-Wl,-undefined,dynamic_lookup -compatibility_version 1.0.0"

# compile NAME DIR SRC... : objects into $obj/NAME
compile() {
	name=$1 dir=$2
	shift 2
	mkdir -p "$obj/$name"
	for f; do
		o="$obj/$name/$(echo "$f" | tr / _).o"
		# shellcheck disable=SC2086
		$CXX $flags $extra -c "$dir/$f" -o "$o"
	done
}

# libc++abi, with operator new/delete as on Apple.
extra="-D_LIBCXXABI_BUILDING_LIBRARY -I$LLVM/libcxxabi/include -I$LLVM/libcxx/src"
compile abi "$LLVM/libcxxabi/src" \
	cxa_aux_runtime.cpp cxa_default_handlers.cpp cxa_demangle.cpp cxa_exception_storage.cpp \
	cxa_guard.cpp cxa_handlers.cpp cxa_vector.cpp cxa_virtual.cpp stdlib_exception.cpp \
	stdlib_stdexcept.cpp stdlib_typeinfo.cpp abort_message.cpp fallback_malloc.cpp \
	private_typeinfo.cpp stdlib_new_delete.cpp cxa_exception.cpp cxa_personality.cpp
exports="$obj/abi.exp"
for l in symbols-not-reexported cxxabiv1 fundamental-types itanium-base std-misc new-delete \
	std-exceptions itanium-exceptions personality-v0; do
	grep -v '^#' "$LLVM/libcxxabi/lib/$l.exp" | grep -v '^[[:space:]]*$'
done > "$exports"
# shellcheck disable=SC2086
$CXX $link -install_name /usr/lib/libc++abi.dylib -current_version 1.0.0 \
	-Wl,-exported_symbols_list,"$exports" \
	-o "$out/usr/lib/libc++abi.dylib" "$obj"/abi/*.o "$LIBSYSTEM"

# libc++, with threads, localization, filesystem and random_device.
extra="-I$LLVM/libcxx/src -I$LLVM/libcxxabi/include -DLIBCXX_BUILDING_LIBCXXABI
	-isystem $LLVM/libc -DLIBC_NAMESPACE=__llvm_libc_common_utils"
compile cxx "$LLVM/libcxx/src" \
	algorithm.cpp any.cpp bind.cpp call_once.cpp charconv.cpp chrono.cpp error_category.cpp \
	exception.cpp expected.cpp filesystem/filesystem_clock.cpp filesystem/filesystem_error.cpp \
	filesystem/path.cpp functional.cpp hash.cpp memory.cpp memory_resource.cpp new_handler.cpp \
	new_helpers.cpp optional.cpp print.cpp random_shuffle.cpp ryu/d2fixed.cpp ryu/d2s.cpp \
	ryu/f2s.cpp stdexcept.cpp string.cpp system_error.cpp typeinfo.cpp valarray.cpp variant.cpp \
	vector.cpp verbose_abort.cpp \
	atomic.cpp barrier.cpp condition_variable_destructor.cpp condition_variable.cpp future.cpp \
	mutex_destructor.cpp mutex.cpp shared_mutex.cpp thread.cpp \
	random.cpp \
	fstream.cpp ios.cpp ios.instantiations.cpp iostream.cpp locale.cpp ostream.cpp regex.cpp \
	strstream.cpp text_encoding.cpp \
	filesystem/directory_entry.cpp filesystem/directory_iterator.cpp filesystem/operations.cpp \
	filesystem/int128_builtins.cpp
# shellcheck disable=SC2086
$CXX $link -install_name /usr/lib/libc++.1.dylib -current_version 1.0.0 \
	-Wl,-reexport_library,"$out/usr/lib/libc++abi.dylib" \
	-o "$out/usr/lib/libc++.1.dylib" "$obj"/cxx/*.o "$LIBSYSTEM"

# What libSystem doesn't provide yet: the imports left to flat lookup.
for l in libc++abi.dylib libc++.1.dylib; do
	llvm-nm -m "$out/usr/lib/$l" | awk -v l="$l" '/dynamically looked up/ { print l ": " $3 }'
done | sort -u > "$out/missing-imports.txt"
echo "built libc++abi.dylib and libc++.1.dylib ($arch); $(wc -l < "$out/missing-imports.txt" | tr -d ' ') imports libSystem doesn't provide yet"
