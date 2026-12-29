//! Passphrase-wrapped recovery kit (03-10, D-08, SYNC-04, 03-RESEARCH Pattern 5).
//!
//! The recovery kit is a **passphrase-wrapped age identity** — the recovery private key — shown
//! ONCE at enable time and never persisted unencrypted (D-08). At enable time the recovery age
//! X25519 identity is generated (see [`crate::AgeIdentity`]) and the VDK is wrapped to its pubkey
//! (`wrap_recovery`, in [`crate::vdk`]). [`seal_recovery_kit`] then wraps the recovery IDENTITY
//! itself with `age`'s **scrypt** passphrase mode (D-05 — the scrypt KDF + ChaCha20-Poly1305 are
//! `age`'s, never hand-rolled), producing a [`crate::RecoveryKit`] whose `wrapped_identity` is
//! ciphertext at rest.
//!
//! After a reinstall only the kit + passphrase survive: [`open_recovery_kit`] scrypt-unwraps the
//! recovery identity, which then unwraps the recovery-wrapped VDK ([`crate::unwrap_vdk`]) and
//! decrypts the vault. A wrong passphrase returns [`SyncCryptoError::BadPassphrase`] cleanly — no
//! partial identity, no panic, nothing leaked.

use crate::error::SyncCryptoError;
use crate::types::RecoveryKit;
use crate::vdk::AgeIdentity;
use secrets::{ExposeSecret, SecretString};
use zeroize::Zeroize;

/// Seal the recovery `identity` into a passphrase-wrapped, show-once [`RecoveryKit`] via `age`'s
/// scrypt mode (03-10, D-08). `header` is a non-secret label (vault id / version) for display. The
/// returned `wrapped_identity` is age scrypt ciphertext — the plaintext `AGE-SECRET-KEY-1…` never
/// appears in it — so the kit is safe to render once and is never persisted unencrypted.
pub fn seal_recovery_kit(
    identity: &AgeIdentity,
    passphrase: &SecretString,
    header: &str,
) -> RecoveryKit {
    // `age` owns the scrypt work-factor KDF + the ChaCha20-Poly1305 payload (D-05 — no hand-roll).
    // The default work factor auto-tunes to ~1s of KDF work on this device.
    let recipient = age::scrypt::Recipient::new(passphrase.clone());
    // The recovery identity's secret string (`AGE-SECRET-KEY-1…`) is the plaintext we wrap.
    let secret = identity.expose_secret();
    let wrapped_identity = age::encrypt(&recipient, secret.expose_secret().as_bytes())
        .expect("age scrypt encryption of the recovery identity");
    RecoveryKit { header: header.to_string(), wrapped_identity }
}

/// Open a [`RecoveryKit`] with its passphrase (03-10, SYNC-04). On success the recovery
/// [`AgeIdentity`] is reconstructed (zeroized on drop) so the caller can [`crate::unwrap_vdk`] the
/// recovery-wrapped VDK. A wrong passphrase (or tampered kit) returns
/// [`SyncCryptoError::BadPassphrase`] cleanly — no partial identity, no plaintext leak.
pub fn open_recovery_kit(
    kit: &RecoveryKit,
    passphrase: &SecretString,
) -> Result<AgeIdentity, SyncCryptoError> {
    let identity = age::scrypt::Identity::new(passphrase.clone());
    // A wrong passphrase fails the scrypt AEAD open — map every age error to a single, static
    // `crypto/bad_passphrase` so the error itself reveals nothing about the key material.
    let decrypted =
        age::decrypt(&identity, &kit.wrapped_identity).map_err(|_| SyncCryptoError::BadPassphrase)?;
    // `decrypted` is the recovery identity's `AGE-SECRET-KEY-1…` secret string bytes. Move them
    // straight into a `SecretString` (zeroized on drop); scrub the buffer on the invalid-UTF-8 path.
    let secret_str = String::from_utf8(decrypted).map_err(|e| {
        let mut bytes = e.into_bytes();
        bytes.zeroize();
        SyncCryptoError::BadPassphrase
    })?;
    Ok(AgeIdentity::from_secret(SecretString::from(secret_str)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn contains(haystack: &[u8], needle: &[u8]) -> bool {
        !needle.is_empty() && haystack.windows(needle.len()).any(|w| w == needle)
    }

    /// D-08: the kit is encrypted at rest — the plaintext `AGE-SECRET-KEY` bech32 HRP of the
    /// recovery identity must never appear in `wrapped_identity`.
    #[test]
    fn wrapped_identity_is_ciphertext_not_a_bare_key() {
        let recovery = AgeIdentity::generate();
        let kit = seal_recovery_kit(
            &recovery,
            &SecretString::from("correct horse battery staple".to_string()),
            "lattice-vault-1/v1",
        );
        assert!(
            !contains(&kit.wrapped_identity, b"AGE-SECRET-KEY"),
            "wrapped_identity must be scrypt ciphertext, never a bare AGE-SECRET-KEY string",
        );
        // Round-trips back to the same identity (same public recipient).
        let opened = open_recovery_kit(
            &kit,
            &SecretString::from("correct horse battery staple".to_string()),
        )
        .expect("right passphrase opens the kit");
        assert_eq!(opened.recipient(), recovery.recipient());
    }
}
