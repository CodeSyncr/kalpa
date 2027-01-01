# Builds Kalpa Code for Linux and Windows, both for x86-64. Ubuntu 22.04 sets the oldest Linux it runs on.
# See make.sh.
FROM ubuntu:22.04
ENV DEBIAN_FRONTEND=noninteractive
RUN sed -i "s/^deb http/deb [arch=$(dpkg --print-architecture)] http/" /etc/apt/sources.list \
 && if [ "$(dpkg --print-architecture)" != amd64 ]; then \
      for s in jammy jammy-updates jammy-security; do echo "deb [arch=amd64] http://archive.ubuntu.com/ubuntu $s main universe"; done > /etc/apt/sources.list.d/amd64.list; dpkg --add-architecture amd64; fi \
 && apt-get update \
 && apt-get install -y --no-install-recommends ca-certificates curl git build-essential crossbuild-essential-amd64 cmake pkg-config clang lld llvm nasm ninja-build nsis xz-utils file imagemagick \
    libfontconfig-dev:amd64 libxkbcommon-dev:amd64 libxkbcommon-x11-dev:amd64 libwayland-dev:amd64 libx11-xcb-dev:amd64 libxcb1-dev:amd64
RUN curl -fsSL https://sh.rustup.rs | sh -s -- -y --profile minimal --default-toolchain 1.100.0 -t x86_64-unknown-linux-gnu -t x86_64-pc-windows-msvc
ENV PATH=/root/.cargo/bin:$PATH
RUN cargo install --locked cargo-xwin
