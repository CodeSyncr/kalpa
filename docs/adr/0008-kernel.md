# ADR-0008: Kernel sources

- Status: Accepted
- Date: 2026-11-21

- **PC (x86_64) and generic ARM:** mainline stable, currently Linux 7.3.5. Image-based updates make tracking
  stable releases cheap, and new hardware (handhelds, recent GPUs) needs recent kernels.
- **Raspberry Pi 5:** `raspberrypi/linux` branch `rpi-7.3.y`, pinned to a commit, because the Pi 5's RP1
  (Ethernet, GPIO) and Wi-Fi support live there. Same 7.3 series as the PC kernel.
- Configs: upstream defconfig (`x86_64_defconfig`, arm64 `defconfig`, `bcm2712_defconfig`) plus Kalpa fragments
  in `kernel/` (`common.config` + one per target). The build warns when a fragment line doesn't survive
  `olddefconfig`. Each kernel records the fragment hashes; `kalpa compose` refuses a kernel built from fragments
  other than the image definition names.
- Everything the layout needs before the root is mounted (EROFS, btrfs, vfat, NVMe, virtio, USB storage) is
  built in, so the initrd carries no modules.
- Kernel headers for userspace stay on the 6.18 LTS (Phase 0); headers are backward compatible.
