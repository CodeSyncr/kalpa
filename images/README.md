# images

Image definitions (CLAUDE.md §6.2). `kalpa compose images/<name>.toml` builds one; `kalpa qemu` boots the UEFI ones.

| File | Boots on |
|---|---|
| pc.toml | x86_64 PCs with UEFI, and QEMU |
| rpi5.toml | Raspberry Pi 5 |
| qemu-aarch64.toml | QEMU / UTM on ARM (generic UEFI) |
