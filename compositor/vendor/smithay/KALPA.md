# Smithay 0.7.0, with Kalpa's changes

The source of the `smithay` 0.7.0 crate (MIT, `LICENSE.txt`), without its examples and benches.
ADR-0051 says why it is here. The changes, each marked `Kalpa:` in the code:

- `src/backend/drm/surface/`: `allow_tearing` and `tore`, page flips that don't wait for the vblank
- `src/backend/renderer/utils/wayland.rs`: `Buffer::is_explicit`
- `src/wayland/drm_syncobj/mod.rs`: a surface can have a second syncobj object after its first is destroyed

`diff -r` against the crate shows them. Take them along, or drop them if upstream has them, when
updating.
