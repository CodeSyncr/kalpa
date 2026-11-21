//! Signed update manifests (ADR-0010), as `kalpa publish` writes them.

use base64::Engine;
use serde::Deserialize;
use sha2::{Digest, Sha256};

pub const FORMAT: u32 = 1;

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub format: u32,
    pub image: String,
    pub arch: String,
    pub version: String,
    pub channel: String,
    #[allow(dead_code)] // informational; the UKI carries the root hash it boots with
    pub created: i64,
    #[allow(dead_code)]
    pub root_hash: String,
    pub usr: File,
    pub verity: File,
    /// One UKI per target slot ("a", "b"): each boots its own slot.
    pub ukis: std::collections::BTreeMap<String, File>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct File {
    #[serde(default)]
    #[allow(dead_code)]
    pub name: String,
    pub size: u64,
    pub sha256: String,
    pub chunks: Vec<Chunk>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Chunk {
    pub sha256: String,
    pub size: usize,
}

#[derive(Deserialize)]
struct Sig {
    key_id: String,
    sig: String,
}

/// A release public key (`kalpa-ed25519-public <id>` + base64 line).
pub struct PublicKey {
    key: ed25519_dalek::VerifyingKey,
    id: String,
}

pub fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

impl PublicKey {
    pub fn parse(text: &str) -> Result<Self, String> {
        let lines: Vec<&str> = text.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
        if lines.len() != 2 || !lines[0].starts_with("kalpa-ed25519-public ") {
            return Err("not a kalpa-ed25519-public key file".into());
        }
        let raw = base64::engine::general_purpose::STANDARD
            .decode(lines[1])
            .map_err(|_| "bad key data".to_string())?;
        let bytes: [u8; 32] = raw.try_into().map_err(|_| "bad key length".to_string())?;
        let key = ed25519_dalek::VerifyingKey::from_bytes(&bytes).map_err(|e| e.to_string())?;
        let id = hex(&Sha256::digest(bytes))[..16].to_string();
        Ok(PublicKey { key, id })
    }

    /// Checks the detached signature over `body` and decodes the manifest.
    pub fn verify(&self, body: &[u8], sig_json: &[u8]) -> Result<Manifest, String> {
        let sig: Sig = serde_json::from_slice(sig_json).map_err(|_| "unreadable signature".to_string())?;
        if sig.key_id != self.id {
            return Err(format!("signed by key {}, expected {}", sig.key_id, self.id));
        }
        let raw = base64::engine::general_purpose::STANDARD
            .decode(&sig.sig)
            .map_err(|_| "bad signature encoding".to_string())?;
        let raw: [u8; 64] = raw.try_into().map_err(|_| "bad signature length".to_string())?;
        self.key
            .verify_strict(body, &ed25519_dalek::Signature::from_bytes(&raw))
            .map_err(|_| "signature does not verify".to_string())?;
        let m: Manifest = serde_json::from_slice(body).map_err(|e| format!("manifest: {e}"))?;
        if m.format != FORMAT {
            return Err(format!("manifest format {}; kalpad reads {FORMAT}", m.format));
        }
        Ok(m)
    }
}
