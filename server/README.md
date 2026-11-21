# server

Go: Kalpa's update server (Phase 2), a Nimbus app. Later: catalog, the Nimbus provider for AI and the mesh relay.

- `updates/`: serves the update store `kalpa publish` writes (ADR-0010) at `/v1`.
- `cmd/kalpa-server`: `KALPA_UPDATES=<store> PORT=8090 kalpa-server`.
