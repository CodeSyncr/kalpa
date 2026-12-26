#!/bin/sh
# Builds Anuvad's libSystem.B.dylib, a Mach-O library, for one architecture:
#   build.sh arm64|x86_64 OUTDIR
# CC is a clang that can target macOS (any clang can: no macOS SDK is used).
# SDK is the Anuvad SDK (sdk/assemble.sh). LLVM is an llvm-project source
# tree: its compiler-rt builtins and libunwind go into the library, as
# macOS's libcompiler_rt and libunwind are re-exported from its libSystem.
# From Apple's releases (ADR-A004): LIBCLOSURE's Blocks runtime, and XNU's
# Mach error strings (libsyscall/mach), as libsystem_blocks and
# libsystem_kernel have them. The math and <fenv.h> functions are LLVM
# libc's, from the same tree (ADR-A006); MUSL, a musl source tree, gives
# those LLVM's libc lacks (A006's amendment), on Intel most of the 80-bit ones.
# LIBDISPATCH is Apple's libdispatch, built in as a Mac's libSystem
# re-exports libsystem_dispatch (ADR-A007); OBJC4's runtime headers give its
# Objective-C classes theirs.
# ld64.lld, LLVM's Mach-O linker, must be on PATH: -fuse-ld=lld is what makes
# clang pass it the platform and architecture. So must llvm-nm (or NM), which
# checks the linked library.
set -eu
arch=$1
out=$2
here=$(cd "$(dirname "$0")" && pwd)
CC=${CC:-clang}
: "${SDK:?set SDK to the Anuvad SDK (sdk/assemble.sh)}"
: "${LLVM:?set LLVM to an llvm-project source tree}"
: "${LIBCLOSURE:?set LIBCLOSURE to Apple's libclosure sources}"
: "${XNU:?set XNU to Apple's xnu sources}"
: "${LIBDISPATCH:?set LIBDISPATCH to Apple's libdispatch sources}"
: "${OBJC4:?set OBJC4 to Apple's objc4 sources}"
: "${MUSL:?set MUSL to a musl source tree}"
resdir=$($CC -print-resource-dir)
obj=$out/obj-$arch
mkdir -p "$obj" "$out/usr/lib"

common="-target $arch-apple-macos13 -nostdinc -isystem $resdir/include -isystem $SDK/usr/include
  -fno-stack-protector -fno-common -fblocks -O2 -g"
objs=

# libSystem's own parts.
for c in "$here"/src/*.c; do
	o=$obj/$(basename "$c" .c).o
	$CC $common -I"$here/include" -D_FORTIFY_SOURCE=0 -fno-builtin -fvisibility=hidden \
		-Wall -Wextra -Wno-unused-parameter -Werror=implicit-function-declaration -c "$c" -o "$o"
	objs="$objs $o"
done

# libdispatch (ADR-A007). dispatch/libdispatch.patch and dispatch/prelude.h
# adapt it to Linux's kernel; dispatch/include stands in for the Linux and
# private headers it needs. Left out: once.c (dispatch_once is libSystem's,
# src/dispatch.c), mach.c (dispatch_mach channels: no Mach IPC yet) and the
# firehose (os_log's buffers: no logd).
d=$obj/libdispatch
if [ ! -f "$d/.anuvad-patched" ]; then
	mkdir -p "$d"
	cp -R "$LIBDISPATCH/." "$d/"
	(cd "$d" && patch -s -p1 < "$here/dispatch/libdispatch.patch")
	: > "$d/.anuvad-patched"
fi
mkdir -p "$obj/objc-include"
[ -e "$obj/objc-include/objc" ] || ln -s "$OBJC4/runtime" "$obj/objc-include/objc"
dflags="$common -fvisibility=hidden -I$d -I$d/private -I$d/src -I$here/dispatch/include
  -I$obj/objc-include -include $here/dispatch/prelude.h -w"
for s in allocator apply benchmark data eventlink init introspection io object queue semaphore shims \
	source time transform voucher workgroup event/event event/event_epoll event/workqueue shims/lock shims/yield; do
	o=$obj/dispatch-$(echo "$s" | tr / -).o
	$CC -std=gnu11 $dflags -c "$d/src/$s.c" -o "$o"
	objs="$objs $o"
done
# The source types the epoll backend has no events for (dispatch/sources.c).
$CC -std=gnu11 $dflags -c "$here/dispatch/sources.c" -o "$obj/dispatch-anuvad-sources.o"
objs="$objs $obj/dispatch-anuvad-sources.o"
# Dispatch objects are Objective-C objects, as on a Mac: ARC code retains
# them with objc_retain. Built without ARC, as Apple builds them.
for s in object data; do
	o=$obj/dispatch-$s-objc.o
	$CC -std=gnu11 $dflags -fno-objc-arc -c "$d/src/$s.m" -o "$o"
	objs="$objs $o"
done
# dispatch_block_create's blocks, and the client callouts, whose
# personality makes an exception thrown through libdispatch end the program,
# as on a Mac. Both without C++ exceptions, as Apple builds them: a Mac's
# libdispatch imports nothing from libc++abi.
cxx="-nostdinc++ -isystem $SDK/usr/include/c++/v1 -std=gnu++17 -fno-rtti -Wno-elaborated-enum-base"
$CC $cxx $dflags -fno-exceptions -c "$d/src/block.cpp" -o "$obj/dispatch-block.o"
$CC -x objective-c++ $cxx $dflags -fno-objc-arc -fno-exceptions -funwind-tables -c "$d/src/client_callout.mm" \
	-o "$obj/dispatch-client_callout.o"
objs="$objs $obj/dispatch-block.o $obj/dispatch-client_callout.o"
# libdispatch's aliases (dispatch_channel_async is dispatch_async, and so on).
aliases=$(sed -n 's/^\([_$A-Za-z0-9]*\) \([_$A-Za-z0-9]*\)$/-Wl,-alias,\1,\2/p' "$d/xcodeconfig/libdispatch.aliases")

# The math and <fenv.h> functions, which call LLVM libc's C++ (ADR-A006).
# LIBC_NAMESPACE keeps LLVM's code under a hidden name of Anuvad's own.
for c in "$here"/src/*.cpp; do
	o=$obj/$(basename "$c" .cpp).o
	$CC $common -std=c++17 -nostdinc++ -fno-exceptions -fno-rtti -fno-builtin -fno-math-errno \
		-fvisibility=hidden -I"$LLVM/libc" -DLIBC_NAMESPACE=__anuvad_libm -DLIBC_MATH=LIBC_MATH_NO_ERRNO \
		-Wall -Wextra -c "$c" -o "$o"
	objs="$objs $o"
done

# The math functions LLVM's libc lacks, from musl (ADR-A006 and its
# amendment): on both CPUs the double hyperbolic functions, erf and erfc
# (erfcf is erfc's, in libm.cpp), lgamma, and the Bessel functions (with musl's helpers,
# which stay hidden), and pow, as LLVM's is inaccurate; on Intel, the 80-bit
# ones too. Its C files are built with musl's own floating-point flags
# against the SDK, with musl/ standing in for the two headers of musl's that
# they need.
m=$MUSL/src/math
musl="acosh asinh atanh cosh sinh tanh __expo2 erf lgamma_r signgam j0 j1 jn __sin
  __cos pow pow_data exp_data __math_oflow __math_uflow __math_xflow __math_invalid __math_divzero"
if [ "$arch" = x86_64 ]; then
	musl="$musl sinl cosl tanl __sinl __cosl __tanl __rem_pio2l __rem_pio2_large fmal acoshl asinhl atanhl
  coshl sinhl tanhl powl cbrtl hypotl erfl lgammal tgammal __polevll"
	# musl/*.patch fix musl bugs; a patched file is built from a copy.
	cp "$m/fmal.c" "$obj/musl-fmal.c"
	patch -s "$obj/musl-fmal.c" "$here/musl/fmal-negative-subnormal.patch"
fi
for s in $musl; do
	c=$m/$s.c
	[ -f "$obj/musl-$s.c" ] && c=$obj/musl-$s.c
	# Functions libSystem has from elsewhere, or wraps (libm.cpp), are
	# renamed and hidden; lgamma_r and lgammal_r are libm.cpp's.
	only=
	case $s in
	j1 | asinh | atanh) only="-include $here/musl/wrapped.h" ;;
	lgamma_r) only="-DANUVAD_NO_ALIAS" ;;
	lgammal) only="-include $here/musl/wrapped.h -DANUVAD_NO_ALIAS" ;;
	tgammal) only="-include $here/musl/wrapped.h" ;;
	esac
	o=$obj/musl-$s.o
	$CC $common -std=c99 -include "$here/musl/prelude.h" $only -I"$here/musl" -iquote "$MUSL/src/internal" \
		-iquote "$MUSL/arch/generic" -frounding-math -ffp-contract=off -fno-builtin -w -c "$c" -o "$o"
	objs="$objs $o"
done
if [ "$arch" = x86_64 ]; then
	# These are x87 code, written for ELF. Mach-O gives C names a leading
	# underscore, has no .type, and calls within a library directly rather
	# than through a PLT; the instructions are unchanged. exp2l.s has expm1l
	# too. -x assembler: for Mac targets clang would otherwise run the C
	# preprocessor, which reads musl's "# if" comments.
	for s in expl exp2l logl log2l log10l acosl asinl atanl atan2l log1pl; do
		script='/^\.type /d; s/^\.global /.globl _/; s/([A-Za-z_][A-Za-z0-9_]*)@PLT/_\1/g'
		for g in $(sed -n 's/^\.global //p' "$m/x86_64/$s.s"); do
			script="$script; s/^$g:/_$g:/"
		done
		sed -E "$script" "$m/x86_64/$s.s" > "$obj/musl-$s.s"
		if [ $s = exp2l ]; then # expm1l is libm.cpp's, which has this one's for x < 1
			{ echo '.private_extern ___anuvad_musl_expm1l'
			  sed 's/_expm1l/___anuvad_musl_expm1l/g' "$obj/musl-$s.s"; } > "$obj/musl-$s.s.new"
			mv "$obj/musl-$s.s.new" "$obj/musl-$s.s"
		fi
		$CC -target $arch-apple-macos13 -x assembler -c "$obj/musl-$s.s" -o "$obj/musl-$s.o"
		objs="$objs $obj/musl-$s.o"
	done
fi

# The Blocks runtime, built as a Mac's libsystem_blocks is (HAVE_OBJC=1):
# a block is an Objective-C object, an instance of one of data.m's classes,
# so objc_retain and Swift's retains work on it. Those classes are
# NSObject's, linked upward to libobjc as libdispatch's are; CoreFoundation
# later makes NSBlock their parent, as on a Mac. Blocks.alias names each
# class's _NSConcrete* symbol, the one compiled blocks point to. ld64.lld
# keeps an -alias of a hidden symbol hidden, where ld64 exports it, so the
# aliases are set in assembly beside the classes.
{
	echo "#include \"$LIBCLOSURE/data.m\""
	sed -n 's/^\([_$A-Za-z0-9]*\) *\([_$A-Za-z0-9]*\)$/__asm__(".globl \2\\n.set \2, \1");/p' "$LIBCLOSURE/Blocks.alias"
} > "$obj/blocks-data.m"
for s in "$LIBCLOSURE/runtime.cpp" "$obj/blocks-data.m" "$LIBCLOSURE/generic_helpers.c"; do
	o=$obj/blocks-$(basename "${s%.*}" | sed 's/^blocks-//').o
	case $s in
	*.cpp) lang="-nostdinc++ -isystem $SDK/usr/include/c++/v1 -std=c++17 -fno-rtti" ;;
	*.m) lang="-std=gnu11 -fno-objc-arc -I$obj/objc-include" ;;
	*) lang="-std=c11" ;;
	esac
	$CC $lang $common -DHAVE_OBJC=1 -DHAVE_UNWIND=1 -fexceptions -w -c "$s" -o "$o"
	objs="$objs $o"
done

# Mach error strings: mach_error_string, mach_error_type, mach_error.
# iokit-codes/ stands in for the two IOKit family headers err_iokit.sub reads.
# errorlib_system_null puts NULL in int fields; it is 0 either way, so the
# int-conversion error newer clangs give is turned back into a warning.
for s in error_codes.c mach_error_string.c mach_error.c; do
	o=$obj/mach-${s%.c}.o
	$CC $common -std=gnu11 -I"$XNU/libsyscall/mach" -I"$here/iokit-codes" -Wno-error=int-conversion -w -c "$XNU/libsyscall/mach/$s" -o "$o"
	objs="$objs $o"
done

# compiler-rt: the functions macOS's libcompiler_rt has (___chkstk_darwin is in src/platform.c).
crt=$LLVM/compiler-rt/lib/builtins
builtins="atomic atomic_flag_clear atomic_flag_clear_explicit atomic_flag_test_and_set
  atomic_flag_test_and_set_explicit atomic_signal_fence atomic_thread_fence clear_cache clzti2 divti3
  enable_execute_stack extendhfsf2 fixdfti fixsfti fixunsdfti fixunssfti floattidf floattisf floatuntidf
  floatuntisf gcc_personality_v0 modti3 muldc3 mulsc3 powidf2 powisf2 truncdfhf2 truncsfhf2 udivmodti4
  udivti3 umodti3 int_util"
if [ "$arch" = x86_64 ]; then
	builtins="$builtins absvdi2 absvsi2 absvti2 addvdi3 addvsi3 addvti3 ashldi3 ashlti3 ashrdi3 ashrti3
  clzdi2 clzsi2 cmpdi2 cmpti2 ctzdi2 ctzsi2 ctzti2 divdc3 divdi3 divsc3 divxc3 ffsdi2 ffsti2 fixdfdi
  fixsfdi fixunsdfdi fixunsdfsi fixunssfdi fixunssfsi fixunsxfdi fixunsxfsi fixunsxfti fixxfdi fixxfti
  floattixf floatuntixf lshrdi3 lshrti3 moddi3 muldi3 mulodi4 mulosi4 muloti4 multi3 mulvdi3 mulvsi3
  mulvti3 mulxc3 negdi2 negti2 negvdi2 negvsi2 negvti2 paritydi2 paritysi2 parityti2 popcountdi2
  popcountsi2 popcountti2 powixf2 subvdi3 subvsi3 subvti3 ucmpdi2 ucmpti2 udivdi3 udivmoddi4 umoddi3
  x86_64/floatdidf x86_64/floatdisf x86_64/floatdixf x86_64/floatundidf x86_64/floatundisf
  x86_64/floatundixf"
fi
for b in $builtins; do
	src=$crt/$b.c
	[ -f "$src" ] || src=$crt/$b.S
	o=$obj/crt-$(echo "$b" | tr / -).o
	$CC $common -I"$LLVM/libunwind/include" -std=c11 -fno-builtin -w -c "$src" -o "$o"
	objs="$objs $o"
done

# libunwind.
uw=$LLVM/libunwind
for s in libunwind.cpp UnwindLevel1.c UnwindLevel1-gcc-ext.c UnwindRegistersRestore.S UnwindRegistersSave.S; do
	o=$obj/unwind-${s%.*}.o
	case $s in
	*.cpp) lang="-std=c++17 -fno-exceptions -fno-rtti -nostdinc++" ;;
	*.c) lang="-std=c99" ;;
	*) lang= ;;
	esac
	$CC $common $lang -I"$uw/include" -D_LIBUNWIND_IS_NATIVE_ONLY -funwind-tables -fvisibility=hidden \
		-w -c "$uw/src/$s" -o "$o"
	objs="$objs $o"
done

# libobjc is linked upward, as a Mac's libdispatch links it: it loads with
# every program, and libdispatch's initializer starts the runtime.
# ld64.lld ignores -upward-l, so it is linked as usual and upward.sh turns
# the link upward. libdispatch's order file puts each dispatch class's
# function table (__OS_dispatch_*_vtable) right after the class, where
# libdispatch looks for it.
$CC -target $arch-apple-macos13 -fuse-ld=lld -nostdlib -dynamiclib -Wl,-Z -Wl,-fixup_chains \
	-install_name /usr/lib/libSystem.B.dylib -current_version 1351.0.0 -compatibility_version 1.0.0 \
	-L"$here/dispatch" -lobjc $aliases -Wl,-order_file,"$d/xcodeconfig/libdispatch.order" \
	-o "$out/usr/lib/libSystem.B.dylib" $objs
sh "$here/dispatch/upward.sh" "$out/usr/lib/libSystem.B.dylib" /usr/lib/libobjc.A.dylib
# A table anywhere else would have libdispatch call whatever is there.
${NM:-llvm-nm} "$out/usr/lib/libSystem.B.dylib" | awk '
	function hex(s,  i, n) {
		for (i = 1; i <= length(s); i++) n = n * 16 + index("0123456789abcdef", substr(tolower(s), i, 1)) - 1
		return n
	}
	$3 ~ /^_OBJC_CLASS_\$_OS_dispatch_/ { c[substr($3, 14)] = $1 }
	$3 ~ /^__OS_dispatch_.*_vtable$/ { v[substr($3, 2, length($3) - 8)] = $1 }
	END {
		for (n in v) {
			if (!(n in c)) { print "build.sh: no class for " n "_vtable"; bad = 1; continue }
			# The class (objc_class) is 5 pointers, 40 bytes.
			if (hex(v[n]) != hex(c[n]) + 40) { print "build.sh: " n "_vtable is not right after its class"; bad = 1 }
			k++
		}
		if (bad || k < 10) { print "build.sh: dispatch tables misplaced (" k " checked)"; exit 1 }
	}' >&2
