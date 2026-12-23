#!/bin/sh
# Builds a Mac's Objective-C runtime for one CPU from Apple's objc4
# (ADR-A001, A004): /usr/lib/libobjc.A.dylib, as objc4's Xcode project
# builds its "objc" target for macOS (Release).
#
#   build.sh arm64|x86_64 OUTDIR
#
# OBJC4      objc4 sources, with anuvad/objc/patches applied (patch -p1)
# SDK        the Anuvad SDK (sdk/assemble.sh), holding usr/include
# LIBSYSTEM  Anuvad's libSystem.B.dylib for this CPU, to link against
# CXXLIB     the directory with Anuvad's libc++abi.dylib
# CXX        clang++ (default), with ld64.lld on PATH
#
# Differences from Apple's build:
#  - No -fno-typed-cxx-new-delete: only Apple's clang has it, and
#    upstream clang makes no typed new and delete to turn off.
#  - prelude.h is included ahead of every C++ file, for the C++ library
#    headers objc4 counts on getting through others.
#  - objc-probes.h, which dtrace -h makes from objc-probes.d, is made here
#    with every probe off: Linux has no DTrace.
#  - patches/ (applied to OBJC4 beforehand) give arm64 the Mac's isa
#    layout and replace ld64's delay-init of swift_retain and swift_release,
#    so there's no -delay-lswiftCore or -upward-lswiftCore.
#  - No -lRosetta: Anuvad's libSystem has the Rosetta functions.
#  - Symbols libSystem doesn't have yet are left to be found when the
#    library loads (-undefined dynamic_lookup); missing-imports.txt in
#    OUTDIR lists them.
set -eu
arch=$1
mkdir -p "$2/usr/lib"
out=$(cd "$2" && pwd)
here=$(cd "$(dirname "$0")" && pwd)
: "${OBJC4:?set OBJC4 to the objc4 sources}"
: "${SDK:?set SDK to the Anuvad SDK}"
: "${LIBSYSTEM:?set LIBSYSTEM to libSystem.B.dylib}"
: "${CXXLIB:?set CXXLIB to the directory holding libc++abi.dylib}"
CXX=${CXX:-clang++}
case $arch in arm64 | x86_64) ;; *) echo "build.sh: arm64 or x86_64, not $arch" >&2; exit 2 ;; esac

rt=$OBJC4/runtime
res=$($CXX -print-resource-dir)
inc=$SDK/usr/include
obj=$(mktemp -d)
trap 'rm -rf "$obj"' EXIT

# objc4's headers as an installed system has them: <objc/...>.
mkdir -p "$obj/include/objc"
cp "$rt"/*.h "$rt"/OldClasses.subproj/*.h "$obj/include/objc/"
# xnu's <ptrauth.h> over clang's own: without pointer authentication,
# clang 23's defines only some of the empty __ptrauth_ qualifiers objc4
# uses, xnu's (in the SDK) all of them.
cp "$inc/ptrauth.h" "$obj/include/"

# objc-probes.h, every probe off.
{
	echo "/* Made by anuvad/objc/build.sh from objc-probes.d: no DTrace on Linux. */"
	sed -n 's/^[[:space:]]*probe[[:space:]]*\([a-z_]*\)(.*/\1/p' "$rt/objc-probes.d" | while read -r p; do
		m=$(echo "$p" | sed 's/__/_/g' | tr a-z A-Z)
		echo "#define OBJC_RUNTIME_$m(...) ((void)0)"
		echo "#define OBJC_RUNTIME_${m}_ENABLED() (0)"
	done
} > "$obj/include/objc-probes.h"

target="-target $arch-apple-macos13"
sys="-nostdinc -isystem $res/include -isystem $inc"
common="$target -I$obj/include -I$rt
	-O2 -g -fPIC -fvisibility=hidden -fno-common -fstrict-aliasing -momit-leaf-frame-pointer
	-DOS_OBJECT_USE_OBJC=0 -DNDEBUG=1
	-fdollars-in-identifiers -fno-objc-convert-messages-to-runtime-calls -fno-objc-msgsend-selector-stubs
	-Wno-deprecated-objc-isa-usage -Wno-cast-of-sel-type -Wno-unused-parameter"
[ "$arch" = x86_64 ] && common="$common -fobjc-legacy-dispatch"
# libc++'s headers before the C ones, as libc++ requires.
# objc4 relies on headers that older libc++ brought along with others
# (prelude.h lists them); -include gives every C++ file what it expected.
cxxflags="-nostdinc++ -isystem $inc/c++/v1 $sys $common -std=gnu++20 -fno-exceptions -fno-rtti
	-fvisibility-inlines-hidden -D_LIBCPP_VISIBLE= -include $here/prelude.h"
cflags="$sys $common -std=gnu17"

srcs="NSObject.mm Object.mm Protocol.mm hashtable2.mm maptable.mm objc-accessors.mm objc-auto.mm
	objc-block-trampolines.mm objc-cache.mm objc-class.mm objc-errors.mm objc-exception.mm objc-file.mm
	objc-initialize.mm objc-layout.mm objc-load.mm objc-loadmethod.mm objc-lockdebug.mm objc-magicsel.m
	objc-opt.mm objc-os.mm objc-references.mm objc-runtime-new.mm objc-runtime.mm objc-sel-table.s
	objc-sel.mm objc-sync.mm objc-typeencoding.mm objc-weak.mm objc-zalloc.mm"
case $arch in
arm64) srcs="$srcs Messengers.subproj/objc-msg-arm64.s retain-release-helpers-arm64.s" ;;
x86_64) srcs="$srcs Messengers.subproj/objc-msg-x86_64.s" ;;
esac

fail=0
for s in $srcs; do
	o=$obj/$(basename "$s" | tr . _).o
	case $s in
	*.mm) set -- $cxxflags -x objective-c++ ;;
	*.m) set -- $cflags -x objective-c ;;
	*.s) set -- $sys $common -x assembler-with-cpp ;;
	esac
	if ! $CXX "$@" -c "$rt/$s" -o "$o" 2> "$obj/err"; then
		echo "build.sh: $s failed:" >&2
		grep -E 'error:' "$obj/err" | sort -u | head -${ERRLINES:-15} >&2
		fail=1
	fi
done
[ $fail = 0 ] || exit 1

$CXX $target -fuse-ld=lld -nostdlib -dynamiclib -Wl,-Z -Wl,-fixup_chains -Wl,-undefined,dynamic_lookup \
	-install_name /usr/lib/libobjc.A.dylib -compatibility_version 1.0.0 -current_version 228 \
	-Wl,-init_offsets -Wl,-sectalign,__DATA,__objc_data,0x1000 \
	-Wl,-unexported_symbols_list,"$OBJC4/unexported_symbols" \
	"$obj"/*.o "$LIBSYSTEM" "$CXXLIB/libc++abi.dylib" \
	-o "$out/usr/lib/libobjc.A.dylib"

# What the runtime imports that nothing it links against exports.
nm=${NM:-llvm-nm}
$nm -u "$out/usr/lib/libobjc.A.dylib" | sort -u > "$obj/imports"
for l in "$LIBSYSTEM" "$CXXLIB/libc++abi.dylib"; do $nm -gU "$l" | awk '{print $3}'; done | sort -u > "$obj/exports"
comm -23 "$obj/imports" "$obj/exports" > "$out/missing-imports.txt"
echo "libobjc.A.dylib: $(wc -l < "$out/missing-imports.txt") imports not found yet"
