//! Passkeys (ADR-0028): Kalpa Browser is its own platform authenticator,
//! on Kalpa and on the Mac alike.
//!
//! A page's `navigator.credentials.create()` and `.get()` are answered by
//! passkeys-page.js, which the browser puts in every top frame. It hands the
//! request to passkeys-bridge.js, in an isolated world the page can't reach,
//! which sends it to the browser with the frame's origin. The platform
//! checks that origin against the page it knows and gives the request to
//! `Browser` (WebEvent::Passkey). The browser checks the request (`parse`),
//! asks the user on the platform's sheet (`Prompt`), has them verified (the
//! account password on Kalpa; Touch ID or the Mac's password), and makes or
//! uses a P-256 key kept in the profile (`Store`).
//!
//! What the page gets is what WebAuthn level 3 says: client data the
//! browser wrote, authenticator data, attestation "none", and ES256
//! signatures.

use p256::ecdsa::{signature::Signer, Signature, SigningKey};
use p256::pkcs8::EncodePublicKey;
use rand_core::{OsRng, RngCore};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

/// The page's side, in the page's own world (top frame, document start).
pub const PAGE_JS: &str = include_str!("passkeys-page.js");
/// The browser's side, in `WORLD` (top frame, document start).
pub const BRIDGE_JS: &str = include_str!("passkeys-bridge.js");
/// The isolated world the bridge runs in, and its message handler there.
pub const WORLD: &str = "kalpa-passkeys";
pub const HANDLER: &str = "kalpaPasskey";

/// Kalpa Browser as an authenticator model, as sites see it (an AAGUID:
/// 0990d0d0-bf0d-4812-b9d8-ef612291d94b).
pub const AAGUID: [u8; 16] = [0x09, 0x90, 0xd0, 0xd0, 0xbf, 0x0d, 0x48, 0x12, 0xb9, 0xd8, 0xef, 0x61, 0x22, 0x91, 0xd9, 0x4b];

/// COSE ES256: ECDSA on P-256 with SHA-256.
pub(crate) const ES256: i64 = -7;
pub(crate) const FLAG_UP: u8 = 0x01;
pub(crate) const FLAG_UV: u8 = 0x04;
pub(crate) const FLAG_AT: u8 = 0x40;

// ------------------------------------------------------------- base64url

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

/// Base64url without padding, as WebAuthn's JSON forms use.
pub fn b64(data: &[u8]) -> String {
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for c in data.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..=c.len() {
            out.push(B64[(n >> (18 - 6 * i) & 63) as usize] as char);
        }
    }
    out
}

/// Base64url or base64, padded or not.
pub fn unb64(s: &str) -> Option<Vec<u8>> {
    let s = s.trim_end_matches('=');
    if s.len() % 4 == 1 {
        return None;
    }
    let mut out = Vec::with_capacity(s.len() * 3 / 4);
    let (mut acc, mut bits) = (0u32, 0u32);
    for ch in s.bytes() {
        let v = match ch {
            b'A'..=b'Z' => ch - b'A',
            b'a'..=b'z' => ch - b'a' + 26,
            b'0'..=b'9' => ch - b'0' + 52,
            b'-' | b'+' => 62,
            b'_' | b'/' => 63,
            _ => return None,
        } as u32;
        acc = acc << 6 | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    Some(out)
}

// ------------------------------------------------------------------ CBOR

/// Just enough CBOR (RFC 8949) for authenticator data and attestation
/// objects, in CTAP2's canonical form (the caller orders map keys).
mod cbor {
    pub fn head(out: &mut Vec<u8>, major: u8, n: u64) {
        let m = major << 5;
        match n {
            0..=23 => out.push(m | n as u8),
            24..=0xff => out.extend_from_slice(&[m | 24, n as u8]),
            0x100..=0xffff => {
                out.push(m | 25);
                out.extend_from_slice(&(n as u16).to_be_bytes());
            }
            0x1_0000..=0xffff_ffff => {
                out.push(m | 26);
                out.extend_from_slice(&(n as u32).to_be_bytes());
            }
            _ => {
                out.push(m | 27);
                out.extend_from_slice(&n.to_be_bytes());
            }
        }
    }
    pub fn int(out: &mut Vec<u8>, v: i64) {
        if v >= 0 {
            head(out, 0, v as u64)
        } else {
            head(out, 1, (-1 - v) as u64)
        }
    }
    pub fn bytes(out: &mut Vec<u8>, b: &[u8]) {
        head(out, 2, b.len() as u64);
        out.extend_from_slice(b);
    }
    pub fn text(out: &mut Vec<u8>, s: &str) {
        head(out, 3, s.len() as u64);
        out.extend_from_slice(s.as_bytes());
    }
    pub fn map(out: &mut Vec<u8>, n: u64) {
        head(out, 5, n)
    }
}

// ------------------------------------------------------- origins, rp ids

/// The origin of a page's address ("https://a.example:8443/x" gives
/// "https://a.example:8443"), as `location.origin` writes it.
pub fn origin_of(url: &str) -> Option<String> {
    let (scheme, rest) = url.split_once("://")?;
    let scheme = scheme.to_ascii_lowercase();
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let auth = &rest[..end];
    let hostport = auth.rsplit_once('@').map(|(_, h)| h).unwrap_or(auth).to_ascii_lowercase();
    if hostport.is_empty() {
        return None;
    }
    let default = match scheme.as_str() {
        "https" => ":443",
        "http" => ":80",
        _ => "",
    };
    let hostport = hostport.strip_suffix(default).filter(|_| !default.is_empty()).unwrap_or(&hostport);
    Some(format!("{scheme}://{hostport}"))
}

/// The host of a secure origin, or None: passkeys need https, or plain
/// http on this computer (localhost), as browsers allow. IP addresses are
/// not domains, so they have no passkeys.
fn secure_host(origin: &str) -> Option<String> {
    let (scheme, rest) = origin.split_once("://")?;
    let host = match rest.rsplit_once(':') {
        Some((h, port)) if !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()) => h,
        _ => rest,
    };
    let host = host.to_ascii_lowercase();
    let bad = host.is_empty() || host.starts_with('[') || host.contains(['/', '@', ':']) || host.parse::<std::net::Ipv4Addr>().is_ok();
    let local = host == "localhost" || host.ends_with(".localhost");
    match scheme {
        _ if bad => None,
        "https" => Some(host),
        "http" if local => Some(host),
        _ => None,
    }
}

/// Whether a page on `host` may use relying-party id `rp`: the host itself,
/// or a domain it is under that isn't a public suffix ("example.com" for
/// "login.example.com", never "com", "co.uk" or "github.io").
pub fn rp_id_ok(rp: &str, host: &str) -> bool {
    if rp == host {
        return true;
    }
    let Some(under) = host.strip_suffix(rp) else { return false };
    if rp.is_empty() || rp.starts_with('.') || !under.ends_with('.') {
        return false;
    }
    psl::suffix_str(rp).is_some_and(|s| s != rp)
}

// --------------------------------------------------------------- requests

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Op {
    Create,
    Get,
    /// PublicKeyCredential.isUserVerifyingPlatformAuthenticatorAvailable().
    Available,
    /// The page aborted its request (an AbortSignal).
    Cancel,
}

/// Whether the site wants the user verified (a password, Touch ID), or
/// only present (they clicked Continue).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Verify {
    Required,
    Preferred,
    Discouraged,
}

#[derive(Debug, Clone, PartialEq)]
pub struct User {
    pub id: Vec<u8>,
    pub name: String,
    pub display_name: String,
}

/// A page's request, checked against its origin.
#[derive(Debug, Clone)]
pub struct Request {
    pub op: Op,
    /// The page's own name for it (a Cancel names the request it ends).
    pub page_id: String,
    pub origin: String,
    pub rp_id: String,
    pub rp_name: String,
    /// Create: the account the passkey is for.
    pub user: Option<User>,
    pub challenge: Vec<u8>,
    /// Create: passkeys the account has already (excludeCredentials); get:
    /// the passkeys the site accepts (allowCredentials; empty for any).
    pub listed: Vec<Vec<u8>>,
    pub verify: Verify,
    /// The site asked for the credProps extension.
    pub cred_props: bool,
}

/// An error for the page: a DOMException's name ("TypeError" is thrown as
/// a TypeError) and message.
#[derive(Debug, Clone, PartialEq)]
pub struct Fail {
    pub name: &'static str,
    pub message: String,
}

impl Fail {
    pub fn new(name: &'static str, message: impl Into<String>) -> Fail {
        Fail { name, message: message.into() }
    }
    /// The user said no, or there was nothing to say yes to: WebAuthn
    /// tells the site no more than that.
    pub fn not_allowed() -> Fail {
        Fail::new("NotAllowedError", "The operation either timed out or was not allowed.")
    }
    pub fn json(&self) -> String {
        json!({ "error": self.name, "message": self.message }).to_string()
    }
}

fn text(v: &Value) -> String {
    v.as_str().unwrap_or("").chars().take(256).collect()
}

fn binary(v: &Value) -> Option<Vec<u8>> {
    unb64(v.as_str()?)
}

fn listed(v: &Value) -> Vec<Vec<u8>> {
    let all = v.as_array().map(|a| a.as_slice()).unwrap_or_default();
    all.iter().filter(|c| c["type"].as_str().unwrap_or("public-key") == "public-key").filter_map(|c| binary(&c["id"])).collect()
}

fn verify(v: &Value) -> Verify {
    match v.as_str() {
        Some("required") => Verify::Required,
        Some("discouraged") => Verify::Discouraged,
        _ => Verify::Preferred,
    }
}

/// Reads a request from the bridge (`json`), sent by a top frame of
/// `origin` (the platform made sure of that).
pub fn parse(json: &str, origin: &str) -> Result<Request, Fail> {
    let m: Value = serde_json::from_str(json).map_err(|_| Fail::new("NotSupportedError", "Kalpa Browser couldn't read this request."))?;
    let op = match m["op"].as_str() {
        Some("create") => Op::Create,
        Some("get") => Op::Get,
        Some("available") => Op::Available,
        Some("cancel") => Op::Cancel,
        _ => return Err(Fail::new("NotSupportedError", "Kalpa Browser doesn't know this request.")),
    };
    let mut r = Request {
        op,
        page_id: text(&m[if op == Op::Cancel { "target" } else { "id" }]),
        origin: origin.to_string(),
        rp_id: String::new(),
        rp_name: String::new(),
        user: None,
        challenge: Vec::new(),
        listed: Vec::new(),
        verify: Verify::Preferred,
        cred_props: false,
    };
    if matches!(op, Op::Available | Op::Cancel) {
        return Ok(r);
    }
    let host = secure_host(origin).ok_or_else(|| Fail::new("SecurityError", "Passkeys work only on secure (https) pages."))?;
    let o = &m["options"];
    r.challenge = binary(&o["challenge"]).ok_or_else(|| Fail::new("TypeError", "The challenge is missing."))?;
    if op == Op::Create {
        let rp = &o["rp"];
        r.rp_id = rp["id"].as_str().map(str::to_ascii_lowercase).unwrap_or_else(|| host.clone());
        r.rp_name = text(&rp["name"]);
        let u = &o["user"];
        let id = binary(&u["id"]).filter(|id| (1..=64).contains(&id.len())).ok_or_else(|| Fail::new("TypeError", "user.id must be 1 to 64 bytes."))?;
        r.user = Some(User { id, name: text(&u["name"]), display_name: text(&u["displayName"]) });
        if let Some(params) = o["pubKeyCredParams"].as_array().filter(|p| !p.is_empty()) {
            if !params.iter().any(|p| p["type"] == "public-key" && p["alg"].as_i64() == Some(ES256)) {
                return Err(Fail::new("NotSupportedError", "Kalpa Browser's passkeys are ES256 keys, which this site doesn't take."));
            }
        }
        r.listed = listed(&o["excludeCredentials"]);
        let sel = &o["authenticatorSelection"];
        if sel["authenticatorAttachment"] == "cross-platform" {
            return Err(Fail::new("NotAllowedError", "Kalpa Browser can't use security keys or phones yet."));
        }
        r.verify = verify(&sel["userVerification"]);
        r.cred_props = o["extensions"]["credProps"] == true;
    } else {
        r.rp_id = o["rpId"].as_str().map(str::to_ascii_lowercase).unwrap_or_else(|| host.clone());
        r.listed = listed(&o["allowCredentials"]);
        r.verify = verify(&o["userVerification"]);
    }
    if !rp_id_ok(&r.rp_id, &host) {
        return Err(Fail::new("SecurityError", format!("“{}” isn't a domain this page may use.", r.rp_id)));
    }
    Ok(r)
}

// -------------------------------------------------------------- the store

/// A passkey: a P-256 key for one account on one site.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Passkey {
    /// The credential id (base64url).
    pub id: String,
    pub rp_id: String,
    #[serde(default)]
    pub rp_name: String,
    /// The site's id for the account, the user handle (base64url).
    pub user_id: String,
    #[serde(default)]
    pub user_name: String,
    #[serde(default)]
    pub display_name: String,
    /// The private key, a P-256 scalar (base64url).
    key: String,
    #[serde(default)]
    pub created: i64,
    #[serde(default)]
    pub last_used: i64,
}

impl Passkey {
    /// The account as the sheet shows it.
    pub fn account(&self) -> String {
        account(&self.user_name, &self.display_name)
    }
}

fn account(name: &str, display: &str) -> String {
    match (name.trim(), display.trim()) {
        ("", "") => "Unnamed account".into(),
        ("", d) => d.into(),
        (n, _) => n.into(),
    }
}

/// The passkeys, in passkeys.json in the profile, which only the user can
/// read (ADR-0028: not yet encrypted at rest).
pub struct Store {
    path: PathBuf,
    pub keys: Vec<Passkey>,
}

impl Store {
    pub fn open(dir: &Path) -> Store {
        let path = dir.join("passkeys.json");
        let keys = std::fs::read(&path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        Store { path, keys }
    }

    pub fn save(&self) {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        let Ok(bytes) = serde_json::to_vec_pretty(&self.keys) else { return };
        if let Some(d) = self.path.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let tmp = self.path.with_extension("tmp");
        let _ = std::fs::remove_file(&tmp);
        let written = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&tmp).and_then(|mut f| f.write_all(&bytes).and_then(|_| f.sync_all()));
        if written.is_ok() {
            let _ = std::fs::rename(&tmp, &self.path);
        }
    }

    /// The site's passkeys, of those it accepts (`allow`, empty for any).
    pub fn matching(&self, rp_id: &str, allow: &[Vec<u8>]) -> Vec<String> {
        let allow: Vec<String> = allow.iter().map(|a| b64(a)).collect();
        self.keys.iter().filter(|k| k.rp_id == rp_id && (allow.is_empty() || allow.contains(&k.id))).map(|k| k.id.clone()).collect()
    }

    /// How many passkeys are for `host`'s site: for it, or a domain it is
    /// under.
    pub fn count_for(&self, host: &str) -> usize {
        self.keys.iter().filter(|k| host == k.rp_id || host.strip_suffix(k.rp_id.as_str()).is_some_and(|sub| sub.ends_with('.'))).count()
    }

    pub fn get(&self, id: &str) -> Option<&Passkey> {
        self.keys.iter().find(|k| k.id == id)
    }

    pub fn remove(&mut self, id: &str) -> bool {
        let before = self.keys.len();
        self.keys.retain(|k| k.id != id);
        before != self.keys.len()
    }
}

// ------------------------------------------------------------ the prompt

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PromptKind {
    /// Save a new passkey for `accounts[0]`.
    Create,
    /// Sign in with one of `accounts`.
    Get,
    /// The site asked for a passkey the browser doesn't have.
    NoPasskey,
    /// The site would make a passkey for an account that has one here
    /// already (excludeCredentials).
    Exists,
}

/// What the platform's sheet asks the user.
#[derive(Debug, Clone, PartialEq)]
pub struct Prompt {
    pub kind: PromptKind,
    pub rp_id: String,
    pub accounts: Vec<String>,
    /// Verify the user (their password, Touch ID) before answering.
    pub verify: bool,
    /// The user may use a passkey on their phone instead (hybrid.rs).
    pub phone: bool,
}

impl Prompt {
    /// The sheet's heading, message, and buttons (no cancel button: "").
    pub fn words(&self) -> (String, String, &'static str, &'static str) {
        let rp = &self.rp_id;
        match self.kind {
            PromptKind::Create => (
                format!("Save a passkey for {rp}?"),
                format!("You'll sign in to {rp} as “{}” with this passkey, kept in Kalpa Browser on this computer.", self.accounts.first().map(String::as_str).unwrap_or("")),
                "Continue",
                "Cancel",
            ),
            PromptKind::Get if self.accounts.len() == 1 => (format!("Sign in to {rp}?"), format!("You'll sign in as “{}” with your passkey.", self.accounts[0]), "Continue", "Cancel"),
            PromptKind::Get => (format!("Sign in to {rp}?"), "Choose the account to sign in with your passkey.".into(), "Continue", "Cancel"),
            PromptKind::NoPasskey if self.phone => (
                format!("No passkey for {rp} on this computer"),
                format!("If your passkey for {rp} is on your phone or tablet, you can sign in with it from there."),
                "Use a Phone",
                "Cancel",
            ),
            PromptKind::NoPasskey => (format!("No passkey for {rp}"), format!("Kalpa Browser has no passkey for {rp} on this computer. Passkeys on phones and security keys aren't supported here yet."), "OK", ""),
            PromptKind::Exists => (format!("You have a passkey for {rp}"), format!("“{}” already has a passkey for {rp} in Kalpa Browser.", self.accounts.first().map(String::as_str).unwrap_or("")), "OK", ""),
        }
    }
}

impl Prompt {
    /// The prompt's button for using a phone instead, if it has one besides
    /// its first (a NoPasskey prompt's first button is the phone).
    pub fn phone_button(&self) -> Option<&'static str> {
        (self.phone && matches!(self.kind, PromptKind::Create | PromptKind::Get)).then_some("Use a Phone")
    }

    /// The heading and message of the sheet with the QR code.
    pub fn phone_words(&self) -> (String, String) {
        let rp = &self.rp_id;
        let heading = match self.kind {
            PromptKind::Create => format!("Save a passkey for {rp} on your phone"),
            _ => format!("Sign in to {rp} with your phone"),
        };
        (heading, "Scan this code with your phone's camera, then follow the steps on your phone. Keep it close to this computer, with Bluetooth on.".into())
    }
}

/// The user's answer to a prompt.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Answer {
    /// They went ahead (Continue), and were verified if the prompt asked.
    pub ok: bool,
    /// Which of the prompt's accounts.
    pub account: usize,
    pub verified: bool,
    /// They chose to use their phone (Prompt::phone).
    pub phone: bool,
}

/// The prompt for a create or get request, given the passkeys the store
/// has for it (`matches`, ids; for create, the ones it lists as existing).
pub fn prompt_for(r: &Request, store: &Store, verify: bool, phone: bool) -> (Prompt, Vec<String>) {
    let (kind, accounts, matches) = match r.op {
        Op::Create => {
            let user = r.user.as_ref();
            let name = user.map(|u| account(&u.name, &u.display_name)).unwrap_or_default();
            let exists = !r.listed.is_empty() && !store.matching(&r.rp_id, &r.listed).is_empty();
            (if exists { PromptKind::Exists } else { PromptKind::Create }, vec![name], Vec::new())
        }
        _ => {
            let m = store.matching(&r.rp_id, &r.listed);
            let names: Vec<String> = m.iter().filter_map(|id| store.get(id)).map(Passkey::account).collect();
            (if m.is_empty() { PromptKind::NoPasskey } else { PromptKind::Get }, names, m)
        }
    };
    let verify = verify && matches!(kind, PromptKind::Create | PromptKind::Get);
    let phone = phone && kind != PromptKind::Exists;
    (Prompt { kind, rp_id: r.rp_id.clone(), accounts, verify, phone }, matches)
}

// ------------------------------------------------------- the authenticator

/// clientDataJSON, as WebAuthn serializes it: in this order, for the
/// "limited verification" sites do.
pub(crate) fn client_data(kind: &str, r: &Request) -> String {
    format!(r#"{{"type":"{kind}","challenge":"{}","origin":{},"crossOrigin":false}}"#, b64(&r.challenge), Value::from(r.origin.as_str()))
}

fn auth_data(rp_id: &str, flags: u8) -> Vec<u8> {
    let mut a = Sha256::digest(rp_id.as_bytes()).to_vec();
    a.push(flags);
    // The signature counter: always 0, as for synced passkeys.
    a.extend_from_slice(&0u32.to_be_bytes());
    a
}

/// The public key as a COSE_Key (EC2, ES256, P-256), keys in CTAP2 order.
fn cose_key(key: &SigningKey) -> Vec<u8> {
    let point = key.verifying_key().to_encoded_point(false);
    let (x, y) = (point.x().map(|x| &x[..]).unwrap_or_default(), point.y().map(|y| &y[..]).unwrap_or_default());
    let mut out = Vec::new();
    cbor::map(&mut out, 5);
    cbor::int(&mut out, 1);
    cbor::int(&mut out, 2);
    cbor::int(&mut out, 3);
    cbor::int(&mut out, ES256);
    cbor::int(&mut out, -1);
    cbor::int(&mut out, 1);
    cbor::int(&mut out, -2);
    cbor::bytes(&mut out, x);
    cbor::int(&mut out, -3);
    cbor::bytes(&mut out, y);
    out
}

fn flags(verified: bool) -> u8 {
    FLAG_UP | if verified { FLAG_UV } else { 0 }
}

/// A new passkey for a create request, saved in `store`: the page's
/// answer (JSON).
pub fn register(r: &Request, store: &mut Store, verified: bool) -> String {
    let Some(user) = r.user.as_ref() else { return Fail::not_allowed().json() };
    let key = SigningKey::random(&mut OsRng);
    let mut id = [0u8; 16];
    OsRng.fill_bytes(&mut id);

    let mut auth = auth_data(&r.rp_id, flags(verified) | FLAG_AT);
    auth.extend_from_slice(&AAGUID);
    auth.extend_from_slice(&(id.len() as u16).to_be_bytes());
    auth.extend_from_slice(&id);
    auth.extend_from_slice(&cose_key(&key));

    let mut att = Vec::new();
    cbor::map(&mut att, 3);
    cbor::text(&mut att, "fmt");
    cbor::text(&mut att, "none");
    cbor::text(&mut att, "attStmt");
    cbor::map(&mut att, 0);
    cbor::text(&mut att, "authData");
    cbor::bytes(&mut att, &auth);

    let spki = p256::PublicKey::from(key.verifying_key()).to_public_key_der().map(|d| d.as_bytes().to_vec()).unwrap_or_default();
    // A new passkey for an account replaces the one it had.
    let user_id = b64(&user.id);
    store.keys.retain(|k| !(k.rp_id == r.rp_id && k.user_id == user_id));
    let now = crate::profile::now();
    store.keys.push(Passkey {
        id: b64(&id),
        rp_id: r.rp_id.clone(),
        rp_name: r.rp_name.clone(),
        user_id,
        user_name: user.name.clone(),
        display_name: user.display_name.clone(),
        key: b64(&key.to_bytes()),
        created: now,
        last_used: now,
    });
    store.save();

    let client = client_data("webauthn.create", r);
    let extensions = if r.cred_props { json!({ "credProps": { "rk": true } }) } else { json!({}) };
    json!({ "ok": {
        "id": b64(&id),
        "rawId": b64(&id),
        "type": "public-key",
        "authenticatorAttachment": "platform",
        "response": {
            "clientDataJSON": b64(client.as_bytes()),
            "attestationObject": b64(&att),
            "authenticatorData": b64(&auth),
            "transports": ["internal"],
            "publicKey": b64(&spki),
            "publicKeyAlgorithm": ES256,
        },
        "clientExtensionResults": extensions,
    }})
    .to_string()
}

/// A get request answered with passkey `id`: the page's answer (JSON).
pub fn sign(r: &Request, store: &mut Store, id: &str, verified: bool) -> String {
    let Some(k) = store.keys.iter_mut().find(|k| k.id == id && k.rp_id == r.rp_id) else { return Fail::not_allowed().json() };
    let Some(key) = unb64(&k.key).and_then(|b| SigningKey::from_slice(&b).ok()) else { return Fail::not_allowed().json() };
    let auth = auth_data(&r.rp_id, flags(verified));
    let client = client_data("webauthn.get", r);
    let mut signed = auth.clone();
    signed.extend_from_slice(&Sha256::digest(client.as_bytes()));
    let sig: Signature = key.sign(&signed);
    k.last_used = crate::profile::now();
    let answer = json!({ "ok": {
        "id": k.id,
        "rawId": k.id,
        "type": "public-key",
        "authenticatorAttachment": "platform",
        "response": {
            "clientDataJSON": b64(client.as_bytes()),
            "authenticatorData": b64(&auth),
            "signature": b64(sig.to_der().as_bytes()),
            "userHandle": k.user_id,
        },
        "clientExtensionResults": {},
    }})
    .to_string();
    store.save();
    answer
}

#[cfg(test)]
mod tests {
    use super::*;
    use p256::ecdsa::{signature::Verifier, DerSignature, VerifyingKey};
    use p256::pkcs8::DecodePublicKey;

    #[test]
    fn base64url_both_ways() {
        for n in 0..40u8 {
            let data: Vec<u8> = (0..n).map(|i| i.wrapping_mul(37).wrapping_add(n)).collect();
            assert_eq!(unb64(&b64(&data)).unwrap(), data);
        }
        assert_eq!(b64(b"\xfb\xff"), "-_8");
        assert_eq!(unb64("-_8=").unwrap(), b"\xfb\xff");
        assert_eq!(unb64("+/8").unwrap(), b"\xfb\xff");
        assert!(unb64("a").is_none());
        assert!(unb64("ab$d").is_none());
    }

    #[test]
    fn origins_and_rp_ids() {
        assert_eq!(origin_of("https://Login.Example.com/a?b#c").unwrap(), "https://login.example.com");
        assert_eq!(origin_of("https://example.com:443/").unwrap(), "https://example.com");
        assert_eq!(origin_of("https://example.com:8443").unwrap(), "https://example.com:8443");
        assert_eq!(origin_of("http://localhost:8000/x").unwrap(), "http://localhost:8000");
        assert_eq!(origin_of("https://user:pw@example.com/").unwrap(), "https://example.com");

        assert_eq!(secure_host("https://login.example.com").unwrap(), "login.example.com");
        assert_eq!(secure_host("http://localhost:8000").unwrap(), "localhost");
        assert!(secure_host("http://example.com").is_none());
        assert!(secure_host("https://127.0.0.1").is_none());
        assert!(secure_host("https://[::1]:443").is_none());
        assert!(secure_host("kalpa://settings").is_none());
        assert!(secure_host("null").is_none());

        assert!(rp_id_ok("login.example.com", "login.example.com"));
        assert!(rp_id_ok("example.com", "login.example.com"));
        assert!(rp_id_ok("example.co.uk", "www.example.co.uk"));
        assert!(!rp_id_ok("com", "example.com"));
        assert!(!rp_id_ok("co.uk", "example.co.uk"));
        assert!(!rp_id_ok("github.io", "someone.github.io"));
        assert!(!rp_id_ok("other.com", "example.com"));
        assert!(!rp_id_ok("ample.com", "example.com"));
        assert!(!rp_id_ok("login.example.com", "example.com"));
        assert!(!rp_id_ok("", "example.com"));
    }

    fn create_json(rp: Option<&str>, user: &[u8]) -> String {
        json!({ "op": "create", "id": "r1", "options": {
            "challenge": b64(b"0123456789abcdef"),
            "rp": { "id": rp, "name": "Example" },
            "user": { "id": b64(user), "name": "ada@example.com", "displayName": "Ada" },
            "pubKeyCredParams": [{ "type": "public-key", "alg": -8 }, { "type": "public-key", "alg": -7 }],
            "authenticatorSelection": { "userVerification": "required", "residentKey": "required" },
            "extensions": { "credProps": true },
        }})
        .to_string()
    }

    #[test]
    fn requests_are_checked_against_the_page() {
        let r = parse(&create_json(None, b"u1"), "https://login.example.com").unwrap();
        assert_eq!((r.op, r.rp_id.as_str(), r.verify, r.cred_props), (Op::Create, "login.example.com", Verify::Required, true));
        assert_eq!(r.user.as_ref().unwrap().id, b"u1");
        assert!(parse(&create_json(Some("example.com"), b"u1"), "https://login.example.com").is_ok());
        let e = |j: &str, o: &str| parse(j, o).unwrap_err().name;
        assert_eq!(e(&create_json(Some("other.com"), b"u1"), "https://example.com"), "SecurityError");
        assert_eq!(e(&create_json(Some("github.io"), b"u1"), "https://someone.github.io"), "SecurityError");
        assert_eq!(e(&create_json(None, b"u1"), "http://example.com"), "SecurityError");
        assert_eq!(e(&create_json(None, &[0; 65]), "https://example.com"), "TypeError");
        assert_eq!(e(&create_json(None, b""), "https://example.com"), "TypeError");
        let rsa_only = create_json(None, b"u1").replace("-7", "-257");
        assert_eq!(e(&rsa_only, "https://example.com"), "NotSupportedError");
        assert_eq!(e("{}", "https://example.com"), "NotSupportedError");
        let no_challenge = json!({ "op": "get", "options": {} }).to_string();
        assert_eq!(e(&no_challenge, "https://example.com"), "TypeError");
        assert_eq!(parse(r#"{"op":"available"}"#, "null").unwrap().op, Op::Available);
    }

    fn get_json(rp: Option<&str>, allow: &[&str]) -> String {
        let allow: Vec<Value> = allow.iter().map(|id| json!({ "type": "public-key", "id": id })).collect();
        json!({ "op": "get", "id": "r2", "options": { "challenge": b64(b"fedcba9876543210"), "rpId": rp, "allowCredentials": allow, "userVerification": "preferred" } }).to_string()
    }

    fn bytes(v: &Value) -> Vec<u8> {
        unb64(v.as_str().unwrap()).unwrap()
    }

    fn cbor_map(data: &[u8]) -> Vec<(ciborium::Value, ciborium::Value)> {
        let v: ciborium::Value = ciborium::from_reader(data).unwrap();
        v.into_map().unwrap()
    }

    fn field<'a>(m: &'a [(ciborium::Value, ciborium::Value)], key: ciborium::Value) -> &'a ciborium::Value {
        &m.iter().find(|(k, _)| *k == key).unwrap().1
    }

    #[test]
    fn a_passkey_made_and_used_checks_out() {
        let dir = std::env::temp_dir().join(format!("kalpa-passkeys-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut store = Store::open(&dir);
        let origin = "https://login.example.com";

        // Made: what a site checks when it registers the passkey.
        let r = parse(&create_json(Some("example.com"), b"u1"), origin).unwrap();
        let (p, _) = prompt_for(&r, &store, true, false);
        assert_eq!((p.kind, p.accounts.clone(), p.verify), (PromptKind::Create, vec!["ada@example.com".to_string()], true));
        let made: Value = serde_json::from_str(&register(&r, &mut store, true)).unwrap();
        let c = &made["ok"];
        assert_eq!((c["type"].as_str(), c["authenticatorAttachment"].as_str()), (Some("public-key"), Some("platform")));
        assert_eq!(c["clientExtensionResults"]["credProps"]["rk"], true);
        let client: Value = serde_json::from_slice(&bytes(&c["response"]["clientDataJSON"])).unwrap();
        assert_eq!(client, json!({ "type": "webauthn.create", "challenge": b64(b"0123456789abcdef"), "origin": origin, "crossOrigin": false }));

        let att = cbor_map(&bytes(&c["response"]["attestationObject"]));
        assert_eq!(att.iter().map(|(k, _)| k.as_text().unwrap()).collect::<Vec<_>>(), ["fmt", "attStmt", "authData"]);
        assert_eq!(field(&att, "fmt".into()).as_text(), Some("none"));
        assert!(field(&att, "attStmt".into()).as_map().unwrap().is_empty());
        let auth = field(&att, "authData".into()).as_bytes().unwrap().clone();
        assert_eq!(auth, bytes(&c["response"]["authenticatorData"]));
        assert_eq!(&auth[..32], &Sha256::digest(b"example.com")[..]);
        assert_eq!(auth[32], FLAG_UP | FLAG_UV | FLAG_AT);
        assert_eq!(&auth[33..37], &[0, 0, 0, 0]);
        assert_eq!(&auth[37..53], &AAGUID);
        let id_len = u16::from_be_bytes([auth[53], auth[54]]) as usize;
        let id = &auth[55..55 + id_len];
        assert_eq!(id, bytes(&c["rawId"]).as_slice());
        let cose = cbor_map(&auth[55 + id_len..]);
        let int = |i: i64| ciborium::Value::Integer(i.into());
        assert_eq!(field(&cose, int(1)), &int(2));
        assert_eq!(field(&cose, int(3)), &int(-7));
        assert_eq!(field(&cose, int(-1)), &int(1));
        let x = field(&cose, int(-2)).as_bytes().unwrap().clone();
        let y = field(&cose, int(-3)).as_bytes().unwrap().clone();
        // The COSE key and the SPKI the page also gets are the same key.
        let spki = VerifyingKey::from_public_key_der(&bytes(&c["response"]["publicKey"])).unwrap();
        let point = spki.to_encoded_point(false);
        assert_eq!((point.x().unwrap().to_vec(), point.y().unwrap().to_vec()), (x, y));

        // Kept, readable only by the user.
        assert_eq!(Store::open(&dir).keys.len(), 1);
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(dir.join("passkeys.json")).unwrap().permissions().mode() & 0o777, 0o600);

        // Used: what a site checks when the user signs in.
        let r = parse(&get_json(Some("example.com"), &[]), origin).unwrap();
        let (p, matches) = prompt_for(&r, &store, true, false);
        assert_eq!((p.kind, p.accounts.len(), matches.len()), (PromptKind::Get, 1, 1));
        let got: Value = serde_json::from_str(&sign(&r, &mut store, &matches[0], true)).unwrap();
        let a = &got["ok"];
        assert_eq!(a["id"], c["id"]);
        assert_eq!(bytes(&a["response"]["userHandle"]), b"u1");
        let client_json = bytes(&a["response"]["clientDataJSON"]);
        let client: Value = serde_json::from_slice(&client_json).unwrap();
        assert_eq!((client["type"].as_str(), client["origin"].as_str()), (Some("webauthn.get"), Some(origin)));
        let auth = bytes(&a["response"]["authenticatorData"]);
        assert_eq!((auth.len(), auth[32]), (37, FLAG_UP | FLAG_UV));
        let mut signed = auth.clone();
        signed.extend_from_slice(&Sha256::digest(&client_json));
        let sig = DerSignature::from_bytes(&bytes(&a["response"]["signature"])).unwrap();
        spki.verify(&signed, &sig).expect("the signature checks out with the registered key");

        // Another site, or a passkey the site doesn't list, finds nothing.
        let other = parse(&get_json(None, &[]), "https://example.org").unwrap();
        assert_eq!(prompt_for(&other, &store, true, false).0.kind, PromptKind::NoPasskey);
        let unlisted = parse(&get_json(Some("example.com"), &[&b64(b"another")]), origin).unwrap();
        assert_eq!(prompt_for(&unlisted, &store, true, false).0.kind, PromptKind::NoPasskey);
        assert!(sign(&other, &mut store, &matches[0], true).contains("NotAllowedError"));

        // The site lists the account's passkey as one it has: no second one.
        let again = create_json(Some("example.com"), b"u1").replace(r#""extensions""#, &format!(r#""excludeCredentials":[{{"type":"public-key","id":"{}"}}],"extensions""#, c["id"].as_str().unwrap()));
        let r = parse(&again, origin).unwrap();
        assert_eq!(prompt_for(&r, &store, true, false).0.kind, PromptKind::Exists);
        // Not listed: the account's new passkey replaces the old one.
        let r = parse(&create_json(Some("example.com"), b"u1"), origin).unwrap();
        register(&r, &mut store, false);
        assert_eq!(store.keys.len(), 1);
        assert_ne!(store.keys[0].id, c["id"].as_str().unwrap());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
