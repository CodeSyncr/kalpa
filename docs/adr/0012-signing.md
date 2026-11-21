# ADR-0012: Signing keys and Secure Boot

- Status: Accepted
- Date: 2026-11-21

**Keys:**

| Key | Type | Signs | Trusted by |
|---|---|---|---|
| package key (`keys/kalpa-dev`) | Ed25519 | `.kpk` packages | `kalpa compose` (ADR-0003) |
| release key (`keys/kalpa-release-dev`) | Ed25519 | update manifests | `kalpad`, public key at `/usr/lib/kalpa/keys/release.pub` |
| Secure Boot PK / KEK / db (`keys/secureboot/`) | RSA-3072, X.509 | db signs systemd-boot and every UKI | the firmware, once our keys are enrolled |

Private keys never enter git (`*.key` is ignored). The `-dev` keys are for development. Release keys for real
users are a separate step before any public release, with offline storage and rotation; the update server
already serves a key list to rotate to.

**Secure Boot:** `kalpa compose` signs `systemd-boot*.efi` and the UKI with the db key (Authenticode, in Go via
`github.com/foxboron/go-uefi`; no sbsigntool). The UKI holds the kernel, initrd, command line and verity root
hash, so one signature covers the whole chain down to every block of `/usr`.

**Enrolling:** QEMU tests use firmware variables pre-enrolled with our keys and Secure Boot on
(`kalpa qemu --secure-boot`). On a real PC the firmware must be in Setup Mode; systemd-boot then enrolls our keys
from `ESP/loader/keys/kalpa/` (`secure-boot-enroll manual`). We don't use shim or Microsoft-signed loaders: Kalpa
trusts only its own keys. Machines whose firmware can't enroll custom keys boot with Secure Boot off; verity
still protects `/usr`, but the UKI itself is then not checked.
