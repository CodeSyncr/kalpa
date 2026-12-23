#!/bin/sh
# Assembles the Anuvad SDK (ADR-A004): the Darwin headers Anuvad's Mach-O
# libraries compile against, from Apple's open-source releases and LLVM,
# plus Anuvad's own (sdk/include), laid out as a Mac's /usr/include.
#   assemble.sh SOURCES OUT
# Needs go (for sdk/mig) and a C compiler, as cc or CC, to preprocess with.
# SOURCES holds xnu, Libc, libpthread, libplatform, libmalloc, libclosure,
# libdispatch, dyld and llvm-project (libcxx, libcxxabi, libunwind). Later
# copies win.
set -eu
src=$(cd "$1" && pwd)
mkdir -p "$2"
out=$(cd "$2" && pwd)/usr/include
here=$(cd "$(dirname "$0")" && pwd)
rm -rf "$out"
mkdir -p "$out"

command -v unifdef >/dev/null || { echo "assemble: needs unifdef" >&2; exit 1; }

# xnu's headers go through unifdef as xnu's own install does them for the
# private System headers (SPINCFRAME_UNIFDEF in makedefs/MakeInc.def), for
# macOS: Anuvad builds Apple's own projects, which compile against those.
xnu_unifdef="-DXNU_PLATFORM_MacOSX"
for p in DriverKit ExclaveKit ExclaveCore iPhoneSimulator iPhoneNanoSimulator tvSimulator \
	AppleTVSimulator WatchSimulator XRSimulator iPhoneOS iPhoneOSNano tvOS AppleTVOS WatchOS XROS BridgeOS; do
	xnu_unifdef="$xnu_unifdef -UXNU_PLATFORM_$p"
done
for k in MACH BSD IOKIT LIBKERN LIBSA PEXPERT XNU; do
	xnu_unifdef="$xnu_unifdef -U${k}_KERNEL_PRIVATE"
done
xnu_unifdef="$xnu_unifdef -DMODULES_SUPPORTED -UKERNEL_PRIVATE -UKERNEL -DPRIVATE -UDRIVERKIT -UEXCLAVEKIT -UEXCLAVECORE -U_OPEN_SOURCE_ -U__OPEN_SOURCE__ -USCHED_TEST_HARNESS"
from_xnu=0

# Copy $1 to $2, through unifdef while copying xnu's. A later copy replaces
# an earlier one, so $2 goes first: unifdef -o leaves an existing file alone
# when it has nothing to change (upstream 2.12; the Mac's writes it anyway).
put() {
	rm -f "$2"
	if [ "$from_xnu" = 1 ]; then
		# unifdef exits 1 when it changed something, 2 on trouble.
		unifdef $xnu_unifdef -o "$2" "$1" || [ $? -eq 1 ] || { echo "assemble: unifdef failed on $1" >&2; exit 1; }
	else
		cp "$1" "$2"
	fi
}
# Every header under $1 into $out/$2.
tree() {
	[ -d "$1" ] || { echo "assemble: no $1" >&2; exit 1; }
	mkdir -p "$out/$2"
	(cd "$1" && find . \( -name '*.h' -o -name '*.modulemap' \) -type f | while read -r f; do
		mkdir -p "$out/$2/$(dirname "$f")"
		put "$f" "$out/$2/$f"
	done)
}
# Named headers from $1 into $out/$2.
some() {
	d=$1 to=$2
	shift 2
	mkdir -p "$out/$to"
	for f; do put "$src/$d/$f" "$out/$to/$(basename "$f")"; done
}

from_xnu=1
# xnu: the kernel's interfaces (bsd, osfmk, libkern), its libsyscall user
# headers, and the external headers it carries (mach-o). Its Availability
# headers are a 2017 copy; Anuvad's own replace them (below).
some xnu/EXTERNAL_HEADERS . AssertMacros.h ptrauth.h ptrcheck.h
tree "$src/xnu/EXTERNAL_HEADERS/mach-o" mach-o
tree "$src/xnu/EXTERNAL_HEADERS/architecture" architecture
for d in sys machine arm i386 uuid bsm net netinet netinet6 miscfs/devfs miscfs/specfs vfs; do
	[ -d "$src/xnu/bsd/$d" ] && tree "$src/xnu/bsd/$d" "$d"
done
tree "$src/xnu/osfmk/mach" mach
tree "$src/xnu/osfmk/mach_debug" mach_debug
# The pthread-priority voucher types, which libdispatch's vouchers use.
some xnu/osfmk/voucher voucher ipc_pthread_priority_types.h
# xnu's private pthread headers (bsd/pthread, PRIVATE_DATAFILES), which
# libpthread and libdispatch include: QoS encoding, thread and workqueue calls.
some xnu/bsd/pthread pthread bsdthread_private.h priority_private.h workqueue_syscalls.h
some xnu/osfmk/kern kern restartable.h
# The machine headers osfmk's Makefiles install (INSTALL_MD_LIST, and the
# private INSTALL_MD_LCL_LIST).
some xnu/osfmk/arm arm arch.h cpu_capabilities_public.h cpu_capabilities.h
some xnu/osfmk/arm64 arm64 mte.h
some xnu/osfmk/i386 i386 eflags.h user_ldt.h cpu_capabilities.h
# osfmk/machine's private INSTALL_MI_LCL_LIST: the header that picks the
# CPU's own cpu_capabilities.h.
some xnu/osfmk/machine machine cpu_capabilities.h
# IOKit's return codes, which libsyscall's Mach error strings include.
some xnu/iokit/IOKit IOKit IOReturn.h
tree "$src/xnu/libkern/libkern" libkern
tree "$src/xnu/libkern/os" os
# The firehose (os_log) buffer types, which libdispatch's voucher headers use.
tree "$src/xnu/libkern/firehose" firehose
tree "$src/xnu/libsyscall/mach/mach" mach
# The MIG headers: the calls of xnu's Mach interfaces, which Apple's MIG
# writes from xnu's .defs files (libsyscall/xcodescripts/
# mach_install_mig.sh, for macOS). Anuvad's own stand-in for MIG (sdk/mig)
# writes the same declarations. They're the same for both CPUs; preprocessing
# for a Mac target, as on a Mac, is what xnu's headers need.
mig=$(mktemp -d)
(cd "$here/mig" && go build -o "$mig/mig" .)
for d in clock clock_priv clock_reply exc host_priv host_security mach_eventlink mach_host mach_port \
	mach_voucher memory_entry processor processor_set task thread_act vm_map mach_vm; do
	"$mig/mig" -cc "${CC:-cc}" -target arm64-apple-macos13 -D LIBSYSCALL_INTERFACE -I "$src/xnu/osfmk" -header "$out/mach/$d.h" "$src/xnu/libsyscall/mach/$d.defs"
done
rm -rf "$mig"
tree "$src/xnu/libsyscall/os" os
# What Libsyscall's project installs from its wrappers.
some xnu/libsyscall/wrappers . gethostuuid.h gethostuuid_private.h _libkernel_init.h _simple_getenv.h
some xnu/libsyscall/wrappers/spawn . spawn.h spawn_private.h spawn_filtering_private.h
some xnu/libsyscall/wrappers/libproc . libproc.h libproc_internal.h libproc_private.h

from_xnu=0

# The C library, by Libc's own header install (xcodescripts/headers.sh, which
# needs bash, perl, unifdef and ed): it picks the headers, drops the
# //Begin-Libc blocks and settles Libc's feature switches for macOS. Its
# public, /usr/local and System.framework private headers all go in, as in
# an internal SDK.
libc=$(mktemp -d)
mkdir -p "$libc/dst" "$libc/derived"
(cd "$src/Libc" && env -i PATH="$PATH" SRCROOT="$src/Libc" DSTROOT="$libc/dst" DEPLOYMENT_LOCATION=YES \
	SDK_INSTALL_HEADERS_ROOT= PLATFORM_NAME=macosx VARIANT_PLATFORM_NAME=macosx ARCHS="arm64 x86_64" \
	DERIVED_FILES_DIR="$libc/derived" BUILT_PRODUCTS_DIR="$libc/dst" \
	bash xcodescripts/headers.sh > "$libc/log" 2>&1) || { cat "$libc/log" >&2; echo "assemble: Libc's headers.sh failed" >&2; exit 1; }
chmod -R u+w "$libc/dst"
cp -R "$libc/dst/usr/include/." "$out/"
cp -R "$libc/dst/usr/local/include/." "$out/"
cp -R "$libc/dst/System/Library/Frameworks/System.framework/Versions/B/PrivateHeaders/." "$out/"
rm -rf "$libc"
# Private headers from Libc/os that Apple's libraries use (libdarwin's).
some Libc/os os variant_private.h linker_set.h

# Threads, the platform layer, malloc and Blocks.
tree "$src/libpthread/include/pthread" pthread
some libpthread/include/pthread . pthread.h pthread_impl.h sched.h qos.h
tree "$src/libpthread/include/sys" sys
tree "$src/libpthread/private/pthread" pthread
tree "$src/libpthread/private/sys" sys
tree "$src/libplatform/include/os" os
tree "$src/libplatform/include/libkern" libkern
some libplatform/include . setjmp.h ucontext.h
tree "$src/libplatform/private/os" os
tree "$src/libplatform/private/libkern" libkern
tree "$src/libplatform/private/platform" platform
some libplatform/private . _simple.h
tree "$src/libmalloc/include/malloc" malloc
[ -d "$src/libmalloc/private" ] && tree "$src/libmalloc/private" .
some libclosure . Block.h Block_private.h

# libdispatch: its public and private headers both in dispatch/, as its Xcode
# project installs them to /usr/include and /usr/local/include, and its os/
# headers, whose object.h replaces xnu's kernel one. The generic_ headers
# are for other systems.
some libdispatch/dispatch dispatch base.h block.h data.h dispatch.h dispatch_swift_shims.h group.h \
	introspection.h io.h object.h once.h queue.h semaphore.h source.h time.h workloop.h
(cd "$src/libdispatch/private" && for f in *.h; do put "$f" "$out/dispatch/$f"; done)
(cd "$src/libdispatch/os" && for f in *.h; do
	case $f in generic_*) ;; *) put "$f" "$out/os/$f" ;; esac
done)

# dyld's own interfaces (dyld.h, dyld_priv.h, dlfcn.h).
tree "$src/dyld/include" .

# C++ and unwinding, from LLVM.
mkdir -p "$out/c++/v1"
(cd "$src/llvm-project/libcxx/include" && find . -type f ! -name 'CMakeLists.txt' ! -name '*.in' | while read -r f; do
	mkdir -p "$out/c++/v1/$(dirname "$f")"
	cp "$f" "$out/c++/v1/$f"
done)
cp "$src/llvm-project/libcxx/vendor/llvm/default_assertion_handler.in" "$out/c++/v1/__assertion_handler"
tree "$src/llvm-project/libcxxabi/include" c++/v1
tree "$src/llvm-project/libunwind/include" .

if grep -rl -e '^//Begin-Libc' "$out" >/dev/null; then
	echo "assemble: a header still has a //Begin-Libc block:" >&2
	grep -rl -e '^//Begin-Libc' "$out" >&2
	exit 1
fi

# Anuvad's changes to Apple's headers, each explained at the top of its
# patch (APSL 2.0 asks that changes be marked).
for p in "$here"/patches/*.patch; do
	patch -s -p1 -d "$out" < "$p"
done

# Anuvad's own last: what no open-source release provides. Every file,
# since libc++'s __config_site has no extension.
cp -R "$here/include/." "$out/"

# Generated: the release constants, from Anuvad's list (sdk/availability),
# and xnu's two cdefs.h helpers, made by xnu's own scripts with that list
# standing in for Apple's availability.pl.
{
	echo "/* Generated by anuvad/sdk/availability. */"
	echo "#ifndef __AVAILABILITY_VERSIONS__"
	echo "#define __AVAILABILITY_VERSIONS__"
	"$here/availability" --versions
	echo "#define __ANUVAD_MAC_LATEST $("$here/availability" --latest)"
	echo "#endif"
} > "$out/AvailabilityVersions.h"
{
	echo "/* Generated by anuvad/sdk/availability. */"
	echo "#ifndef __AVAILABILITY_MACROS_VERSIONS__"
	echo "#define __AVAILABILITY_MACROS_VERSIONS__"
	"$here/availability" --macros
	echo "#endif"
} > "$out/AvailabilityMacrosVersions.h"
{
	echo "/* Generated by anuvad/sdk/availability. */"
	echo "#ifndef _MACH_O_DYLD_VERSION_DEFINES_H_"
	echo "#define _MACH_O_DYLD_VERSION_DEFINES_H_"
	"$here/availability" --dyld
	echo "#endif"
} > "$out/mach-o/dyld_version_defines.h"
fake=$(mktemp -d)
mkdir -p "$fake/usr/local/libexec"
cp "$here/availability" "$fake/usr/local/libexec/availability.pl"
bash "$src/xnu/bsd/sys/make_symbol_aliasing.sh" "$fake" "$out/sys/_symbol_aliasing.h"
bash "$src/xnu/bsd/sys/make_posix_availability.sh" "$out/sys/_posix_availability.h"
rm -rf "$fake"
echo "assembled $(find "$out" -type f | wc -l | tr -d ' ') headers in $out"
