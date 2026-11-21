# ADR-0007: Networking stack

- Status: Accepted
- Date: 2026-11-21

**Decision:** systemd-networkd (wired and wireless IP configuration) + systemd-resolved (DNS) + iwd (Wi-Fi
authentication). `kalpa-base` ships `80-kalpa-wired.network` and `80-kalpa-wifi.network` (DHCP everywhere);
users join Wi-Fi with `iwctl`. No fallback DNS or NTP servers are compiled into systemd.

**Why not NetworkManager now:** it pulls in glib, libndp and more for no Phase 1 benefit. The Phase 5 control
center needs a D-Bus API for Wi-Fi and VPNs; iwd and networkd both have one. If they turn out too limited,
switching to NetworkManager then is a contained change (one ADR).
