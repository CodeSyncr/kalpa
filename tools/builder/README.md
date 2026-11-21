# builder

The Linux build environment `kalpa build` uses on macOS (ADR-0002). `kalpa` builds this image on first use
and tags it with a hash of the Dockerfile, so editing the Dockerfile rebuilds it.
