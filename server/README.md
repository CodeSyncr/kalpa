# server

Go: Kalpa's update server (Phase 2), a Nimbus app. Later: catalog, the Nimbus provider for AI and the mesh relay.

- `updates/`: serves the update store `kalpa publish` writes (ADR-0010) at `/v1`.
- `reports/`: takes in what devices report, at `/v1/reports` (ADR-0054). `kalpa reports` reads them.
- `site/`: the page at `/` for people. Plain HTML, CSS and JavaScript, built into the program.
- `cmd/kalpa-server`: `KALPA_UPDATES=<store> PORT=8090 kalpa-server`.
  With `KALPA_REPORTS=<folder> KALPA_REPORTS_TOKEN=<secret>` it takes reports too.
- `deploy.sh`: puts it on a machine with Docker Swarm and Traefik, in its own container (`Dockerfile`), and later replaces it.
- `send-updates.sh`: sends a store there. Devices look every six hours, or at once with `kalpad update`.

It runs at https://kalpa.nimbusgo.space. What reading the reports takes is in `keys/reports-token.key`, which git ignores:

    KALPA_REPORTS_TOKEN=$(cat keys/reports-token.key) kalpa reports --server https://kalpa.nimbusgo.space/v1
