# Gate 1 evidence: minimal bootable base (PC first)

- Date: 2026-11-21
- Build host: Docker Desktop on an Apple M1 (ADR-0002); x86_64 packages built natively under Rosetta binfmt
- Commit: see `git log docs/gates/phase1.md`
- Image: `kalpa compose pc --root-password …` → `kalpa-pc.raw`, sha256 `0c6664b40a94b2d6b91e44880012ec386472d413bf5b551b309a213d711eb286`, 47 packages, kernel 7.3.5-kalpa (compose is reproducible: two runs give the same hash)
- Tests: `kalpa qemu pc --test` (q35 + OVMF, virtio disk and network, serial console) and `kalpa qemu pc --hardware --test` (the virtual PC below); 4 vCPUs, 2 GiB, fully emulated x86_64 on arm64

The Raspberry Pi 5 is set aside for now, at the user's request: the image composes (`kalpa compose rpi5`) and its
boot partition was inspected, but it has not run on hardware and QEMU can't emulate a Pi 5.

## Checklist (PHASES.md, Gate 1)

| Check | Result |
|---|---|
| PC image boots in QEMU (OVMF) to a TTY login, with networking up | **Pass**: systemd-boot → UKI → systemd initrd → EROFS `/usr` + btrfs root made by systemd-repart on first boot; `running`, no failed units, Ethernet routable, ping + DNS |
| PC image boots on a PC-like virtual machine | **Pass**: from a 16 GB USB stick (xHCI, usb-storage) beside an empty 64 GB NVMe disk, Intel e1000e network, VGA screen; login shown on the screen; NVMe disk untouched (0 bytes written) |
| PC image boots on the real test PC | **Skipped** at the user's request (2026-11-21): no x86_64 PC at hand; the virtual PC above stands in. The only machine here is an Apple M1 Mac, which can't run an x86_64 image natively |
| RPi 5 boots from SD/NVMe, Ethernet + Wi-Fi, our kernel | **Deferred** by the user |
| Boot timing (`systemd-analyze`) for both | PC (QEMU, emulated): 3.2 s kernel + 7.5 s initrd + 15.0 s userspace = 25.6 s; virtual PC from USB: 3.3 + 7.5 + 16.9 = 27.8 s. Real PC and Pi: open |

## What the image is

- Layout (ADR-0006): GPT with `ESP` (512 MiB FAT: systemd-boot + one UKI), `kalpa-usr-a` (4 GiB EROFS, lz4hc, read-only `/usr`), and `kalpa-var` (btrfs, zstd), which systemd-repart creates on first boot to fill the disk.
- Hermetic `/usr`: package defaults for `/etc` and `/var` live in `/usr/share/factory` and are copied in by tmpfiles; `/usr/sbin` is merged into `/usr/bin`.
- Networking (ADR-0007): systemd-networkd (DHCP on any Ethernet port) + resolved; iwd for Wi-Fi.
- First boot asks for a timezone on the screen; the root password comes from the image (development builds only).
- Nothing failed during boot. Remaining warnings, all expected: the GPT backup header (the disk is bigger than the image until repart fixes it), presets skipping generated units, and dbus not dropping supplementary groups.

## QEMU run

```
[kalpa qemu] login prompt after 33s (emulated)
root
Password: 
### uname -a
Linux kalpa 7.3.5-kalpa #1 SMP PREEMPT_DYNAMIC @1795248155 x86_64 GNU/Linux
### cat /etc/os-release
NAME="Kalpa OS"
PRETTY_NAME="Kalpa OS (development)"
ID=kalpa
VERSION_ID=2026.11.21
IMAGE_ID=kalpa-pc
IMAGE_VERSION=2026.11.21
HOME_URL="https://kalpa.dev"
ANSI_COLOR="38;2;47;107;79"
### findmnt -no SOURCE,FSTYPE,OPTIONS /
/dev/vda3
        btr rw,relatime,compress=zstd:1,discard=async,space_cache=v2,subvolid=5,
### findmnt -no SOURCE,FSTYPE,OPTIONS /usr
/dev/vda2 erofs ro,relatime,user_xattr,acl,cache_strategy=readaround
### lsblk -o NAME,SIZE,FSTYPE,PARTLABEL
NAME    SIZE FSTYPE PARTLABEL
sr0    1024M        
vda    20.5G        
├─vda1  512M vfat   ESP
├─vda2    4G erofs  kalpa-usr-a
└─vda3   16G btrfs  kalpa-var
### systemctl is-system-running --wait
running
### systemctl --failed --no-legend
### networkctl list --no-legend
  1 lo     loopback carrier  unmanaged
  2 enp0s2 ether    routable configured
### ip -br addr
lo               UNKNOWN        127.0.0.1/8 ::1/128 
enp0s2           UP             10.0.2.15/24 metric 100 fec0::5054:ff:fe12:3456/64 fe80::5054:ff:fe12:3456/64 
### ping -c 3 -W 3 10.0.2.2
PING 10.0.2.2 (10.0.2.2) 56(84) bytes of data.
64 bytes from 10.0.2.2: icmp_seq=1 ttl=255 time=2.68 ms
64 bytes from 10.0.2.2: icmp_seq=2 ttl=255 time=2.12 ms
64 bytes from 10.0.2.2: icmp_seq=3 ttl=255 time=1.72 ms

--- 10.0.2.2 ping statistics ---
3 packets transmitted, 3 received, 0% packet loss, time 2005ms
rtt min/avg/max/mdev = 1.720/2.175/2.684/0.395 ms
### resolvectl query kernel.org
kernel.org: 172.234.252.31                     -- link: enp0s2
            2600:3c04:e001:324:0:1991:8:25     -- link: enp0s2

-- Information acquired via protocol DNS in 104.9ms.
-- Data is authenticated: no; Data was acquired via local or encrypted transport: no
-- Data from: network
### systemd-analyze
Startup finished in 3.156s (kernel) + 7.460s (initrd) + 15.032s (userspace) = 25.649s 
graphical.target reached after 15.020s in userspace.
### journalctl -b -p warning --no-pager -o short-monotonic | tail -n 60
[    5.673296] kalpa kernel: tsc: Unable to calibrate against PIT
[    5.680936] kalpa kernel: mtrr: your CPUs had inconsistent fixed MTRR settings
[    5.681124] kalpa kernel: mtrr: your CPUs had inconsistent variable MTRR settings
[    5.681236] kalpa kernel: mtrr: your CPUs had inconsistent MTRRdefType settings
[    5.763651] kalpa kernel: GPT:Primary header thinks Alt. header is not at the end of the disk.
[    5.763806] kalpa kernel: GPT:9441279 != 42995711
[    5.763909] kalpa kernel: GPT:Alternate GPT header not at the end of the disk.
[    5.764003] kalpa kernel: GPT:9441279 != 42995711
[    5.764241] kalpa kernel: GPT: Use GNU Parted to correct GPT errors.
[   14.822835] kalpa systemd[1]: Failed to preset all unit: Unit /run/systemd/generator/sshd-unix-local.socket is transient or generated
[   14.823062] kalpa systemd[1]: Failed to preset all unit: Unit /run/systemd/generator/sshd-generated@.service is transient or generated
[   14.823393] kalpa systemd[1]: Failed to preset all unit: Unit /run/systemd/generator.late/boot.automount is transient or generated
[   14.823539] kalpa systemd[1]: Failed to preset all unit: Unit /run/systemd/generator.late/boot.mount is transient or generated
[   24.853493] kalpa dbus-daemon[354]: Failed to drop supplementary groups: Operation not permitted
### all checks ran

```

## Virtual PC (`--hardware`)

Built to match the real test: firmware boots the USB stick, the kernel finds it over USB (xHCI + usb-storage, built
in), systemd-repart grows the root partition on the stick (10.4 GB of the 16 GB), the e1000e module loads for the
network card, and the screen shows the login. This run found that the screen stayed on the firmware's last frame:
the kernel lacked `efidrm`, the driver for the framebuffer UEFI leaves behind; added in `kernel/pc.config`.

![The virtual PC's screen after boot](phase1-pc-screen.png)

```
NAME    TRAN    SIZE FSTYPE PARTLABEL   MOUNTPOINTS
sda     usb    14.9G
├─sda1          512M vfat   ESP         /boot
├─sda2            4G erofs  kalpa-usr-a /usr
└─sda3         10.4G btrfs  kalpa-var   /
nvme0n1 nvme     64G
```

## The real PC (skipped; steps for when one is available)

Needs: an x86_64 PC with UEFI (most from 2012 on), a USB stick of 8 GB or more, a screen, a keyboard and Ethernet.

1. `kalpa flash pc /dev/diskN` on the Mac (`diskutil list external` shows N; it refuses internal disks and the build drive).
2. In the PC's firmware setup: turn off Secure Boot (our boot loader and UKI aren't signed yet; signed UKIs arrive in Phase 2) and boot from the USB stick.
3. Expected: the boot loader, then systemd's status lines on the screen, a timezone question, and `kalpa login:`. Log in as root.
4. Evidence to collect: `uname -a`, `networkctl`, `ping -c3 kernel.org`, `systemd-analyze`, `systemctl --failed`, and for Wi-Fi `iwctl station wlan0 connect <SSID>`.

Booting from the stick doesn't touch the PC's own disk: the root partition is created on the stick.
