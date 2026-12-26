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
	# Step 2: Swift Concurrency, Dispatch from Swift, the Darwin and ObjectiveC overlays.
	xcrun swiftc -O -parse-as-library -target $a-apple-macos13 "$here/concurrencytest.swift" -o "$out/concurrencytest-$a"
	xcrun swiftc -O -target $a-apple-macos13 "$here/dispatchtest-swift.swift" -o "$out/dispatchtest-swift-$a"
	xcrun swiftc -O -target $a-apple-macos13 "$here/darwintest.swift" -o "$out/darwintest-$a"
	# What the overlays import from libSystem: semaphores, ioctl, math.
	for t in semtest ioctltest mathtest; do
		xcrun clang -O2 -Wno-deprecated-declarations -target $a-apple-macos13 "$here/$t.c" -o "$out/$t-$a"
	done
	# The rest of libsystem_m: -fno-builtin, so that each function is called
	# rather than folded or inlined (sqrt, fabs and the rounding functions
	# are instructions).
	xcrun clang -O1 -fno-builtin -Wno-deprecated-declarations -target $a-apple-macos13 "$here/mathtest2.c" \
		-o "$out/mathtest2-$a"
	# For mathacc.py, which measures each function against exact values.
	xcrun clang -O1 -fno-builtin -target $a-apple-macos13 "$here/mathcalc3.c" -o "$out/mathcalc3-$a"
done
python3 -I -m http.server 8080 --bind 127.0.0.1 --directory "$here" >/dev/null 2>&1 &
server=$!
trap 'kill $server' EXIT
sleep 1
for p in fetchjson-swift-arm64 fetchjson-objc-arm64 fetchjson-swift-x86_64 fetchjson-objc-x86_64 \
	dispatchtest-arm64 dispatchtest-objc-arm64 dispatchtest-x86_64 dispatchtest-objc-x86_64 \
	locktest-arm64 locktest-x86_64 concurrencytest-arm64 concurrencytest-x86_64 \
	dispatchtest-swift-arm64 dispatchtest-swift-x86_64 darwintest-arm64 darwintest-x86_64 \
	semtest-arm64 semtest-x86_64 ioctltest-arm64 ioctltest-x86_64 mathtest-arm64 mathtest-x86_64 \
	mathtest2-arm64 mathtest2-x86_64; do
	env TZ= LANG=C.UTF-8 LC_ALL= "$out/$p" > "$out/$p.out"
done
ls "$out"
