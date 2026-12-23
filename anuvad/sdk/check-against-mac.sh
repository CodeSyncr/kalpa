#!/bin/sh
# Checks one of Anuvad's own SDK headers against the Mac's: every numeric
# macro the Anuvad header defines must have the same value under the Mac's
# SDK. Run on a Mac with Xcode or its command-line tools and Docker.
#
#   check-against-mac.sh HEADER [EXTRA_C_LINES]
#
# HEADER is the name to #include (math.h, copyfile.h). SDK is the assembled
# Anuvad SDK (default out/anuvad-sdk), RUN holds a Mac-built arm64
# anuvad-dyld and its root (default out/anuvad-test/a1), which run the
# program built with Anuvad's headers in a Linux container.
set -eu
h=$1
extra=${2:-}
here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/../.." && pwd)
SDK=${SDK:-$repo/out/anuvad-sdk}
RUN=${RUN:-$repo/out/anuvad-test/a1}
IMAGE=${IMAGE:-$(docker images --format '{{.Repository}}:{{.Tag}}' | grep '^kalpa-builder:' | head -n 1)}
w=$(mktemp -d "$RUN/check.XXXXXX")
trap 'rm -rf "$w"' EXIT

# Every object-like macro whose name isn't reserved, in Anuvad's header or
# the Mac's (only the names are read from the Mac's); each value is printed
# as its type calls for, floats exactly in hex, so a macro one side lacks
# shows up too.
macnames() {
	grep -h '^[[:space:]]*#[[:space:]]*define[[:space:]]\+[A-Za-z][A-Za-z0-9_]*[[:space:]]' "$1" |
		sed 's/^[[:space:]]*#[[:space:]]*define[[:space:]]*\([A-Za-z0-9_]*\).*/\1/'
}
names=$({ macnames "$SDK/usr/include/$h"; macnames "$(xcrun --show-sdk-path)/usr/include/$h"; } | sort -u)
{
	cat <<'EOF'
#include <stdio.h>
static void si(const char *n, long long v) { printf("%-34s %lld\n", n, v); }
static void su(const char *n, unsigned long long v) { printf("%-34s %llu\n", n, v); }
static void sf(const char *n, long double v) { printf("%-34s %La\n", n, v); }
static void ss(const char *n, const char *v) { printf("%-34s \"%s\"\n", n, v); }
static void sp(const char *n, ...) { printf("%-34s (pointer or other)\n", n); }
#define SHOW(n, x) _Generic((x), \
	char: si, signed char: si, short: si, int: si, long: si, long long: si, \
	unsigned char: su, unsigned short: su, unsigned: su, unsigned long: su, unsigned long long: su, \
	float: sf, double: sf, long double: sf, char *: ss, const char *: ss, default: sp)(n, x)
EOF
	echo "#include <$h>"
	echo "int main(void) {"
	for n in $names; do
		echo "#ifdef $n"
		echo "	SHOW(\"$n\", $n);"
		echo "#else"
		printf '\tprintf("%%-34s (not defined)\\n", "%s");\n' "$n"
		echo "#endif"
	done
	printf '%s\n' "$extra"
	echo "	return 0;"
	echo "}"
} > "$w/check.c"

res=$(xcrun clang -print-resource-dir)
xcrun clang -target arm64-apple-macos13 -w -o "$w/mac" "$w/check.c" || { cp "$w/check.c" "${TMPDIR:-/tmp}/check-against-mac.c"; echo "kept the program as ${TMPDIR:-/tmp}/check-against-mac.c" >&2; exit 1; }
xcrun clang -target arm64-apple-macos13 -w -nostdinc -isystem "$res/include" -isystem "$SDK/usr/include" \
	-o "$w/anuvad" "$w/check.c"
"$w/mac" > "$w/mac.txt"
docker run --rm -v "$RUN:/run" -e ANUVAD_ROOT=/run/root -e ANUVAD_MISSING=trap "$IMAGE" \
	/run/anuvad-dyld-arm64 "/run/$(basename "$w")/anuvad" > "$w/anuvad.txt"
if diff "$w/mac.txt" "$w/anuvad.txt"; then
	echo "$h: $(wc -l < "$w/mac.txt" | tr -d ' ') values identical to the Mac's"
else
	echo "$h: differs from the Mac's (above: < Mac, > Anuvad)" >&2
	exit 1
fi
