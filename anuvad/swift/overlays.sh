#!/bin/sh
# Builds the Mac's Swift overlays for one CPU (ADR-A007), against the Swift
# runtime build.sh made, the Anuvad SDK and Anuvad's libSystem and libobjc:
#
#   /usr/lib/swift/libswiftDarwin.dylib      Swift 6.2.3's stdlib/public/Platform,
#                                            the last release with Darwin's overlay
#   /usr/lib/swift/libswiftObjectiveC.dylib  objc4's ObjectiveC/ObjectiveC.swift
#   /usr/lib/swift/libswiftDispatch.dylib    libdispatch's src/swift, the Mac's
#   /usr/lib/swift/libswift_Builtin_float.dylib and
#   libswift_DarwinFoundation1, 2 and 3      names macOS 26 splits Darwin's
#                                            overlay into: each re-exports
#                                            libswiftDarwin, which has it all
#
#   overlays.sh arm64|x86_64 OUTDIR
#
# CORE    the Swift runtime build.sh built: its OBJDIR's dest/usr/lib/swift,
#         with Swift.swiftmodule, _Concurrency.swiftmodule, shims and the
#         libraries
# SWIFT   swift's sources (6.3.3, for gyb and the shims)
# DARWIN  swift 6.2.3's sources (stdlib/public/Platform is enough)
# OBJC4, LIBDISPATCH  Apple's objc4 and libdispatch, as anuvad-libsystem uses
# SDK, LIBDIR, SWIFTC, CC, CXX, OBJDIR, NM  as for build.sh
#
# Differences from a Mac's:
#  - No Combine: libswiftDispatch leaves out Schedulers+DispatchQueue.swift,
#    which makes dispatch queues Combine schedulers, until Anuvad has Combine.
#  - No magic-symbols-for-install-name: those tell a Mac's linker where a
#    symbol lived in older releases; nothing links against these libraries.
#  - The C modules come from one include folder overlays.sh assembles:
#    Anuvad's Darwin and MachO_Private (anuvad.modulemap), objc4's and
#    libdispatch's own module maps and API notes, over the SDK's headers.
set -eu
arch=$1
mkdir -p "$2"
out=$(cd "$2" && pwd)
here=$(cd "$(dirname "$0")" && pwd)
: "${CORE:?set CORE to the Swift runtime build}"
: "${SWIFT:?set SWIFT to swift sources}"
: "${DARWIN:?set DARWIN to swift 6.2.3 sources}"
: "${OBJC4:?set OBJC4 to objc4 sources}"
: "${LIBDISPATCH:?set LIBDISPATCH to libdispatch sources}"
: "${SDK:?set SDK to the Anuvad SDK}"
: "${LIBDIR:?set LIBDIR to the directory holding libSystem.B.dylib}"
SWIFTC=${SWIFTC:-swiftc}
CC=${CC:-clang}
CXX=${CXX:-clang++}
nm=${NM:-llvm-nm}
case $arch in arm64 | x86_64) ;; *) echo "overlays.sh: arm64 or x86_64, not $arch" >&2; exit 2 ;; esac
target=$arch-apple-macosx13.0
obj=${OBJDIR:-$(mktemp -d)}
mkdir -p "$obj"
dest=$out/usr/lib/swift
mkdir -p "$dest"

# What the overlays link against, where a Mac has it (as build.sh does).
lib=$obj/root/usr/lib
mkdir -p "$lib/swift"
for l in libSystem.B.dylib libc++.1.dylib libc++abi.dylib libobjc.A.dylib; do
	ln -sf "$LIBDIR/$l" "$lib/$l"
done
ln -sf libSystem.B.dylib "$lib/libSystem.dylib"
ln -sf libc++.1.dylib "$lib/libc++.dylib"
ln -sf libobjc.A.dylib "$lib/libobjc.dylib"
for l in libswiftCore.dylib libswift_Concurrency.dylib; do
	ln -sf "$CORE/$l" "$lib/swift/$l"
done
mkdir -p "$obj/tools"
printf '#!/bin/sh\nexec ld64.lld "$@"\n' > "$obj/tools/ld"
chmod +x "$obj/tools/ld"

# The C modules, in one folder searched before the SDK. Their module maps
# are named outright (-fmodule-map-file): clang looks for one beside a
# header, and these headers are the SDK's.
inc=$obj/include
priv=$obj/include-private
mkdir -p "$inc" "$priv/objc"
cp "$here/overlays/darwin.h" "$here/overlays/dyld-priv.h" "$inc/"
ln -sfn "$SDK/usr/include/objc" "$inc/objc"
ln -sfn "$SDK/usr/include/dispatch" "$inc/dispatch"
ln -sf "$OBJC4/runtime/objc-internal.h" "$priv/objc/objc-internal.h"
cp "$LIBDISPATCH/src/swift/shims/DispatchOverlayShims.h" "$inc/"
# objc4's module maps go through the preprocessor first, as its build does.
modmap() { "$CC" -E -P -x c -DBUILD_FOR_OSX=1 "$1" | grep -v '^#'; }
# Darwin owns every SDK header darwin.h reaches for this CPU, as a Mac's
# Darwin module does: other modules (objc4's, libdispatch's) then import those
# headers instead of each holding its own copy, which clang refuses when one
# of those modules imports another.
"$CC" --target=$target -isysroot "$SDK" -M -MT darwin -x c "$inc/darwin.h" |
	tr ' \\' '\n\n' | grep "^$SDK/usr/include/" | sort -u |
	sed 's/.*/  header "&"/' > "$obj/darwin-headers"
{
	sed "/^  header \"darwin.h\"$/r $obj/darwin-headers" "$here/overlays/anuvad.modulemap"
	modmap "$OBJC4/runtime/Module/ObjectiveC.modulemap"
	cat "$LIBDISPATCH/dispatch/darwin/dispatch.modulemap"
	cat "$LIBDISPATCH/private/darwin/dispatch_private.modulemap"
	cat "$LIBDISPATCH/src/swift/shims/module.modulemap"
} > "$inc/module.modulemap"
modmap "$OBJC4/runtime/ModulePrivate/ObjectiveC_Private.modulemap" > "$priv/module.modulemap"
# A Mac's Dispatch API notes are dispatch/'s: the headers name their types for
# Swift themselves; src/swift's are for the overlay that wraps them on Linux.
cp "$OBJC4/runtime/Module/ObjectiveC.apinotes" "$LIBDISPATCH/dispatch/Dispatch.apinotes" "$inc/"
cp "$OBJC4/runtime/ModulePrivate/ObjectiveC_Private.apinotes" "$priv/"

# Swift sources from .gyb templates.
gyb() { PYTHONPATH="$SWIFT/utils" python3 "$SWIFT/utils/gyb.py" -DCMAKE_SIZEOF_VOID_P=8 --line-directive '' -o "$2" "$1"; }
gen=$obj/gen
mkdir -p "$gen"
platform=$DARWIN/stdlib/public/Platform
gyb "$platform/Darwin.swift.gyb" "$gen/Darwin.swift"
gyb "$platform/tgmath.swift.gyb" "$gen/tgmath.swift"

mods=$obj/modules
mkdir -p "$mods"
swift_flags="-target $target -sdk $SDK -nostdlibimport -I $CORE -I $mods -I $inc -I $priv
  -Xcc -fmodule-map-file=$CORE/shims/module.modulemap -Xcc -fmodule-map-file=$inc/module.modulemap
  -Xcc -fmodule-map-file=$priv/module.modulemap -Xcc -iapinotes-modules -Xcc $inc
  -parse-as-library -O -wmo -swift-version 5 -enable-library-evolution
  -runtime-compatibility-version none -autolink-force-load -no-link-objc-runtime
  -Xfrontend -disable-objc-attr-requires-foundation-module
  -Xfrontend -experimental-spi-only-imports
  -tools-directory $obj/tools -use-ld=lld -nostartfiles
  -Xlinker -syslibroot -Xlinker $obj/root -L $lib -L $lib/swift -L $dest
  -lSystem -Xlinker -undefined -Xlinker dynamic_lookup"

# overlay MODULE COMPAT CURRENT EXTRA-FLAGS... -- SOURCES... (objects go
# through -Xlinker: swiftc reads every other file as Swift)
overlay() {
	m=$1 compat=$2 current=$3
	shift 3
	extra=
	while [ "$1" != -- ]; do extra="$extra $1"; shift; done
	shift
	mkdir -p "$mods/$m.swiftmodule"
	# shellcheck disable=SC2086
	"$SWIFTC" $swift_flags $extra -module-name "$m" -module-link-name "swift$m" \
		-emit-module -emit-module-path "$mods/$m.swiftmodule/$arch-apple-macos.swiftmodule" \
		-emit-library -o "$dest/libswift$m.dylib" \
		-Xlinker -install_name -Xlinker "/usr/lib/swift/libswift$m.dylib" \
		-Xlinker -compatibility_version -Xlinker "$compat" -Xlinker -current_version -Xlinker "$current" \
		"$@"
}

# Darwin: macOS 26 splits it into _DarwinFoundation1, 2 and 3 and
# _Builtin_float, which a program made for it may name; each one's force-load
# symbol is here, and a library of each name re-exports this one (below).
cat > "$gen/force-load.c" <<'EOF'
/* The force-load symbols of the libraries macOS 26 splits Darwin's overlay
 * into: programs made for macOS 26 name them (overlays.sh). */
__attribute__((visibility("default"))) const char _swift_FORCE_LOAD_$_swift_Builtin_float = 0;
__attribute__((visibility("default"))) const char _swift_FORCE_LOAD_$_swift_DarwinFoundation1 = 0;
__attribute__((visibility("default"))) const char _swift_FORCE_LOAD_$_swift_DarwinFoundation2 = 0;
__attribute__((visibility("default"))) const char _swift_FORCE_LOAD_$_swift_DarwinFoundation3 = 0;
EOF
"$CC" --target=$target -isysroot "$SDK" -fdollars-in-identifiers -O2 -c "$gen/force-load.c" -o "$gen/force-load.o"
overlay Darwin 1.0.0 347.40.2 -- \
	"$platform/Platform.swift" "$platform/TiocConstants.swift" "$platform/POSIXError.swift" \
	"$platform/MachError.swift" "$gen/Darwin.swift" "$gen/tgmath.swift" -Xlinker "$gen/force-load.o"

# ObjectiveC.
overlay ObjectiveC 1.0.0 951.1.0 -- "$OBJC4/ObjectiveC/ObjectiveC.swift"

# Dispatch, with Dispatch.mm (Objective-C++, ARC) and its alias list.
"$CXX" --target=$target -isysroot "$SDK" -I "$inc" -fobjc-arc -fno-exceptions -O2 \
	-DSWIFT_TARGET_LIBRARY_NAME=swiftDispatch -c "$LIBDISPATCH/src/swift/Dispatch.mm" -o "$gen/Dispatch-mm.o"
aliases=$(sed -n 's/^\([_$A-Za-z0-9]*\) \([_$A-Za-z0-9]*\)$/-Xlinker -alias -Xlinker \1 -Xlinker \2/p' \
	"$LIBDISPATCH/xcodeconfig/libdispatch-swiftoverlay.aliases")
d=$LIBDISPATCH/src/swift
# shellcheck disable=SC2086
overlay Dispatch 1.0.0 56.0.0 -lc++ $aliases -- \
	"$d/Block.swift" "$d/Data.swift" "$d/Dispatch.swift" "$d/IO.swift" "$d/Private.swift" \
	"$d/Queue.swift" "$d/Source.swift" "$d/Time.swift" -Xlinker "$gen/Dispatch-mm.o"

# The libraries macOS 26 splits Darwin into, each re-exporting libswiftDarwin.
: > "$gen/empty.c"
for l in _Builtin_float:0.0.0 _DarwinFoundation1:347.40.2 _DarwinFoundation2:347.40.2 _DarwinFoundation3:347.40.2; do
	n=${l%%:*} v=${l#*:}
	"$CC" --target=$target -isysroot "$SDK" -fuse-ld=lld -nostdlib -dynamiclib "$gen/empty.c" \
		-Wl,-syslibroot,"$obj/root" -L"$lib" -lSystem \
		-Wl,-reexport_library,"$dest/libswiftDarwin.dylib" \
		-install_name "/usr/lib/swift/libswift$n.dylib" -compatibility_version 1.0.0 -current_version "$v" \
		-o "$dest/libswift$n.dylib"
done

# What the overlays import that nothing they link against exports (as in
# build.sh): the programs that use them run only once this list is empty.
libs="libswiftDarwin.dylib libswiftObjectiveC.dylib libswiftDispatch.dylib"
for l in $libs; do
	$nm -u "$dest/$l"
done | sort -u > "$obj/imports"
{
	for l in libSystem.B.dylib libc++.1.dylib libc++abi.dylib libobjc.A.dylib; do
		$nm -gU "$LIBDIR/$l"
	done
	for l in libswiftCore.dylib libswift_Concurrency.dylib; do
		$nm -gU "$CORE/$l"
	done
	for l in $libs; do
		$nm -gU "$dest/$l"
	done
} | awk '{print $3}' | sort -u > "$obj/exports"
comm -23 "$obj/imports" "$obj/exports" > "$out/missing-overlay-imports.txt"
echo "Swift overlays: $(wc -l < "$out/missing-overlay-imports.txt") imports not found yet"
