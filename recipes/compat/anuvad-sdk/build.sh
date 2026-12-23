# The Anuvad SDK, assembled from the Apple releases and LLVM in /build/extra
# by anuvad/sdk/assemble.sh into /usr/lib/anuvad/sdk/usr/include.
set -e
s="$BUILD/sources"
# Each Apple archive unpacks to a folder named for its project (xnu-12377.121.6.tar.gz -> xnu).
for a in /build/extra/*.tar.gz; do
	p=$(basename "$a" | sed 's/-[0-9][0-9.]*\.tar\.gz$//')
	mkdir -p "$s/$p"
	tar -xzf "$a" -C "$s/$p" --strip-components=1
done
llvm=$(basename /build/extra/llvm-project-*.src.tar.xz .tar.xz)
mkdir -p "$s/llvm-project"
tar -xJf "/build/extra/$llvm.tar.xz" -C "$s/llvm-project" --strip-components=1 \
	"$llvm/libcxx" "$llvm/libcxxabi" "$llvm/libunwind"
export CC=clang GOCACHE="$BUILD/gocache" GOPATH="$BUILD/gopath" GOTOOLCHAIN=local GOFLAGS=-mod=mod
sh ./assemble.sh "$s" "$DESTDIR/usr/lib/anuvad/sdk"
