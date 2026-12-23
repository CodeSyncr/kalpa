# Go from source, compiled by the stage 0 release in /build/extra (ADR-0032).
set -e
mkdir -p "$BUILD/stage0"
tar -xzf /build/extra/go1.26.12.linux-*.tar.gz -C "$BUILD/stage0"
cd "$SRC/src"
export GOROOT_BOOTSTRAP="$BUILD/stage0/go" GOCACHE="$BUILD/cache" GOTOOLCHAIN=local GOFLAGS=
./make.bash -v=0
cd "$SRC"
rm -rf pkg/obj pkg/bootstrap "$BUILD/cache"
mkdir -p "$DESTDIR/usr/lib/go" "$DESTDIR/usr/bin"
cp -a VERSION go.env LICENSE PATENTS api bin lib misc pkg src "$DESTDIR/usr/lib/go/"
# Tests and their data stay out of the package; the standard library's sources stay in.
find "$DESTDIR/usr/lib/go/src" -type d -name testdata -prune -exec rm -rf {} +
ln -s ../lib/go/bin/go "$DESTDIR/usr/bin/go"
ln -s ../lib/go/bin/gofmt "$DESTDIR/usr/bin/gofmt"
