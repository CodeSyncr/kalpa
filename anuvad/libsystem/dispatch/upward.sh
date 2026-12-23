#!/bin/sh
# upward.sh FILE INSTALL_NAME: turns FILE's LC_LOAD_DYLIB of INSTALL_NAME into
# LC_LOAD_UPWARD_DYLIB, the link a Mac's libdispatch has to libobjc. ld64.lld
# ignores -upward-l and -upward_library ("not yet implemented"); the two load
# commands differ only in their cmd field.
#
# This leaves the ad hoc code signature ld64.lld wrote stale for the first
# page. Anuvad's loader doesn't check signatures, and libSystem.B.dylib only
# ever runs on Kalpa.
set -eu
f=$1
name=$2

# A little-endian 32-bit field of the file, at a byte offset.
u32() { od -An -tu4 -j "$1" -N4 "$f" | tr -d ' '; }

[ "$(u32 0)" = 4277009103 ] || { echo "upward.sh: $f: not a 64-bit Mach-O" >&2; exit 1; }
ncmds=$(u32 16)
off=32
i=0
while [ "$i" -lt "$ncmds" ]; do
	cmd=$(u32 "$off")
	size=$(u32 $((off + 4)))
	if [ "$cmd" = 12 ]; then # LC_LOAD_DYLIB
		noff=$(u32 $((off + 8)))
		s=$(dd if="$f" bs=1 skip=$((off + noff)) count=$((size - noff)) 2>/dev/null | tr -d '\000')
		if [ "$s" = "$name" ]; then
			# LC_LOAD_UPWARD_DYLIB, 0x80000023, little-endian.
			printf '\043\000\000\200' | dd of="$f" bs=1 seek="$off" conv=notrunc 2>/dev/null
			exit 0
		fi
	fi
	off=$((off + size))
	i=$((i + 1))
done
echo "upward.sh: $f doesn't load $name" >&2
exit 1
