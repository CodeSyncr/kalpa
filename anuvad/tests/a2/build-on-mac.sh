#!/bin/sh
# build-on-mac.sh OUTDIR: builds the A2 gate tools and test programs on a Mac
# with Xcode, for arm64 and x86_64 with macOS 13 as the minimum, and records
# what each prints on this Mac (NAME.out); the gate tools fetch repos.json
# from a local web server.
# ADR-A007. Run it on the Mac, never on Kalpa.
set -e
[ $# = 1 ] || { echo "usage: build-on-mac.sh OUTDIR" >&2; exit 2; }
here=$(cd "$(dirname "$0")" && pwd)
mkdir -p "$1"; out=$(cd "$1" && pwd)
for a in arm64 x86_64; do
	xcrun swiftc -O -parse-as-library -target $a-apple-macos13 "$here/fetchjson.swift" -o "$out/fetchjson-swift-$a"
	xcrun clang -O2 -fobjc-arc -target $a-apple-macos13 -framework Foundation "$here/fetchjson.m" -o "$out/fetchjson-objc-$a"
	xcrun clang -O2 -target $a-apple-macos13 "$here/dispatchtest.c" -o "$out/dispatchtest-$a"
	xcrun clang -O2 -target $a-apple-macos13 "$here/locktest.c" -o "$out/locktest-$a"
	# With ARC, clang adds Foundation to the link; this test doesn't use it.
	xcrun clang -O2 -fobjc-arc -target $a-apple-macos13 -Wl,-dead_strip_dylibs \
		"$here/dispatchtest-objc.m" -o "$out/dispatchtest-objc-$a"
done
python3 -I -m http.server 8080 --bind 127.0.0.1 --directory "$here" >/dev/null 2>&1 &
server=$!
trap 'kill $server' EXIT
sleep 1
for p in fetchjson-swift-arm64 fetchjson-objc-arm64 fetchjson-swift-x86_64 fetchjson-objc-x86_64 \
	dispatchtest-arm64 dispatchtest-objc-arm64 dispatchtest-x86_64 dispatchtest-objc-x86_64 \
	locktest-arm64 locktest-x86_64; do
	"$out/$p" > "$out/$p.out"
done
ls "$out"
