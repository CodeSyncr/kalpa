# ADR-0010: Update format: content-defined chunks

- Status: Accepted
- Date: 2026-11-21

**Decision:** an update is a signed **manifest** plus a store of **chunks**. `kalpa publish` splits each
release's `/usr` image and verity image into content-defined chunks (FastCDC; 16 KiB min, 64 KiB average,
256 KiB max), compresses each with zstd and stores it under its sha256. The manifest lists, per image, its size,
sha256 and ordered chunk list, plus one UKI per target slot (each names its slot on its command line) and the verity root hash; it is signed with the release key
(ADR-0012).

The client (`kalpad update`) chunks the slot it is running from with the same parameters, downloads only chunks
it doesn't already have, and assembles the new image straight into the inactive slot. Then it checks the image's
sha256 before anything can boot it.

**Why chunks, not binary diffs (zstd + bsdiff):** one chunk store serves an update from *any* earlier release,
with no per-pair diffs on the server; interrupted downloads resume chunk by chunk; chunks cache well on plain
HTTP. Our images are reproducible, so unchanged files mostly produce identical chunks. bsdiff wins on size for a
single N → N+1 step, but needs a lot of memory on small devices (the Pi) and a diff for every pair of versions.

**Transport:** plain HTTP(S) GETs of static files. Integrity never depends on the transport: the manifest is
signed and every chunk and image is checked by hash. FastCDC is implemented twice (Go for publish, Rust for
the client) with shared test vectors in `tests/update/`.
