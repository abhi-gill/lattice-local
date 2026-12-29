//! The E2E content envelope + recovery kit + no-plaintext guard (D-05/D-07/D-08, 03-RESEARCH
//! Patterns 5/6).
//!
//! Content is encrypted with `age` (X25519 + ChaCha20-Poly1305) under a per-file key derived as
//! `HKDF(VDK, "content" || file_id)` — the HKDF output is used as a deterministic age x25519
//! identity, so `age` still performs ALL AEAD / nonce / framing work and nothing is hand-rolled
//! (D-05). The per-device/recovery VDK wrap hierarchy lives in [`crate::vdk`]; the HKDF-keyed
//! path-meta records live in [`crate::pathmeta`].
//!
//! 03-07 fills content round-trip + ciphertext. The recovery kit ([`crate::recovery`]) and the
//! E2E_LOCKED guard ([`crate::guard`]) are owned by 03-10 and live in their own modules; this
//! module owns only the content envelope.

use crate::error::SyncCryptoError;
use crate::types::Vdk;
use zeroize::Zeroize;

/// Bech32 HRP for an age X25519 secret key, matching `age`'s own `AGE-SECRET-KEY-` prefix.
const AGE_SECRET_HRP: bech32::Hrp = bech32::Hrp::parse_unchecked("AGE-SECRET-KEY-");

/// Turn the per-file content subkey `HKDF(VDK, "content" || file_id)` into a deterministic `age`
/// X25519 identity. The 32-byte HKDF output is a uniformly-random scalar — a sound X25519 private
/// key — serialized as the `AGE-SECRET-KEY-1…` bech32 string that `age` parses. `age` then does the
/// ephemeral-static ECDH + ChaCha20-Poly1305 payload (D-05); we never touch the AEAD ourselves.
fn content_identity(vdk: &Vdk, file_id: &str) -> age::x25519::Identity {
    let mut subkey = vdk.derive_subkey(b"content", file_id);
    let mut secret = bech32::encode_upper::<bech32::Bech32>(AGE_SECRET_HRP, &subkey)
        .expect("bech32 encode of a 32-byte scalar");
    subkey.zeroize();
    let identity = secret
        .parse::<age::x25519::Identity>()
        .expect("a bech32-encoded 32-byte scalar is a valid age x25519 identity");
    secret.zeroize();
    identity
}

/// Encrypt `plaintext` under the per-file content key `HKDF(VDK, "content" || file_id)` (03-07,
/// D-05) using `age`. The returned blob is what the server stores as `blob_ct` — it contains no
/// plaintext (age ciphertext). A fresh ephemeral key per call randomises the output.
pub fn encrypt_content(vdk: &Vdk, file_id: &str, plaintext: &[u8]) -> Vec<u8> {
    let recipient = content_identity(vdk, file_id).to_public();
    age::encrypt(&recipient, plaintext).expect("age content encryption")
}

/// Decrypt a content blob produced by [`encrypt_content`] (03-07). Byte-identical round-trip; a
/// wrong `file_id`/VDK or tampered ciphertext returns [`SyncCryptoError::Decrypt`].
pub fn decrypt_content(
    vdk: &Vdk,
    file_id: &str,
    ciphertext: &[u8],
) -> Result<Vec<u8>, SyncCryptoError> {
    let identity = content_identity(vdk, file_id);
    age::decrypt(&identity, ciphertext).map_err(|_| SyncCryptoError::Decrypt)
}
