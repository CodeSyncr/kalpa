# Kalpa build host (ADR-0002): the Linux environment `kalpa build` runs in
# when the developer machine isn't Linux. Only host tools live here; every
# Kalpa component is built from a recipe inside bubblewrap.
FROM debian:trixie-slim

ENV DEBIAN_FRONTEND=noninteractive LANG=C.UTF-8 LC_ALL=C.UTF-8 TZ=UTC
RUN apt-get update && apt-get install -y --no-install-recommends \
      build-essential bubblewrap ca-certificates curl gnupg gpgv git \
      bison flex gawk m4 texinfo bc rsync cpio file patch \
      python3 xz-utils bzip2 zstd \
      libgmp-dev libmpfr-dev libmpc-dev \
      autoconf automake libtool pkgconf meson ninja-build cmake \
      qemu-user graphviz \
      qemu-system-x86 qemu-system-arm ovmf qemu-efi-aarch64 python3-virt-firmware \
      dosfstools mtools erofs-utils kmod openssl \
      libssl-dev libelf-dev \
    && rm -rf /var/lib/apt/lists/* \
    && git config --system --add safe.directory '*'

# GNU release signing keys, for checking tarball signatures.
RUN curl -fsSL https://mirrors.kernel.org/gnu/gnu-keyring.gpg -o /usr/share/gnu-keyring.gpg

WORKDIR /kalpa
