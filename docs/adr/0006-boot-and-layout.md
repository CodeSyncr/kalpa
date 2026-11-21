# ADR-0006: Boot flow and disk layout (Phase 1)

- Status: Accepted
- Date: 2026-11-21

## Decision

**Hermetic /usr.** Everything the OS ships lives in `/usr`, a read-only EROFS image (`usr-a`). Anything packages
install into `/etc` or `/var` is moved to `/usr/share/factory/{etc,var}` by `kalpa compose`, with a generated
tmpfiles.d file that copies each entry into place when it's missing. `/usr/lib/os-release` identifies the image. Where systemd
already ships a factory file, the package's own `/etc` copy wins. `/usr/sbin` is folded into `/usr/bin` and left as
a `sbin -> bin` link, so `PATH=/usr/local/bin:/usr/bin` finds every command; compose refuses an image where both
hold the same name. Empty directories under `/run` are dropped (it's a tmpfs; tmpfiles.d recreates them); files
there are an error.

**Partitions (GPT).**

| # | Label | Type | Contents |
|---|---|---|---|
| 1 | `ESP` / `KALPA-BOOT` | ESP | PC/ARM UEFI: systemd-boot + a UKI. Pi 5: firmware boot files |
| 2 | `kalpa-usr-a` | DPS "usr" for the arch | EROFS `/usr` (fixed size from `rootfs.size_mb`) |
| 3 | `kalpa-var` | DPS "root" for the arch | btrfs: `/etc`, `/var`, `/home`. Created on first boot |

CLAUDE.md §5.2 calls the writable partition `var`; it is mounted as `/` and holds `/var` (and `/etc`,
`/home`). The label keeps the name. `usr-b` arrives in Phase 2.

**Boot.** A systemd initrd built by `kalpa compose` (systemd, udev, repart, mkfs.btrfs and the libraries they
link, found from ELF headers). The kernel command line says
`mount.usr=PARTLABEL=kalpa-usr-a mount.usrfstype=erofs root=PARTLABEL=kalpa-var rootfstype=btrfs`.
On first boot, `systemd-repart` in the initrd (which runs on the disk holding `/sysroot/usr`) creates the root
partition in the free space and formats it. systemd creates `/bin`, `/lib` and friends on the empty root and
applies presets because `/etc` is empty.

- PC and generic ARM: the UKI (systemd-stub + os-release, cmdline, uname, initrd, kernel) in
  `EFI/Linux/`, found by systemd-boot (`BOOTX64.EFI` / `BOOTAA64.EFI`).
- Raspberry Pi 5: `kernel_2712.img`, `initrd.img`, device trees, `config.txt`, `cmdline.txt` on the FAT
  partition; the EEPROM bootloader reads them. (tryboot A/B: Phase 2.)

**Development login.** `kalpa compose --root-password` passes a SHA-512 hash as the
`passwd.hashed-password.root` credential on the kernel command line; systemd-sysusers sets it on first boot.
Never used for releases; release images get a first-boot user setup (Phase 5).

## Why the initrd now

Mounting a separate read-only `/usr` before PID 1 needs an initrd, and Phase 2's dm-verity and A/B health checks
need the same one. Booting without an initrd in Phase 1 would be redone in Phase 2.
