# images

Image definitions (CLAUDE.md §6.2). `kalpa compose images/<name>.toml` builds one; `kalpa qemu` boots the UEFI ones.

| File | Boots on |
|---|---|
| pc.toml | x86_64 PCs with UEFI, and QEMU |
| handheld.toml | Steam Deck, ROG Ally / Ally X, Legion Go: starts in Game Mode (ADR-0036) |
| rpi5.toml | Raspberry Pi 5 |
| qemu-aarch64.toml | QEMU / UTM on ARM (generic UEFI) |
