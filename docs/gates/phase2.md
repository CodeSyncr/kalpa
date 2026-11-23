# Gate 2 evidence: atomic A/B updates and rollback

- Date: 2026-11-23 (aarch64 run 2026-11-22, PC run 2026-11-23)
- Build host: Docker Desktop on an Apple M1 (ADR-0002); both targets fully emulated in QEMU
- Commit: see `git log docs/gates/phase2.md`
- Harness: `kalpa gate2 aarch64` and `kalpa gate2 --secure-boot pc` (`tools/kalpa/cmd/kalpa/gate2.go`). One command runs the whole gate:
  - It composes five releases N … N+4 of the image, publishes them with `kalpa publish` to a local `kalpa-server`, boots the disk in QEMU and drives `kalpad` over the serial console.
  - N+2 is deliberately broken: it carries `kalpa-test-broken`, a failing health check.
- Decisions: ADR-0010 (update format), 0011 (slots, verity, boot counting), 0012 (signing), 0013 (`/etc` merge), 0014 (Rust for `kalpad`)

The second target is the `qemu-aarch64` image (UEFI on the QEMU `virt` machine). It stands in for the Raspberry Pi 5,
which is still set aside at the user's request. See "Open" below.

## Checklist (PHASES.md, Gate 2)

| Check | PC (x86_64, Secure Boot enforced) | aarch64 |
|---|---|---|
| Update N → N+1: slot flips, `/var` untouched | **Pass**: slot a → b, a marker file in `/var` survived, health checks passed and the entry was blessed | **Pass**: same |
| Broken N+2 rolls back on its own | **Pass**: booted 3 times, then systemd-boot fell back to N+1 by itself (ESP after: `kalpa-a+0-3.efi kalpa-b.efi`) | **Pass**: same |
| Power pulled mid-update → still boots N+1 | **Pass**: QEMU killed while `kalpad` was writing slot a; N+1 still booted from slot b, and the half-written slot had no boot entry | **Pass**: same |
| … and the retried update completes | **Pass**: N+4 from slot a | **Pass**: same |
| Tampered manifest refused | **Pass**: `kalpad: manifest refused: signature does not verify` | **Pass**: same |
| Tampered chunk refused | **Pass**: `chunk d242bc93… failed its hash check: refusing the update` | **Pass**: same |
| Tampered `/usr` refused by verity | **Pass**: one bit flipped in slot b's EROFS gave `device-mapper: verity: 253:4: data block 0 is corrupted`; 3 failed tries, then back to N+4 in slot a | **Pass**: same, with systemd-veritysetup refusing the device |
| Tampered UKI refused by signature | **Pass**: one byte of the verity root hash changed inside slot b's signed UKI gave `Error loading EFI binary \EFI\Linux\kalpa-b+0-3.efi: Access denied` from the firmware, 3 times; N+4 kept running from slot a | Not run (the aarch64 image is signed, but this run did not enforce Secure Boot) |
| Total | **PASS**, 8/8 in 1h8m34s | **PASS**, 7/7 in 1h36m4s |

```
==== gate 2 on kalpa-pc: PASS in 1h8m34s
  PASS  update 20261123.154901 -> 20261123.154902: slot a -> b, /var marker intact, health checks passed and the entry was blessed (apply took 2m6s, budget 60 s)
  PASS  broken 20261123.154903 (failing health check) booted 3 times, then systemd-boot fell back to 20261123.154902 on its own (ESP: kalpa-a+0-3.efi kalpa-b.efi)
  PASS  power cut during the update to 20261123.154904: 20261123.154902 still boots from slot b (half-written slot a has no boot entry: kalpa-b.efi)
  PASS  the retried update completed: 20261123.154904 from slot a
  PASS  tampered manifest refused by kalpad: kalpad: manifest refused: signature does not verify
  PASS  tampered chunk refused by kalpad: kalpad: chunk d242bc937511a5f8b4dd1bc6693aed1995dd65f12c1393879ed8ebfe25ff81fc failed its hash check: refusing the update
  PASS  tampered /usr in slot b refused (3 failed tries, [   53.787033] device-mapper: verity: 253:4: data block 0 is corrupted), fell back to 20261123.154904
  PASS  tampered UKI refused by Secure Boot 3 times (Error loading EFI binary \EFI\Linux\kalpa-b+0-3.efi: Access denied); 20261123.154904 kept running from slot a

==== gate 2 on kalpa-qemu-aarch64: PASS in 1h36m4s
  PASS  update 20261121.181701 -> 20261121.181702: slot a -> b, /var marker intact, health checks passed and the entry was blessed (apply took 3m2s, budget 60 s)
  PASS  broken 20261121.181703 (failing health check) booted 3 times, then systemd-boot fell back to 20261121.181702 on its own (ESP: kalpa-a+0-3.efi kalpa-b.efi)
  PASS  power cut during the update to 20261121.181704: 20261121.181702 still boots from slot b (half-written slot a has no boot entry: kalpa-b.efi)
  PASS  the retried update completed: 20261121.181704 from slot a
  PASS  tampered manifest refused by kalpad: kalpad: manifest refused: signature does not verify
  PASS  tampered chunk refused by kalpad: kalpad: chunk 3e928ff1… failed its hash check: refusing the update
  PASS  tampered /usr in slot b refused (3 failed tries), fell back to 20261121.181704
```

## Update sizes

Consecutive releases differ by one package (the gate rebuilds a test marker). The chunked format (ADR-0010) carries that small change:

| | usr.erofs | changed chunks | `kalpad` result |
|---|---|---|---|
| PC | 334 MiB, 4,605 chunks | 1 new | 333 MiB reused from the running slot, 37 MiB downloaded |
| aarch64 | 369 MiB, 5,170 chunks | 1 new | 369 MiB reused, 36 MiB downloaded |

Almost all of the download is the boot entry. `kalpad` fetches the UKI whole (34 MiB on PC, 61 MiB on aarch64, compressed in transit). It could instead take unchanged chunks from the running slot's UKI on the ESP. That is listed under "Follow-ups".

## Notes

- **Apply time is over the 60 s budget.** It was 2m6s on PC and 3m2s on aarch64. Both are fully emulated on an M1, with another build sharing the CPU. Where the time goes has not been profiled yet. It needs a measurement on real hardware before we decide whether to optimise.
- **Signed files are not bit-for-bit reproducible.** The Authenticode signature carries a signing time (ADR-0012). The signed-over content is reproducible, so two composes differ only in the signature.
- **The Secure Boot check boots through refusals.** After the firmware refuses an entry, systemd-boot reboots, and each refused try uses up one of the entry's 3 tries. The harness boots again each time until slot a comes back. The check fails unless the firmware's refusal line appears (fixed in 0132a03 and 9e67c5f).
- **The `/etc` 3-way merge (ADR-0013) runs on every boot of the gate** (`kalpa-etc-merge.service` finishes cleanly each time). Nothing in the gate changes `/etc` between releases, so the merge rules themselves are covered only by the unit test in `daemons/kalpad/src/etcmerge.rs`.

## Open

- **Raspberry Pi 5:** the `tryboot` A/B path (ADR-0011) is written but has not run. The Pi is set aside, and QEMU can't emulate a Pi 5.
- **Secure Boot enrollment on real firmware:** the gate's OVMF is pre-loaded with our PK/KEK/db. The signed `.auth` files for enrolling keys on a real PC are not made yet.
- **Release keys** are development keys. Production keys, offline storage and rotation come before any public release (ADR-0012).

## Follow-ups

- Take UKI chunks from the running slot's entry, so an update downloads only what changed instead of the whole 34–61 MiB entry.
- Measure apply time on real hardware.
- Add an `/etc` change between releases to the gate, so the merge runs against a real difference.
