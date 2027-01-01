#!/bin/sh
# Builds Kalpa Code for Linux and Windows, from any computer with Docker:
#
#	code/pc/make.sh [linux] [windows]
#
# Gives target/linux/Kalpa-Code-<version>-x86_64.deb and .tar.gz, and
# target/windows/Kalpa-Code-<version>-x86_64.exe. The Windows build takes
# Microsoft's headers and libraries, whose licence cargo-xwin accepts for you.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
crate=$(dirname "$here")
[ $# -gt 0 ] || set -- linux windows
docker build -q -t kalpa-code-box "$here" -f "$here/Dockerfile" >/dev/null
mkdir -p "$crate/target/linux" "$crate/target/windows"
for os; do
	docker run --rm -v "$crate:/src:ro" -v "$crate/../keys/kalpa-code.pub:/keys/kalpa-code.pub:ro" -v "$crate/target/$os:/out" \
		-v kbox-target:/target -v kbox-cargo:/root/.cargo/registry -v kbox-xwin:/root/.cache kalpa-code-box sh /src/pc/inside.sh "$os"
done
