//! Passkeys on a phone (ADR-0028): the hybrid transport of CTAP 2.2
//! (§11.5, "caBLE v2"), spoken as Chromium speaks it.
//!
//! The browser shows a QR code holding a public key and a secret. The phone
//! scans it, opens a tunnel on its relay (Google's or Apple's), and sends a
//! Bluetooth advert that only the secret decrypts: it says which tunnel, and
//! proves the phone is near. The browser joins the tunnel, the two run a
//! Noise handshake keyed by the secret, and the browser sends the page's
//! request as a CTAP2 command. The phone asks its user (Face ID) and answers.
//!
//! The platform finds the advert (Bluetooth) and carries the messages (a
//! WebSocket, `Tunnel`). This is everything else: the QR code, the advert,
//! the handshake, the messages, and the page's answer.

use crate::passkeys::{b64, client_data, Fail, Op, Request, Verify, ES256, FLAG_AT};
use aes::cipher::{BlockDecrypt, KeyInit};
use aes_gcm::aead::{Aead, Payload};
use aes_gcm::{Aes256Gcm, Nonce};
use ciborium::Value as Cbor;
use hkdf::Hkdf;
use hmac::{Hmac, Mac};
use p256::ecdh::diffie_hellman;
use p256::elliptic_curve::sec1::ToEncodedPoint;
use p256::pkcs8::EncodePublicKey;
use p256::{PublicKey, SecretKey};
use rand_core::{OsRng, RngCore};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::time::{SystemTime, UNIX_EPOCH};

/// The relays a phone may use, by the number its advert gives.
const DOMAINS: [&str; 2] = ["cable.ua5v.com", "cable.auth.com"];
/// The 16-bit Bluetooth service ids a phone's advert comes under: FIDO's,
/// and Google's older one.
pub const SERVICE_UUIDS: [&str; 2] = ["FFF9", "FDE2"];
/// The WebSocket subprotocol the relays speak.
pub const PROTOCOL: &str = "fido.cable";

// HKDF "purposes" (CTAP 2.2 §11.5.1.1), as 32-bit little-endian infos.
const EID_KEY: u32 = 1;
const TUNNEL_ID: u32 = 2;
const PSK: u32 = 3;

// The tunnel's messages, after the handshake: their first byte.
const MSG_SHUTDOWN: u8 = 0;
const MSG_CTAP: u8 = 1;
const MSG_UPDATE: u8 = 2;

const CTAP_MAKE_CREDENTIAL: u8 = 0x01;
const CTAP_GET_ASSERTION: u8 = 0x02;

fn derive<const N: usize>(secret: &[u8], salt: &[u8], purpose: u32) -> [u8; N] {
    let mut out = [0u8; N];
    Hkdf::<Sha256>::new(Some(salt), secret).expand(&purpose.to_le_bytes(), &mut out).expect("HKDF output fits");
    out
}

/// A relay's domain from its number: two assigned ones, then hashed names.
pub fn domain(n: u16) -> Option<String> {
    if n < 256 {
        return DOMAINS.get(n as usize).map(|d| d.to_string());
    }
    let mut seed = b"caBLEv2 tunnel server domain".to_vec();
    seed.extend_from_slice(&n.to_le_bytes());
    seed.push(0);
    let digest = Sha256::digest(&seed);
    let mut v = u64::from_le_bytes(digest[..8].try_into().expect("8 bytes"));
    let tld = ["com", "org", "net", "info"][(v & 3) as usize];
    v >>= 2;
    let mut name = String::from("cable.");
    while v != 0 {
        name.push(b"abcdefghijklmnopqrstuvwxyz234567"[(v & 31) as usize] as char);
        v >>= 5;
    }
    Some(format!("{name}.{tld}"))
}

/// Bytes as decimal digits, for a QR code's numeric mode: every 7 bytes
/// (little-endian) as 17 digits, a shorter tail as fewer.
pub fn digits(data: &[u8]) -> String {
    const WIDTHS: [usize; 8] = [0, 3, 5, 8, 10, 13, 15, 17];
    let mut out = String::new();
    for chunk in data.chunks(7) {
        let mut b = [0u8; 8];
        b[..chunk.len()].copy_from_slice(chunk);
        out.push_str(&format!("{:0w$}", u64::from_le_bytes(b), w = WIDTHS[chunk.len()]));
    }
    out
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02X}")).collect()
}

fn to_cbor(v: &Cbor) -> Vec<u8> {
    let mut out = Vec::new();
    ciborium::into_writer(v, &mut out).expect("CBOR into memory");
    out
}

fn int(i: i64) -> Cbor {
    Cbor::Integer(i.into())
}

fn text(s: &str) -> Cbor {
    Cbor::Text(s.to_string())
}

fn bytes(b: &[u8]) -> Cbor {
    Cbor::Bytes(b.to_vec())
}

fn field(map: &[(Cbor, Cbor)], key: &Cbor) -> Option<Cbor> {
    map.iter().find(|(k, _)| k == key).map(|(_, v)| v.clone())
}

// ------------------------------------------------------------- the advert

/// The advert: an AES block (the decrypted "EID": a zero byte, a nonce, the
/// tunnel's routing id, the relay's number) and 4 bytes of its HMAC.
fn decrypt_advert(key: &[u8; 64], advert: &[u8]) -> Option<[u8; 16]> {
    if advert.len() != 20 {
        return None;
    }
    let mut mac = <Hmac<Sha256> as Mac>::new_from_slice(&key[32..]).expect("any key length");
    mac.update(&advert[..16]);
    if mac.verify_truncated_left(&advert[16..]).is_err() {
        return None;
    }
    let mut block = aes::Block::from(<[u8; 16]>::try_from(&advert[..16]).expect("16 bytes"));
    aes::Aes256::new_from_slice(&key[..32]).expect("32-byte key").decrypt_block(&mut block);
    let mut eid = [0u8; 16];
    eid.copy_from_slice(&block);
    let relay = u16::from_le_bytes([eid[14], eid[15]]);
    (eid[0] == 0 && (relay < DOMAINS.len() as u16 || relay >= 256)).then_some(eid)
}

/// The phone, found by its advert: where its tunnel is.
#[derive(Debug, Clone, PartialEq)]
pub struct Found {
    eid: [u8; 16],
    pub domain: String,
    routing_id: [u8; 3],
}

// ------------------------------------------------------------- handshake

/// Noise's symmetric state, as Chromium keeps it (its handshake nonce is a
/// big-endian counter at the front).
struct Noise {
    ck: [u8; 32],
    h: [u8; 32],
    k: [u8; 32],
    n: u32,
}

impl Noise {
    fn new(name: &str) -> Noise {
        let mut ck = [0u8; 32];
        ck[..name.len()].copy_from_slice(name.as_bytes());
        Noise { ck, h: ck, k: [0; 32], n: 0 }
    }

    fn mix_hash(&mut self, data: &[u8]) {
        let mut s = Sha256::new();
        s.update(self.h);
        s.update(data);
        self.h = s.finalize().into();
    }

    fn hkdf<const N: usize>(&self, ikm: &[u8]) -> [u8; N] {
        let mut out = [0u8; N];
        Hkdf::<Sha256>::new(Some(&self.ck), ikm).expand(&[], &mut out).expect("HKDF output fits");
        out
    }

    fn mix_key(&mut self, ikm: &[u8]) {
        let o: [u8; 64] = self.hkdf(ikm);
        self.ck.copy_from_slice(&o[..32]);
        self.k.copy_from_slice(&o[32..]);
        self.n = 0;
    }

    fn mix_key_and_hash(&mut self, ikm: &[u8]) {
        let o: [u8; 96] = self.hkdf(ikm);
        self.ck.copy_from_slice(&o[..32]);
        self.mix_hash(&o[32..64]);
        self.k.copy_from_slice(&o[64..]);
        self.n = 0;
    }

    fn nonce(&mut self) -> [u8; 12] {
        let mut n = [0u8; 12];
        n[..4].copy_from_slice(&self.n.to_be_bytes());
        self.n += 1;
        n
    }

    fn encrypt_and_hash(&mut self, plain: &[u8]) -> Vec<u8> {
        let nonce = self.nonce();
        let aead = Aes256Gcm::new_from_slice(&self.k).expect("32-byte key");
        let c = aead.encrypt(&Nonce::from(nonce), Payload { msg: plain, aad: &self.h }).expect("AES-GCM seals");
        self.mix_hash(&c);
        c
    }

    fn decrypt_and_hash(&mut self, c: &[u8]) -> Option<Vec<u8>> {
        let nonce = self.nonce();
        let aead = Aes256Gcm::new_from_slice(&self.k).expect("32-byte key");
        let p = aead.decrypt(&Nonce::from(nonce), Payload { msg: c, aad: &self.h }).ok()?;
        self.mix_hash(c);
        Some(p)
    }

    /// The two traffic keys: the initiator writes with the first.
    fn split(&self) -> ([u8; 32], [u8; 32]) {
        let o: [u8; 64] = self.hkdf(&[]);
        (o[..32].try_into().expect("32"), o[32..].try_into().expect("32"))
    }
}

const NOISE_KN: &str = "Noise_KNpsk0_P256_AESGCM_SHA256";

fn point(key: &PublicKey) -> Vec<u8> {
    key.to_encoded_point(false).as_bytes().to_vec()
}

/// The tunnel's messages after the handshake: AES-256-GCM, a big-endian
/// counter at the end of the nonce, padded to 32 bytes (the last byte
/// counts the zeros before it).
struct Crypter {
    read: [u8; 32],
    write: [u8; 32],
    reads: u32,
    writes: u32,
}

fn counter_nonce(n: u32) -> [u8; 12] {
    let mut x = [0u8; 12];
    x[8..].copy_from_slice(&n.to_be_bytes());
    x
}

impl Crypter {
    fn encrypt(&mut self, msg: &[u8]) -> Vec<u8> {
        let size = (msg.len() + 1 + 31) & !31;
        let mut padded = msg.to_vec();
        padded.resize(size, 0);
        padded[size - 1] = (size - msg.len() - 1) as u8;
        let nonce = counter_nonce(self.writes);
        self.writes += 1;
        Aes256Gcm::new_from_slice(&self.write).expect("32-byte key").encrypt(&Nonce::from(nonce), padded.as_slice()).expect("AES-GCM seals")
    }

    fn decrypt(&mut self, c: &[u8]) -> Option<Vec<u8>> {
        let nonce = counter_nonce(self.reads);
        let mut p = Aes256Gcm::new_from_slice(&self.read).expect("32-byte key").decrypt(&Nonce::from(nonce), c).ok()?;
        self.reads += 1;
        let pad = *p.last()? as usize;
        if pad + 1 > p.len() {
            return None;
        }
        p.truncate(p.len() - pad - 1);
        Some(p)
    }
}

/// How the platform carries the tunnel's messages (binary WebSocket
/// messages, each way).
pub trait Tunnel {
    fn send(&mut self, data: &[u8]) -> Result<(), String>;
    fn recv(&mut self) -> Result<Vec<u8>, String>;
}

// ------------------------------------------------------------- the phone

/// A page's request, to be answered by a phone: the QR code to show, and
/// what to send once the phone is found.
pub struct Phone {
    /// What the QR code says: "FIDO:/" and digits.
    pub qr: String,
    identity: SecretKey,
    secret: [u8; 16],
    eid_key: [u8; 64],
    /// The CTAP2 command: its byte, then CBOR.
    command: Vec<u8>,
}

impl Phone {
    /// The phone's part in request `r`, and the client data the page's
    /// answer will carry.
    pub fn new(r: &Request) -> (Phone, String) {
        let identity = SecretKey::random(&mut OsRng);
        let mut secret = [0u8; 16];
        OsRng.fill_bytes(&mut secret);
        let now = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
        let qr = Cbor::Map(vec![
            (int(0), bytes(identity.public_key().to_encoded_point(true).as_bytes())),
            (int(1), bytes(&secret)),
            (int(2), int(DOMAINS.len() as i64)),
            (int(3), int(now)),
            (int(4), Cbor::Bool(false)),
            (int(5), text(if r.op == Op::Create { "mc" } else { "ga" })),
        ]);
        let client = client_data(if r.op == Op::Create { "webauthn.create" } else { "webauthn.get" }, r);
        let phone = Phone {
            qr: format!("FIDO:/{}", digits(&to_cbor(&qr))),
            identity,
            eid_key: derive(&secret, &[], EID_KEY),
            secret,
            command: command(r, &Sha256::digest(client.as_bytes())),
        };
        (phone, client)
    }

    /// The QR code's modules, row by row (true: dark), and its width.
    pub fn qr_modules(&self) -> (usize, Vec<bool>) {
        match qrcode::QrCode::new(self.qr.as_bytes()) {
            Ok(code) => (code.width(), code.to_colors().into_iter().map(|c| c == qrcode::Color::Dark).collect()),
            Err(_) => (0, Vec::new()),
        }
    }

    /// Whether a Bluetooth advert (a service's data) is this phone's.
    pub fn find(&self, advert: &[u8]) -> Option<Found> {
        let eid = decrypt_advert(&self.eid_key, advert)?;
        Some(Found { eid, domain: domain(u16::from_le_bytes([eid[14], eid[15]]))?, routing_id: [eid[11], eid[12], eid[13]] })
    }

    /// Where the phone's tunnel is joined.
    pub fn url(&self, f: &Found) -> String {
        let tunnel: [u8; 16] = derive(&self.secret, &[], TUNNEL_ID);
        format!("wss://{}/cable/connect/{}/{}", f.domain, hex(&f.routing_id), hex(&tunnel))
    }

    /// The exchange, over a joined tunnel: the handshake, then the command.
    /// `step` hears when the phone is connected ("ready"). The phone's
    /// CTAP2 reply: its status byte, then CBOR.
    pub fn run(&self, f: &Found, t: &mut dyn Tunnel, step: &mut dyn FnMut(&'static str)) -> Result<Vec<u8>, String> {
        let psk: [u8; 32] = derive(&self.secret, &f.eid, PSK);
        let mut noise = Noise::new(NOISE_KN);
        noise.mix_hash(&[1]);
        noise.mix_hash(&point(&self.identity.public_key()));
        noise.mix_key_and_hash(&psk);
        let ephemeral = SecretKey::random(&mut OsRng);
        let e = point(&ephemeral.public_key());
        noise.mix_hash(&e);
        noise.mix_key(&e);
        let mut hello = e;
        hello.extend(noise.encrypt_and_hash(&[]));
        t.send(&hello)?;

        let reply = t.recv()?;
        let lost = || "The phone's answer didn't check out.".to_string();
        if reply.len() != 65 + 16 {
            return Err(lost());
        }
        let peer = PublicKey::from_sec1_bytes(&reply[..65]).map_err(|_| lost())?;
        noise.mix_hash(&reply[..65]);
        noise.mix_key(&reply[..65]);
        noise.mix_key(diffie_hellman(ephemeral.to_nonzero_scalar(), peer.as_affine()).raw_secret_bytes());
        noise.mix_key(diffie_hellman(self.identity.to_nonzero_scalar(), peer.as_affine()).raw_secret_bytes());
        if noise.decrypt_and_hash(&reply[65..]).filter(|p| p.is_empty()).is_none() {
            return Err(lost());
        }
        let (write, read) = noise.split();
        let mut c = Crypter { read, write, reads: 0, writes: 0 };

        // The phone's first message: its getInfo, and what it supports. A
        // message that is exactly one CBOR map is protocol revision 1, whose
        // messages start with their type; revision 0 padded this one.
        let first = c.decrypt(&t.recv()?).ok_or_else(lost)?;
        let mut rest = first.as_slice();
        let typed = matches!(ciborium::from_reader::<Cbor, _>(&mut rest), Ok(Cbor::Map(_))) && rest.is_empty();
        step("ready");

        let mut command = self.command.clone();
        if typed {
            command.insert(0, MSG_CTAP);
        }
        t.send(&c.encrypt(&command))?;
        loop {
            let m = c.decrypt(&t.recv()?).ok_or_else(lost)?;
            if !typed {
                return Ok(m);
            }
            match m.split_first() {
                Some((&MSG_CTAP, reply)) => {
                    let _ = t.send(&c.encrypt(&[MSG_SHUTDOWN]));
                    return Ok(reply.to_vec());
                }
                // Linking information, for a phone to remember this
                // computer: Kalpa Browser doesn't keep it.
                Some((&MSG_UPDATE, _)) => continue,
                _ => return Err(lost()),
            }
        }
    }
}

fn credentials(ids: &[Vec<u8>]) -> Cbor {
    Cbor::Array(ids.iter().map(|id| Cbor::Map(vec![(text("id"), bytes(id)), (text("type"), text("public-key"))])).collect())
}

/// The CTAP2 command for request `r` (canonical CBOR: keys in order).
fn command(r: &Request, client_hash: &[u8]) -> Vec<u8> {
    let uv = r.verify != Verify::Discouraged;
    let (op, map) = if r.op == Op::Create {
        let mut rp = vec![(text("id"), text(&r.rp_id))];
        if !r.rp_name.is_empty() {
            rp.push((text("name"), text(&r.rp_name)));
        }
        let mut user = Vec::new();
        if let Some(u) = &r.user {
            user.push((text("id"), bytes(&u.id)));
            if !u.name.is_empty() {
                user.push((text("name"), text(&u.name)));
            }
            if !u.display_name.is_empty() {
                user.push((text("displayName"), text(&u.display_name)));
            }
        }
        let mut m = vec![
            (int(1), bytes(client_hash)),
            (int(2), Cbor::Map(rp)),
            (int(3), Cbor::Map(user)),
            (int(4), Cbor::Array(vec![Cbor::Map(vec![(text("alg"), int(ES256)), (text("type"), text("public-key"))])])),
        ];
        if !r.listed.is_empty() {
            m.push((int(5), credentials(&r.listed)));
        }
        let mut options = vec![(text("rk"), Cbor::Bool(true))];
        if uv {
            options.push((text("uv"), Cbor::Bool(true)));
        }
        m.push((int(7), Cbor::Map(options)));
        (CTAP_MAKE_CREDENTIAL, m)
    } else {
        let mut m = vec![(int(1), text(&r.rp_id)), (int(2), bytes(client_hash))];
        if !r.listed.is_empty() {
            m.push((int(3), credentials(&r.listed)));
        }
        if uv {
            m.push((int(5), Cbor::Map(vec![(text("uv"), Cbor::Bool(true))])));
        }
        (CTAP_GET_ASSERTION, m)
    };
    let mut out = vec![op];
    out.extend(to_cbor(&Cbor::Map(map)));
    out
}

// ------------------------------------------------------------ the answer

/// What a CTAP2 error tells the page.
fn ctap_fail(status: u8) -> Fail {
    match status {
        // CREDENTIAL_EXCLUDED: the phone has a passkey for this account.
        0x19 => Fail::new("InvalidStateError", "The user has a passkey for this site already."),
        _ => Fail::not_allowed(),
    }
}

/// The page's answer (JSON) to request `r`, from the phone's reply.
pub fn answer(r: &Request, client: &str, reply: Result<Vec<u8>, Fail>) -> String {
    match reply.and_then(|m| decode(r, client, &m)) {
        Ok(json) => json,
        Err(f) => f.json(),
    }
}

fn decode(r: &Request, client: &str, reply: &[u8]) -> Result<String, Fail> {
    let bad = || Fail::new("NotAllowedError", "The phone's answer couldn't be read.");
    let (&status, body) = reply.split_first().ok_or_else(bad)?;
    if status != 0 {
        return Err(ctap_fail(status));
    }
    let map = match ciborium::from_reader::<Cbor, _>(body) {
        Ok(Cbor::Map(m)) => m,
        _ => return Err(bad()),
    };
    // Both replies have the authenticator data under 2.
    let auth = field(&map, &int(2)).and_then(|v| v.into_bytes().ok()).ok_or_else(bad)?;
    if auth.len() < 37 || auth[..32] != Sha256::digest(r.rp_id.as_bytes())[..] {
        return Err(bad());
    }
    let client64 = b64(client.as_bytes());
    if r.op == Op::Create {
        // Attested credential data: AAGUID, the id's length and the id, the
        // COSE key.
        if auth[32] & FLAG_AT == 0 || auth.len() < 55 {
            return Err(bad());
        }
        let len = u16::from_be_bytes([auth[53], auth[54]]) as usize;
        let id = auth.get(55..55 + len).ok_or_else(bad)?.to_vec();
        let mut rest = &auth[55 + len..];
        let cose = match ciborium::from_reader::<Cbor, _>(&mut rest) {
            Ok(Cbor::Map(m)) => m,
            _ => return Err(bad()),
        };
        let alg = field(&cose, &int(3)).and_then(|a| a.as_integer()).and_then(|a| i64::try_from(a).ok()).unwrap_or(0);
        let spki = (alg == ES256)
            .then(|| {
                let x = field(&cose, &int(-2))?.into_bytes().ok()?;
                let y = field(&cose, &int(-3))?.into_bytes().ok()?;
                let mut sec1 = vec![4u8];
                sec1.extend(x);
                sec1.extend(y);
                let key = PublicKey::from_sec1_bytes(&sec1).ok()?;
                key.to_public_key_der().ok().map(|d| b64(d.as_bytes()))
            })
            .flatten();
        // Attestation "none": the page asked for no more (Kalpa Browser
        // doesn't pass on who made the phone).
        let att = Cbor::Map(vec![(text("fmt"), text("none")), (text("attStmt"), Cbor::Map(vec![])), (text("authData"), bytes(&auth))]);
        let extensions = if r.cred_props { json!({ "credProps": { "rk": true } }) } else { json!({}) };
        Ok(json!({ "ok": {
            "id": b64(&id),
            "rawId": b64(&id),
            "type": "public-key",
            "authenticatorAttachment": "cross-platform",
            "response": {
                "clientDataJSON": client64,
                "attestationObject": b64(&to_cbor(&att)),
                "authenticatorData": b64(&auth),
                "transports": ["hybrid", "internal"],
                "publicKey": spki,
                "publicKeyAlgorithm": alg,
            },
            "clientExtensionResults": extensions,
        }})
        .to_string())
    } else {
        let named = field(&map, &int(1)).and_then(|c| c.into_map().ok()).and_then(|c| field(&c, &text("id"))).and_then(|id| id.into_bytes().ok());
        let id = named.or_else(|| (r.listed.len() == 1).then(|| r.listed[0].clone())).ok_or_else(bad)?;
        let signature = field(&map, &int(3)).and_then(|v| v.into_bytes().ok()).ok_or_else(bad)?;
        let user = field(&map, &int(4)).and_then(|u| u.into_map().ok()).and_then(|u| field(&u, &text("id"))).and_then(|id| id.into_bytes().ok());
        Ok(json!({ "ok": {
            "id": b64(&id),
            "rawId": b64(&id),
            "type": "public-key",
            "authenticatorAttachment": "cross-platform",
            "response": {
                "clientDataJSON": client64,
                "authenticatorData": b64(&auth),
                "signature": b64(&signature),
                "userHandle": user.map(|u| b64(&u)).map(Value::from).unwrap_or(Value::Null),
            },
            "clientExtensionResults": {},
        }})
        .to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::passkeys::{parse, unb64, FLAG_UP, FLAG_UV};
    use aes::cipher::BlockEncrypt;
    use p256::ecdsa::{signature::Signer, signature::Verifier, DerSignature, Signature, SigningKey, VerifyingKey};
    use p256::pkcs8::DecodePublicKey;
    use std::collections::VecDeque;

    #[test]
    fn encodings_match_chromium() {
        // Chromium's own test vectors (device/fido/cable/v2_handshake_unittest.cc).
        assert_eq!(digits(&[b'a', b'b', 255]), "16736865");
        assert_eq!(domain(0).unwrap(), "cable.ua5v.com");
        assert_eq!(domain(1).unwrap(), "cable.auth.com");
        assert_eq!(domain(2), None);
        assert_eq!(domain(266).unwrap(), "cable.wufkweyy3uaxb.com");
        assert_eq!(digits(&[0; 7]), "0".repeat(17));
        assert_eq!(digits(&[255; 7]), format!("{:017}", (1u64 << 56) - 1));
    }

    fn undigits(s: &str) -> Vec<u8> {
        let mut out = Vec::new();
        let mut s = s;
        while !s.is_empty() {
            let w = s.len().min(17);
            let n = [0, 3, 5, 8, 10, 13, 15, 17].iter().position(|&x| x == w).unwrap();
            let v: u64 = s[..w].parse().unwrap();
            out.extend_from_slice(&v.to_le_bytes()[..n]);
            s = &s[w..];
        }
        out
    }

    fn request(json: Value) -> Request {
        parse(&json.to_string(), "https://login.example.com").unwrap()
    }

    fn get_request(allow: &[&[u8]]) -> Request {
        let allow: Vec<Value> = allow.iter().map(|id| json!({ "type": "public-key", "id": b64(id) })).collect();
        request(json!({ "op": "get", "id": "g", "options": { "challenge": b64(b"challenge-for-get"), "rpId": "example.com", "allowCredentials": allow } }))
    }

    fn create_request() -> Request {
        request(json!({ "op": "create", "id": "c", "options": {
            "challenge": b64(b"challenge-for-create"),
            "rp": { "id": "example.com", "name": "Example" },
            "user": { "id": b64(b"user-7"), "name": "ada@example.com", "displayName": "Ada" },
            "pubKeyCredParams": [{ "type": "public-key", "alg": -7 }],
            "extensions": { "credProps": true },
        }}))
    }

    #[test]
    fn the_qr_code_carries_the_key_and_secret() {
        let (phone, client) = Phone::new(&create_request());
        assert!(client.contains(r#""type":"webauthn.create""#));
        let data = undigits(phone.qr.strip_prefix("FIDO:/").unwrap());
        let m = ciborium::from_reader::<Cbor, _>(data.as_slice()).unwrap().into_map().unwrap();
        assert_eq!(m.iter().map(|(k, _)| k.as_integer().map(i64::try_from).unwrap().unwrap()).collect::<Vec<_>>(), [0, 1, 2, 3, 4, 5]);
        let key = field(&m, &int(0)).unwrap().into_bytes().unwrap();
        assert_eq!(PublicKey::from_sec1_bytes(&key).unwrap(), phone.identity.public_key());
        assert_eq!(field(&m, &int(1)).unwrap().into_bytes().unwrap(), phone.secret);
        assert_eq!(field(&m, &int(2)), Some(int(2)));
        assert_eq!(field(&m, &int(5)), Some(text("mc")));
        let (width, modules) = phone.qr_modules();
        assert!(width >= 21 && modules.len() == width * width);
        // The finder pattern's corner.
        assert!(modules[0] && modules[6] && !modules[width + 1]);
    }

    /// A phone, as Chromium's RespondToHandshake and Crypter write one.
    struct TestPhone {
        qr_secret: [u8; 16],
        browser_identity: Vec<u8>,
        eid: [u8; 16],
        crypter: Option<Crypter>,
        out: VecDeque<Vec<u8>>,
        /// What the phone answers the command with (status, then CBOR).
        reply: Vec<u8>,
        command: Option<Vec<u8>>,
        shut_down: bool,
        send_update: bool,
    }

    impl TestPhone {
        fn advert(&self) -> Vec<u8> {
            let key: [u8; 64] = derive(&self.qr_secret, &[], EID_KEY);
            let mut block = aes::Block::from(self.eid);
            aes::Aes256::new_from_slice(&key[..32]).unwrap().encrypt_block(&mut block);
            let mut mac = <Hmac<Sha256> as Mac>::new_from_slice(&key[32..]).unwrap();
            mac.update(&block);
            let mut advert = block.to_vec();
            advert.extend_from_slice(&mac.finalize().into_bytes()[..4]);
            advert
        }

        fn respond(&mut self, hello: &[u8]) {
            let psk: [u8; 32] = derive(&self.qr_secret, &self.eid, PSK);
            let mut noise = Noise::new(NOISE_KN);
            noise.mix_hash(&[1]);
            noise.mix_hash(&self.browser_identity);
            noise.mix_key_and_hash(&psk);
            noise.mix_hash(&hello[..65]);
            noise.mix_key(&hello[..65]);
            let peer = PublicKey::from_sec1_bytes(&hello[..65]).unwrap();
            assert_eq!(noise.decrypt_and_hash(&hello[65..]).unwrap(), b"");
            let ephemeral = SecretKey::random(&mut OsRng);
            let e = point(&ephemeral.public_key());
            noise.mix_hash(&e);
            noise.mix_key(&e);
            noise.mix_key(diffie_hellman(ephemeral.to_nonzero_scalar(), peer.as_affine()).raw_secret_bytes());
            let identity = PublicKey::from_sec1_bytes(&self.browser_identity).unwrap();
            noise.mix_key(diffie_hellman(ephemeral.to_nonzero_scalar(), identity.as_affine()).raw_secret_bytes());
            let mut answer = e;
            answer.extend(noise.encrypt_and_hash(&[]));
            self.out.push_back(answer);
            let (read, write) = noise.split();
            let mut c = Crypter { read, write, reads: 0, writes: 0 };
            let info = Cbor::Map(vec![(int(1), bytes(b"\xa1\x01\x81\x68FIDO_2_0")), (int(3), Cbor::Array(vec![text("ctap")]))]);
            self.out.push_back(c.encrypt(&to_cbor(&info)));
            self.crypter = Some(c);
        }
    }

    impl Tunnel for TestPhone {
        fn send(&mut self, data: &[u8]) -> Result<(), String> {
            let Some(c) = self.crypter.as_mut() else {
                self.respond(data);
                return Ok(());
            };
            let m = c.decrypt(data).expect("the phone reads the browser's message");
            if m == [MSG_SHUTDOWN] {
                self.shut_down = true;
                return Ok(());
            }
            assert_eq!(m[0], MSG_CTAP);
            self.command = Some(m[1..].to_vec());
            if self.send_update {
                let update = c.encrypt(&[MSG_UPDATE, 0xa0]);
                self.out.push_back(update);
            }
            let mut reply = vec![MSG_CTAP];
            reply.extend_from_slice(&self.reply);
            let reply = c.encrypt(&reply);
            self.out.push_back(reply);
            Ok(())
        }

        fn recv(&mut self) -> Result<Vec<u8>, String> {
            self.out.pop_front().ok_or_else(|| "nothing to read".to_string())
        }
    }

    fn test_phone(phone: &Phone, relay: u16, reply: Vec<u8>) -> TestPhone {
        let mut eid = [0u8; 16];
        OsRng.fill_bytes(&mut eid[1..11]);
        eid[11..14].copy_from_slice(&[0xab, 0xcd, 0xef]);
        eid[14..].copy_from_slice(&relay.to_le_bytes());
        TestPhone {
            qr_secret: phone.secret,
            browser_identity: point(&phone.identity.public_key()),
            eid,
            crypter: None,
            out: VecDeque::new(),
            reply,
            command: None,
            shut_down: false,
            send_update: true,
        }
    }

    /// What a phone signs in with: authenticator data and a signature over
    /// it and the client data's hash.
    fn assertion(key: &SigningKey, rp: &str, client: &str, id: &[u8], user: &[u8]) -> Vec<u8> {
        let mut auth = Sha256::digest(rp.as_bytes()).to_vec();
        auth.push(FLAG_UP | FLAG_UV);
        auth.extend_from_slice(&[0, 0, 0, 0]);
        let mut signed = auth.clone();
        signed.extend_from_slice(&Sha256::digest(client.as_bytes()));
        let sig: Signature = key.sign(&signed);
        let m = Cbor::Map(vec![
            (int(1), Cbor::Map(vec![(text("id"), bytes(id)), (text("type"), text("public-key"))])),
            (int(2), bytes(&auth)),
            (int(3), bytes(sig.to_der().as_bytes())),
            (int(4), Cbor::Map(vec![(text("id"), bytes(user))])),
        ]);
        let mut reply = vec![0];
        reply.extend(to_cbor(&m));
        reply
    }

    #[test]
    fn a_phone_signs_in_over_the_tunnel() {
        let r = get_request(&[b"cred-1"]);
        let (phone, client) = Phone::new(&r);
        let key = SigningKey::random(&mut OsRng);
        let mut t = test_phone(&phone, 1, Vec::new());
        t.reply = assertion(&key, "example.com", &client, b"cred-1", b"user-7");

        // Only this QR code's phone is found, and an advert that was
        // tampered with isn't.
        let advert = t.advert();
        let found = phone.find(&advert).expect("the phone's advert");
        assert_eq!(found.domain, "cable.auth.com");
        let mut tampered = advert.clone();
        tampered[3] ^= 1;
        assert!(phone.find(&tampered).is_none());
        let (other, _) = Phone::new(&r);
        assert!(other.find(&advert).is_none());
        let url = phone.url(&found);
        assert!(url.starts_with("wss://cable.auth.com/cable/connect/ABCDEF/"), "{url}");
        assert_eq!(url.rsplit('/').next().unwrap().len(), 32);

        let mut steps = Vec::new();
        let reply = phone.run(&found, &mut t, &mut |s| steps.push(s)).expect("the exchange");
        assert_eq!(steps, ["ready"]);
        assert!(t.shut_down, "the browser says goodbye");

        // The command the phone got: getAssertion for the site and the
        // client data, with the allowed passkey, verifying the user.
        let command = t.command.clone().unwrap();
        assert_eq!(command[0], CTAP_GET_ASSERTION);
        let m = ciborium::from_reader::<Cbor, _>(&command[1..]).unwrap().into_map().unwrap();
        assert_eq!(field(&m, &int(1)), Some(text("example.com")));
        assert_eq!(field(&m, &int(2)), Some(bytes(&Sha256::digest(client.as_bytes()))));
        assert_eq!(field(&m, &int(3)), Some(credentials(&[b"cred-1".to_vec()])));
        assert_eq!(field(&m, &int(5)), Some(Cbor::Map(vec![(text("uv"), Cbor::Bool(true))])));

        // The page's answer checks out with the phone's key.
        let a: Value = serde_json::from_str(&answer(&r, &client, Ok(reply))).unwrap();
        let ok = &a["ok"];
        assert_eq!((ok["id"].as_str(), ok["authenticatorAttachment"].as_str()), (Some(b64(b"cred-1").as_str()), Some("cross-platform")));
        let get = |k: &str| unb64(ok["response"][k].as_str().unwrap()).unwrap();
        assert_eq!(get("userHandle"), b"user-7");
        assert_eq!(get("clientDataJSON"), client.as_bytes());
        let mut signed = get("authenticatorData");
        signed.extend_from_slice(&Sha256::digest(client.as_bytes()));
        let sig = DerSignature::from_bytes(&get("signature")).unwrap();
        VerifyingKey::from(&key).verify(&signed, &sig).expect("the phone's signature");
    }

    #[test]
    fn a_phone_makes_a_passkey() {
        let r = create_request();
        let (phone, client) = Phone::new(&r);
        let key = SigningKey::random(&mut OsRng);
        let point = key.verifying_key().to_encoded_point(false);
        let cose = Cbor::Map(vec![
            (int(1), int(2)),
            (int(3), int(-7)),
            (int(-1), int(1)),
            (int(-2), bytes(point.x().unwrap())),
            (int(-3), bytes(point.y().unwrap())),
        ]);
        let mut auth = Sha256::digest(b"example.com").to_vec();
        auth.push(FLAG_UP | FLAG_UV | FLAG_AT);
        auth.extend_from_slice(&[0, 0, 0, 0]);
        auth.extend_from_slice(&[7; 16]);
        auth.extend_from_slice(&5u16.to_be_bytes());
        auth.extend_from_slice(b"new-1");
        auth.extend(to_cbor(&cose));
        let made = Cbor::Map(vec![(int(1), text("packed")), (int(2), bytes(&auth)), (int(3), Cbor::Map(vec![(text("alg"), int(-7))]))]);
        let mut reply = vec![0];
        reply.extend(to_cbor(&made));

        let mut t = test_phone(&phone, 0, reply);
        t.send_update = false;
        let found = phone.find(&t.advert()).unwrap();
        assert_eq!(found.domain, "cable.ua5v.com");
        let reply = phone.run(&found, &mut t, &mut |_| {}).unwrap();
        let command = t.command.clone().unwrap();
        assert_eq!(command[0], CTAP_MAKE_CREDENTIAL);
        let m = ciborium::from_reader::<Cbor, _>(&command[1..]).unwrap().into_map().unwrap();
        assert_eq!(field(&m, &int(2)), Some(Cbor::Map(vec![(text("id"), text("example.com")), (text("name"), text("Example"))])));
        assert_eq!(
            field(&m, &int(3)),
            Some(Cbor::Map(vec![(text("id"), bytes(b"user-7")), (text("name"), text("ada@example.com")), (text("displayName"), text("Ada"))]))
        );
        assert_eq!(field(&m, &int(7)), Some(Cbor::Map(vec![(text("rk"), Cbor::Bool(true)), (text("uv"), Cbor::Bool(true))])));

        let a: Value = serde_json::from_str(&answer(&r, &client, Ok(reply))).unwrap();
        let ok = &a["ok"];
        assert_eq!(ok["id"].as_str(), Some(b64(b"new-1").as_str()));
        assert_eq!(ok["clientExtensionResults"]["credProps"]["rk"], true);
        assert_eq!(ok["response"]["publicKeyAlgorithm"], -7);
        let spki = VerifyingKey::from_public_key_der(&unb64(ok["response"]["publicKey"].as_str().unwrap()).unwrap()).unwrap();
        assert_eq!(spki, *key.verifying_key());
        let att = unb64(ok["response"]["attestationObject"].as_str().unwrap()).unwrap();
        let att = ciborium::from_reader::<Cbor, _>(att.as_slice()).unwrap().into_map().unwrap();
        assert_eq!(field(&att, &text("fmt")), Some(text("none")));
        assert_eq!(field(&att, &text("authData")), Some(bytes(&auth)));
    }

    #[test]
    fn a_phone_that_says_no() {
        let r = get_request(&[]);
        let (_, client) = Phone::new(&r);
        assert!(answer(&r, &client, Ok(vec![0x27])).contains("NotAllowedError"));
        assert!(answer(&r, &client, Ok(vec![0x19])).contains("InvalidStateError"));
        assert!(answer(&r, &client, Err(Fail::not_allowed())).contains("NotAllowedError"));
        // Signed for another site: not passed on.
        let key = SigningKey::random(&mut OsRng);
        assert!(answer(&r, &client, Ok(assertion(&key, "example.org", &client, b"x", b"u"))).contains("NotAllowedError"));
    }
}
