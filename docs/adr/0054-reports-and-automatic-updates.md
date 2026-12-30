# ADR-0054: Problem reports, and updates that install themselves

- Status: Proposed
- Date: 2026-12-30
- Phase: 6B (Game Mode), completing Phase 2
- Builds on: ADR-0010 (updates), ADR-0011 (slots and rollback), ADR-0012 (signing), ADR-0053 (crashes)

## Context

We can't own every handheld and PC. What is missing on one (a driver, a firmware file) only shows there, and
each fix so far meant writing a new image to a USB stick. Signed updates that fall back have existed since
Phase 2, but nothing ran them by itself, they had no HTTPS, and no device could tell us what was wrong.

## Decision

1. **`kalpad report`** on the device collects three things: kernel crashes that systemd-pstore saved, an
   update that didn't start, and hardware with no driver or firmware, with services that failed.
2. **Off until the owner turns it on** (`kalpad report --on`). `kalpad report` alone prints exactly what would
   be sent. Only images made for testing have it on from the start, and their instructions say so.
3. **Nothing that names a device or person on purpose.** No account, serial number or device id. Network
   addresses, disk ids, serial numbers and the kernel's command line are removed from logs before they
   leave. The maker and model stay: they are the point.
4. **`server/reports`**, part of the Nimbus app that serves updates, takes them at `POST /v1/reports`. Anyone
   can send, within limits on size, rate and total. Reading takes a token. The sender's address is never stored.
5. **`kalpa reports`** groups them by problem, with the models and versions each one is on.
6. **`kalpa-update.timer`** gets the channel's latest release every six hours. It starts at the next restart,
   never by itself. A release that failed on a device isn't fetched there again; a newer one is.

## Consequences

- A fix is: read `kalpa reports`, change the recipe, build, `kalpa publish`. Signing stays on the
  developer's machine. The server can't make a device install anything: it holds no key.
- **Reports are claims by strangers.** They show where to look. Nothing is built or published because of one.
- An update replaces the kernel, drivers, firmware and apps in `/usr`. It can't help a device that Kalpa
  doesn't start on, or that can't get online.
- A log can still hold something private that we didn't think of, which is why it is off by default.

## Not yet

- A switch in Settings and Game Mode, and a notice that an update is ready.
- Checking that a new release works on a few devices before all get it (the `beta` channel can do that by hand).
- A release key for real users, kept offline (ADR-0012). The development key signs until then.
- Updates on the Raspberry Pi 5 (ADR-0011).
