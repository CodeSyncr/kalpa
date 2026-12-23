# ADR-0028: Passkeys in Kalpa Browser

- Status: Accepted
- Date: 2026-12-21
- Changes: ADR-0021 (Kalpa Browser had no Web Authentication)

## Context

Sites sign in with passkeys through Web Authentication (WebAuthn). Kalpa Browser had none.

- **On Kalpa**, WPE WebKit ships with `ENABLE_WEB_AUTHN` off. The rest of WebKit's WebAuthn
  code is shared by every port, but its authenticators (USB keys, passkeys kept on the computer,
  NFC, smart cards) exist only for Apple's ports, on IOKit, LocalAuthentication and other Apple
  frameworks. The WPE source omits them, and a WPE build with the feature on doesn't compile.
  WebKit's bug for Linux support ([205350](https://bugs.webkit.org/show_bug.cgi?id=205350)) has been
  open since 2019.
- **On the Mac**, Kalpa Browser uses WKWebView, which allows passkeys only in apps that carry
  Apple's restricted `com.apple.developer.web-browser.public-key-credential` entitlement. That needs
  a paid developer account and Apple's approval.
- Password managers (1Password, Bitwarden) bring their own passkeys to every browser without
  either: their extension answers the page's `navigator.credentials` calls itself, and sites accept
  those passkeys like any other.

A first plan was to patch WebKit: turn `ENABLE_WEB_AUTHN` on for WPE, give Apple's transports Linux
stand-ins, and add an API handing checked requests to the app. It was dropped before any of it was
written: every try at the patch costs hours of WebKit build, Kalpa would carry a large patch to
WebKit's internals, and the Mac would still have no passkeys.

## Decision

**Kalpa Browser answers WebAuthn itself, as a password manager's extension does, on Kalpa and on
the Mac alike.** The code is shared (`browser/src/passkeys.rs` and two scripts); each platform adds
only its message channel, its sheet and how it confirms it's you.

### In the page

- `passkeys-page.js` runs in each top frame's own world before the page's scripts. It provides
  `navigator.credentials.create()` and `.get()` for public keys, `PublicKeyCredential` (with
  `isUserVerifyingPlatformAuthenticatorAvailable`, `getClientCapabilities`, the JSON forms and
  `toJSON`) and the two response types, with AbortSignal. On the Mac it takes over only public-key
  requests from WKWebView's own `navigator.credentials`.
- `passkeys-bridge.js` runs in an isolated world (`kalpa-passkeys`) the page's scripts can't reach,
  in top frames only. It passes each request to the browser as text, with `location.origin` as
  that world sees it, and the browser's answer back.
- Nothing in the page's world is trusted: a page that tampers with it breaks only its own passkeys.
  Frames inside other pages get no passkeys (they need permission policy, which isn't there yet).

### In the browser

- **Whose request.** On the Mac, WebKit's message says which view and frame sent it and that
  frame's origin. On Kalpa, WebKit's GLib API says only which content manager it came through
  (shared by a page and the windows it opened): the request belongs to the view whose address has
  the origin the bridge reported, and is refused if none has.
- **Checks** (`passkeys::parse`): a secure origin (https, or http on localhost; no IP addresses);
  an RP ID that is the page's host or a domain it is under, never a public suffix (the `psl`
  crate's list); ES256 among the site's algorithms; one request at a time per tab. A request ends
  when its tab closes or goes to another origin.
- **The authenticator**: discoverable P-256 keys (ES256), attestation "none", Kalpa Browser's AAGUID
  (`0990d0d0-bf0d-4812-b9d8-ef612291d94b`), a signature counter of 0, the backup flags off. The
  browser writes `clientDataJSON` itself from the origin it checked.
- **The sheet**: save a passkey for this account; sign in, choosing the account if there are several;
  "no passkey here"; "you have one already" (excludeCredentials, answered `InvalidStateError` only
  after the user has seen it).
- **Confirm it's you**, unless the site says `userVerification: "discouraged"`:
  - Kalpa: the account's password on the sheet, checked by PAM's `kalpa-browser` service in a child
    process (`kalpa-browser --check-password`). As the browser isn't root, `pam_unix` runs
    `unix_chkpwd`, which `linux-pam` now installs setuid root: Kalpa's first setuid program. It is
    Linux-PAM's own helper for this, and checks only the calling user's own password. The lock
    screen will need it too.
  - The Mac: Touch ID, or the Mac's password (LocalAuthentication).
- **Storage**: `passkeys.json` in the profile, readable only by the user (0600).

### Passkeys on a phone (hybrid)

Most people's passkeys are already on their phone (iCloud Keychain, Google Password Manager), and
sites like Google offer them even when the browser has none ("make sure that Bluetooth is on"). The
sheet offers **Use a Phone** (and, when the browser has no passkey for the site, offers it first).
`browser/src/hybrid.rs` speaks CTAP 2.2's hybrid transport as Chromium does, checked against
Chromium's source (`device/fido/cable/`) and its test vectors:

- a QR code (`FIDO:/` and digits) with a fresh P-256 public key and a 16-byte secret;
- the phone opens a tunnel on its relay (Google's `cable.ua5v.com`, Apple's `cable.auth.com`) and
  sends a Bluetooth advert (service `FFF9`) that only the secret's key decrypts and authenticates:
  it names the tunnel and proves the phone is near;
- the browser joins `wss://<relay>/cable/connect/<routing id>/<tunnel id>` (subprotocol
  `fido.cable`), runs a `Noise_KNpsk0_P256_AESGCM_SHA256` handshake keyed by the secret, and sends
  the request as a CTAP2 `makeCredential` or `getAssertion` with the client data's hash;
- the page gets the phone's answer with `authenticatorAttachment: "cross-platform"`, attestation
  "none", and the client data the browser wrote.

The protocol is shared; each platform brings Bluetooth and the WebSocket. On the Mac: CoreBluetooth
(`NSBluetoothAlwaysUsageDescription`, so macOS asks once) and `tungstenite` over `rustls` with the
web's root certificates (`webpki-roots`), on a thread of its own. Kalpa has no Bluetooth stack yet, so
it doesn't offer phones.

### Checked by

- unit tests: the store, the checks, and a passkey made and used, its CBOR read back and its
  signature verified with the key the site was given;
- for phones: Chromium's test vectors (digits, relay names), and a test phone written from
  Chromium's responder (`RespondToHandshake`, its message encryption) that the browser's side
  finds by advert, handshakes with, and gets a signature or a new passkey from;
- on the Mac, the debug driver (`KALPA_BROWSER_DEBUG`) through a test site on localhost;
- on Kalpa, `kalpa passkeytest`: QEMU, the same test site, the sheets typed into (a wrong password
  once).

The test site is its own relying party: it reads the attestation with its own CBOR code and checks
the signature with WebCrypto.

## Order of work

1. Passkeys kept on the computer, Kalpa and the Mac (this ADR's first step).
2. Phones (hybrid) on the Mac: done next, as the passkeys people already have are on their phones.
   On Kalpa once it has Bluetooth (BlueZ), on hardware.
3. `kalpa://settings` lists saved passkeys and deletes them; passkeys offered in sign-in forms'
   autofill (conditional mediation); encryption at rest.
4. Security keys over USB (CTAP2), through a Rust CTAP library (libwebauthn or authenticator-rs),
   with PIN entry on the sheet.

## Consequences

- Passkeys stay on the computer they were made on: no sync and no backup. If the disk is lost, so
  are they, and sign-in falls back to a site's other methods. Sync can come with Kalpa accounts.
- The private keys are in a file only the user can read, but not yet encrypted (step 2: a key
  from `systemd-creds` on Kalpa, the Keychain on the Mac).
- On Kalpa an account needs a password to confirm it's you; without one, sites that require
  verification get `NotAllowedError`. The test images' `kalpa` user has none, so
  `kalpa passkeytest` sets one.
- Sites see `isConditionalMediationAvailable() === false` until autofill comes, and offer a
  "Sign in with a passkey" button instead.
- No passkeys in frames inside other sites or on security keys yet, and none on phones on Kalpa.
- A phone is used afresh each time (scan the code again): the phone's offer to remember this
  computer ("linking") is ignored, as Chrome does for WebAuthn.
- Using a phone needs the internet: the tunnel goes through Google's or Apple's relay, which sees
  only encrypted traffic.
- Kalpa carries no WebKit patch. A page can tell this WebAuthn is a script (as it can with a password
  manager's); it can't get past the browser's checks.
- The keys are used in the browser's UI process. Moving the authenticator into a service (or
  behind the credentials portal) would let other apps use it and keep the keys out of the browser.
