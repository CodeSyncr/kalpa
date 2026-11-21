# ADR-0009: Composing images

- Status: Accepted
- Date: 2026-11-21

- `kalpa compose images/<name>.toml` runs in the build container. It resolves the image's packages (`@name`
  means a `[sets]` entry in `kalpa.toml`, else a recipes folder), adds runtime dependencies, drops
  `compose.never` (stage 0 cross tools, the build-root skeleton), verifies every signature, and refuses two
  packages that ship the same file.
- Our own Go code writes the GPT, the initrd cpio and the UKI (`internal/bootfmt`). The container's
  `mkfs.erofs`, `mkfs.vfat`/`mcopy` and `depmod` make the file systems and module index.
- Reproducible by construction: timestamps are the newest package's `SOURCE_DATE_EPOCH`; EROFS gets `-T` and
  `--all-root`; FAT gets `--invariant` and a derived volume ID; partition and disk GUIDs are derived from the
  image name and the `/usr` image hash.
- Output: `out/images/<name>/<name>.raw` and `manifest.json` (packages, kernel, sha256, cmdline with any
  password hash redacted). `kalpa qemu` boots UEFI images; `kalpa qemu --test` logs in on the serial console and
  runs the Gate 1 checks.
