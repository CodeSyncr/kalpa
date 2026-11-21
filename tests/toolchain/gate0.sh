#!/bin/sh
# Gate 0 checks that need the build environment. Run from the repo root with:
#   kalpa shell sh tests/toolchain/gate0.sh [x86_64|aarch64]...
set -eu
arches=${*:-"x86_64 aarch64"}
gate=/work/gate0
mkdir -p "$gate"

echo "== GNU release signatures (cached sources vs ftp.gnu.org .sig, GNU keyring)"
for r in $(find recipes/core/toolchain -name recipe.toml | sort); do
  ver=$(sed -n 's/^version *= *"\(.*\)"/\1/p' "$r")
  url=$(sed -n 's/^url *= *"\(.*\)"/\1/p' "$r" | sed "s/\${version}/$ver/g")
  sha=$(sed -n 's/^sha256 *= *"\(.*\)"/\1/p' "$r")
  case "$url" in *ftp.gnu.org*|*mirrors.kernel.org/gnu*) ;; *) continue ;; esac
  sig="$gate/$(basename "$url").sig"
  # Signatures come from the kernel.org GNU mirror (ftp.gnu.org is often slow or down).
  [ -f "$sig" ] || curl -fsSL "$(echo "$url" | sed 's#https://ftp.gnu.org/gnu/#https://mirrors.kernel.org/gnu/#').sig" -o "$sig"
  printf '%-24s ' "$(basename "$url")"
  out=$(gpgv --keyring /usr/share/gnu-keyring.gpg "$sig" "/work/cache/$sha" 2>&1) || { echo "BAD SIGNATURE"; echo "$out"; exit 1; }
  echo "$out" | sed -n 's/^gpgv: \(Good signature.*\)/\1/p'
done

# Run a command inside a root made only of our stage 1 packages.
inroot() { root=$1; w=$2; shift 2
  bwrap --unshare-all --die-with-parent --bind "$root" / --bind "$w" /w \
        --proc /proc --dev /dev --tmpfs /tmp --setenv PATH /usr/bin --chdir /w -- "$@"; }

for arch in $arches; do
  echo "== $arch: stage 1 toolchain"
  root="$gate/$arch-root"
  rm -rf "$root" && mkdir -p "$root"
  kalpa unpack --arch "$arch" "$root" linux-headers glibc binutils gmp mpfr mpc gcc | tr '\n' ' '; echo
  readelf -h "$root/usr/bin/gcc" | sed -n 's/^ *Machine: *//p'
  readelf -l "$root/usr/bin/gcc" | sed -n 's/.*\(program interpreter.*\)\]/\1/p'

  w="$gate/$arch-hello" && rm -rf "$w" && mkdir -p "$w"
  # The root needs its own loader cache, made by our ldconfig. Without it,
  # qemu -L falls back to the build host's /etc/ld.so.cache, which points
  # our ld.so at the host's libc.
  mkdir -p "$root/etc" && : > "$root/etc/ld.so.conf"
  printf '#include <stdio.h>\nint main(void){printf("hello from Kalpa, gcc %%s\\n", __VERSION__);return 0;}\n' > "$w/hello.c"
  printf '#include <iostream>\nint main(){std::cout << "hello from Kalpa, C++" << std::endl;}\n' > "$w/hello.cpp"
  if inroot "$root" "$w" /usr/bin/gcc --version >/dev/null 2>&1; then
    inroot "$root" "$w" /usr/sbin/ldconfig
    inroot "$root" "$w" /usr/bin/gcc --version | head -1
    inroot "$root" "$w" /usr/bin/gcc -O2 -o hello hello.c
    inroot "$root" "$w" /usr/bin/g++ -O2 -o hello++ hello.cpp
    echo "compiled by stage 1 gcc inside the stage 1 root:"
    file "$w/hello" "$w/hello++" | sed "s|$w/||"
    echo "-- qemu-$arch (user mode):"
    "qemu-$arch" -L "$root" "$w/hello"
    "qemu-$arch" -L "$root" "$w/hello++"
  else
    echo "this build environment can't execute $arch binaries directly; stage 1 gcc not run here"
  fi
done
