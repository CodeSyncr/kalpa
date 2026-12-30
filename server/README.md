# server

Go: Kalpa's update server (Phase 2), a Nimbus app. Later: catalog, the Nimbus provider for AI and the mesh relay.

- `updates/`: serves the update store `kalpa publish` writes (ADR-0010) at `/v1`.
- `reports/`: takes in what devices report, at `/v1/reports` (ADR-0054). `kalpa reports` reads them.
- `cmd/kalpa-server`: `KALPA_UPDATES=<store> PORT=8090 kalpa-server`.
  With `KALPA_REPORTS=<folder> KALPA_REPORTS_TOKEN=<secret>` it takes reports too.
