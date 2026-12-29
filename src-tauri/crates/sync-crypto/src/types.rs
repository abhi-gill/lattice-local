//! E2E crypto contracts: the Vault-Data-Key wrap hierarchy, per-device + recovery identities, the
//! encrypted path-meta record, the recovery kit, and the E2E state flag (D-05/D-06/D-08).
//!
//! Layering note: `sync-core` depends on `sync-crypto` (the engine drives crypto), so these types
//! must NOT import `sync-core`'s `DeviceId`/`VersionVector`/`ContentHash` (that would be a cycle).
//! Cross-layer fields therefore use their structural wire form — a plain `String` device id and a
//! `BTreeMap<String, u64>` version vector — which serialize identically to the `sync-core` types
//! the engine converts them to/from. `sync-core` remains the single home of the typed vocabulary.
//!
//! Key material is non-`Serialize` and zeroized on drop, mirroring the `secrets` crate discipline,
//! so a VDK can never become a Tauri command return type / reach the webview.

use chacha20poly1305::aead::Generate;
use hkdf::Hkdf;
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use std::collections::BTreeMap;
use zeroize::Zeroize;

/// Vault Data Key — 32 random bytes generated once per vault when E2E is enabled (D-05). Content
/// and path-meta keys are HKDF-derived from it; the VDK itself is only ever stored *wrapped*
/// (per-device + recovery). Non-`Serialize` and zeroized on drop; there is no getter returning the
/// raw bytes to the webview.
///
/// ```compile_fail
/// // A VDK cannot be serialized to the webview.
/// let v = sync_crypto::Vdk::from_bytes([0u8; 32]);
/// let _ = serde_json::to_string(&v);
/// ```
pub struct Vdk([u8; 32]);

impl Vdk {
    /// Generate a fresh random VDK (03-07). 32 bytes from the OS CSPRNG (via `getrandom`, through
    /// the `aead`/`crypto-common` [`Generate`] impl for `[u8; 32]`).
    pub fn generate() -> Self {
        Self(<[u8; 32] as Generate>::generate())
    }

    /// Construct from raw bytes (device/recovery unwrap path). Consumes the bytes; does not expose
    /// them back out.
    pub fn from_bytes(bytes: [u8; 32]) -> Self {
        Self(bytes)
    }

    /// Crate-internal only: the raw VDK bytes, for `age`-wrapping the key to a recipient. This is
    /// NOT `pub` — it can never reach a Tauri command / the webview (D-05).
    pub(crate) fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }

    /// Rust-internal only: derive an HKDF-SHA256 subkey for `label` ("content" / "meta") bound to a
    /// `file_id`. The VDK is the IKM; `label || 0x00 || file_id` is the HKDF `info`, so distinct
    /// labels and distinct `file_id`s yield independent subkeys (no key reuse across files). Never
    /// returns the VDK itself (D-05/D-06).
    pub fn derive_subkey(&self, label: &[u8], file_id: &str) -> [u8; 32] {
        let hk = Hkdf::<Sha256>::new(None, &self.0);
        let mut info = Vec::with_capacity(label.len() + 1 + file_id.len());
        info.extend_from_slice(label);
        info.push(0); // domain separator between label and file_id
        info.extend_from_slice(file_id.as_bytes());
        let mut okm = [0u8; 32];
        hk.expand(&info, &mut okm).expect("32 bytes is a valid HKDF-SHA256 output length");
        info.zeroize();
        okm
    }
}

impl Drop for Vdk {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

/// Public enrollment record for one device: its id and age X25519 recipient (public key). Carries
/// no secret — the matching private key lives only in that device's OS keychain.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceIdentity {
    /// Structural device id (see module note); maps to `sync_core::DeviceId`.
    pub device_id: String,
    /// age X25519 recipient, e.g. `age1...`.
    pub pubkey: String,
}

/// The VDK wrapped (age-encrypted) to one recipient — a device pubkey or the recovery pubkey.
/// Ciphertext only; safe to store on the server.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WrappedVdk(pub Vec<u8>);

/// Offline recovery kit (D-08): a passphrase-wrapped age identity (via age's scrypt mode), shown
/// **once** at enable time. This is the ONLY crypto type that crosses to the webview, and even then
/// `wrapped_identity` is ciphertext — never a bare identity string.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecoveryKit {
    /// Human-readable header (vault id / label / version) — no secret.
    pub header: String,
    /// The recovery age identity, passphrase-wrapped (age scrypt). Encrypted at rest.
    pub wrapped_identity: Vec<u8>,
}

/// Per-file metadata, held in **plaintext only client-side** and on the server only as the
/// encrypted `meta_ct` blob (D-06). `vv` is the structural version vector (see module note).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PathMeta {
    pub path: String,
    pub vv: BTreeMap<String, u64>,
    /// blake3 hex content hash; maps to `sync_core::ContentHash`.
    pub content_hash: String,
}

/// Authenticated E2E state for a vault (03-RESEARCH Pattern 6). `enabled` is bound into the
/// encrypted meta (not server-mutable to `false` without the key); `locked` is a device-local hard
/// stop when this device lacks the VDK (D-07 — no silent plaintext fallback).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct E2eState {
    pub enabled: bool,
    pub locked: bool,
}
