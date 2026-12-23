#!/bin/sh
# Builds a Mac's Swift runtime for one CPU from Swift's sources (ADR-A005):
# /usr/lib/swift/libswiftCore.dylib and libswiftSwiftOnoneSupport.dylib, as
# Swift's Runtimes/Core project builds them for macOS, with Objective-C
# interop, against the Anuvad SDK and Anuvad's libSystem, libc++ and libobjc.
#
#   build.sh arm64|x86_64 OUTDIR
#
# SWIFT   swift's sources, of the same release as SWIFTC
# SDK     the Anuvad SDK (sdk/assemble.sh), holding usr/include, objc4's
#         headers among them (anuvad-libobjc installs those)
# LIBDIR  the directory with Anuvad's libSystem.B.dylib, libc++.1.dylib and
#         libobjc.A.dylib for this CPU, to link against
# SWIFTC  the Swift compiler (default swiftc)
# CC, CXX clang and clang++ (default), with ld64.lld on PATH
#
# CMake 4.1 and later write Swift modules as swiftmodule folders only under
# CMP0195; Runtimes/ lays its folders out itself, so the policy is set (NEW)
# to keep CMake from writing a file where a folder goes.
#
# Differences from a Mac's build:
#  - No CrashReporter client: there is no CrashReporterClient.h to build
#    against, and nothing on Kalpa reads the message it leaves.
#  - cf-types/ stands in for CoreFoundation's headers: the runtime only names
#    CoreFoundation's types (see cf-types/CoreFoundation/CoreFoundation.h).
#  - Symbols the libraries above don't have yet are left to be found when the
#    library loads (-undefined dynamic_lookup); missing-imports.txt in OUTDIR
#    lists them.
set -eu
arch=$1
mkdir -p "$2"
out=$(cd "$2" && pwd)
here=$(cd "$(dirname "$0")" && pwd)
: "${SWIFT:?set SWIFT to swift sources}"
: "${SDK:?set SDK to the Anuvad SDK}"
: "${LIBDIR:?set LIBDIR to the directory holding libSystem.B.dylib}"
SWIFTC=${SWIFTC:-swiftc}
CC=${CC:-clang}
CXX=${CXX:-clang++}
case $arch in arm64 | x86_64) ;; *) echo "build.sh: arm64 or x86_64, not $arch" >&2; exit 2 ;; esac
target=$arch-apple-macosx13.0
obj=${OBJDIR:-$(mktemp -d)}
mkdir -p "$obj"

# The libraries where a Mac has them, and under the names -l looks for, as a
# second root for the linker: it finds re-exported libraries (libc++'s
# libc++abi) by their install names under it.
lib=$obj/root/usr/lib
mkdir -p "$lib"
for l in libSystem.B.dylib libc++.1.dylib libc++abi.dylib libobjc.A.dylib; do
	ln -sf "$LIBDIR/$l" "$lib/$l"
done
ln -sf libSystem.B.dylib "$lib/libSystem.dylib"
ln -sf libc++.1.dylib "$lib/libc++.dylib"
ln -sf libobjc.A.dylib "$lib/libobjc.dylib"

# What every library links with, spelled for clang (the runtime's C++) and
# for swiftc (libraries written only in Swift). No -nostdlib for swiftc: it
# adds no compiler-rt or crt files of its own.
libs="-L$lib -lSystem -lc++ -lobjc"
clang_link="-fuse-ld=lld -nostdlib -Wl,-syslibroot,$obj/root $libs -Wl,-undefined,dynamic_lookup"
# Swift's legacy driver (what swiftc is when swift-driver isn't installed)
# links Mac targets by running `ld`, from -tools-directory if it has one:
# that `ld` is LLVM's Mac linker. A script, not a link: lld picks which linker
# to be from the name it's run by. swift-driver links through clang instead,
# which -use-ld=lld points at the same linker.
mkdir -p "$obj/tools"
printf '#!/bin/sh\nexec ld64.lld "$@"\n' > "$obj/tools/ld"
chmod +x "$obj/tools/ld"
swift_link="-tools-directory $obj/tools -use-ld=lld -Xlinker -syslibroot -Xlinker $obj/root $libs -Xlinker -undefined -Xlinker dynamic_lookup"
cat > "$obj/toolchain.cmake" <<EOF
set(CMAKE_SYSTEM_NAME Darwin)
set(CMAKE_SYSTEM_VERSION 22.0)
set(CMAKE_SYSTEM_PROCESSOR $arch)
set(CMAKE_OSX_SYSROOT "$SDK")
set(CMAKE_OSX_ARCHITECTURES $arch)
set(CMAKE_OSX_DEPLOYMENT_TARGET 13.0)
set(CMAKE_C_COMPILER "$CC")
set(CMAKE_CXX_COMPILER "$CXX")
set(CMAKE_C_COMPILER_TARGET $target)
set(CMAKE_CXX_COMPILER_TARGET $target)
set(CMAKE_Swift_COMPILER "$SWIFTC")
set(CMAKE_Swift_COMPILER_TARGET $target)
set(CMAKE_AR llvm-ar)
set(CMAKE_RANLIB llvm-ranlib)
set(CMAKE_INSTALL_NAME_TOOL llvm-install-name-tool)
set(CMAKE_TRY_COMPILE_TARGET_TYPE STATIC_LIBRARY)
set(CMAKE_Swift_COMPILER_WORKS YES)
set(CMAKE_C_FLAGS_INIT "-isystem $here/cf-types")
set(CMAKE_CXX_FLAGS_INIT "-isystem $here/cf-types")
set(CMAKE_C_STANDARD_LIBRARIES "$clang_link")
set(CMAKE_CXX_STANDARD_LIBRARIES "$clang_link")
set(CMAKE_Swift_STANDARD_LIBRARIES "$swift_link")
EOF

# Runtimes/ builds from copies of the standard library's sources, which
# Resync.cmake puts in place (Runtimes/Readme.md); SWIFT must be writable.
[ -f "$SWIFT/Runtimes/Core/Info.plist.in" ] || (cd "$SWIFT/Runtimes" && cmake -P Resync.cmake > /dev/null)

cmake -G Ninja -S "$SWIFT/Runtimes/Core" -B "$obj/build" \
	-DCMAKE_TOOLCHAIN_FILE="$obj/toolchain.cmake" \
	-DCMAKE_POLICY_DEFAULT_CMP0195=NEW \
	-DCMAKE_BUILD_TYPE=Release \
	-DCMAKE_INSTALL_PREFIX=/usr \
	-DCMAKE_INSTALL_NAME_DIR=/usr/lib/swift \
	-DCMAKE_BUILD_WITH_INSTALL_NAME_DIR=YES \
	-DBUILD_SHARED_LIBS=YES \
	-DSwiftCore_ENABLE_CRASH_REPORTER_CLIENT=NO \
	-DSwiftCore_INSTALL_NESTED_SUBDIR=NO
cmake --build "$obj/build" -j "${JOBS:-4}"
DESTDIR="$obj/dest" cmake --install "$obj/build"

# The libraries a Mac program loads, at the paths it names.
mkdir -p "$out/usr/lib/swift"
for l in libswiftCore.dylib libswiftSwiftOnoneSupport.dylib; do
	cp "$obj/dest/usr/lib/swift/$l" "$out/usr/lib/swift/$l"
done

# What the runtime imports that nothing it links against exports: with
# -undefined dynamic_lookup the link doesn't stop on them, so this list is
# how they're found (the Swift hello world runs only once it's empty).
nm=${NM:-llvm-nm}
for l in libswiftCore.dylib libswiftSwiftOnoneSupport.dylib; do
	$nm -u "$out/usr/lib/swift/$l"
done | sort -u > "$obj/imports"
for l in libSystem.B.dylib libc++.1.dylib libc++abi.dylib libobjc.A.dylib; do
	$nm -gU "$LIBDIR/$l" | awk '{print $3}'
done > "$obj/exports"
$nm -gU "$out/usr/lib/swift/libswiftCore.dylib" | awk '{print $3}' >> "$obj/exports"
sort -u -o "$obj/exports" "$obj/exports"
comm -23 "$obj/imports" "$obj/exports" > "$out/missing-imports.txt"
echo "Swift runtime: $(wc -l < "$out/missing-imports.txt") imports not found yet"
