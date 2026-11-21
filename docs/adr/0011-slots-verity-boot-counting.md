# ADR-0011: A/B slots, dm-verity and boot counting

- Status: Accepted
- Date: 2026-11-21
- Supersedes the single-slot parts of ADR-0006

**Partitions (GPT, DPS types):** `ESP` · `kalpa-usr-a` + `kalpa-usr-a-v` (verity) · `kalpa-usr-b` +
`kalpa-usr-b-v` · `kalpa-var` (btrfs). The image ships the ESP and slot A; systemd-repart creates slot B (empty,
same sizes) and the root partition on first boot, so the flashed image stays small. Slot identity is the
partition label and never changes; updates only write partition contents, never the partition table.

**Verity:** compose formats a dm-verity hash tree for `/usr` (sha256, 4 KiB blocks, salt derived from the image)
into the slot's verity partition. Each UKI's command line names its slot and pins the root hash:
`usrhash=<root> systemd.verity_usr_data=PARTLABEL=kalpa-usr-a systemd.verity_usr_hash=PARTLABEL=kalpa-usr-a-v
mount.usr=/dev/mapper/usr`. The kernel then checks every block of `/usr` it reads. This needs libcryptsetup in
the initrd, so Phase 2 adds json-c, device-mapper (from lvm2), popt and cryptsetup, and turns on systemd's
`libcryptsetup` option. device-mapper is built without udev support (it would make a build cycle: systemd →
cryptsetup → lvm2 → libudev), so `kalpa-base` ships `10-kalpa-dm.rules`, which gives resumed dm devices the
`DM_NAME` systemd waits for and the `/dev/mapper/<name>` link.

**Boot counting (PC and generic ARM):** UKIs live in `ESP/EFI/Linux/` named `kalpa_<version>+3.efi`.
systemd-boot boots the newest entry and counts down its tries; `systemd-bless-boot` drops the counter once
`boot-complete.target` is reached. `kalpa-health.target` is ordered before it and pulls in the health checks
(`/usr/lib/kalpa/health.d/*`, run by `kalpad health`). A failed check reboots the machine without blessing it.
After 3 failed tries systemd-boot sorts the entry last and boots the previous release. A trial boot that
fails earlier, in the initrd (say `/usr` fails its verity check), reaches emergency mode; `kalpa-boot-failed.service`
then reboots it, but only while systemd-boot is counting tries for the entry (`LoaderBootCountPath` is set), so
ordinary boots keep the emergency shell for debugging. Rollback needs no code of
ours at boot time.

**Update order, safe against power loss at any point:** delete the UKI of the release in the inactive slot →
write the slot → verify its sha256 → write the new UKI to a temporary name, fsync, rename. Until that rename the
running release is the only bootable one in the inactive slot's place.

**Raspberry Pi 5:** the firmware's `tryboot` with `autoboot.txt` (`tryboot_a_b=1`) flips between two boot
partitions. It is written in Phase 2 but tested when a Pi is available.
