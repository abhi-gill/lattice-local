//! HKDF-subkeyed AEAD path-metadata records (03-07, D-06, 03-RESEARCH Pattern 5).
//!
//! Each file's [`PathMeta`] (plaintext path + version vector + content hash) is sealed under a
//! per-file subkey `Hkdf<Sha256>(VDK, "meta" || file_id)` (derived by [`Vdk::derive_subkey`]). The
//! server stores only the resulting `meta_ct` blob — it never sees the plaintext path (D-06). A
//! rename is a cheap meta-only re-encrypt under the SAME per-file subkey.
//!
//! AEAD choice — **XChaCha20-Poly1305** (192-bit / 24-byte random nonce) rather than
//! ChaCha20-Poly1305's 96-bit nonce (W6 plan-check hardening). Because a rename re-encrypts the
//! meta record under the same per-file subkey, a random 96-bit nonce would accrue birthday-bound
//! collision risk over a file's lifetime of renames; the 192-bit XChaCha nonce makes random-nonce
//! reuse negligible, so no per-subkey counter is required. This is the one sanctioned direct use of
//! `chacha20poly1305` — `age` carries everything else (D-05). The nonce is prepended to the
//! ciphertext and the Poly1305 tag authenticates the record (tampering → `crypto/decrypt`).

use crate::error::SyncCryptoError;
use crate::types::{PathMeta, Vdk};
use chacha20poly1305::aead::{Aead, Generate, KeyInit};
use chacha20poly1305::{Key, XChaCha20Poly1305, XNonce};
use zeroize::Zeroize;

/// XChaCha20-Poly1305 nonce length (192-bit).
const XNONCE_LEN: usize = 24;

/// Build the per-file meta cipher keyed by `Hkdf<Sha256>(VDK, "meta" || file_id)`. Distinct
/// `file_id`s (and the distinct "meta" vs "content" labels) yield independent subkeys, so there is
/// no key reuse across files (D-06, threat T-03-07-4).
fn meta_cipher(vdk: &Vdk, file_id: &str) -> XChaCha20Poly1305 {
    let mut subkey = vdk.derive_subkey(b"meta", file_id);
    let key = Key::from(subkey);
    subkey.zeroize();
    XChaCha20Poly1305::new(&key)
}

/// Encrypt a [`PathMeta`] record under the per-file meta subkey (03-07, D-06). The returned blob is
/// the server's `meta_ct` — `[ 24-byte nonce || XChaCha20-Poly1305(ciphertext||tag) ]`. The
/// plaintext path never leaves the client.
pub fn encrypt_meta(vdk: &Vdk, file_id: &str, meta: &PathMeta) -> Vec<u8> {
    let mut plaintext = serde_json::to_vec(meta).expect("PathMeta serializes to JSON");
    let cipher = meta_cipher(vdk, file_id);
    let nonce = XNonce::generate(); // 24 random bytes from the OS CSPRNG
    let ciphertext = cipher
        .encrypt(&nonce, plaintext.as_slice())
        .expect("XChaCha20-Poly1305 meta encryption");
    plaintext.zeroize();

    let mut out = Vec::with_capacity(XNONCE_LEN + ciphertext.len());
    out.extend_from_slice(nonce.as_slice());
    out.extend_from_slice(&ciphertext);
    out
}

/// Decrypt a `meta_ct` record produced by [`encrypt_meta`] (03-07). Rebuilds the client-side
/// manifest entry. A wrong `file_id`/VDK, a truncated blob, or tampering returns
/// [`SyncCryptoError::Decrypt`].
pub fn decrypt_meta(vdk: &Vdk, file_id: &str, meta_ct: &[u8]) -> Result<PathMeta, SyncCryptoError> {
    if meta_ct.len() < XNONCE_LEN {
        return Err(SyncCryptoError::Decrypt);
    }
    let (nonce_bytes, ciphertext) = meta_ct.split_at(XNONCE_LEN);
    let nonce = XNonce::try_from(nonce_bytes).map_err(|_| SyncCryptoError::Decrypt)?;
    let cipher = meta_cipher(vdk, file_id);
    let mut plaintext =
        cipher.decrypt(&nonce, ciphertext).map_err(|_| SyncCryptoError::Decrypt)?;
    let meta = serde_json::from_slice::<PathMeta>(&plaintext).map_err(|_| SyncCryptoError::Decrypt);
    plaintext.zeroize();
    meta
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    fn meta(path: &str) -> PathMeta {
        PathMeta {
            path: path.to_string(),
            vv: BTreeMap::from([("device-a".to_string(), 1u64)]),
            content_hash: "abc123".to_string(),
        }
    }

    /// Distinct `file_id`s must produce independent subkeys: a record sealed for one `file_id` must
    /// NOT decrypt under another (no cross-file key reuse — D-06, T-03-07-4).
    #[test]
    fn distinct_file_ids_use_distinct_subkeys() {
        let vdk = Vdk::generate();
        let ct = encrypt_meta(&vdk, "file-a", &meta("Notes/A.md"));
        assert!(
            decrypt_meta(&vdk, "file-b", &ct).is_err(),
            "a meta record must not decrypt under a different file_id",
        );
        assert_eq!(decrypt_meta(&vdk, "file-a", &ct).unwrap(), meta("Notes/A.md"));
    }

    /// A rename re-encrypts under the same subkey; two encryptions must differ (random nonce) yet
    /// both round-trip.
    #[test]
    fn rename_reencrypt_differs_but_roundtrips() {
        let vdk = Vdk::generate();
        let first = encrypt_meta(&vdk, "file-a", &meta("Notes/Old.md"));
        let second = encrypt_meta(&vdk, "file-a", &meta("Notes/New.md"));
        assert_ne!(first, second, "distinct nonces must yield distinct ciphertext");
        assert_eq!(decrypt_meta(&vdk, "file-a", &second).unwrap(), meta("Notes/New.md"));
    }
}
